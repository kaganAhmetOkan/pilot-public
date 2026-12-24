use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::permissions::{
    FsOperation, PermissionDecision, PermissionError, PermissionManager, is_within_root,
    resolve_existing_path,
};

use super::error::FilesystemError;
use super::types::{
    DEFAULT_SEARCH_LIMIT, DeletePathResult, DirEntryInfo, DirectoryListing, EntryKind,
    FileSearchResult, MAX_SEARCH_DEPTH, MAX_SEARCH_LIMIT, MAX_TEXT_FILE_BYTES, OpenPathResult,
    RenamePathResult, SearchMatch, TextFileContents, TextFileWriteAction, TextFileWriteResult,
};

/// List directory contents after path validation and read authorization.
pub fn list_directory(
    permissions: &PermissionManager,
    path: impl AsRef<Path>,
) -> Result<DirectoryListing, FilesystemError> {
    let resolved = resolve_authorized_existing(permissions, path.as_ref(), FsOperation::Read)?;
    let metadata = fs::metadata(&resolved).map_err(|source| map_io(&resolved, source))?;
    if !metadata.is_dir() {
        return Err(FilesystemError::NotADirectory(resolved));
    }

    let mut entries = Vec::new();
    let read_dir = fs::read_dir(&resolved).map_err(|source| map_io(&resolved, source))?;
    for entry in read_dir {
        let entry = entry.map_err(|source| map_io(&resolved, source))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = classify_entry(&entry);
        entries.push(DirEntryInfo { name, kind });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(DirectoryListing {
        path: resolved.to_string_lossy().into_owned(),
        entries,
    })
}

/// Read a UTF-8 text file after path validation and read authorization.
pub fn read_text_file(
    permissions: &PermissionManager,
    path: impl AsRef<Path>,
) -> Result<TextFileContents, FilesystemError> {
    let resolved = resolve_authorized_existing(permissions, path.as_ref(), FsOperation::Read)?;
    let metadata = fs::metadata(&resolved).map_err(|source| map_io(&resolved, source))?;
    if !metadata.is_file() {
        return Err(FilesystemError::NotAFile(resolved));
    }

    let size = metadata.len();
    if size > MAX_TEXT_FILE_BYTES {
        return Err(FilesystemError::TooLarge {
            path: resolved,
            size,
            limit: MAX_TEXT_FILE_BYTES,
        });
    }

    let bytes = fs::read(&resolved).map_err(|source| map_io(&resolved, source))?;
    let content =
        String::from_utf8(bytes).map_err(|_| FilesystemError::NotUtf8(resolved.clone()))?;

    Ok(TextFileContents {
        path: resolved.to_string_lossy().into_owned(),
        byte_size: size,
        content,
    })
}

/// Search file and directory names under an authorized root (case-insensitive substring).
///
/// Does not search file contents. Stops at [`MAX_SEARCH_LIMIT`] matches and
/// [`MAX_SEARCH_DEPTH`] directory depth. Symlinks that resolve outside the root
/// are not followed.
pub fn search_files(
    permissions: &PermissionManager,
    root: impl AsRef<Path>,
    query: &str,
    limit: Option<usize>,
) -> Result<FileSearchResult, FilesystemError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(FilesystemError::EmptyQuery);
    }

    let limit = limit
        .unwrap_or(DEFAULT_SEARCH_LIMIT)
        .clamp(1, MAX_SEARCH_LIMIT);

    let resolved = resolve_authorized_existing(permissions, root.as_ref(), FsOperation::Read)?;
    let metadata = fs::metadata(&resolved).map_err(|source| map_io(&resolved, source))?;
    if !metadata.is_dir() {
        return Err(FilesystemError::NotADirectory(resolved));
    }

    let query_lower = query.to_lowercase();
    let mut matches = Vec::new();
    let mut truncated = false;
    walk_search(
        &resolved,
        &resolved,
        &query_lower,
        0,
        limit,
        &mut matches,
        &mut truncated,
    )?;

    Ok(FileSearchResult {
        root: resolved.to_string_lossy().into_owned(),
        query: query.to_string(),
        count: matches.len() as u64,
        matches,
        truncated,
    })
}

