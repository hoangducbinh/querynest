use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, io, path::PathBuf};
use uuid::Uuid;

pub fn app_config_dir() -> Result<PathBuf, String> {
    // Isolate native QA runs without changing HOME or touching the user's workspace.
    if let Some(path) = std::env::var_os("MAX_LEARNING_CONFIG_DIR") {
        return Ok(PathBuf::from(path));
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").ok_or("Missing HOME directory")?;
        Ok(PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("dev.maxlearning.desktop"))
    }
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .ok_or("Missing APPDATA directory")?;
        Ok(PathBuf::from(appdata).join("dev.maxlearning.desktop"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            Ok(PathBuf::from(xdg).join("dev.maxlearning.desktop"))
        } else {
            let home = std::env::var_os("HOME").ok_or("Missing HOME directory")?;
            Ok(PathBuf::from(home)
                .join(".config")
                .join("dev.maxlearning.desktop"))
        }
    }
}

fn preference_path() -> Result<PathBuf, String> {
    Ok(app_config_dir()?.join("sql-folder.json"))
}

fn read_folder() -> Result<Option<PathBuf>, String> {
    match fs::read(preference_path()?) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

pub fn sql_folder() -> Result<Option<PathBuf>, String> {
    existing_sql_folder()
}

pub(crate) fn existing_sql_folder() -> Result<Option<PathBuf>, String> {
    Ok(read_folder()?.filter(|folder| {
        folder.is_dir() && folder.canonicalize().is_ok_and(|path| path == *folder)
    }))
}

pub fn sql_folder_picker(window: &gpui::Window) -> rfd::AsyncFileDialog {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title("Open SQL Folder")
        .set_parent(window);
    if let Ok(Some(current)) = existing_sql_folder() {
        dialog = dialog.set_directory(current);
    }
    dialog
}

pub fn save_sql_folder(selected: &std::path::Path) -> Result<PathBuf, String> {
    let folder = selected.canonicalize().map_err(|e| e.to_string())?;
    let preference = preference_path()?;
    fs::create_dir_all(
        preference
            .parent()
            .ok_or("Missing app configuration folder")?,
    )
    .map_err(|e| e.to_string())?;
    let contents = serde_json::to_vec(&folder).map_err(|e| e.to_string())?;
    atomic_write(preference, &contents)?;
    Ok(folder)
}

pub(crate) fn create_numbered_query_file(
    folder: &std::path::Path,
    start: usize,
) -> Result<(String, PathBuf), String> {
    if folder.canonicalize().map_err(|error| error.to_string())? != folder {
        return Err("Choose the SQL folder again. Its location changed.".into());
    }
    for number in start..usize::MAX {
        let title = format!("Query{number}");
        let path = folder.join(sql_file_name(&title)?);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok((format!("{title}.sql"), path)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("No query file name available.".into())
}

pub(crate) fn validated_tab_file_name(name: &str) -> Result<(&str, String), String> {
    let stem = if is_sql_path(std::path::Path::new(name)) {
        &name[..name.len() - 4]
    } else {
        name
    };
    if stem.is_empty() || !stem.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err("Use letters A–Z and digits 0–9 only, without spaces.".into());
    }
    Ok((stem, sql_file_name(stem)?))
}

pub(crate) fn move_query_file(
    source: &std::path::Path,
    destination: &std::path::Path,
) -> Result<(), String> {
    if source == destination {
        return Ok(());
    }
    for path in [source, destination] {
        let parent = path.parent().ok_or("Invalid SQL file path.")?;
        if parent.canonicalize().map_err(|e| e.to_string())? != parent || !is_sql_path(path) {
            return Err("Invalid SQL file path.".into());
        }
    }
    if !fs::symlink_metadata(source)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("The SQL source is not a regular file.".into());
    }
    fs::hard_link(source, destination).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            format!(
                "{} already exists.",
                destination
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
            )
        } else {
            error.to_string()
        }
    })?;
    if let Err(error) = fs::remove_file(source) {
        let _ = fs::remove_file(destination);
        return Err(error.to_string());
    }
    Ok(())
}

