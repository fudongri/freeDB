use aes::Aes128;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, Result};
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, KeyIvInit};
use connection_store::database_path;
use i18n::tr;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::{fs, path::PathBuf, sync::Arc};

const SERVICE_NAME: &str = "freedb";

/// 主密钥文件名（与 freedb.sqlite3 同目录，权限 0600）。
const MASTER_KEY_FILE: &str = "secure.key";
const KEY_LEN: usize = 32;
/// 密文格式版本：首字节 0x02 表示 AES-256-GCM（12 字节 nonce + 密文 + 16 字节 tag）。
const FORMAT_V2: u8 = 0x02;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

/// 旧版本的全局硬编码密钥，**只用于解密历史数据并迁移**。
///
/// 旧密文一旦密钥变更就无法恢复，因此保留这段常量；新写入的数据一律使用
/// 每台机器随机生成的主密钥 + AES-256-GCM，不再使用这里的密钥。
const LEGACY_KEY: &[u8; 16] = b"fdr6668888\x00\x00\x00\x00\x00\x00";

#[derive(Clone)]
pub struct SecureStore {
    connection: Arc<Mutex<Connection>>,
    key: [u8; KEY_LEN],
}

impl SecureStore {
    pub fn new() -> Result<Self> {
        let path = database_path()?;
        let connection = Connection::open(path)?;
        connection_store::configure_connection(&connection)?;
        connection_store::install_sql_trace(&connection);
        // 主密钥缺失但库里已有密文时，旧密码将无法解密，必须留下明确日志。
        let key_existed = master_key_path()?.exists();
        let store = Self {
            connection: Arc::new(Mutex::new(connection)),
            key: load_or_create_master_key()?,
        };
        store.init()?;
        if !key_existed {
            // 只有新格式（首字节 0x02）的密文才依赖这把新密钥；旧 CBC 密文
            // 仍可用历史密钥解密并迁移，不能误报成"密码全部失效"。
            let unusable: i64 = store
                .connection
                .lock()
                .query_row(
                    "SELECT COUNT(*) FROM passwords WHERE substr(encrypted_password, 1, 1) = X'02'",
                    [],
                    |row| row.get(0),
                )
                .unwrap_or(0);
            if unusable > 0 {
                tracing::warn!(
                    unusable,
                    "主密钥缺失，已生成新密钥；这些新格式密码需要重新输入"
                );
            } else {
                tracing::info!("已生成新的本机主密钥，旧版密码将在读取时自动迁移");
            }
        }
        // 旧数据迁移是尽力而为：旧库损坏/被占用只告警，不能阻止应用启动
        if let Err(error) = store.migrate_from_legacy_store() {
            tracing::warn!(error = %error, "迁移旧版密码库失败，已跳过");
        }
        if let Err(error) = store.migrate_legacy_json() {
            tracing::warn!(error = %error, "迁移旧版 credentials.json 失败，已跳过");
        }
        Ok(store)
    }

    pub fn save_password(&self, connection_id: &str, password: &str) -> Result<()> {
        let encrypted = encrypt(&self.key, password.as_bytes())?;
        let connection = self.connection.lock();
        connection.execute(
            "INSERT OR REPLACE INTO passwords (connection_id, encrypted_password)
             VALUES (?1, ?2)",
            params![connection_id, encrypted],
        )?;
        Ok(())
    }

    pub fn load_password(&self, connection_id: &str) -> Result<Option<String>> {
        let encrypted: Option<Vec<u8>> = {
            let connection = self.connection.lock();
            connection
                .query_row(
                    "SELECT encrypted_password FROM passwords WHERE connection_id = ?1",
                    params![connection_id],
                    |row| row.get(0),
                )
                .optional()?
        };
        let Some(encrypted) = encrypted else {
            return Ok(None);
        };
        match decrypt(&self.key, &encrypted) {
            Ok(decrypted) => {
                let password = String::from_utf8(decrypted)?;
                // 读到旧格式密文时顺手用新密钥重写，实现无感迁移。
                if encrypted.first() != Some(&FORMAT_V2) {
                    match encrypt(&self.key, password.as_bytes()) {
                        Ok(migrated) => {
                            let connection = self.connection.lock();
                            if let Err(error) = connection.execute(
                                "UPDATE passwords SET encrypted_password = ?2 WHERE connection_id = ?1",
                                params![connection_id, migrated],
                            ) {
                                tracing::warn!(connection_id, error = %error, "旧密码迁移失败");
                            }
                        }
                        Err(error) => {
                            tracing::warn!(connection_id, error = %error, "旧密码重新加密失败");
                        }
                    }
                }
                Ok(Some(password))
            }
            Err(error) => {
                // 密文损坏 / 密钥丢失时按「未保存密码」处理，让用户重新输入，
                // 而不是让整个连接列表加载失败。
                tracing::warn!(connection_id, error = %error, "密码解密失败，按未保存处理");
                Ok(None)
            }
        }
    }

