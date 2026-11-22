# Database Design Playground — GPUI

Native Rust SQL workspace using GPUI, SQLx (PostgreSQL), and Tiberius (SQL Server).
The current migration focuses on the **SQL tab**. The retired React/Tauri frontend
and its build tooling have been removed; the desktop runtime is Rust/GPUI.

## Run

From the repository root, start the desktop app:

```sh
cargo dev
```

To check, test, or build a release:

```sh
cargo check --manifest-path src/Cargo.toml
cargo test --manifest-path src/Cargo.toml --lib
cargo build --release --manifest-path src/Cargo.toml
```

For automatic restarts during development, run this from the repository root
with `watchexec` installed:

```sh
cargo watch-dev
```

On macOS, install the watcher once with `brew install watchexec`.
Saving Rust source or Cargo files rebuilds and restarts the app. Press Ctrl+C to stop.

## Current scope

- Configure, test, and connect PostgreSQL / SQL Server connections.
- Use the connection picker in the bottom task bar to choose a server and
  database for the active tab. Changing either clears that tab's previous
  results. Other tabs keep their database selection.
- Select a connection/database and search a virtualized list of tables and views,
  sorted by schema and name. Right-click a table for SQL/DDL actions.
- Click a table to open a dialect-specific SELECT query limited to 1,000 rows.
  Opening the query does not execute it; review it and press F5.
- Edit SQL in tabs. Cmd/Ctrl+Enter and F5 execute selected SQL; with no
  selection they execute the whole active tab. A whitespace-only selection executes
  nothing. Selection uses the editor’s UTF-16 API, preserving Unicode text.
- The SQL editor highlights syntax and suggests keywords, schemas, tables, views,
  and columns from the tab's available catalog.
- Stop running queries; inspect result sets and diagnostic messages.
- Multiple result sets are stacked vertically. Each SQL tab retains its own
  result sets, scroll positions, and cell selection until rerun or closed.
- Click a cell, drag a rectangular range, or Shift-click to extend selection.
  Click row numbers to select rows; click column headers to select columns; `#`
  selects the whole grid. Arrow keys navigate and Shift+arrows extend selection.
- Cmd/Ctrl+C copies selected cells as TSV; Cmd/Ctrl+Shift+C includes column names.
  Cmd/Ctrl+A selects the grid, Escape clears selection. These shortcuts apply
  only while the grid has focus. Right-click for Copy / Copy with column names /
  Copy as CSV. A single-cell copy preserves its complete original value.
- Connection settings and SQL are stored locally.
- Right-click a SQL tab to rename, duplicate, split, move it left or right, pin,
  lock, or close tabs in that pane. Middle-click closes the clicked tab, and
  Cmd/Ctrl+W closes the active tab. Close actions skip pinned and locked tabs.
  Cmd/Ctrl+Shift+T reopens the last closed SQL tab with its SQL and database.
- Drag a SQL tab onto another tab to reorder it or move it to another pane.
  Drop it on empty space in another pane's tab bar to append it.
- Drag the vertical divider between split panes to resize them, or double-click
  it to restore equal widths. A pane closes when its last tab is closed or moved.
- Use the Stop icon in Results to cancel a running query.
- Use the bottom task bar icons for connection settings, split editor, results,
  SQL Folder, snippets, and appearance.
- Cmd/Ctrl+O toggles the SQL Folder sidebar on the right. Choose a folder and search its SQL files by name.
  Expand or collapse folders in the tree. New queries create `QueryN.sql` in the
  selected folder. Drag SQL files onto any visible folder, including the root. Right-click a file or folder to
  rename or delete it. New names accept ASCII letters and digits.
- Type a SQL snippet abbreviation on its own line (for example, `ssf`) and
  accept the suggestion with Tab or Enter. Edit abbreviations and SQL in the Snippets
  dialog. Edits apply to all SQL tabs.
- Cmd/Ctrl+F finds text in the active SQL tab, Cmd/Ctrl+H opens Find and Replace,
  and Cmd/Ctrl+G goes to a line number.
- Cmd/Ctrl+N creates a SQL tab in the active pane. Open Keyboard shortcuts from
  the keyboard icon to customize it and search commands in the dialog. Double-click a command to record a new
  binding, or right-click it to remove or reset the binding. Cmd/Ctrl+J toggles
  Results for the active SQL tab. Each tab
  remembers its own Results visibility and height. Changes save automatically.
- Use the connection menu in the bottom bar to choose a server and database for
  the active tab, edit connections, or disconnect.
- Drag the divider above results to change editor/result proportions.

## Responsiveness

SQL edits update memory immediately. Workspace snapshots are queued after a
600 ms pause in typing; one background writer serializes JSON and writes files
in order. Closing the window or quitting flushes pending edits before exit.
Result rows, columns, and explorer entries render only for the visible viewport.
The result table caches layout/paint separately from the editor to reduce
repeated grid work while editing. Cell previews are bounded to 256 characters.
Copy reads the complete values on demand.
All fetched rows remain scrollable; the previous 250-row UI cutoff is removed.

After the release build, run `src/target/release/max-learning` (or
`src/target/release/max-learning.exe` on Windows).

The Data navigation entry is hidden for now. Data grid editing and schema editing
code remain available for later development. The embedded terminal is no longer
part of the GPUI runtime. Existing workspace and connection files are retained.

## Migration limitations

GPUI is not yet at feature parity with the old Tauri interface.
Monaco completion, IndexedDB persistence, and legacy session import from the
web frontend must not be assumed to work in GPUI.

Passwords and live sessions are not persisted. Reconnect after restarting.
Use a disposable database when validating writes or cancellation: cancellation
does not undo committed writes or automatically roll back an explicit transaction.

## Source layout

- `src/src/ui`: native SQL workspace, explorer, dialogs, and retained Data UI.
- `src/src/postgres.rs`, `mssql.rs`: native database drivers.
- `src/src/storage.rs`, `models.rs`: native persistence and workspace models.
- `src/src/sql_utils.rs`: SQL splitting, templates, formatting, and exports.
- `scripts/`: native database fixtures and SQL stress queries.

Native fixture instructions are in [scripts/sqlserver/README.md](scripts/sqlserver/README.md)
and `scripts/postgres-qa.sh`. Live database tests require disposable test servers.

## SQL selection QA

Connect to a disposable database and create a tab containing:

```sql
SELECT 'Tiếng Việt 😀' AS selected_text;
SELECT 2 AS other_query;
```

- Highlight only the first statement and press Cmd+Enter (macOS) or Ctrl+Enter.
  Only its result should appear; editor text and selection should remain intact.
- Clear the selection and repeat: both result sets should appear.
- Highlight only whitespace: no query should run.
- Repeat in each split pane to verify execution uses the focused pane’s editor.
- Open connection settings and press the shortcut: no background SQL should run.

## Native UI QA

The `sql_workspace_qa` Cargo example opens a read-only session against the local
`AdventureWorksLT2019_Test` fixture. Set `SQLSERVER_TEST_PASSWORD` in the process
environment and `MAX_LEARNING_CONFIG_DIR` to a disposable, isolated directory.
The harness never writes the password or loads the user's normal workspace.

```sh
cargo run --manifest-path src/Cargo.toml --example sql_workspace_qa
```

Set `MAX_LEARNING_PROFILE_UI=1` to print visible row/column ranges, cell-build
counts, preview cache misses, and cell-build time. These diagnostics measure cell
preparation, not total frame time or FPS.
