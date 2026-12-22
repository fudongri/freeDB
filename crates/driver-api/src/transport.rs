//! SSH 隧道与 SOCKS5/HTTP 代理的本地转发层。
//!
//! 驱动把连接目标改到本机临时端口，由这里建立的本地 listener 负责把流量
//! 通过 SSH direct-tcpip 或代理隧道转发到真实数据库；TLS 校验仍由驱动
//! 使用连接配置里的原始主机名完成。

use base64::Engine;
use core_domain::{AppError, AppResult, ConnectionProfile, ProxyConfig, ProxyType, SshAuthMethod, SshTunnelConfig};
use i18n::tr;
use russh::client::Handler;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::agent::AgentIdentity;
use russh::keys::{load_secret_key, PrivateKeyWithHashAlg};
use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::AbortHandle;

struct AcceptAllHandler;

impl Handler for AcceptAllHandler {
    type Error = russh::Error;

    fn check_server_key(
        &mut self,
        _server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        async { Ok(true) }
    }
}

/// 连接目标与运行期隧道句柄；句柄随数据库连接一起释放。
pub struct Transport {
    pub host: String,
    pub port: u16,
    pub guard: Option<TransportGuard>,
}

/// 本地转发 listener 的句柄，Drop 时中止转发任务。
pub struct TransportGuard {
    abort: AbortHandle,
}

impl Drop for TransportGuard {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

/// 根据连接配置启动 SSH 隧道或代理转发；都不启用时返回原始主机端口。
pub async fn prepare_transport(profile: &ConnectionProfile) -> AppResult<Transport> {
    let target_host = profile.host.clone();
    let target_port = profile.port;
    if let Some(ssh) = profile.ssh_tunnel.as_ref().filter(|ssh| ssh.enabled) {
        let password = profile.ssh_password.as_deref();
        let passphrase = profile.ssh_passphrase.as_deref();
        let (port, abort) = start_ssh_tunnel(ssh, &target_host, target_port, password, passphrase).await?;
        return Ok(Transport {
            host: "127.0.0.1".into(),
            port,
            guard: Some(TransportGuard { abort }),
        });
    }
    if let Some(proxy) = profile.proxy.as_ref().filter(|proxy| proxy.enabled) {
        let password = profile.proxy_password.as_deref();
        let (port, abort) = start_proxy_tunnel(proxy, &target_host, target_port, password).await?;
        return Ok(Transport {
            host: "127.0.0.1".into(),
            port,
            guard: Some(TransportGuard { abort }),
        });
    }
    Ok(Transport {
        host: target_host,
        port: target_port,
        guard: None,
    })
}

async fn start_ssh_tunnel(
    ssh: &SshTunnelConfig,
    target_host: &str,
    target_port: u16,
    password: Option<&str>,
    passphrase: Option<&str>,
) -> AppResult<(u16, AbortHandle)> {
    let config = Arc::new(russh::client::Config::default());
    let mut handle = russh::client::connect(config, (ssh.host.as_str(), ssh.port), AcceptAllHandler)
        .await
        .map_err(|error| AppError::connection(tr!("SSH 连接失败: {}", error)))?;
    let authenticated = match ssh.auth_method {
        SshAuthMethod::Password => {
            let result = handle
                .authenticate_password(&ssh.username, password.unwrap_or(""))
                .await
                .map_err(|error| AppError::connection(tr!("SSH 认证失败: {}", error)))?;
            result.success()
        }
        SshAuthMethod::PrivateKey => {
            let key = load_secret_key(&ssh.private_key_path, passphrase)
                .map_err(|error| AppError::connection(tr!("SSH 私钥加载失败: {}", error)))?;
            let hash_alg = handle
                .best_supported_rsa_hash()
                .await
                .ok()
                .flatten()
                .flatten();
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg);
            let result = handle
                .authenticate_publickey(&ssh.username, key)
                .await
                .map_err(|error| AppError::connection(tr!("SSH 认证失败: {}", error)))?;
            result.success()
        }
        SshAuthMethod::Agent => authenticate_agent(&mut handle, &ssh.username).await?,
    };
    if !authenticated {
        return Err(AppError::connection(tr!("SSH 认证失败")));
    }

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|error| AppError::connection(tr!("SSH 隧道监听失败: {}", error)))?;
    let local_port = listener
        .local_addr()
        .map_err(|error| AppError::connection(tr!("SSH 隧道监听失败: {}", error)))?
        .port();
    let target_host = target_host.to_string();
    let handle = Arc::new(handle);
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut local, _)) = listener.accept().await else {
                break;
            };
            let handle = Arc::clone(&handle);
            let target_host = target_host.clone();
            tokio::spawn(async move {
                let Ok(channel) = handle
                    .channel_open_direct_tcpip(target_host, u32::from(target_port), "127.0.0.1", 0)
                    .await
                else {
                    return;
                };
                let mut remote = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut local, &mut remote).await;
            });
        }
    });
    Ok((local_port, task.abort_handle()))
}