    /// 加密任意敏感文本（如连接 URI），返回十六进制密文。
    /// 复用与密码相同的 AES-256-GCM 主密钥，调用方负责标记密文格式。
    pub fn encrypt_text(&self, plaintext: &str) -> Result<String> {
        encode_secret(&self.key, plaintext)
    }

    /// 解密 [`Self::encrypt_text`] 的输出。
    pub fn decrypt_text(&self, ciphertext: &str) -> Result<String> {
        decode_secret(&self.key, ciphertext)
    }

    pub fn delete_password(&self, connection_id: &str) -> Result<()> {
        let connection = self.connection.lock();
        connection.execute(
            "DELETE FROM passwords WHERE connection_id = ?1",
            params![connection_id],
        )?;
        Ok(())
    }

    /// 导入配置里的密码密文（旧版导出可能带 `<password>`）：能解开就用本机密钥重写，
    /// 解不开（其他机器的密钥/格式不符）则丢弃并返回 false，绝不当明文猜测。
    pub fn import_encrypted_password(&self, connection_id: &str, encrypted: &[u8]) -> bool {
        let Ok(plain) = decrypt(&self.key, encrypted) else {
            return false;
        };
        let Ok(password) = String::from_utf8(plain) else {
            return false;
        };
        self.save_password(connection_id, &password).is_ok()
    }

    fn init(&self) -> Result<()> {
        let connection = self.connection.lock();
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS passwords (
                connection_id TEXT PRIMARY KEY,
                encrypted_password BLOB NOT NULL
            );",
        )?;
        Ok(())
    }

    /// 从旧的 secure-store.sqlite3 迁移数据到新位置。
    ///
    /// 只有"全部读到且全部落库、无冲突"时才删除源库：
    /// 旧实现用 `filter_map(...ok())` 丢行后无条件删源，读失败/同 ID 冲突
    /// 会让对应口令永久丢失。
    fn migrate_from_legacy_store(&self) -> Result<()> {
        let dir = primary_data_dir()?;
        let legacy_path = dir.join("secure-store.sqlite3");
        if !legacy_path.exists() {
            return Ok(());
        }
        let legacy_conn = Connection::open(&legacy_path)?;
        let mut stmt = legacy_conn.prepare(
            "SELECT connection_id, encrypted_password FROM passwords",
        )?;
        let mut passwords: Vec<(String, Vec<u8>)> = Vec::new();
        let mut read_failures = 0usize;
        for row in stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })? {
            match row {
                Ok(item) => passwords.push(item),
                Err(_) => read_failures += 1,
            }
        }

        if passwords.is_empty() && read_failures == 0 {
            let _ = fs::remove_file(&legacy_path);
            return Ok(());
        }

        let connection = self.connection.lock();
        let mut conflicts = 0usize;
        for (id, encrypted) in &passwords {
            let existing: Option<Vec<u8>> = connection
                .query_row(
                    "SELECT encrypted_password FROM passwords WHERE connection_id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()?;
            match existing {
                // 已迁移过（值一致）：幂等跳过
                Some(current) if current == *encrypted => {}
                // 同一连接在新库里已有不同的密文：无法判断哪份更新，保留新库、保留源库
                Some(_) => conflicts += 1,
                None => {
                    connection.execute(
                        "INSERT INTO passwords (connection_id, encrypted_password)
                         VALUES (?1, ?2)",
                        params![id, encrypted],
                    )?;
                }
            }
        }
        drop(connection);

        if read_failures == 0 && conflicts == 0 {
            let _ = fs::remove_file(&legacy_path);
        } else {
            tracing::warn!(
                read_failures,
                conflicts,
                path = %legacy_path.display(),
                "旧密码库迁移不完整，已保留源文件"
            );
        }
        Ok(())
    }

    fn migrate_legacy_json(&self) -> Result<()> {
        let legacy_path = legacy_json_path()?;
        if !legacy_path.exists() {
            return Ok(());
        }
        let content = fs::read_to_string(&legacy_path)?;
        if content.trim().is_empty() {
            return Ok(());
        }
        let store: serde_json::Value = serde_json::from_str(&content)?;
        let Some(entries) = store.get("entries").and_then(|v| v.as_object()) else {
            return Ok(());
        };
        if entries.is_empty() {
            return Ok(());
        }
        let connection = self.connection.lock();
        for (id, value) in entries {
            if let Some(password) = value.as_str() {
                let encrypted = encrypt(&self.key, password.as_bytes())?;
                connection.execute(
                    "INSERT OR IGNORE INTO passwords (connection_id, encrypted_password)
                     VALUES (?1, ?2)",
                    params![id, encrypted],
                )?;
            }
        }
        drop(connection);
        let _ = fs::remove_file(&legacy_path);
        Ok(())
    }
}

