//! In-memory reservation of output names.
//!
//! Two downloads that start at the same moment must never choose the same file name:
//! both would see the disk as free before either has created its partial file. Names
//! are therefore reserved in a process-wide set for as long as an engine is working on
//! them; the files on disk take over once the engine is done.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

fn set() -> &'static Mutex<HashSet<PathBuf>> {
    static RESERVED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    RESERVED.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn is_reserved(path: &Path) -> bool {
    set().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).contains(path)
}

/// Reserves `path`. Returns false when another download already holds it.
pub fn try_reserve(path: &Path) -> bool {
    set().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(path.to_path_buf())
}

pub fn release(path: &Path) {
    set().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(path);
}

/// Picks a free name derived from `base` and reserves it in one atomic step.
///
/// `is_taken` reports whether a path already exists on disk (the final file or its
/// partial files). Names reserved by other downloads count as taken as well, which is
/// what keeps two downloads that start at the same moment from choosing the same name.
pub fn choose_and_reserve(dir: &Path, base: &str, is_taken: impl Fn(&Path) -> bool) -> (String, Reservation) {
    let (stem, ext) = crate::security::filename::split_extension(base);
    let mut guard = set().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut candidate = base.to_string();
    let mut n = 0u32;
    loop {
        let path = dir.join(&candidate);
        if !guard.contains(&path) && !is_taken(&path) {
            guard.insert(path.clone());
            return (candidate, Reservation(path));
        }
        if n >= 999 {
            let path = dir.join(&candidate);
            guard.insert(path.clone());
            return (candidate, Reservation(path));
        }
        n += 1;
        candidate = if ext.is_empty() { format!("{stem} ({n})") } else { format!("{stem} ({n}).{ext}") };
    }
}

/// Releases the reservation when the engine returns, however it returns.
pub struct Reservation(PathBuf);

impl Reservation {
    pub fn acquire(path: PathBuf) -> Self {
        // The caller has already chosen a name that nothing else holds; if a race
        // slipped through, taking it over is still better than writing two files to one.
        try_reserve(&path);
        Self(path)
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        release(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_and_reserving_is_atomic() {
        let dir = PathBuf::from("/tmp/gs-reservation-choose");
        let (first, guard) = choose_and_reserve(&dir, "clip.mp4", |_| false);
        assert_eq!(first, "clip.mp4");
        let (second, _second_guard) = choose_and_reserve(&dir, "clip.mp4", |_| false);
        assert_eq!(second, "clip (1).mp4");
        drop(guard);
        // With the first reservation released but the file on disk, the next free name is used.
        let (third, _third_guard) = choose_and_reserve(&dir, "clip.mp4", |path| path.ends_with("clip.mp4"));
        assert_eq!(third, "clip (2).mp4");
        let (plain, _plain_guard) = choose_and_reserve(&dir, "notes", |_| false);
        assert_eq!(plain, "notes");
    }

    #[test]
    fn names_can_only_be_reserved_once() {
        let a = PathBuf::from("/tmp/gs-reservation-test/a.mp4");
        let b = PathBuf::from("/tmp/gs-reservation-test/b.mp4");
        assert!(try_reserve(&a));
        assert!(!try_reserve(&a));
        assert!(is_reserved(&a));
        assert!(try_reserve(&b));
        release(&a);
        assert!(!is_reserved(&a));
        assert!(try_reserve(&a));
        {
            let _guard = Reservation::acquire(b.clone());
            assert!(is_reserved(&b));
        }
        assert!(!is_reserved(&b));
    }
}
