use std::path::{Component, Path, PathBuf};

use super::error::PermissionError;

/// Resolve `path` to an absolute, canonical filesystem path.
pub fn resolve_existing_path(path: &Path) -> Result<PathBuf, PermissionError> {
    if path.as_os_str().is_empty() {
        return Err(PermissionError::EmptyPath);
    }

    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|source| PermissionError::Resolve {
                path: path.to_path_buf(),
                source,
            })?
            .join(path)
    };

    let canonical = std::fs::canonicalize(&absolute).map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            PermissionError::NotFound(absolute.clone())
        } else {
            PermissionError::Resolve {
                path: absolute.clone(),
                source,
            }
        }
    })?;

    Ok(strip_verbatim_prefix(canonical))
}

/// Resolve a path for evaluation. Existing paths are canonicalized; missing
/// paths keep a normalized absolute form so grant matching still works.
pub fn resolve_for_evaluate(path: &Path) -> Result<PathBuf, PermissionError> {
    if path.as_os_str().is_empty() {
        return Err(PermissionError::EmptyPath);
    }

    match resolve_existing_path(path) {
        Ok(resolved) => Ok(resolved),
        Err(PermissionError::NotFound(_)) => Ok(normalize_lexical(path)?),
        Err(error) => Err(error),
    }
}

fn normalize_lexical(path: &Path) -> Result<PathBuf, PermissionError> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|source| PermissionError::Resolve {
                path: path.to_path_buf(),
                source,
            })?
            .join(path)
    };

    Ok(strip_verbatim_prefix(normalize_components(&absolute)))
}

fn normalize_components(path: &Path) -> PathBuf {
    let mut parts = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => parts.push(prefix.as_os_str()),
            Component::RootDir => parts.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            Component::Normal(segment) => parts.push(segment),
        }
    }
    parts
}

/// Strip Windows `\\?\` / `\\?\UNC\` verbatim prefixes from canonical paths.
pub fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let Some(path_str) = path.to_str() else {
        return path;
    };

    #[cfg(windows)]
    {
        if let Some(rest) = path_str.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = path_str.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }

    #[cfg(not(windows))]
    {
        let _ = path_str;
    }

    path
}

/// Returns true when `candidate` is the same as `root` or a descendant of it.
pub fn is_within_root(candidate: &Path, root: &Path) -> bool {
    if paths_equal(candidate, root) {
        return true;
    }

    let candidate_str = path_cmp_key(candidate);
    let root_str = path_cmp_key(root);
    if root_str.is_empty() {
        return false;
    }

    let separator = std::path::MAIN_SEPARATOR;
    let prefix = format!("{root_str}{separator}");
    candidate_str.starts_with(&prefix)
}

fn paths_equal(left: &Path, right: &Path) -> bool {
    path_cmp_key(left) == path_cmp_key(right)
}

fn path_cmp_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    {
        raw.replace('/', r"\").to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        raw.into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn within_root_accepts_descendant() {
        let root = PathBuf::from(if cfg!(windows) {
            r"C:\authorized"
        } else {
            "/authorized"
        });
        let child = root.join("docs").join("a.txt");
        assert!(is_within_root(&child, &root));
        assert!(is_within_root(&root, &root));
    }

    #[test]
    fn within_root_rejects_sibling_prefix() {
        let root = PathBuf::from(if cfg!(windows) {
            r"C:\authorized"
        } else {
            "/authorized"
        });
        let sibling = PathBuf::from(if cfg!(windows) {
            r"C:\authorized-evil\secret.txt"
        } else {
            "/authorized-evil/secret.txt"
        });
        assert!(!is_within_root(&sibling, &root));
    }

    #[test]
    fn normalize_components_drops_parent_segments() {
        let path = if cfg!(windows) {
            PathBuf::from(r"C:\authorized\docs\..\secret.txt")
        } else {
            PathBuf::from("/authorized/docs/../secret.txt")
        };
        let normalized = normalize_components(&path);
        let expected = if cfg!(windows) {
            PathBuf::from(r"C:\authorized\secret.txt")
        } else {
            PathBuf::from("/authorized/secret.txt")
        };
        assert_eq!(normalized, expected);
    }
}