const PASSPHRASE_SALT_LEN: usize = 16;
const PASSPHRASE_ITERATIONS: u32 = 100_000;

/// 用导出密码加密敏感文本，格式 `v1:<hex(salt + nonce + ciphertext)>`。
/// 与主密钥无关，可在其他机器上凭同一导出密码解密。
pub fn encrypt_text_with_passphrase(plaintext: &str, passphrase: &str) -> Result<String> {
    let mut salt = [0u8; PASSPHRASE_SALT_LEN];
    getrandom::fill(&mut salt).map_err(|error| anyhow!("生成随机盐失败: {error}"))?;
    let key = derive_passphrase_key(passphrase, &salt);
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|error| anyhow!("生成随机 nonce 失败: {error}"))?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| anyhow!("导出密钥长度非法"))?;
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext.as_bytes())
        .map_err(|_| anyhow!(tr!("加密失败")))?;
    let mut result = Vec::with_capacity(PASSPHRASE_SALT_LEN + NONCE_LEN + ciphertext.len());
    result.extend_from_slice(&salt);
    result.extend_from_slice(&nonce);
    result.extend_from_slice(&ciphertext);
    Ok(format!("v1:{}", hex::encode(result)))
}

/// 解密 [`encrypt_text_with_passphrase`] 的输出。
pub fn decrypt_text_with_passphrase(ciphertext: &str, passphrase: &str) -> Result<String> {
    let encoded = ciphertext
        .strip_prefix("v1:")
        .ok_or_else(|| anyhow!("{}", tr!("不支持的导出密码密文格式")))?;
    let raw = hex::decode(encoded)?;
    if raw.len() < PASSPHRASE_SALT_LEN + NONCE_LEN + TAG_LEN {
        anyhow::bail!("{}", tr!("导出密码密文已损坏"));
    }
    let (salt, rest) = raw.split_at(PASSPHRASE_SALT_LEN);
    let (nonce, encrypted) = rest.split_at(NONCE_LEN);
    let key = derive_passphrase_key(passphrase, salt);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| anyhow!("导出密钥长度非法"))?;
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce), encrypted)
        .map_err(|_| anyhow!("{}", tr!("无法解密导出文件中的密码，请检查导出密码")))?;
    Ok(String::from_utf8(plain)?)
}

fn derive_passphrase_key(passphrase: &str, salt: &[u8]) -> [u8; KEY_LEN] {
    let mut key = [0u8; KEY_LEN];
    let iterations = std::num::NonZeroU32::new(PASSPHRASE_ITERATIONS).expect("迭代次数必须大于 0");
    ring::pbkdf2::derive(
        ring::pbkdf2::PBKDF2_HMAC_SHA256,
        iterations,
        salt,
        passphrase.as_bytes(),
        &mut key,
    );
    key
}

/// 用主密钥加密：`[0x02][12B nonce][密文+tag]`。
/// 敏感文本 → 十六进制密文（供连接 URI 等字段落库使用）。
fn encode_secret(key: &[u8; KEY_LEN], plaintext: &str) -> Result<String> {
    Ok(hex::encode(encrypt(key, plaintext.as_bytes())?))
}

