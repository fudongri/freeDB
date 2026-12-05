# FreeDB

[![CI](https://github.com/fudongri/freeDB/actions/workflows/ci.yml/badge.svg)](https://github.com/fudongri/freeDB/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/fudongri/freeDB)](https://github.com/fudongri/freeDB/releases)
[![License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey)]()
[![Rust](https://img.shields.io/badge/rust-1.85%2B-orange)](https://www.rust-lang.org)

[English](README.md) | [中文](README_zh.md)

<img src="apps/desktop/assets/freedb-icon-256.png" width="96" alt="FreeDB icon" />

**A lightweight, native desktop database client for MySQL, PostgreSQL, MongoDB, and SQLite — built with Rust and [egui](https://github.com/emilk/egui).**

No Electron, no browser runtime: one small binary, instant startup, and a UI that stays responsive on large result sets.

- **Four databases, one tool** — SQL and document databases side by side
- **Fast by default** — virtualized grids, connection pooling, per-frame rendering budget
- **Safe editing** — row edits are located by primary key; tables without one are read-only
- **Local-first** — credentials encrypted with AES-256-GCM, nothing leaves your machine

## Install

**macOS (Homebrew)**

```bash
brew install --cask fudongri/tap/freedb
```

**Windows**

Download the installer or portable ZIP from [Releases](https://github.com/fudongri/freeDB/releases).

**Linux**

Build from source (see below). Linux packages are not published yet.

## Features

### Connections & explorer

- MySQL, PostgreSQL, MongoDB, and SQLite
- Connection groups, drag-to-reorder, one-click connect/disconnect
- Connection pooling with health checks, auto-reconnect, and per-tab sessions
- SSL/TLS modes for server databases: `disable`, `prefer`, `require`
- Passwords are optional to save; when saved they are encrypted locally
- Table tree with views, routines, and lazy-loaded schemas
- Table summary (rows, size, engine, collation) and schema summary

### Query editor

- Syntax highlighting and schema-aware autocomplete
- Multi-statement execution with one result tab per statement
- Run selection, current statement, or the whole script
- `EXPLAIN` plan viewer (tree and JSON) with `EXPLAIN ANALYZE` support
- Query-only mode that blocks write statements
- Configurable default row limit (1000 rows) with a “run without limit” action
- Find & replace, code folding, SQL formatting
- MongoDB shell syntax: `find`, `aggregate`, `insertMany`, `updateOne`, `deleteMany`, `explain`, index management

### Data grid

- Inline cell editing, insert row, delete rows, bulk edit by cell range
- Multi-column sort, pagination, AND/OR filters with 20+ operators
- Column reorder, show/hide, and resize
- Search inside results, with regex support
- Copy as TSV, INSERT statements, JSON, or `IN` clause
- Cell viewer for long text and binary values

### Schema & DDL

- Structure editor: columns, types, defaults, comments, primary keys, auto-increment
- Index editor: create/drop indexes with type and method selection (MySQL / PostgreSQL / MongoDB)
- Visual table creation
- Create/rename/drop databases and schemas; truncate, copy, rename, drop tables
- DDL viewer, routine definitions
- Process list (`SHOW PROCESSLIST`, MySQL)

### AI assistant

- Optimize or explain the current SQL statement
- Data quality checks and data analysis on query results
- Works with OpenAI-compatible endpoints and Claude
- API keys are stored encrypted; you choose the provider, base URL, and model

### Analysis & files

- MySQL slow query log analyzer: aggregated fingerprints plus raw entries
- SQL file panel: open a working folder, browse `.sql` files, autosave with external-change detection
- Export results as CSV, XLSX, SQL dump, or a MongoDB shell script
- Import/export connection configuration

### Application

- Light and dark themes with multiple variants
- Zoom (0.5×–3.0×) and adjustable scroll speed
- Chinese / English UI, switchable at runtime
- Keyboard shortcut cheatsheet
- Auto-update on macOS and Windows
- Cross-platform: macOS, Windows, Linux

## Data & privacy

Everything is stored locally; FreeDB never uploads your data. The only network traffic is to the database servers you connect to and, if you use the AI assistant, to the provider you configured.

| Platform | Data directory |
|----------|----------------|
| macOS | `~/Library/Application Support/freedb/` |
| Windows | `C:\Users\<user>\AppData\Local\freedb\` |
| Linux | `$XDG_DATA_HOME/freedb/` or `~/.local/share/freedb/` |

| File | Content |
|------|---------|
| `freedb.sqlite3` | Connections, query history, saved queries, UI state, encrypted passwords |
| `secure.key` | Local master key for credential encryption (mode `0600`) |

Passwords and connection URIs are encrypted with AES-256-GCM. Legacy plaintext data is migrated automatically on first launch.

## Build from source

Requirements: [Rust](https://www.rust-lang.org/tools/install) 1.85+ (edition 2024). Linux builds additionally need the usual X11/Wayland development packages.

```bash
git clone https://github.com/fudongri/freeDB.git
cd freeDB
cargo build --release
```

Run it:

```bash
cargo run --release
# or
./target/release/freedb
```

Run the test suite:

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

## Project structure

```
freeDB/
├── apps/desktop/          # egui/eframe desktop application
├── crates/
│   ├── ai-service/        # AI providers, prompts, tool calls
│   ├── app-services/      # Application service layer
│   ├── connection-pool/   # Pooling, health checks, retry
│   ├── connection-store/  # Connection persistence
│   ├── core-domain/       # Shared domain types
│   ├── driver-api/        # Database driver abstraction
│   ├── driver-mongodb/    # MongoDB driver
│   ├── driver-mysql/      # MySQL driver
│   ├── driver-postgres/   # PostgreSQL driver
│   ├── driver-sqlite/     # SQLite driver
│   ├── export-service/    # CSV, XLSX, SQL, MongoDB export
│   ├── history-store/     # Query history and saved queries
│   ├── i18n/              # zh-CN / en translations
│   ├── metadata-cache/    # Schema metadata cache
│   ├── secure-store/      # AES-256-GCM credential storage
│   ├── session-manager/   # Session lifecycle and retries
│   ├── slowlog-parser/    # MySQL slow query log parser
│   └── ui-theme/          # Colors, fonts, spacing
└── scripts/               # Packaging scripts (DMG, Windows installer, Homebrew)
```

## Contributing

Issues and pull requests are welcome. Before submitting a PR:

1. `cargo test --workspace` must pass.
2. `cargo clippy --workspace --all-targets` should not introduce new warnings.
3. User-visible strings must go through `tr!` and have an English entry in `crates/i18n`.

## License

MIT — see [LICENSE](LICENSE).

## Star History

[![Star History Chart](https://api.star-history.com/svg?repos=fudongri/freeDB&type=Date)](https://star-history.com/#fudongri/freeDB&Date)
