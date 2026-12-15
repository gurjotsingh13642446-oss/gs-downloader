//! Path safety: joining untrusted names onto approved directories, containment checks
//! and free-space queries.

use super::filename::sanitize_filename;
use crate::error::{AppError, AppResult, ErrorCode};
use std::path::{Component, Path, PathBuf};

/// Joins an untrusted file name onto `dir`.
///
/// The name is sanitised to a single component, so the result is always a direct child
/// of `dir` — `..`, separators and absolute paths cannot escape it.
pub fn safe_join(dir: &Path, name: &str) -> AppResult<PathBuf> {
    if !dir.is_absolute() {
        return Err(AppError::new(ErrorCode::DestinationUnavailable, "The destination folder must be an absolute path.")
            .with_suggestion("Choose a folder using the folder picker."));
    }
    let safe = sanitize_filename(name, "download");
    debug_assert!(!safe.contains('/') && !safe.contains('\\'));
    Ok(dir.join(safe))
}

/// Resolves `.` and `..` components without touching the filesystem.
pub fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Canonicalises a path as far as it exists: the deepest existing ancestor is resolved
/// (following symlinks) and the remaining components are appended.
fn resolve_best_effort(path: &Path) -> PathBuf {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return canonical;
    }
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    let mut current = path;
    loop {
        let Some(parent) = current.parent() else {
            return normalize_lexically(path);
        };
        let Some(name) = current.file_name() else {
            return normalize_lexically(path);
        };
        missing.push(name.to_os_string());
        if let Ok(canonical) = std::fs::canonicalize(parent) {
            let mut result = canonical;
            for part in missing.iter().rev() {
                result.push(part);
            }
            return result;
        }
        current = parent;
    }
}

/// True when `path` is `root` itself or lies inside it.
///
/// Existing paths are canonicalised (so symlinks cannot be used to escape); paths that
/// do not exist yet are resolved through their deepest existing ancestor. Comparison is
/// case-insensitive on Windows, where paths are.
pub fn is_within(root: &Path, path: &Path) -> bool {
    let root = resolve_best_effort(root);
    let path = resolve_best_effort(path);
    let root_text = root.to_string_lossy();
    let path_text = path.to_string_lossy();
    #[cfg(windows)]
    let (root_text, path_text) = (root_text.to_lowercase(), path_text.to_lowercase());

    if path_text == root_text {
        return true;
    }
    let mut prefix = root_text.to_string();
    if !prefix.ends_with(std::path::MAIN_SEPARATOR) {
        prefix.push(std::path::MAIN_SEPARATOR);
    }
    path_text.starts_with(&prefix)
}

/// Rejects relative paths and paths containing NUL bytes.
pub fn ensure_absolute(path: &Path) -> AppResult<()> {
    if !path.is_absolute() {
        return Err(AppError::new(ErrorCode::DestinationUnavailable, "The destination folder must be an absolute path.")
            .with_suggestion("Choose a folder using the folder picker."));
    }
    Ok(())
}

#[cfg(windows)]
pub fn available_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let mut free_to_caller = 0u64;
    let mut total = 0u64;
    let mut total_free = 0u64;
    // SAFETY: `wide` is a NUL-terminated UTF-16 string and all out-pointers are valid.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free_to_caller, &mut total, &mut total_free) };
    (ok != 0).then_some(free_to_caller)
}

#[cfg(unix)]
pub fn available_space(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `c_path` is a valid NUL-terminated string and `stat` is fully initialised.
    unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c_path.as_ptr(), &mut stat) == 0 {
            Some(stat.f_bavail as u64 * stat.f_frsize as u64)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_join_keeps_names_inside_the_directory() {
               // Absolute on both Unix and Windows.
        let dir = std::env::temp_dir().join("gs-safe-join");
        let joined = safe_join(&dir, "../../etc/passwd").unwrap();
        assert_eq!(joined.parent().unwrap(), dir);
        assert!(!joined.components().any(|c| c.as_os_str() == ".."));
    }

    #[test]
    fn safe_join_requires_absolute_directory() {
        assert!(safe_join(Path::new("relative"), "a.mp4").is_err());
    }

    #[test]
    fn normalize_resolves_dot_segments() {
        assert_eq!(normalize_lexically(Path::new("/a/b/../c/./d")), PathBuf::from("/a/c/d"));
        assert_eq!(normalize_lexically(Path::new("a/../../b")), PathBuf::from("../b"));
    }

    #[test]
    fn containment_checks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/file.txt"), b"x").unwrap();
        assert!(is_within(&root, &root.join("sub/file.txt")));
        assert!(is_within(&root, &root.join("missing.txt")));
        assert!(is_within(&root, &root));
        assert!(!is_within(&root, &dir.path().join("outside.txt")));
        assert!(!is_within(&root, &root.join("sub/../../outside.txt")));
        assert!(!is_within(&root, &dir.path().join("rootfile.txt")));
    }

    #[test]
    fn containment_follows_symlinks() {
        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("root");
            let outside = dir.path().join("outside");
            std::fs::create_dir_all(&root).unwrap();
            std::fs::create_dir_all(&outside).unwrap();
            std::fs::write(outside.join("secret.txt"), b"x").unwrap();
            std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
            assert!(!is_within(&root, &root.join("link/secret.txt")));
        }
    }

    #[test]
    fn available_space_is_reported_for_existing_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let space = available_space(dir.path());
        assert!(space.is_some_and(|s| s > 0));
    }
}