pub(crate) fn managed_entry_path(relative: &std::path::Path) -> Result<PathBuf, String> {
    let root = existing_sql_folder()?.ok_or("Choose a SQL folder first.")?;
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err("Invalid SQL Folder path.".into());
    }
    let path = root.join(relative);
    if path.canonicalize().map_err(|e| e.to_string())? != path {
        return Err("The entry is outside the SQL Folder or is a symbolic link.".into());
    }
    Ok(path)
}

pub(crate) fn rename_query_folder(
    source: &std::path::Path,
    destination: &std::path::Path,
) -> Result<(), String> {
    if source == destination {
        return Ok(());
    }
    #[cfg(unix)]
    fs::create_dir(destination).map_err(|e| e.to_string())?;
    #[cfg(not(unix))]
    if fs::symlink_metadata(destination).is_ok() {
        return Err("A file or folder with that name already exists.".into());
    }
    if let Err(error) = fs::rename(source, destination) {
        #[cfg(unix)]
        let _ = fs::remove_dir(destination);
        return Err(error.to_string());
    }
    Ok(())
}

pub(crate) fn validated_folder_name(name: &str) -> Result<&str, String> {
    if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err("Use letters A–Z and digits 0–9 only, without spaces.".into());
    }
    sql_file_name(name)?;
    Ok(name)
}

pub(crate) fn sync_query_file(
    path: &std::path::Path,
    previous: &str,
    sql: &str,
) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid SQL path")?;
    if parent.canonicalize().map_err(|e| e.to_string())? != parent
        || !is_sql_path(path)
        || !fs::symlink_metadata(path)
            .map_err(|e| e.to_string())?
            .is_file()
    {
        return Err("The SQL file path changed.".into());
    }
    let disk = fs::read_to_string(path).map_err(|e| e.to_string())?;
    if disk == sql {
        return Ok(());
    }
    if disk != previous {
        return Err("The SQL file was changed outside the app.".into());
    }
    atomic_write(path.to_owned(), sql.as_bytes())
}

pub fn atomic_write(path: PathBuf, contents: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let temporary = path.with_file_name(format!(".{}.tmp", Uuid::new_v4()));
    let result = (|| -> io::Result<()> {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|e| e.to_string())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SqlFolderEntry {
    pub name: String,
    pub directory: bool,
}

pub fn list_sql_folder(relative: PathBuf) -> Result<Vec<SqlFolderEntry>, String> {
    let root = existing_sql_folder()?.ok_or("Choose a SQL autosave folder first")?;
    if relative
        .components()
        .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err("Invalid folder path.".into());
    }
    let folder = root
        .join(relative)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !folder.starts_with(&root) {
        return Err("Folder is outside the SQL autosave directory.".into());
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(folder).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        if (kind.is_dir() || kind.is_file() && is_sql_path(std::path::Path::new(&name)))
            && !name.starts_with('.')
        {
            entries.push(SqlFolderEntry {
                name,
                directory: kind.is_dir(),
            });
        }
    }
    entries.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

fn is_sql_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
}

fn sql_file_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    let has_sql_extension = is_sql_path(std::path::Path::new(name));
    let stem = if has_sql_extension {
        &name[..name.len() - 4]
    } else {
        name
    };
    if stem.is_empty()
        || stem.starts_with('.')
        || stem.ends_with(['.', ' '])
        || stem.len() > 240
        || stem
            .chars()
            .any(|ch| ch.is_control() || "/\\:*?\"<>|".contains(ch))
    {
        return Err("Use a valid SQL file name without path characters.".into());
    }
    let device = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            device.strip_prefix(prefix).is_some_and(|number| {
                matches!(number, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            })
        })
    {
        return Err("That SQL file name is reserved by the operating system.".into());
    }
    Ok(if has_sql_extension {
        name.to_owned()
    } else {
        format!("{name}.sql")
    })
}