async fn authenticate_agent(
    handle: &mut russh::client::Handle<AcceptAllHandler>,
    username: &str,
) -> AppResult<bool> {
    let hash_alg = handle
        .best_supported_rsa_hash()
        .await
        .ok()
        .flatten()
        .flatten();
    #[cfg(unix)]
    {
        let agent = AgentClient::connect_env()
            .await
            .map_err(|error| AppError::connection(tr!("SSH Agent 连接失败: {}", error)))?;
        authenticate_agent_with(handle, username, agent, hash_alg).await
    }
    #[cfg(windows)]
    {
        match AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await {
            Ok(agent) => authenticate_agent_with(handle, username, agent, hash_alg).await,
            Err(_) => {
                let agent = AgentClient::connect_pageant()
                    .await
                    .map_err(|error| AppError::connection(tr!("SSH Agent 连接失败: {}", error)))?;
                authenticate_agent_with(handle, username, agent, hash_alg).await
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (handle, username, hash_alg);
        Err(AppError::connection(tr!("当前平台不支持 SSH Agent")))
    }
}

async fn authenticate_agent_with<S: AgentStream + Send + Unpin>(
    handle: &mut russh::client::Handle<AcceptAllHandler>,
    username: &str,
    mut agent: AgentClient<S>,
    hash_alg: Option<russh::keys::HashAlg>,
) -> AppResult<bool> {
    let identities = agent
        .request_identities()
        .await
        .map_err(|error| AppError::connection(tr!("SSH Agent 连接失败: {}", error)))?;
    for identity in identities {
        let success = match identity {
            AgentIdentity::PublicKey { key, .. } => handle
                .authenticate_publickey_with(username, key, hash_alg, &mut agent)
                .await
                .map(|result| result.success())
                .unwrap_or(false),
            AgentIdentity::Certificate { certificate, .. } => handle
                .authenticate_certificate_with(username, certificate, hash_alg, &mut agent)
                .await
                .map(|result| result.success())
                .unwrap_or(false),
        };
        if success {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn start_proxy_tunnel(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
    password: Option<&str>,
) -> AppResult<(u16, AbortHandle)> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|error| AppError::connection(tr!("代理监听失败: {}", error)))?;
    let local_port = listener
        .local_addr()
        .map_err(|error| AppError::connection(tr!("代理监听失败: {}", error)))?
        .port();
    let proxy = proxy.clone();
    let target_host = target_host.to_string();
    let password = password.map(str::to_string);
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut local, _)) = listener.accept().await else {
                break;
            };
            let proxy = proxy.clone();
            let target_host = target_host.clone();
            let password = password.clone();
            tokio::spawn(async move {
                let Ok(mut remote) =
                    dial_proxy(&proxy, &target_host, target_port, password.as_deref()).await
                else {
                    return;
                };
                let _ = tokio::io::copy_bidirectional(&mut local, &mut remote).await;
            });
        }
    });
    Ok((local_port, task.abort_handle()))
}