fn walk_search(
    dir: &Path,
    root: &Path,
    query_lower: &str,
    depth: u32,
    limit: usize,
    matches: &mut Vec<SearchMatch>,
    truncated: &mut bool,
) -> Result<(), FilesystemError> {
    if matches.len() >= limit {
        *truncated = true;
        return Ok(());
    }

    let read_dir = fs::read_dir(dir).map_err(|source| map_io(dir, source))?;
    let mut entries: Vec<fs::DirEntry> = Vec::new();
    for entry in read_dir {
        entries.push(entry.map_err(|source| map_io(dir, source))?);
    }
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        if matches.len() >= limit {
            *truncated = true;
            break;
        }

        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = classify_entry(&entry);
        let entry_path = entry.path();

        if name.to_lowercase().contains(query_lower) {
            matches.push(SearchMatch {
                path: entry_path.to_string_lossy().into_owned(),
                name: name.clone(),
                kind,
            });
            if matches.len() >= limit {
                // Check whether more matching siblings/descendants might exist.
                *truncated = true;
                break;
            }
        }

        if depth >= MAX_SEARCH_DEPTH {
            continue;
        }

        let should_descend = match kind {
            EntryKind::Directory => true,
            EntryKind::Symlink => true,
            EntryKind::File | EntryKind::Other => false,
        };
        if !should_descend {
            continue;
        }

        let Ok(canonical) = resolve_existing_path(&entry_path) else {
            continue;
        };
        if !is_within_root(&canonical, root) {
            continue;
        }
        let Ok(meta) = fs::metadata(&canonical) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }

        walk_search(
            &canonical,
            root,
            query_lower,
            depth + 1,
            limit,
            matches,
            truncated,
        )?;
        if *truncated && matches.len() >= limit {
            break;
        }
    }

    Ok(())
}

/// Create a new UTF-8 text file. Fails if the path already exists.
pub fn create_text_file(
    permissions: &PermissionManager,
    path: impl AsRef<Path>,
    content: &str,
) -> Result<TextFileWriteResult, FilesystemError> {
    let path = path.as_ref();
    reject_empty_path(path)?;
    reject_oversized_content(path, content)?;

    let target = resolve_create_target(path)?;
    ensure_allowed(permissions, &target, FsOperation::Write)?;

    if target.exists() {
        return Err(FilesystemError::AlreadyExists(target));
    }

    // Recheck immediately before the state-changing write.
    ensure_allowed(permissions, &target, FsOperation::Write)?;

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|source| {
            if source.kind() == std::io::ErrorKind::AlreadyExists {
                FilesystemError::AlreadyExists(target.clone())
            } else {
                map_io(&target, source)
            }
        })?;
    file.write_all(content.as_bytes())
        .map_err(|source| map_io(&target, source))?;
    file.flush().map_err(|source| map_io(&target, source))?;

    Ok(TextFileWriteResult {
        path: target.to_string_lossy().into_owned(),
        byte_size: content.len() as u64,
        action: TextFileWriteAction::Created,
    })
}

/// Overwrite an existing UTF-8 text file. Fails if the path is missing.
pub fn write_text_file(
    permissions: &PermissionManager,
    path: impl AsRef<Path>,
    content: &str,
) -> Result<TextFileWriteResult, FilesystemError> {
    let path = path.as_ref();
    reject_empty_path(path)?;
    reject_oversized_content(path, content)?;

    let resolved = resolve_existing_path(path).map_err(map_permission_resolve)?;
    ensure_allowed(permissions, &resolved, FsOperation::Write)?;

    let metadata = fs::metadata(&resolved).map_err(|source| map_io(&resolved, source))?;
    if !metadata.is_file() {
        return Err(FilesystemError::NotAFile(resolved));
    }

    // Recheck immediately before the state-changing write.
    ensure_allowed(permissions, &resolved, FsOperation::Write)?;

    fs::write(&resolved, content.as_bytes()).map_err(|source| map_io(&resolved, source))?;

    Ok(TextFileWriteResult {
        path: resolved.to_string_lossy().into_owned(),
        byte_size: content.len() as u64,
        action: TextFileWriteAction::Updated,
    })
}

