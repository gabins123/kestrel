//! Safe filesystem operations for SQL files in a project directory.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

use anyhow::{Context, Result, bail};

const TRASH_DIR: &str = ".kestrel-trash";
const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".idea",
    ".history",
    ".kestrel-trash",
    "target",
    "node_modules",
    ".next",
    "dist",
    "build",
    ".venv",
    "venv",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub path: PathBuf,
    pub directory: bool,
}

/// Lists project directories and SQL files in depth-first order.
pub(crate) fn scan(root: &Path) -> Result<Vec<Entry>> {
    let root = canonical_root(root)?;
    let mut entries = Vec::new();
    scan_directory(&root, &root, &mut entries)?;
    Ok(entries)
}

/// Reads a SQL file beneath the project root.
pub(crate) fn read(root: &Path, path: &Path) -> Result<String> {
    let mut text = read_disk_text(root, path)?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(text)
}

/// Copies the on-disk UTF-8 text including its original byte order mark.
pub(crate) fn duplicate(root: &Path, from: &Path, to: &Path) -> Result<()> {
    save(root, to, &read_disk_text(root, from)?, None)
}

fn read_disk_text(root: &Path, path: &Path) -> Result<String> {
    let root = canonical_root(root)?;
    let relative = checked_relative(path)?;
    require_sql_file(&relative)?;
    let absolute = resolve_existing(&root, &relative)?;
    let metadata = fs::symlink_metadata(&absolute)
        .with_context(|| format!("cannot inspect {}", relative.display()))?;
    if !metadata.is_file() {
        bail!("{} is not a SQL file", relative.display());
    }
    fs::read_to_string(&absolute).with_context(|| format!("cannot read {}", relative.display()))
}

