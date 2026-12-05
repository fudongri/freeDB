# FreeDB

[![CI](https://github.com/fudongri/freeDB/actions/workflows/ci.yml/badge.svg)](https://github.com/fudongri/freeDB/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/fudongri/freeDB)](https://github.com/fudongri/freeDB/releases)
[![License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey)]()
[![Rust](https://img.shields.io/badge/rust-1.85%2B-orange)](https://www.rust-lang.org)

[English](README.md) | [中文](README_zh.md)

<img src="apps/desktop/assets/freedb-icon-256.png" width="96" alt="FreeDB 图标" />

**轻量、原生的跨平台数据库客户端，支持 MySQL、PostgreSQL、MongoDB 和 SQLite —— 使用 Rust 与 [egui](https://github.com/emilk/egui) 构建。**

没有 Electron、没有浏览器运行时：一个小体积二进制，启动即用，大结果集下界面依然流畅。

- **四种数据库，一个工具** —— SQL 与文档数据库并排使用
- **默认就快** —— 虚拟化表格、连接池、逐帧渲染预算
- **安全编辑** —— 按主键定位行；没有主键的表自动转为只读
- **本地优先** —— 凭据使用 AES-256-GCM 加密，数据不出本机

## 安装

**macOS（Homebrew）**

```bash
brew install --cask fudongri/tap/freedb
```

**Windows**

从 [Releases](https://github.com/fudongri/freeDB/releases) 下载安装包或便携版 ZIP。

**Linux**

请从源码构建（见下文）。暂未提供 Linux 安装包。

## 功能

### 连接与资源树

- 支持 MySQL、PostgreSQL、MongoDB、SQLite
- 连接分组、拖拽排序、一键连接/断开
- 连接池：健康检查、断线重连、按标签页隔离会话
- 服务端数据库的 SSL/TLS 模式：`disable`、`prefer`、`require`
- 密码可选保存；保存后本地加密存储
- 表/视图/存储过程树，按需懒加载
- 表汇总（行数、大小、引擎、排序规则）与模式汇总

### 查询编辑器

- 语法高亮、结合表结构的自动补全
- 多语句执行，每条语句一个结果页
- 执行选中语句、光标所在语句或整段脚本
- `EXPLAIN` 执行计划查看（树形与 JSON），支持 `EXPLAIN ANALYZE`
- 「仅查询」模式，拦截写语句
- 默认 1000 行限制（可配置），支持「不限行数重跑」
- 查找替换、括号折叠、SQL 美化
- MongoDB Shell 语法：`find`、`aggregate`、`insertMany`、`updateOne`、`deleteMany`、`explain`、索引管理

### 数据表格

- 单元格内联编辑、插入行、删除行、按矩形选区批量修改
- 多列排序、分页、AND/OR 多条件筛选（20+ 操作符）
- 列拖拽排序、显示/隐藏、列宽调整
- 结果内搜索（支持正则）
- 复制为 TSV、INSERT 语句、JSON、`IN` 条件
- 长文本/二进制单元格查看器

### 表结构与 DDL

- 结构编辑器：列、类型、默认值、注释、主键、自增
- 索引编辑器：创建/删除索引，可选类型与方法（MySQL / PostgreSQL / MongoDB）
- 可视化建表
- 创建/重命名/删除数据库与模式；清空、复制、重命名、删除表
- 查看 DDL、存储过程/函数定义
- 进程列表（`SHOW PROCESSLIST`，MySQL）

### AI 助手

- 优化或解释当前 SQL 语句
- 对查询结果做数据质量检查与数据分析
- 支持 OpenAI 兼容接口与 Claude
- API Key 加密存储；服务商、Base URL、模型均可自选

### 分析与文件

- MySQL 慢查询日志分析：聚合指纹 + 原始记录
- SQL 文件面板：打开工作目录、浏览 `.sql`、自动保存并检测外部修改
- 结果导出为 CSV、XLSX、SQL 转储或 MongoDB Shell 脚本
- 连接配置导入/导出

### 应用

- 浅色/深色主题，多套配色变体
- 缩放（0.5×–3.0×）与滚动速度调节
- 中英文界面，运行时切换
- 快捷键速查表
- macOS / Windows 自动更新
- 跨平台：macOS、Windows、Linux

## 数据与隐私

所有数据都保存在本地，FreeDB 不会上传你的数据。唯一的网络请求来自你连接的数据库服务器；使用 AI 助手时，请求发往你配置的服务商。

| 平台 | 数据目录 |
|------|----------|
| macOS | `~/Library/Application Support/freedb/` |
| Windows | `C:\Users\<用户名>\AppData\Local\freedb\` |
| Linux | `$XDG_DATA_HOME/freedb/` 或 `~/.local/share/freedb/` |

| 文件 | 内容 |
|------|------|
| `freedb.sqlite3` | 连接、查询历史、保存的查询、界面状态、加密后的密码 |
| `secure.key` | 本机主密钥，用于凭据加密（权限 `0600`） |

密码与连接 URI 均使用 AES-256-GCM 加密；旧版本遗留的明文数据会在首次读取时自动迁移。

## 从源码构建

环境要求：[Rust](https://www.rust-lang.org/tools/install) 1.85+（edition 2024）。Linux 构建还需要常规的 X11/Wayland 开发包。

```bash
git clone https://github.com/fudongri/freeDB.git
cd freeDB
cargo build --release
```

运行：

```bash
cargo run --release
# 或
./target/release/freedb
```

跑测试：

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

## 项目结构

```
freeDB/
├── apps/desktop/          # 桌面 GUI（egui/eframe）
├── crates/
│   ├── ai-service/        # AI 服务商、提示词、工具调用
│   ├── app-services/      # 应用服务层
│   ├── connection-pool/   # 连接池、健康检查、重试
│   ├── connection-store/  # 连接持久化
│   ├── core-domain/       # 共享领域类型
│   ├── driver-api/        # 数据库驱动抽象
│   ├── driver-mongodb/    # MongoDB 驱动
│   ├── driver-mysql/      # MySQL 驱动
│   ├── driver-postgres/   # PostgreSQL 驱动
│   ├── driver-sqlite/     # SQLite 驱动
│   ├── export-service/    # CSV、XLSX、SQL、MongoDB 导出
│   ├── history-store/     # 查询历史与已保存查询
│   ├── i18n/              # 中英文翻译
│   ├── metadata-cache/    # 元数据缓存
│   ├── secure-store/      # AES-256-GCM 凭据存储
│   ├── session-manager/   # 会话生命周期与重试
│   ├── slowlog-parser/    # MySQL 慢查询日志解析
│   └── ui-theme/          # 颜色、字体、间距
└── scripts/               # 打包脚本（DMG、Windows 安装包、Homebrew）
```

## 参与贡献

欢迎提交 Issue 和 PR。提交前请确认：

1. `cargo test --workspace` 通过；
2. `cargo clippy --workspace --all-targets` 不引入新告警；
3. 所有用户可见文本使用 `tr!`，并在 `crates/i18n` 中补上英文翻译。

## 许可证

MIT，详见 [LICENSE](LICENSE)。

## Star History

[![Star History Chart](https://api.star-history.com/svg?repos=fudongri/freeDB&type=Date)](https://star-history.com/#fudongri/freeDB&Date)