/// 十六进制密文 → 敏感文本。
fn decode_secret(key: &[u8; KEY_LEN], ciphertext: &str) -> Result<String> {
    let bytes = hex::decode(ciphertext)?;
    let decrypted = decrypt(key, &bytes)?;
    Ok(String::from_utf8(decrypted)?)
}

fn encrypt(key: &[u8; KEY_LEN], data: &[u8]) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| anyhow!("主密钥长度非法"))?;
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|error| anyhow!("生成随机 nonce 失败: {error}"))?;
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), data)
        .map_err(|_| anyhow!(tr!("加密失败")))?;
    let mut result = Vec::with_capacity(1 + NONCE_LEN + ciphertext.len());
    result.push(FORMAT_V2);
    result.extend_from_slice(&nonce);
    result.extend_from_slice(&ciphertext);
    Ok(result)
}

/// 解密：优先按新格式（AEAD 校验），失败后回退到旧版 CBC 格式。
fn decrypt(key: &[u8; KEY_LEN], data: &[u8]) -> Result<Vec<u8>> {
    if data.first() == Some(&FORMAT_V2) && data.len() >= 1 + NONCE_LEN + TAG_LEN {
        let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| anyhow!("主密钥长度非法"))?;
        let nonce = Nonce::from_slice(&data[1..1 + NONCE_LEN]);
        return cipher
            .decrypt(nonce, &data[1 + NONCE_LEN..])
            .map_err(|_| anyhow!(tr!("密文校验失败（可能被篡改，或主密钥不匹配）")));
    }
    decrypt_legacy(data)
}

/// 旧版 AES-128-CBC（全局固定密钥），仅用于解密历史数据。
fn decrypt_legacy(data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 32 || data.len() % 16 != 0 {
        return Err(anyhow!("invalid encrypted data length"));
    }
    let (iv, ciphertext) = data.split_at(16);
    let cipher = cbc::Decryptor::<Aes128>::new(LEGACY_KEY.into(), iv.into());
    cipher
        .decrypt_padded_vec_mut::<Pkcs7>(ciphertext)
        .map_err(|_| anyhow!("decryption failed"))
}

/// 读取（或首次生成）本机主密钥。密钥文件与数据库同目录，Unix 下权限 0600。
fn load_or_create_master_key() -> Result<[u8; KEY_LEN]> {
    let path = master_key_path()?;
    if path.exists() {
        let bytes = fs::read(&path)?;
        let key: [u8; KEY_LEN] = bytes.as_slice().try_into().map_err(|_| {
            anyhow!(
                tr!(
                    "主密钥文件损坏（应为 32 字节）：{}。删除该文件后需重新输入所有已保存的密码",
                    path.display()
                )
            )
        })?;
        return Ok(key);
    }
    let mut key = [0u8; KEY_LEN];
    getrandom::fill(&mut key).map_err(|error| anyhow!("生成主密钥失败: {error}"))?;
    write_private_file(&path, &key)?;
    tracing::info!(path = %path.display(), "已生成新的本机主密钥");
    Ok(key)
}

fn master_key_path() -> Result<PathBuf> {
    Ok(database_path()?.with_file_name(MASTER_KEY_FILE))
}