/// Saves a SQL file if its current contents match `expected`.
///
/// Passing `None` creates a new file and fails if it already exists. Passing `Some` updates an
/// existing file only when its contents still match the caller's earlier read.
pub(crate) fn save(root: &Path, path: &Path, text: &str, expected: Option<&str>) -> Result<()> {
    let root = canonical_root(root)?;
    let relative = checked_relative(path)?;
    require_sql_file(&relative)?;
    let absolute = resolve_for_creation(&root, &relative)?;
    let existing = fs::symlink_metadata(&absolute);

    match (expected, existing) {
        (None, Ok(_)) => bail!("{} already exists", relative.display()),
        (None, Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(error).with_context(|| format!("cannot inspect {}", relative.display()));
        }
        (Some(_), Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            bail!("{} was removed since it was opened", relative.display());
        }
        (Some(_), Err(error)) => {
            return Err(error).with_context(|| format!("cannot inspect {}", relative.display()));
        }
        _ => {}
    }

    let current = match expected {
        Some(_) => {
            let metadata = fs::symlink_metadata(&absolute)?;
            if !metadata.is_file() {
                bail!("{} is not a regular file", relative.display());
            }
            Some(
                fs::read_to_string(&absolute)
                    .with_context(|| format!("cannot read {} before saving", relative.display()))?,
            )
        }
        None => None,
    };
    if let (Some(expected), Some(current)) = (expected, current.as_deref())
        && current.strip_prefix('\u{feff}').unwrap_or(current) != expected
    {
        bail!("{} changed since it was opened", relative.display());
    }

    let keep_bom = current
        .as_deref()
        .is_some_and(|contents| contents.starts_with('\u{feff}'));
    let contents = if keep_bom && !text.starts_with('\u{feff}') {
        format!("\u{feff}{text}")
    } else {
        text.to_owned()
    };

    let (temporary, mut file) = create_temporary_file(&absolute)?;
    let result = (|| {
        file.write_all(contents.as_bytes())
            .and_then(|()| file.sync_all())
            .with_context(|| format!("cannot write SQL file {}", relative.display()))?;
        drop(file);

        // Recheck immediately before replacement so an editor conflict or newly introduced
        // symlink does not silently overwrite another file.
        let checked_again = resolve_for_creation(&root, &relative)?;
        if checked_again != absolute {
            bail!("project path changed while saving {}", relative.display());
        }
        match expected {
            None if absolute.exists() => {
                bail!("{} was created while saving", relative.display());
            }
            Some(_) => {
                let metadata = fs::symlink_metadata(&absolute)
                    .with_context(|| format!("cannot recheck {}", relative.display()))?;
                if !metadata.is_file()
                    || fs::read_to_string(&absolute)? != current.as_deref().unwrap_or_default()
                {
                    bail!("{} changed while saving", relative.display());
                }
            }
            _ => {}
        }
        fs::rename(&temporary, &absolute)
            .with_context(|| format!("cannot replace {}", relative.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Creates one project folder beneath an existing project directory.
pub(crate) fn create_folder(root: &Path, path: &Path) -> Result<()> {
    let root = canonical_root(root)?;
    let relative = checked_relative(path)?;
    let absolute = resolve_for_creation(&root, &relative)?;
    if absolute.exists() {
        bail!("{} already exists", relative.display());
    }
    fs::create_dir(&absolute).with_context(|| format!("cannot create {}", relative.display()))
}

/// Resolves an explorer paste or drop without ever choosing to replace an existing file.
pub(crate) fn transfer_destination(
    root: &Path,
    from: &Path,
    folder: &Path,
    cut: bool,
) -> Result<PathBuf> {
    let root = canonical_root(root)?;
    let from = checked_relative(from)?;
    let folder = if folder.as_os_str().is_empty() {
        PathBuf::new()
    } else {
        checked_relative(folder)?
    };
    let destination = folder.join(from.file_name().expect("checked relative path"));
    if cut {
        // rename validates the destination and rejects collisions and nested moves.
        return Ok(destination);
    }
    require_sql_file(&from)?;
    let stem = from.file_stem().unwrap_or_default().to_string_lossy();
    let mut candidate = destination;
    let mut number = 1;
    while resolve_for_creation(&root, &candidate)?.try_exists()? {
        let suffix = if number == 1 {
            String::new()
        } else {
            format!(" {number}")
        };
        candidate = folder.join(format!("{stem} copy{suffix}.sql"));
        number += 1;
    }
    Ok(candidate)
}

/// Renames a SQL file or a folder containing SQL files and folders only.
pub(crate) fn rename(root: &Path, from: &Path, to: &Path) -> Result<()> {
    let root = canonical_root(root)?;
    let from = checked_relative(from)?;
    let to = checked_relative(to)?;
    if from == to {
        return Ok(());
    }
    let source = resolve_existing(&root, &from)?;
    let metadata = fs::symlink_metadata(&source)
        .with_context(|| format!("cannot inspect {}", from.display()))?;
    if metadata.is_dir() {
        ensure_sql_tree(&source)?;
    } else {
        require_sql_file(&from)?;
        if !metadata.is_file() {
            bail!("{} is not a regular file", from.display());
        }
        require_sql_file(&to)?;
    }
    let destination = resolve_for_creation(&root, &to)?;
    if destination.exists() {
        bail!("{} already exists", to.display());
    }
    if destination.starts_with(&source) {
        bail!("a folder cannot be moved inside itself");
    }
    fs::rename(&source, &destination)
        .with_context(|| format!("cannot rename {} to {}", from.display(), to.display()))
}

/// Moves a SQL file or SQL-only folder into hidden, recoverable project trash.
pub(crate) fn trash(root: &Path, path: &Path) -> Result<()> {
    let root = canonical_root(root)?;
    let relative = checked_relative(path)?;
    let source = resolve_existing(&root, &relative)?;
    let metadata = fs::symlink_metadata(&source)
        .with_context(|| format!("cannot inspect {}", relative.display()))?;
    if metadata.is_dir() {
        ensure_sql_tree(&source)?;
    } else {
        require_sql_file(&relative)?;
        if !metadata.is_file() {
            bail!("{} is not a regular file", relative.display());
        }
    }

    let trash_root = root.join(TRASH_DIR);
    match fs::symlink_metadata(&trash_root) {
        Ok(metadata) if metadata.is_dir() && !is_link(&metadata) => {}
        Ok(_) => bail!("project trash path is not a regular directory"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&trash_root).context("cannot create project trash")?;
        }
        Err(error) => return Err(error).context("cannot inspect project trash"),
    }
    let destination = trash_root.join(Uuid::new_v4().to_string()).join(&relative);
    fs::create_dir_all(destination.parent().context("missing trash parent")?)?;
    fs::rename(&source, &destination)
        .with_context(|| format!("cannot move {} to project trash", relative.display()))
}

/// Finds SQL files and folders whose names or SQL contents contain `query`.
pub(crate) fn search(root: &Path, query: &str) -> Result<Vec<Entry>> {
    let entries = scan(root)?;
    let needle = query.to_lowercase();
    if needle.trim().is_empty() {
        return Ok(entries);
    }
    let mut matches = Vec::new();
    for entry in entries {
        if entry
            .path
            .to_string_lossy()
            .to_lowercase()
            .contains(&needle)
            || (!entry.directory && read(root, &entry.path)?.to_lowercase().contains(&needle))
        {
            matches.push(entry);
        }
    }
    Ok(matches)
}

fn scan_directory(root: &Path, directory: &Path, entries: &mut Vec<Entry>) -> Result<()> {
    let mut directories = Vec::new();
    let mut files = Vec::new();
    for item in
        fs::read_dir(directory).with_context(|| format!("cannot list {}", directory.display()))?
    {
        let item = item?;
        let name = item.file_name();
        if is_ignored_name(&name) {
            continue;
        }
        let file_type = item.file_type()?;
        if file_type.is_symlink()
            || (file_type.is_dir() && is_link(&fs::symlink_metadata(item.path())?))
        {
            continue;
        }
        let path = item.path();
        if file_type.is_dir() {
            directories.push(path);
        } else if file_type.is_file() && is_sql_path(&path) {
            files.push(path);
        }
    }
    directories.sort();
    files.sort();
    for path in directories {
        let relative = path
            .strip_prefix(root)
            .context("project entry escaped its root")?
            .to_path_buf();
        entries.push(Entry {
            path: relative,
            directory: true,
        });
        scan_directory(root, &path, entries)?;
    }
    for path in files {
        entries.push(Entry {
            path: path
                .strip_prefix(root)
                .context("project entry escaped its root")?
                .to_path_buf(),
            directory: false,
        });
    }
    Ok(())
}

fn canonical_root(root: &Path) -> Result<PathBuf> {
    let root = fs::canonicalize(root).context("cannot resolve SQL project directory")?;
    if !fs::metadata(&root)?.is_dir() {
        bail!("SQL project path is not a directory");
    }
    Ok(root)
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes directory junctions, which can cross the project boundary.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

fn checked_relative(path: &Path) -> Result<PathBuf> {
    let mut relative = PathBuf::new();
    let mut has_component = false;
    for component in path.components() {
        match component {
            Component::Normal(name) => {
                if is_ignored_name(name) {
                    bail!("project metadata paths cannot be changed");
                }
                #[cfg(windows)]
                if name.to_string_lossy().contains(':')
                    || name.to_string_lossy().ends_with([' ', '.'])
                {
                    bail!("invalid Windows file name");
                }
                relative.push(name);
                has_component = true;
            }
            _ => bail!("project paths must stay beneath the project directory"),
        }
    }
    if !has_component {
        bail!("project path is empty");
    }
    Ok(relative)
}

fn resolve_existing(root: &Path, relative: &Path) -> Result<PathBuf> {
    let absolute = root.join(relative);
    inspect_components(root, relative, false)?;
    Ok(absolute)
}

fn resolve_for_creation(root: &Path, relative: &Path) -> Result<PathBuf> {
    inspect_components(root, relative, true)?;
    Ok(root.join(relative))
}

fn inspect_components(root: &Path, relative: &Path, allow_missing_final: bool) -> Result<()> {
    let components = relative.components().collect::<Vec<_>>();
    let mut current = root.to_path_buf();
    for (index, component) in components.iter().enumerate() {
        let Component::Normal(name) = component else {
            bail!("project paths must stay beneath the project directory");
        };
        if is_ignored_name(name) {
            bail!("project metadata paths cannot be changed");
        }
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if is_link(&metadata) {
                    bail!("project paths cannot pass through symbolic links");
                }
                if index + 1 < components.len() && !metadata.is_dir() {
                    bail!("a project path component is not a directory");
                }
            }
            Err(error)
                if allow_missing_final
                    && index + 1 == components.len()
                    && error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("cannot inspect {}", current.display()));
            }
        }
    }
    Ok(())
}

fn ensure_sql_tree(directory: &Path) -> Result<()> {
    for item in
        fs::read_dir(directory).with_context(|| format!("cannot list {}", directory.display()))?
    {
        let item = item?;
        if is_ignored_name(&item.file_name()) {
            bail!("folder contains project metadata");
        }
        let metadata = fs::symlink_metadata(item.path())?;
        if is_link(&metadata) {
            bail!("folder contains a symbolic link");
        }
        if metadata.is_dir() {
            ensure_sql_tree(&item.path())?;
        } else if !metadata.is_file() || !is_sql_path(&item.path()) {
            bail!("folder contains files other than SQL files");
        }
    }
    Ok(())
}

fn require_sql_file(path: &Path) -> Result<()> {
    if !is_sql_path(path) {
        bail!("only .sql files can be opened or changed");
    }
    Ok(())
}

fn is_sql_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("sql"))
}

