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
cargo check
cargo test --lib
cargo build --release
```

## Desktop builds

The [Build Desktop workflow](.github/workflows/build-desktop.yml) automatically
builds release downloads on pushes and pull requests to `desktop/gpui` or `main`,
version tags (`v*`), and manual dispatch. Each platform builds independently:

- **Windows x64**: `max-learning-windows-x64`, containing `max-learning.exe`.
- **macOS Apple Silicon (M1 and later)**: `max-learning-macos-arm64`, containing
  a `.tar.gz` archive of `Max Learning.app`.
- **macOS Intel**: `max-learning-macos-x64`, containing the Intel `.app` archive.
- **Linux x64**: `max-learning-linux-x64`, containing the executable and runtime
  library list in a `.tar.gz` archive. Built on Ubuntu 22.04; requires a compatible
  graphical desktop, GPU drivers, and system libraries. It is not an AppImage.

Open **Actions → Build Desktop**, select a run, and download the platform artifact
under **Artifacts**, or follow its link in the job summary. Sign in to GitHub to
download artifacts. Extract the outer ZIP, then the `.tar.gz` archive on macOS or
Linux. The tar archive preserves executable permissions. `SHA256SUMS.txt` contains
a checksum. Artifacts are retained for 30 days.

To build manually, choose **Run workflow** and select a branch. The workflow must
first exist on the repository's default branch. Local edits trigger a build only
after they are committed and pushed to GitHub.

macOS bundles use ad-hoc signing, without Apple Developer ID signing or
notarization. macOS may ask you to approve opening the downloaded app in
**System Settings → Privacy & Security**. Linux file dialogs require an installed
`xdg-desktop-portal` service and a desktop portal backend (for example GTK or KDE).
These are application builds, not installers. GUI and live database integration
tests are not run by this packaging workflow.

## Current scope

- Configure, test, and connect PostgreSQL / SQL Server connections.
- Use the connection picker in the bottom task bar to choose a server and
  database for the active tab. Changing either clears that tab's previous
  results. Other tabs keep their database selection. New tabs and files opened
  from SQL Folder inherit the active tab's server and database in that pane.
  Disconnect hides the server from the picker; reconnecting the same configuration
  reuses its workspace and preserves SQL tabs and their database selections.
- Select a connection/database and search a virtualized list of tables and views,
  sorted by schema and name. Right-click a table for SQL/DDL actions.
- Click a table to open a dialect-specific SELECT query limited to 1,000 rows.
  Opening the query does not execute it; review it and press F5.
- Hold Cmd/Ctrl and click in the code editor to add multiple cursors (Option/Alt
  + click also works). Type, paste, Backspace, or Delete to edit all cursor positions
  together; for example, add `;` to the end of several SELECT lines in one keystroke.
  Click a cursor again with the modifier to remove it. Esc or a normal click returns
  to a single cursor. Hold the modifier and drag vertically to place a cursor at
  the same column on every crossed line; shorter lines clamp to their end. Drag
  upwards or back over lines to shrink the cursor set before releasing the mouse.
  Left/right arrows move all cursors; Undo/Redo restores the
  complete edit and cursor positions together.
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
- Split moves the current tab into the other pane without creating a new SQL tab.
  If it is the only tab, the source pane stays empty until you open or move a tab into it.
- Drag the vertical divider between split panes to resize them, or double-click
  it to restore equal widths. A pane closes when its last tab is closed or moved.
- Use the Stop icon in Results to cancel a running query.
- Open Settings in the bottom bar. Workspace controls the side panels, results, split editor,
  and Excel import. Use the sidebar to switch to Appearance, Keyboard shortcuts, or SQL snippets.
- On macOS, Cmd+O opens a file or folder picker. On Windows and Linux, Ctrl+O opens a file and Ctrl+K followed by Ctrl+O opens a folder. A standalone `.sql` file can be edited without a database connection.
- Cmd/Ctrl+Shift+E and Cmd/Ctrl+B toggle Object Explorer, which contains the **Database Objects** and **SQL Files** tabs. Cmd/Ctrl+J toggles query results, and Cmd/Ctrl+\ splits or merges the editor.
- Press Cmd+K on macOS or Ctrl+K on Windows and Linux, then F, to close the folder and keep open editor tabs. Use the **Object Explorer** switch under **Settings → Workspace → Side panels** to toggle the sidebar.
  Expand or collapse folders in the tree. New queries create `QueryN.sql` in the
  selected folder. Drag SQL files onto any visible folder, including the root. Right-click a file or folder to
  rename or delete it. New names accept ASCII letters and digits.
- Type a SQL snippet abbreviation on its own line (for example, `ssf`) and
  press Enter, Space, or Tab to expand the complete abbreviation without opening a suggestion menu. Edit abbreviations and SQL in the Snippets
  dialog. Edits apply to all SQL tabs.
- Select cells or rows in a query result, then right-click and choose **Copy as INSERT** or **Copy as UPDATE**. Confirm the destination table and, for UPDATE, select columns that uniquely identify each row.
- Cmd/Ctrl+F finds text in the active SQL tab, Cmd/Ctrl+H opens Find and Replace,
  and Cmd/Ctrl+G goes to a line number.
- Cmd/Ctrl+N creates a SQL tab in the active pane. Open Keyboard shortcuts from
  Settings → Keyboard shortcuts to customize it and search commands in the dialog. Click a command to record a new
  binding, or right-click it to remove or reset the binding. Cmd/Ctrl+J toggles
  Results for the active SQL tab. Each tab
  remembers its own Results visibility and height. Changes save automatically.
- Use the connection menu in the bottom bar to choose a server and database for
  the active tab, edit connections, or disconnect.
- Drag the divider above results to change editor/result proportions.

## Import Excel to SQL

Choose **Settings → Workspace → Import Excel** in the bottom bar to import `.xlsx`, `.xls`,
`.xlsb`, or `.xlsm` into the current SQL workspace. Select a worksheet, then choose
an existing table from the loaded catalog or enter its schema and table name.
The first data row supplies column headers. Match source columns to destination
columns, uncheck **Use** to skip a column, and select **Text** to quote a value as
text. Text cells retain leading zeros; numeric display formats are not imported.

Choose **INSERT** or **UPDATE**. UPDATE requires one or more **Key** columns and
at least one non-key column. Composite keys are supported; empty keys and repeated
key values are rejected. Keys are used in WHERE and excluded from SET. When a
catalog table is selected, matching columns and primary keys are suggested;
generated/read-only columns are initially excluded and can be reviewed manually.

Click **Preview SQL**, review or edit the generated script, then **Open SQL tab**.
The new tab retains the server and database selected when import was opened.
No SQL executes automatically and the workbook is never modified.

Blank cells become SQL NULL; empty text stays empty text. Strings, booleans,
numbers, and Excel dates are supported. Formula cells use cached values from the
saved workbook; recalculate and save in Excel first. Cell errors and elapsed
durations must be corrected or converted to text before import. Current limits
are 50 MB per workbook, 1,000,000 cells per sheet, and 20 MB of generated SQL.

## Appearance

Open Settings → Appearance and select a theme preview. VS Code Dark+ is the default.

## Responsiveness

SQL edits update memory immediately. Workspace snapshots are queued after a
600 ms pause in typing; one background writer serializes JSON and writes files
in order. Closing the window or quitting flushes pending edits before exit.
Result rows, columns, and explorer entries render only for the visible viewport.
The result table caches layout/paint separately from the editor to reduce
repeated grid work while editing. Cell previews are bounded to 256 characters.
Copy reads the complete values on demand.
All fetched rows remain scrollable; the previous 250-row UI cutoff is removed.

After the release build, run `target/release/max-learning` (or
`target/release/max-learning.exe` on Windows).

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

- `src/lib.rs`, `src/main.rs`: desktop bootstrap and executable entry point.
- `src/database/`: PostgreSQL and SQL Server drivers, sessions, and catalog access.
- `src/sql/`: statement utilities (`utils.rs`), local query files (`files.rs`), and
  Excel-to-SQL generation (`excel_import.rs`). These services do not render UI.
- `src/models.rs`: shared connection, catalog, tab, and workspace models.
- `src/storage.rs`: local preferences, connections, and workspace persistence.
- `src/appearance.rs`, `src/assets.rs`: appearance presets and embedded icons.
- `src/ui/mod.rs`: application state, initialization, and editor subscriptions.
- `src/ui/connections.rs`, `tabs.rs`, `queries.rs`: connection lifecycle, tab/pane
  operations, and query execution/cancellation.
- `src/ui/files.rs`, `navigation.rs`, `snippets.rs`: folder operations, editor
  navigation, and snippet editing.
- `src/ui/view.rs`: root layout and window events; `runtime.rs`: shared Tokio runtime.
- Other `src/ui/` modules render panels/dialogs or implement editor completion,
  diagnostics, shortcuts, and result grids. `tests.rs` holds workspace regressions;
  pure services keep their unit tests beside their implementation.

- `vendor/`: patched dependencies required by the native runtime.
- `.cargo/config.toml`: development command alias.
- `scripts/`: native database fixtures and SQL stress queries.

UI changes belong in panel/render modules; state transitions belong in the
corresponding action module. Keep database and SQL services independent of GPUI.
The public `app_lib::mssql` path remains available for compatibility.

Native fixture instructions are in [scripts/sqlserver/README.md](scripts/sqlserver/README.md)
and `scripts/postgres-qa.sh`. Live database tests require disposable test servers.

## SQL selection QA

Connect to a disposable database and create a tab containing:

```sql
SELECT 'English text 😀' AS selected_text;
SELECT 2 AS other_query;
```

- Highlight only the first statement and press Cmd+Enter (macOS) or Ctrl+Enter.
  Only its result should appear; editor text and selection should remain intact.
- Clear the selection and repeat: both result sets should appear.
- Highlight only whitespace: no query should run.
- Repeat in each split pane to verify execution uses the focused pane’s editor.
- Open connection settings and press the shortcut: no background SQL should run.

## UI profiling

Set `MAX_LEARNING_PROFILE_UI=1` when running `cargo dev` to print visible
row/column ranges, cell-build counts, preview cache misses, and cell-build time.
These diagnostics measure cell preparation, not total frame time or FPS.
