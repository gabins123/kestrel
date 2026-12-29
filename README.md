<div align="center">
  <img src="crates/ui/assets/kestrel-logo.svg" alt="Kestrel logo" width="68" height="68" />
  <h1>Kestrel</h1>
  <p>
    <strong>Databases, queues, and clusters in one native Rust + GPUI desktop app.</strong>
  </p>
  <p>
    <a href="https://usekestrel.dev"><img src="https://img.shields.io/badge/website-usekestrel.dev-38BDF8?style=flat" alt="Website" /></a>
    <a href="https://github.com/sequester0/kestrel/releases/latest"><img src="https://img.shields.io/github/v/release/sequester0/kestrel?include_prereleases&label=download&color=0284C7" alt="Latest Release" /></a>
    <a href="https://github.com/sequester0/kestrel/actions/workflows/ci.yml"><img src="https://github.com/sequester0/kestrel/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
    <a href="rust-toolchain.toml"><img src="https://img.shields.io/badge/rust-stable-orange?logo=rust" alt="Rust" /></a>
    <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg" alt="License" /></a>
  </p>
  <p>
    <a href="https://usekestrel.dev">Live Browser Demo</a> ·
    <a href="https://github.com/sequester0/kestrel/releases/latest">Download (Windows · macOS · Linux)</a> ·
    <a href="#building-from-source">Build from Source</a>
  </p>
</div>

<br />

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/kestrel-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/kestrel-light.png" />
    <img src="docs/screenshots/kestrel-dark.png" alt="Kestrel desktop workbench showing Explorer, SQL console, results grid, and read-only Copilot" width="100%" />
  </picture>
</p>

## SQL projects in this fork

Build this branch with current stable Rust. The upstream downloads above do not include SQL projects.

1. Select **SQL Files** beside **Database**, then **Open folder…**. You can also press Ctrl+O (Cmd+O on macOS). Pick an existing folder or create one in the folder picker.
2. Expand the connection picker to set the project default. Use **+** to add other connections. Files remember their connection and selected database in the local project session after you close them. A file without an attachment uses the project default on first open.
3. Single-click to select a file. Double-click or press Enter to open it. Use the arrow keys to navigate and F2 to rename. The tree follows the active tab. Choose **Collapse all folders** beside the project name to return to the top level.
4. Press Ctrl+S to save or Ctrl+Shift+S to save a copy (Cmd on macOS). Type to filter file paths instantly. Enable **SQL** to include file contents on disk. Press Enter on a completed search to focus the first result. Clear the search to restore the tree. A dot marks unsaved tabs. The editor shows the relative path, environment and connection.
5. Switch projects from the folder menu. **Close project** returns to the original workspace. Each project remembers its connections, active tab, and open SQL editors, including unsaved text.

### Exporting results and running scripts

Choose **Export…** in the result grid toolbar. Preview the first five rows, then choose **Copy** or **Save to file…**. The dialog shows the loaded row count, any query limit and any pending edits. By default, export uses the grid snapshot (normally up to 500 rows). For a partial read-only result, **Load up to 100,000 rows** reruns that statement in a separate read-only session on the same database for export only. Temporary tables, session settings and uncommitted changes do not carry over. Data may have changed. Explicit SQL limits still apply. Check the partial-result warning before saving. Submit pending edits first to include them.

- **CSV** offers comma, semicolon and tab delimiters. **JSON** exports an array of objects.
- **SQL · Multi-row** groups up to 500 rows per INSERT. **SQL · Per row** writes one INSERT per row.
- Check the destination schema and table in the SQL preview. For complex queries, enter the destination table. **Review script…** sends the generated SQL to a new review dialog with no destination selected. Choose a compatible data source and database explicitly.

You can also right-click a connection, database or project SQL file and choose **Run SQL Script…**. The script button beside the execution mode opens the current editor buffer or a file on disk. Project files use unsaved text when open. Changing the destination here applies only to this run.

Check the environment, host and database. **Connect** establishes the connection without executing SQL. **Open in editor** opens a separate console for inspection. **Run script** executes the entire reviewed script in a new console with the usual read-only and production safeguards. Execution stops at the first error. Check Output before retrying because earlier statements may have committed.

### Organizing SQL files

- **New SQL file** and **New folder** create items inside a selected folder or beside a selected file. Use the project name menu for top-level items. Kestrel adds `.sql` if you omit the file extension.
- Drag a file or SQL-only folder onto a folder or the project name to move it. You can also cut with Ctrl+X and paste with Ctrl+V. A move keeps open editors and file attachments.
- Copy a file with Ctrl+C, then paste it in the same project. On macOS use Cmd for these shortcuts. The copy uses the saved text on disk, including its encoding marker, and inherits the database attachment. A name collision creates a numbered copy or stops a move.
- Right-click a row or use **⋯** for file actions. To change connections, close the file, choose a new project default, then right-click the file and choose **Attach to project default**. To change the database within that connection, use the editor's database picker.

A dot marks unsaved edits. Save before closing a modified file, or use **Reload** to discard the edits after confirmation. If another editor changes the file, use **Save As** to keep your changes separately or **Reload** to read the disk version. Use the refresh button after external changes to the folder. Opening a file can connect to the database but does not run the script.

Project files are ordinary files that you can version with your existing Git tools. Kestrel stores project paths, profile IDs and editor contents in the local `sql_projects.json` configuration file. It starts from the original `workspace_state.json` when no fork session exists. Saved connection definitions and keyring entries remain shared. Removing a connection with the project's check mark only unlinks it. Editing or deleting a profile in Database affects all projects.