// Existing autosaves retain their original paths.
fn query_suffix(workspace_id: &str, tab_id: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(workspace_id.len().to_le_bytes());
    hash.update(workspace_id.as_bytes());
    hash.update(tab_id.as_bytes());
    format!(" - {:x}.sql", hash.finalize())
}

fn resolve_sql_file(root: &std::path::Path, relative: &std::path::Path) -> Result<PathBuf, String> {
    if relative
        .components()
        .any(|part| !matches!(part, std::path::Component::Normal(_)))
        || !relative
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
    {
        return Err("Choose a SQL file inside the SQL folder.".into());
    }
    let path = root.join(relative);
    let parent = path.parent().ok_or("Invalid SQL file path.")?;
    if parent.canonicalize().map_err(|e| e.to_string())? != parent {
        return Err("The SQL path is outside the SQL folder.".into());
    }
    Ok(path)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenSqlFile {
    pub name: String,
    pub sql: String,
    pub tab_id: Option<String>,
}

pub fn read_sql_file(
    relative: PathBuf,
    workspace_id: String,
    tab_ids: Vec<String>,
) -> Result<OpenSqlFile, String> {
    let root = existing_sql_folder()?.ok_or("Choose a SQL autosave folder first")?;
    let path = resolve_sql_file(&root, &relative)?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Invalid SQL file name")?
        .to_owned();
    let tab_id = if relative.components().count() == 1 {
        tab_ids
            .into_iter()
            .find(|id| name.ends_with(&query_suffix(&workspace_id, id)))
    } else {
        None
    };
    if !fs::symlink_metadata(&path)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("The SQL path is not a regular file.".into());
    }
    let sql = fs::read_to_string(path).map_err(|e| e.to_string())?;
    Ok(OpenSqlFile { name, sql, tab_id })
}

#[cfg(test)]
mod tests {
    use super::{create_numbered_query_file, fs, sql_file_name, sync_query_file};

    #[test]
    fn moving_sql_files_never_replaces_an_existing_destination() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let source = root.join("Query1.sql");
        let destination = root.join("Report.sql");
        fs::write(&source, "first").unwrap();
        fs::write(&destination, "second").unwrap();
        assert!(super::move_query_file(&source, &destination).is_err());
        assert_eq!(fs::read_to_string(&source).unwrap(), "first");
        assert_eq!(fs::read_to_string(&destination).unwrap(), "second");
        let renamed = root.join("NewReport.sql");
        super::move_query_file(&source, &renamed).unwrap();
        assert!(!source.exists());
        assert_eq!(fs::read_to_string(&renamed).unwrap(), "first");
        assert!(super::validated_tab_file_name("My Report").is_err());
        assert!(super::validated_tab_file_name("BáoCáo").is_err());
        assert_eq!(
            super::validated_tab_file_name("Report1").unwrap().1,
            "Report1.sql"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn new_query_creates_a_file_without_replacing_existing_work() {
        let folder = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&folder).unwrap();
        let folder = folder.canonicalize().unwrap();
        fs::write(folder.join("Query1.sql"), "select 1").unwrap();
        let (title, path) = create_numbered_query_file(&folder, 1).unwrap();
        assert_eq!(title, "Query2.sql");
        assert_eq!(fs::read_to_string(&path).unwrap(), "");
        sync_query_file(&path, "", "select 2").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "select 2");
        fs::write(&path, "external edit").unwrap();
        assert!(sync_query_file(&path, "select 2", "select 3").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "external edit");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn sql_names_keep_the_user_title_and_reject_invalid_paths() {
        assert_eq!(
            sql_file_name("Kiểm tra doanh thu").unwrap(),
            "Kiểm tra doanh thu.sql"
        );
        assert_eq!(sql_file_name("Report.SQL").unwrap(), "Report.SQL");
        for invalid in [
            "../report",
            "some/report.sql",
            "some\\report",
            "",
            "NUL.sql",
            "report?.sql",
        ] {
            assert!(sql_file_name(invalid).is_err(), "{invalid}");
        }
    }
}