fn is_ignored_name(name: &std::ffi::OsStr) -> bool {
    IGNORED_DIRS
        .iter()
        .any(|ignored| name.eq_ignore_ascii_case(ignored))
}

fn create_temporary_file(destination: &Path) -> Result<(PathBuf, fs::File)> {
    let path = destination.with_file_name(format!(".kestrel-save-{}", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(&path)
        .context("cannot create temporary SQL file")?;
    Ok((path, file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn scan_is_depth_first_and_skips_generated_and_non_sql_files() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("queries/nested")).unwrap();
        fs::create_dir_all(root.path().join("target/generated")).unwrap();
        fs::write(root.path().join("queries/nested/two.SQL"), "select 2").unwrap();
        fs::write(root.path().join("queries/one.sql"), "select 1").unwrap();
        fs::write(root.path().join("README.md"), "ignored").unwrap();
        fs::write(root.path().join("target/generated/no.sql"), "ignored").unwrap();

        let entries = scan(root.path()).unwrap();
        let paths = entries
            .into_iter()
            .map(|entry| (entry.path, entry.directory))
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            vec![
                (PathBuf::from("queries"), true),
                (PathBuf::from("queries/nested"), true),
                (PathBuf::from("queries/nested/two.SQL"), false),
                (PathBuf::from("queries/one.sql"), false),
            ]
        );
    }

    #[test]
    fn save_preserves_bom_and_rejects_conflicting_changes() {
        let root = tempdir().unwrap();
        fs::write(root.path().join("query.sql"), "\u{feff}select 1").unwrap();
        let original = read(root.path(), Path::new("query.sql")).unwrap();
        save(
            root.path(),
            Path::new("query.sql"),
            "select 2",
            Some(&original),
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join("query.sql")).unwrap(),
            "\u{feff}select 2"
        );
        assert!(
            save(
                root.path(),
                Path::new("query.sql"),
                "select 3",
                Some("stale text")
            )
            .is_err()
        );
        assert!(save(root.path(), Path::new("new.sql"), "select 4", None).is_ok());
        assert!(save(root.path(), Path::new("new.sql"), "select 5", None).is_err());
    }

    #[test]
    fn paste_keeps_existing_files_and_rejects_paths_outside_the_project() {
        let root = tempdir().unwrap();
        for name in ["query.sql", "query copy.sql"] {
            fs::write(root.path().join(name), "select 1").unwrap();
        }
        let from = Path::new("query.sql");
        let paste =
            |folder: &str, cut| transfer_destination(root.path(), from, Path::new(folder), cut);
        assert_eq!(paste("", false).unwrap(), Path::new("query copy 2.sql"));
        assert!(paste("../outside", false).is_err());
        assert!(paste("../outside", true).is_err());
        fs::create_dir(root.path().join("sales")).unwrap();
        assert_eq!(paste("sales", false).unwrap(), Path::new("sales/query.sql"));
        fs::write(root.path().join(from), "\u{feff}select 2").unwrap();
        duplicate(root.path(), from, &paste("sales", false).unwrap()).unwrap();
        assert_eq!(
            fs::read(root.path().join("sales/query.sql")).unwrap(),
            fs::read(root.path().join(from)).unwrap()
        );
        assert!(rename(root.path(), from, &paste("sales", true).unwrap()).is_err());
        assert_eq!(
            read(root.path(), Path::new("sales/query.sql")).unwrap(),
            "select 2"
        );
    }

    #[test]
    fn rename_and_trash_keep_sql_recoverable_and_refuse_mixed_folders() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("queries/nested")).unwrap();
        fs::write(root.path().join("queries/nested/query.sql"), "select 1").unwrap();
        rename(root.path(), Path::new("queries"), Path::new("archive")).unwrap();
        assert!(root.path().join("archive/nested/query.sql").is_file());
        trash(root.path(), Path::new("archive/nested/query.sql")).unwrap();
        assert!(!root.path().join("archive/nested/query.sql").exists());
        assert_eq!(scan(root.path()).unwrap().len(), 2);

        fs::create_dir_all(root.path().join("mixed")).unwrap();
        fs::write(root.path().join("mixed/query.sql"), "select 2").unwrap();
        fs::write(root.path().join("mixed/notes.txt"), "keep").unwrap();
        assert!(trash(root.path(), Path::new("mixed")).is_err());
        assert!(root.path().join("mixed/notes.txt").exists());
    }

    #[test]
    fn rejects_paths_outside_project_and_metadata() {
        let root = tempdir().unwrap();
        for path in [
            "../other.sql",
            ".git/file.sql",
            "notes.txt",
            "dir/../other.sql",
        ] {
            assert!(save(root.path(), Path::new(path), "sql", None).is_err());
        }
        assert!(create_folder(root.path(), &root.path().join("other")).is_err());
        assert!(create_folder(root.path(), Path::new(".idea")).is_err());
    }

    #[test]
    fn search_matches_names_and_sql_contents() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("reports")).unwrap();
        fs::write(
            root.path().join("reports/monthly.sql"),
            "select Revenue from sales",
        )
        .unwrap();
        let matches = search(root.path(), "revenue").unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].path, PathBuf::from("reports/monthly.sql"));
    }
}