#[cfg(unix)]
fn write_private_file(path: &PathBuf, data: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    // 覆盖已存在文件时 mode 不生效，显式再设一次。
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn write_private_file(path: &PathBuf, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file = fs::File::create(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

fn legacy_json_path() -> Result<PathBuf> {
    let dir = primary_data_dir()?;
    Ok(dir.join("credentials.json"))
}

fn primary_data_dir() -> Result<PathBuf> {
    for dir in candidate_data_dirs() {
        if ensure_dir_writable(&dir).is_ok() {
            return Ok(dir);
        }
    }
    Err(anyhow::anyhow!("unable to create secure store directory"))
}

fn candidate_data_dirs() -> Vec<PathBuf> {
    [
        dirs::data_local_dir().map(|p| p.join(SERVICE_NAME)),
        std::env::current_dir().ok().map(|p| p.join(format!(".{}-data", SERVICE_NAME))),
        dirs::home_dir().map(|p| p.join(format!(".{}", SERVICE_NAME))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn ensure_dir_writable(dir: &PathBuf) -> Result<()> {
    fs::create_dir_all(dir)?;
    let probe = dir.join(".write-test");
    fs::write(&probe, b"ok")?;
    fs::remove_file(probe)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbc::cipher::BlockEncryptMut;

    fn test_key() -> [u8; KEY_LEN] {
        [0x5a; KEY_LEN]
    }

    fn legacy_encrypt(data: &[u8]) -> Vec<u8> {
        let mut iv = [0u8; 16];
        getrandom::fill(&mut iv).unwrap();
        let cipher = cbc::Encryptor::<Aes128>::new(LEGACY_KEY.into(), &iv.into());
        let encrypted = cipher.encrypt_padded_vec_mut::<Pkcs7>(data);
        let mut result = Vec::with_capacity(16 + encrypted.len());
        result.extend_from_slice(&iv);
        result.extend_from_slice(&encrypted);
        result
    }

    #[test]
    fn encrypt_decrypt_roundtrip() {
        let key = test_key();
        let passwords = ["", "123456", "dexintest@2024", "B5j9JulWR6in2lnjwY88nnwGc9cuhA"];
        for password in &passwords {
            let encrypted = encrypt(&key, password.as_bytes()).unwrap();
            assert_eq!(encrypted[0], FORMAT_V2);
            let decrypted = decrypt(&key, &encrypted).unwrap();
            assert_eq!(*password, String::from_utf8(decrypted).unwrap());
        }
    }

    #[test]
    fn encrypt_produces_different_ciphertext_each_time() {
        let key = test_key();
        let enc1 = encrypt(&key, b"test_password").unwrap();
        let enc2 = encrypt(&key, b"test_password").unwrap();
        assert_ne!(enc1, enc2); // 每次随机 nonce，密文不同
        assert_eq!(decrypt(&key, &enc1).unwrap(), decrypt(&key, &enc2).unwrap());
    }

    #[test]
    fn tampered_ciphertext_is_rejected() {
        let key = test_key();
        let mut encrypted = encrypt(&key, b"secret").unwrap();
        let last = encrypted.len() - 1;
        encrypted[last] ^= 0x01;
        assert!(decrypt(&key, &encrypted).is_err(), "AEAD 必须能发现篡改");
    }

    #[test]
    fn ciphertext_from_other_key_cannot_be_decrypted() {
        let encrypted = encrypt(&test_key(), b"secret").unwrap();
        let mut other = [0x11; KEY_LEN];
        other[0] = 0x12;
        assert!(decrypt(&other, &encrypted).is_err());
    }

    #[test]
    fn legacy_ciphertext_still_decrypts() {
        let key = test_key();
        let legacy = legacy_encrypt(b"old-password");
        assert_ne!(legacy.first(), Some(&FORMAT_V2));
        let decrypted = decrypt(&key, &legacy).unwrap();
        assert_eq!(decrypted, b"old-password");
    }

    #[test]
    fn decrypt_invalid_data_returns_error() {
        let key = test_key();
        assert!(decrypt(&key, &[0u8; 16]).is_err());
        assert!(decrypt(&key, &[0u8; 32]).is_err());
    }

    #[test]
    fn secret_text_roundtrip_and_wrong_key_fails() {
        let key = test_key();
        let uri = "mongodb://alice:secret@db.example.com:27017/app?authSource=admin";
        let encoded = encode_secret(&key, uri).unwrap();
        assert!(!encoded.contains("secret"), "密文不能包含明文口令");
        assert_eq!(decode_secret(&key, &encoded).unwrap(), uri);

        let mut other = test_key();
        other[0] ^= 0xff;
        assert!(decode_secret(&other, &encoded).is_err(), "换密钥必须解密失败");
        assert!(decode_secret(&key, "not-hex").is_err(), "非法密文必须报错");
    }

    #[test]
    fn passphrase_roundtrip_and_wrong_passphrase_fails() {
        let encoded = encrypt_text_with_passphrase("secret-password", "export-pass").unwrap();
        assert!(encoded.starts_with("v1:"));
        assert!(!encoded.contains("secret-password"), "密文不能包含明文口令");
        assert_eq!(
            decrypt_text_with_passphrase(&encoded, "export-pass").unwrap(),
            "secret-password"
        );
        assert!(decrypt_text_with_passphrase(&encoded, "wrong-pass").is_err());
        assert!(decrypt_text_with_passphrase("plain-text", "export-pass").is_err());
    }
}