/// Rename a file within authorized Write scope. Fails if the destination exists.
///
/// Directory moves are not supported in this phase.
pub fn rename_path(
    permissions: &PermissionManager,
    from: impl AsRef<Path>,
    to: impl AsRef<Path>,
) -> Result<RenamePathResult, FilesystemError> {
    let from = from.as_ref();
    let to = to.as_ref();
    reject_empty_path(from)?;
    reject_empty_path(to)?;

    let resolved_from = resolve_existing_path(from).map_err(map_permission_resolve)?;
    ensure_allowed(permissions, &resolved_from, FsOperation::Write)?;

    let metadata =
        fs::metadata(&resolved_from).map_err(|source| map_io(&resolved_from, source))?;
    if !metadata.is_file() {
        return Err(FilesystemError::NotAFile(resolved_from));
    }

    let resolved_to = resolve_create_target(to)?;
    ensure_allowed(permissions, &resolved_to, FsOperation::Write)?;

    if resolved_to.exists() {
        return Err(FilesystemError::AlreadyExists(resolved_to));
    }

    // Recheck immediately before the state-changing rename.
    ensure_allowed(permissions, &resolved_from, FsOperation::Write)?;
    ensure_allowed(permissions, &resolved_to, FsOperation::Write)?;

    fs::rename(&resolved_from, &resolved_to)
        .map_err(|source| map_io(&resolved_from, source))?;

    Ok(RenamePathResult {
        from: resolved_from.to_string_lossy().into_owned(),
        to: resolved_to.to_string_lossy().into_owned(),
    })
}

/// Delete a file within authorized Delete scope. Directories are not deleted.
pub fn delete_path(
    permissions: &PermissionManager,
    path: impl AsRef<Path>,
) -> Result<DeletePathResult, FilesystemError> {
    let path = path.as_ref();
    reject_empty_path(path)?;

    let resolved = resolve_existing_path(path).map_err(map_permission_resolve)?;
    ensure_allowed(permissions, &resolved, FsOperation::Delete)?;

    let metadata = fs::metadata(&resolved).map_err(|source| map_io(&resolved, source))?;
    if !metadata.is_file() {
        return Err(FilesystemError::NotAFile(resolved));
    }

    // Recheck immediately before the state-changing delete.
    ensure_allowed(permissions, &resolved, FsOperation::Delete)?;

    fs::remove_file(&resolved).map_err(|source| map_io(&resolved, source))?;

    Ok(DeletePathResult {
        path: resolved.to_string_lossy().into_owned(),
        deleted: true,
    })
}

/// Open a file or directory with the OS default handler after Read authorization.
pub fn open_path(
    permissions: &PermissionManager,
    path: impl AsRef<Path>,
) -> Result<OpenPathResult, FilesystemError> {
    open_path_with(permissions, path, system_open_path)
}

/// Like [`open_path`], but uses `opener` instead of the OS default handler (tests).
pub fn open_path_with<F>(
    permissions: &PermissionManager,
    path: impl AsRef<Path>,
    opener: F,
) -> Result<OpenPathResult, FilesystemError>
where
    F: FnOnce(&Path) -> Result<(), FilesystemError>,
{
    let resolved = resolve_authorized_existing(permissions, path.as_ref(), FsOperation::Read)?;

    // Recheck immediately before opening (handler launch is consequential).
    ensure_allowed(permissions, &resolved, FsOperation::Read)?;

    opener(&resolved)?;

    Ok(OpenPathResult {
        path: resolved.to_string_lossy().into_owned(),
        opened: true,
    })
}

fn system_open_path(path: &Path) -> Result<(), FilesystemError> {
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(|error| {
        FilesystemError::OpenFailed {
            path: path.to_path_buf(),
            message: error.to_string(),
        }
    })
}

fn resolve_authorized_existing(
    permissions: &PermissionManager,
    path: &Path,
    operation: FsOperation,
) -> Result<PathBuf, FilesystemError> {
    reject_empty_path(path)?;
    let resolved = resolve_existing_path(path).map_err(map_permission_resolve)?;
    ensure_allowed(permissions, &resolved, operation)?;
    Ok(resolved)
}