Trash moves items to `.kestrel-trash/<id>/<original path>` in the project. Move them back with a file manager to recover them. Exclude this directory from version control before committing a project. Folder moves and trash require SQL-only contents. Keep credentials out of SQL files and editor history.

## Supported Services

| Service | Capabilities |
| --- | --- |
| **PostgreSQL** | SQL console, multi-result tabs, WHERE filter, FK navigation, ER diagrams, row counts, roles/grants DDL, tablespaces |
| **SQL Server / MSSQL** | SQL console, Windows Auth & SQL Auth, ER diagrams, row counts, server/database principals, linked servers |
| **MySQL / MariaDB** | SQL console, database and table browser, inline cell editing, read-only mode, query cancellation |
| **MongoDB** | Find & aggregation pipelines, table & Extended JSON views, document CRUD, Atlas SRV & replica sets |
| **Redis** | Key browser, scanner, inspector, command runner |
| **RabbitMQ** | Queues, exchanges, bindings, message peek/publish |
| **Kubernetes** | Resources, live pod logs, embedded ConPTY/PTY terminal with isolated `KUBECONFIG`, external terminal launcher |
| **MinIO / S3** | Bucket/prefix browser, instant filter, structured CSV/TSV table preview, PDF/image/text preview with zoom/pan, upload/download |
| **Jenkins** | Jobs, build history, live build console logs |

## Native Performance

Kestrel compiles to a single native binary with GPU-accelerated rendering (`gpui`), with no Electron, Chromium, or JVM runtime.

| Scenario (Windows 11 Task Manager) | Kestrel | DataGrip | Difference |
| --- | ---: | ---: | ---: |
| **Idle** (no open connections) | **63.3 MB** | 1,240.5 MB | **19.6x less RAM** |
| **Active** (connections & tabs open) | **103.0 MB** | 1,395.8 MB | **13.5x less RAM** |

## Highlights

- **GPU-accelerated Islands UI (`gpui`)** with 5 built-in themes (Kestrel Dark, Kestrel Midnight, Kestrel Light, Tokyo Night, Catppuccin Mocha) and custom user themes (`themes/*.json`).
- **Safety by default:** OS keyring secret storage, hard Read-Only mode, and Production write confirmation guardrails.
- **In-app updates:** Official release builds check GitHub for new releases automatically and can download, verify with SHA-256, and install updates from the version menu (with an opt-out toggle).
- **Local migration:** import connections from DataGrip (`dataSources.xml` / clipboard) and DBeaver (`.dbp` / local workspace) without sending credentials over the network.
- **Optional Kestrel Copilot:** read-only, metadata-only by default (`never_send_row_values: true`) cross-datasource AI assistant with automatic secret and PII redaction plus Production approval gates.
- **Pure `rustls` + `ring` TLS stack:** zero OpenSSL or `aws-lc-rs` dependencies, verified in CI by `scripts/check-tls-deps.sh`.

## Download & Demo Mode

Pre-built binaries for **Windows (x86_64)**, **macOS (Apple Silicon & Intel)**, and **Linux (x86_64 & ARM64)** are published on [GitHub Releases](https://github.com/sequester0/kestrel/releases/latest).

Official release builds check GitHub for new releases automatically (this can be turned off in the version menu). When an update is available and you choose to install it, Kestrel downloads the release asset, verifies its SHA-256 checksum, and then offers **Restart to Update** on Windows and Linux or opens the verified DMG installer on macOS.

On macOS, drag Kestrel to **Applications** before opening it. The app is not notarized by Apple yet, so macOS may block the first launch. If the warning says Apple could not verify Kestrel and you downloaded it from the release page above, close the warning, open **System Settings > Privacy & Security**, and choose **Open Anyway** next to Kestrel. After an update, macOS may ask for your login password again before Kestrel can read saved connection passwords from the keychain.

You can also try Kestrel with in-process demo providers and sample data, without any live services:

```sh
cargo run -p kestrel -- --demo
```

Open a specific demo view with `KESTREL_DEMO_VIEW`:

```sh
KESTREL_DEMO_VIEW=mongodb cargo run -p kestrel -- --demo
```

Supported views: `mongodb`, `terminal`, `logs`, `redis`, `rabbitmq`, `minio`, `jenkins`.

## Building from Source

Requirements:

- Rust stable toolchain (see `rust-toolchain.toml`).
- Linux: `pkg-config`, `libdbus-1-dev`, `libxkbcommon-dev`, `libxkbcommon-x11-dev`, and the X11/Wayland/fontconfig development packages required by GPUI.

```sh
cargo run -p kestrel
cargo build --release -p kestrel
cargo test --workspace
./scripts/check-tls-deps.sh
```

Tagged releases use the `dist` Cargo profile (`cargo build --profile dist -p kestrel`).

## Acknowledgments

Special thanks to [@alp1x](https://github.com/alp1x) for designing [usekestrel.dev](https://usekestrel.dev).

## Contributing & License

See [CONTRIBUTING.md](CONTRIBUTING.md) for the GitHub Flow branching model, commit conventions, and verification checklist. Security reports should follow [SECURITY.md](SECURITY.md).

Kestrel is dual-licensed under either of:

- [MIT License](LICENSE-MIT)
- [Apache License, Version 2.0](LICENSE-APACHE)

at your option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project shall be dual-licensed as above, without any additional terms or conditions.
