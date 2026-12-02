//! Crash recovery: unsaved text is kept as a draft in the user's data folder (never next to the original), and offered
//! when the file is opened again. A normal save, or a deliberate "discard", removes it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The path as the key of its draft: the same for `a/b` and `a\\b` on Windows.
fn name_of(path: &Path) -> String {
    path.components().collect::<PathBuf>().display().to_string()
}

/// How often unsaved changes are written.
const EVERY: Duration = Duration::from_secs(10);

pub struct Drafts {
    dir: Option<PathBuf>,
    next: Instant,
}

impl Drafts {
    /// `%LOCALAPPDATA%\\Spark\\drafts`, `~/.local/share/Spark/drafts`, `~/Library/Application Support/Spark/drafts`.
    pub fn new() -> Self {
        Self::at(dirs::data_local_dir().map(|d| d.join("Spark").join("drafts")))
    }

    pub fn at(dir: Option<PathBuf>) -> Self {
        Self { dir, next: Instant::now() + EVERY }
    }

    /// True once every few seconds: time to write the drafts of what is unsaved.
    pub fn due(&mut self) -> bool {
        if Instant::now() < self.next {
            return false;
        }
        self.next = Instant::now() + EVERY;
        true
    }

    /// The draft file of a path: its hash (FNV-1a), so that any path gives a short valid name.
    fn file(&self, path: &Path) -> Option<PathBuf> {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in name_of(path).bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        Some(self.dir.as_ref()?.join(format!("{h:016x}.draft")))
    }

    pub fn write(&self, path: &Path, text: &str) {
        let Some(file) = self.file(path) else { return };
        // The first line is the path: hashes may collide, and a person looking into the folder sees what is what.
        if let Err(e) = crate::scene::document::write_atomic(&file, &format!("{}\n{text}", name_of(path))) {
            log::warn!("draft: {e}");
        }
    }

    /// The draft of `path`, when there is one.
    pub fn read(&self, path: &Path) -> Option<String> {
        let all = std::fs::read_to_string(self.file(path)?).ok()?;
        let (name, text) = all.split_once('\n')?;
        (name == name_of(path)).then(|| text.to_string())
    }

    pub fn remove(&self, path: &Path) {
        if let Some(file) = self.file(path) {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_are_kept_per_path() {
        let dir = std::env::temp_dir().join(format!("spark-drafts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let d = Drafts::at(Some(dir.clone()));
        let (a, b) = (Path::new("/g/a.luau"), Path::new("/g/b.luau"));
        assert!(d.read(a).is_none());
        d.write(a, "one\ntwo\n");
        assert_eq!(d.read(a).as_deref(), Some("one\ntwo\n"));
        assert!(d.read(b).is_none());
        d.remove(a);
        assert!(d.read(a).is_none());
        assert!(Drafts::at(None).read(a).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