/// Resolve a create target by canonicalizing the parent directory.
fn resolve_create_target(path: &Path) -> Result<PathBuf, FilesystemError> {
    let Some(file_name) = path.file_name() else {
        return Err(FilesystemError::MissingParent(path.to_path_buf()));
    };
    let Some(parent) = path.parent() else {
        return Err(FilesystemError::MissingParent(path.to_path_buf()));
    };
    if parent.as_os_str().is_empty() {
        return Err(FilesystemError::MissingParent(path.to_path_buf()));
    }

    let resolved_parent = resolve_existing_path(parent).map_err(|error| match error {
        PermissionError::NotFound(missing) => FilesystemError::MissingParent(missing),
        other => map_permission_resolve(other),
    })?;
    let metadata =
        fs::metadata(&resolved_parent).map_err(|source| map_io(&resolved_parent, source))?;
    if !metadata.is_dir() {
        return Err(FilesystemError::NotADirectory(resolved_parent));
    }

    Ok(resolved_parent.join(file_name))
}

fn ensure_allowed(
    permissions: &PermissionManager,
    resolved: &Path,
    operation: FsOperation,
) -> Result<(), FilesystemError> {
    let decision = permissions
        .evaluate(resolved, operation)
        .map_err(map_permission_resolve)?;

    match decision {
        PermissionDecision::Allow => Ok(()),
        PermissionDecision::Deny | PermissionDecision::Ask => {
            Err(FilesystemError::PermissionDenied {
                path: resolved.to_path_buf(),
                decision,
            })
        }
    }
}

fn reject_empty_path(path: &Path) -> Result<(), FilesystemError> {
    if path.as_os_str().is_empty() {
        Err(FilesystemError::EmptyPath)
    } else {
        Ok(())
    }
}

fn reject_oversized_content(path: &Path, content: &str) -> Result<(), FilesystemError> {
    let size = content.len() as u64;
    if size > MAX_TEXT_FILE_BYTES {
        Err(FilesystemError::TooLarge {
            path: path.to_path_buf(),
            size,
            limit: MAX_TEXT_FILE_BYTES,
        })
    } else {
        Ok(())
    }
}