async fn dial_proxy(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
    password: Option<&str>,
) -> AppResult<TcpStream> {
    match proxy.proxy_type {
        ProxyType::Socks5 => dial_socks5(proxy, target_host, target_port, password).await,
        ProxyType::Http => dial_http_connect(proxy, target_host, target_port, password).await,
    }
}

async fn dial_http_connect(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
    password: Option<&str>,
) -> AppResult<TcpStream> {
    let mut stream = TcpStream::connect((proxy.host.as_str(), proxy.port))
        .await
        .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
    let mut request = format!(
        "CONNECT {target_host}:{target_port} HTTP/1.1\r\nHost: {target_host}:{target_port}\r\n"
    );
    if !proxy.username.is_empty() {
        let token = base64::engine::general_purpose::STANDARD.encode(format!(
            "{}:{}",
            proxy.username,
            password.unwrap_or("")
        ));
        request.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
    let mut head = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        let read = stream
            .read(&mut byte)
            .await
            .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
        if read == 0 || head.len() > 16 * 1024 {
            return Err(AppError::connection(tr!("代理 CONNECT 握手失败")));
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let status_ok = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .is_some_and(|code| code == "200");
    if !status_ok {
        return Err(AppError::connection(tr!("代理 CONNECT 握手失败")));
    }
    Ok(stream)
}

async fn dial_socks5(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
    password: Option<&str>,
) -> AppResult<TcpStream> {
    let mut stream = TcpStream::connect((proxy.host.as_str(), proxy.port))
        .await
        .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
    let use_auth = !proxy.username.is_empty();
    let greeting: &[u8] = if use_auth { &[5, 2, 0, 2] } else { &[5, 1, 0] };
    stream
        .write_all(greeting)
        .await
        .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
    let mut reply = [0u8; 2];
    stream
        .read_exact(&mut reply)
        .await
        .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
    if reply[0] != 5 {
        return Err(AppError::connection(tr!("SOCKS5 代理握手失败")));
    }
    if reply[1] == 2 {
        let username = proxy.username.as_bytes();
        let password = password.unwrap_or("").as_bytes();
        if username.len() > 255 || password.len() > 255 {
            return Err(AppError::connection(tr!("SOCKS5 代理认证信息过长")));
        }
        let mut auth = vec![1, username.len() as u8];
        auth.extend_from_slice(username);
        auth.push(password.len() as u8);
        auth.extend_from_slice(password);
        stream
            .write_all(&auth)
            .await
            .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
        let mut auth_reply = [0u8; 2];
        stream
            .read_exact(&mut auth_reply)
            .await
            .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
        if auth_reply[1] != 0 {
            return Err(AppError::connection(tr!("SOCKS5 代理认证失败")));
        }
    } else if reply[1] != 0 {
        return Err(AppError::connection(tr!("SOCKS5 代理握手失败")));
    }
    let mut request = vec![5, 1, 0];
    match target_host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            request.push(1);
            request.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            request.push(4);
            request.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            let bytes = target_host.as_bytes();
            if bytes.len() > 255 {
                return Err(AppError::connection(tr!("SOCKS5 目标主机名过长")));
            }
            request.push(3);
            request.push(bytes.len() as u8);
            request.extend_from_slice(bytes);
        }
    }
    request.extend_from_slice(&target_port.to_be_bytes());
    stream
        .write_all(&request)
        .await
        .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
    let mut header = [0u8; 4];
    stream
        .read_exact(&mut header)
        .await
        .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
    if header[0] != 5 || header[1] != 0 {
        return Err(AppError::connection(tr!("SOCKS5 代理握手失败")));
    }
    let remaining = match header[3] {
        1 => 4 + 2,
        4 => 16 + 2,
        3 => {
            let mut len = [0u8; 1];
            stream
                .read_exact(&mut len)
                .await
                .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
            usize::from(len[0]) + 2
        }
        _ => return Err(AppError::connection(tr!("SOCKS5 代理握手失败"))),
    };
    let mut discard = vec![0u8; remaining];
    stream
        .read_exact(&mut discard)
        .await
        .map_err(|error| AppError::connection(tr!("代理连接失败: {}", error)))?;
    Ok(stream)
}