fn classify_entry(entry: &fs::DirEntry) -> EntryKind {
    let Ok(file_type) = entry.file_type() else {
        return EntryKind::Other;
    };
    if file_type.is_symlink() {
        EntryKind::Symlink
    } else if file_type.is_dir() {
        EntryKind::Directory
    } else if file_type.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

fn map_io(path: &Path, source: std::io::Error) -> FilesystemError {
    if source.kind() == std::io::ErrorKind::NotFound {
        FilesystemError::NotFound(path.to_path_buf())
    } else {
        FilesystemError::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

fn map_permission_resolve(error: PermissionError) -> FilesystemError {
    match error {
        PermissionError::EmptyPath => FilesystemError::EmptyPath,
        PermissionError::NotFound(path) => FilesystemError::NotFound(path),
        PermissionError::NotADirectory(path) => FilesystemError::NotADirectory(path),
        PermissionError::Resolve { path, source } => FilesystemError::Io { path, source },
        PermissionError::UnknownGrant(_) => FilesystemError::Io {
            path: PathBuf::new(),
            source: std::io::Error::other(error.user_message()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pilot-fs-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn granted(root: &Path) -> PermissionManager {
        let mut manager = PermissionManager::new();
        manager
            .grant_directory(root, crate::permissions::FsOperation::Read)
            .expect("grant");
        manager
    }

    fn write_granted(root: &Path) -> PermissionManager {
        let mut manager = PermissionManager::new();
        manager
            .grant_directory(root, crate::permissions::FsOperation::Write)
            .expect("grant write");
        manager
    }

    fn read_and_write_granted(root: &Path) -> PermissionManager {
        let mut manager = PermissionManager::new();
        manager
            .grant_directory(root, crate::permissions::FsOperation::Read)
            .expect("grant read");
        manager
            .grant_directory(root, crate::permissions::FsOperation::Write)
            .expect("grant write");
        manager
    }

    #[test]
    fn list_and_read_succeed_inside_grant() {
        let root = temp_dir("ok");
        let notes = root.join("notes.txt");
        fs::write(&notes, "hello pilot").expect("write");
        fs::create_dir_all(root.join("docs")).expect("docs");

        let permissions = granted(&root);
        let listing = list_directory(&permissions, &root).expect("list");
        assert_eq!(listing.entries.len(), 2);
        assert!(listing.entries.iter().any(|e| e.name == "notes.txt"));
        assert!(
            listing
                .entries
                .iter()
                .any(|e| { e.name == "docs" && e.kind == EntryKind::Directory })
        );

        let file = read_text_file(&permissions, &notes).expect("read");
        assert_eq!(file.content, "hello pilot");
        assert_eq!(file.byte_size, 11);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deny_without_grant() {
        let root = temp_dir("nogrant");
        fs::write(root.join("a.txt"), "x").expect("write");
        let permissions = PermissionManager::new();

        let err = list_directory(&permissions, &root).expect_err("must deny");
        assert_eq!(err.code(), "permission_required");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn search_finds_nested_names_case_insensitive() {
        let root = temp_dir("search-ok");
        fs::create_dir_all(root.join("docs")).expect("docs");
        fs::write(root.join("docs").join("Meeting-Notes.txt"), "x").expect("write");
        fs::write(root.join("other.txt"), "y").expect("write");

        let permissions = granted(&root);
        let result = search_files(&permissions, &root, "notes", None).expect("search");
        assert_eq!(result.count, 1);
        assert!(!result.truncated);
        assert_eq!(result.matches[0].name, "Meeting-Notes.txt");
        assert_eq!(result.matches[0].kind, EntryKind::File);
        assert!(result.matches[0].path.contains("Meeting-Notes.txt"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn search_requires_read_grant() {
        let root = temp_dir("search-nogrant");
        fs::write(root.join("a.txt"), "x").expect("write");
        let permissions = PermissionManager::new();

        let err = search_files(&permissions, &root, "a", None).expect_err("must deny");
        assert_eq!(err.code(), "permission_required");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn search_rejects_empty_query() {
        let root = temp_dir("search-empty-q");
        let permissions = granted(&root);
        let err = search_files(&permissions, &root, "  ", None).expect_err("empty");
        assert_eq!(err.code(), "invalid_arguments");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn search_truncates_at_limit() {
        let root = temp_dir("search-limit");
        for i in 0..5 {
            fs::write(root.join(format!("note-{i}.txt")), "x").expect("write");
        }
        let permissions = granted(&root);
        let result = search_files(&permissions, &root, "note", Some(2)).expect("search");
        assert_eq!(result.count, 2);
        assert!(result.truncated);
        assert_eq!(result.matches.len(), 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn search_write_grant_does_not_allow() {
        let root = temp_dir("search-write-only");
        fs::write(root.join("a.txt"), "x").expect("write");
        let permissions = write_granted(&root);
        let err = search_files(&permissions, &root, "a", None).expect_err("must deny");
        assert_eq!(err.code(), "permission_required");
        let _ = fs::remove_dir_all(&root);
    }

    fn delete_granted(root: &Path) -> PermissionManager {
        let mut manager = PermissionManager::new();
        manager
            .grant_directory(root, crate::permissions::FsOperation::Delete)
            .expect("grant delete");
        manager
    }

    #[test]
    fn rename_moves_file_with_write_on_both() {
        let root = temp_dir("rename-ok");
        let from = root.join("old.txt");
        let to = root.join("new.txt");
        fs::write(&from, "payload").expect("seed");
        let permissions = write_granted(&root);

        let result = rename_path(&permissions, &from, &to).expect("rename");
        assert!(!from.exists());
        assert_eq!(fs::read_to_string(&to).expect("read"), "payload");
        assert!(result.to.ends_with("new.txt") || result.to.contains("new.txt"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_fails_when_destination_exists() {
        let root = temp_dir("rename-exists");
        let from = root.join("a.txt");
        let to = root.join("b.txt");
        fs::write(&from, "a").expect("seed a");
        fs::write(&to, "b").expect("seed b");
        let permissions = write_granted(&root);

        let err = rename_path(&permissions, &from, &to).expect_err("exists");
        assert_eq!(err.code(), "already_exists");
        assert_eq!(fs::read_to_string(&from).expect("read"), "a");
        assert_eq!(fs::read_to_string(&to).expect("read"), "b");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_rejects_directory() {
        let root = temp_dir("rename-dir");
        let from = root.join("folder");
        fs::create_dir_all(&from).expect("dir");
        let permissions = write_granted(&root);
        let err = rename_path(&permissions, &from, root.join("folder2")).expect_err("dir");
        assert_eq!(err.code(), "not_a_file");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_requires_write_on_source() {
        let root = temp_dir("rename-no-write");
        let from = root.join("a.txt");
        fs::write(&from, "x").expect("seed");
        let permissions = granted(&root);
        let err = rename_path(&permissions, &from, root.join("b.txt")).expect_err("deny");
        assert_eq!(err.code(), "permission_required");
        assert!(from.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn delete_removes_file_with_delete_grant() {
        let root = temp_dir("delete-ok");
        let target = root.join("gone.txt");
        fs::write(&target, "x").expect("seed");
        let permissions = delete_granted(&root);

        let result = delete_path(&permissions, &target).expect("delete");
        assert!(result.deleted);
        assert!(!target.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn delete_write_grant_does_not_allow() {
        let root = temp_dir("delete-write-only");
        let target = root.join("keep.txt");
        fs::write(&target, "x").expect("seed");
        let permissions = write_granted(&root);
        let err = delete_path(&permissions, &target).expect_err("deny");
        assert_eq!(err.code(), "permission_required");
        assert!(target.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn delete_rejects_directory() {
        let root = temp_dir("delete-dir");
        let target = root.join("folder");
        fs::create_dir_all(&target).expect("dir");
        let permissions = delete_granted(&root);
        let err = delete_path(&permissions, &target).expect_err("dir");
        assert_eq!(err.code(), "not_a_file");
        assert!(target.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn open_path_requires_read_and_invokes_opener() {
        let root = temp_dir("open-ok");
        let target = root.join("notes.txt");
        fs::write(&target, "hello").expect("seed");
        let permissions = granted(&root);

        let mut opened: Option<PathBuf> = None;
        let result = open_path_with(&permissions, &target, |path| {
            opened = Some(path.to_path_buf());
            Ok(())
        })
        .expect("open");

        assert!(result.opened);
        assert_eq!(
            opened.expect("called").to_string_lossy(),
            result.path.as_str()
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn open_path_denied_without_read() {
        let root = temp_dir("open-nogrant");
        let target = root.join("notes.txt");
        fs::write(&target, "hello").expect("seed");
        let permissions = PermissionManager::new();

        let err = open_path_with(&permissions, &target, |_| {
            panic!("opener must not run");
        })
        .expect_err("deny");
        assert_eq!(err.code(), "permission_required");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn open_path_write_grant_does_not_allow() {
        let root = temp_dir("open-write-only");
        let target = root.join("notes.txt");
        fs::write(&target, "hello").expect("seed");
        let permissions = write_granted(&root);

        let err = open_path_with(&permissions, &target, |_| {
            panic!("opener must not run");
        })
        .expect_err("deny");
        assert_eq!(err.code(), "permission_required");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deny_explicit_rule() {
        let root = temp_dir("explicit-deny");
        let secret = root.join("secret");
        fs::create_dir_all(&secret).expect("secret");
        fs::write(secret.join("x.txt"), "nope").expect("write");

        let mut permissions = PermissionManager::new();
        permissions
            .grant_directory(&root, crate::permissions::FsOperation::Read)
            .expect("grant");
        permissions
            .deny_directory(&secret, crate::permissions::FsOperation::Read)
            .expect("deny");

        let err = read_text_file(&permissions, secret.join("x.txt")).expect_err("denied");
        assert_eq!(err.code(), "permission_denied");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reject_traversal_outside_grant() {
        let root = temp_dir("traversal");
        let outside = temp_dir("traversal-outside");
        fs::write(outside.join("secret.txt"), "leak").expect("write");

        let permissions = granted(&root);
        let escape = root
            .join("..")
            .join(
                outside
                    .file_name()
                    .expect("name")
                    .to_string_lossy()
                    .as_ref(),
            )
            .join("secret.txt");

        // Resolve via the parent of root so `..` is meaningful.
        let crafted = root
            .parent()
            .expect("parent")
            .join(root.file_name().expect("root name"))
            .join("..")
            .join(outside.file_name().expect("outside name"))
            .join("secret.txt");

        let err = read_text_file(&permissions, &crafted).expect_err("escape");
        assert!(
            matches!(err, FilesystemError::PermissionDenied { .. }),
            "unexpected error: {err:?}"
        );

        let _ = escape;
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn reject_absolute_path_outside_grant() {
        let root = temp_dir("abs-root");
        let outside = temp_dir("abs-outside");
        let secret = outside.join("secret.txt");
        fs::write(&secret, "no").expect("write");

        let permissions = granted(&root);
        let err = read_text_file(&permissions, &secret).expect_err("outside");
        assert_eq!(err.code(), "permission_required");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn reject_symlink_escape_when_supported() {
        let root = temp_dir("symlink-root");
        let outside = temp_dir("symlink-outside");
        let secret = outside.join("secret.txt");
        fs::write(&secret, "symlink-leak").expect("write");

        let link = root.join("escape.txt");
        let created = create_symlink_file(&secret, &link);
        if !created {
            let _ = fs::remove_dir_all(&root);
            let _ = fs::remove_dir_all(&outside);
            return;
        }

        let permissions = granted(&root);
        let err = read_text_file(&permissions, &link).expect_err("symlink escape");
        assert!(
            matches!(err, FilesystemError::PermissionDenied { .. }),
            "unexpected error: {err:?}"
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn reject_missing_path() {
        let root = temp_dir("missing");
        let permissions = granted(&root);
        let err = read_text_file(&permissions, root.join("nope.txt")).expect_err("missing");
        assert_eq!(err.code(), "not_found");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reject_empty_path() {
        let permissions = PermissionManager::new();
        let err = list_directory(&permissions, "").expect_err("empty");
        assert_eq!(err.code(), "empty_path");
    }

    #[test]
    fn reject_directory_as_file() {
        let root = temp_dir("dir-as-file");
        let permissions = granted(&root);
        let err = read_text_file(&permissions, &root).expect_err("not a file");
        assert_eq!(err.code(), "not_a_file");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reject_file_as_directory() {
        let root = temp_dir("file-as-dir");
        let file = root.join("a.txt");
        fs::write(&file, "x").expect("write");
        let permissions = granted(&root);
        let err = list_directory(&permissions, &file).expect_err("not a dir");
        assert_eq!(err.code(), "not_a_directory");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reject_non_utf8() {
        let root = temp_dir("binary");
        let file = root.join("bin.dat");
        fs::write(&file, [0xff, 0xfe, 0xfd]).expect("write");
        let permissions = granted(&root);
        let err = read_text_file(&permissions, &file).expect_err("utf8");
        assert_eq!(err.code(), "not_utf8");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reject_too_large() {
        let root = temp_dir("large");
        let file = root.join("big.txt");
        let oversized = vec![b'a'; (MAX_TEXT_FILE_BYTES as usize) + 1];
        fs::write(&file, &oversized).expect("write");
        let permissions = granted(&root);
        let err = read_text_file(&permissions, &file).expect_err("too large");
        assert_eq!(err.code(), "too_large");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_text_file_succeeds_inside_write_grant() {
        let root = temp_dir("create-ok");
        let target = root.join("notes.txt");
        let permissions = write_granted(&root);

        let result = create_text_file(&permissions, &target, "hello create").expect("create");
        assert_eq!(result.action, TextFileWriteAction::Created);
        assert_eq!(result.byte_size, 12);
        assert_eq!(fs::read_to_string(&target).expect("read"), "hello create");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn write_text_file_overwrites_inside_write_grant() {
        let root = temp_dir("write-ok");
        let target = root.join("notes.txt");
        fs::write(&target, "old").expect("seed");
        let permissions = write_granted(&root);

        let result = write_text_file(&permissions, &target, "new content").expect("write");
        assert_eq!(result.action, TextFileWriteAction::Updated);
        assert_eq!(result.byte_size, 11);
        assert_eq!(fs::read_to_string(&target).expect("read"), "new content");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_fails_with_read_only_grant() {
        let root = temp_dir("create-readonly");
        let target = root.join("notes.txt");
        let permissions = granted(&root);

        let err = create_text_file(&permissions, &target, "x").expect_err("must deny");
        assert_eq!(err.code(), "permission_required");
        assert!(!target.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn write_fails_with_read_only_grant() {
        let root = temp_dir("write-readonly");
        let target = root.join("notes.txt");
        fs::write(&target, "keep").expect("seed");
        let permissions = granted(&root);

        let err = write_text_file(&permissions, &target, "changed").expect_err("must deny");
        assert_eq!(err.code(), "permission_required");
        assert_eq!(fs::read_to_string(&target).expect("read"), "keep");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_rejects_already_exists() {
        let root = temp_dir("create-exists");
        let target = root.join("notes.txt");
        fs::write(&target, "existing").expect("seed");
        let permissions = write_granted(&root);

        let err = create_text_file(&permissions, &target, "new").expect_err("exists");
        assert_eq!(err.code(), "already_exists");
        assert_eq!(fs::read_to_string(&target).expect("read"), "existing");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn write_rejects_missing_file() {
        let root = temp_dir("write-missing");
        let permissions = write_granted(&root);
        let err = write_text_file(&permissions, root.join("nope.txt"), "x").expect_err("missing");
        assert_eq!(err.code(), "not_found");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_rejects_missing_parent() {
        let root = temp_dir("create-missing-parent");
        let permissions = write_granted(&root);
        let err = create_text_file(&permissions, root.join("missing").join("notes.txt"), "x")
            .expect_err("missing parent");
        assert_eq!(err.code(), "missing_parent");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_and_write_reject_too_large_content() {
        let root = temp_dir("write-large");
        let target = root.join("big.txt");
        let permissions = write_granted(&root);
        let oversized = "a".repeat((MAX_TEXT_FILE_BYTES as usize) + 1);

        let create_err =
            create_text_file(&permissions, &target, &oversized).expect_err("create too large");
        assert_eq!(create_err.code(), "too_large");

        fs::write(&target, "ok").expect("seed");
        let write_err =
            write_text_file(&permissions, &target, &oversized).expect_err("write too large");
        assert_eq!(write_err.code(), "too_large");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_rejects_absolute_path_outside_write_grant() {
        let root = temp_dir("create-bound-root");
        let outside = temp_dir("create-bound-out");
        let permissions = write_granted(&root);

        let err = create_text_file(&permissions, outside.join("leak.txt"), "secret")
            .expect_err("outside");
        assert_eq!(err.code(), "permission_required");
        assert!(!outside.join("leak.txt").exists());

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn write_rejects_absolute_path_outside_write_grant() {
        let root = temp_dir("write-bound-root");
        let outside = temp_dir("write-bound-out");
        let secret = outside.join("leak.txt");
        fs::write(&secret, "keep").expect("seed");
        let permissions = write_granted(&root);

        let err = write_text_file(&permissions, &secret, "changed").expect_err("outside");
        assert_eq!(err.code(), "permission_required");
        assert_eq!(fs::read_to_string(&secret).expect("read"), "keep");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn write_rejects_symlink_escape_when_supported() {
        let root = temp_dir("write-symlink-root");
        let outside = temp_dir("write-symlink-out");
        let secret = outside.join("secret.txt");
        fs::write(&secret, "keep").expect("seed");

        let link = root.join("escape.txt");
        let created = create_symlink_file(&secret, &link);
        if !created {
            let _ = fs::remove_dir_all(&root);
            let _ = fs::remove_dir_all(&outside);
            return;
        }

        let permissions = write_granted(&root);
        let err = write_text_file(&permissions, &link, "changed").expect_err("symlink escape");
        assert!(
            matches!(err, FilesystemError::PermissionDenied { .. }),
            "unexpected error: {err:?}"
        );
        assert_eq!(fs::read_to_string(&secret).expect("read"), "keep");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn create_allows_empty_content() {
        let root = temp_dir("create-empty");
        let target = root.join("empty.txt");
        let permissions = read_and_write_granted(&root);

        let result = create_text_file(&permissions, &target, "").expect("create");
        assert_eq!(result.action, TextFileWriteAction::Created);
        assert_eq!(result.byte_size, 0);
        assert_eq!(fs::read_to_string(&target).expect("read"), "");

        let _ = fs::remove_dir_all(&root);
    }

    fn create_symlink_file(target: &Path, link: &Path) -> bool {
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(target, link).is_ok()
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
    }
}
