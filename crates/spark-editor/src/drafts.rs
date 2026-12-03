//! Crash recovery: unsaved text is kept as a draft in the user's data folder (never next to the original), and offered
//! when the file is opened again. A normal save, or a deliberate "discard", removes it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, mpsc};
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
    /// Hash of the text last written per draft file: an unchanged document is not written again.
    written: RefCell<HashMap<PathBuf, u64>>,
    /// Writes the files off the UI thread (they are synced to disk).
    writer: Writer,
}

/// A thread that writes draft files; `wait` returns when everything handed to it is on disk.
struct Writer {
    tx: Option<mpsc::Sender<(PathBuf, String)>>,
    pending: Arc<(Mutex<usize>, Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Writer {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel::<(PathBuf, String)>();
        let pending = Arc::new((Mutex::new(0usize), Condvar::new()));
        let p = pending.clone();
        let thread = std::thread::Builder::new()
            .name("spark drafts".into())
            .spawn(move || {
                for (file, text) in rx {
                    if let Err(e) = crate::scene::document::write_atomic(&file, &text) {
                        log::warn!("draft: {e}");
                    }
                    let (m, cv) = &*p;
                    *m.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
                    cv.notify_all();
                }
            })
            .ok();
        Self { tx: thread.is_some().then_some(tx), pending, thread }
    }

    fn send(&self, file: PathBuf, text: String) {
        match &self.tx {
            Some(tx) => {
                *self.pending.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
                if let Err(mpsc::SendError((file, text))) = tx.send((file, text)) {
                    *self.pending.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
                    let _ = crate::scene::document::write_atomic(&file, &text);
                }
            }
            None => {
                if let Err(e) = crate::scene::document::write_atomic(&file, &text) {
                    log::warn!("draft: {e}");
                }
            }
        }
    }

    fn wait(&self) {
        let (m, cv) = &*self.pending;
        let mut n = m.lock().unwrap_or_else(|e| e.into_inner());
        while *n > 0 {
            n = cv.wait(n).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

impl Drafts {
    /// `%LOCALAPPDATA%\\Spark\\drafts`, `~/.local/share/Spark/drafts`, `~/Library/Application Support/Spark/drafts`.
    pub fn new() -> Self {
        Self::at(dirs::data_local_dir().map(|d| d.join("Spark").join("drafts")))
    }

    pub fn at(dir: Option<PathBuf>) -> Self {
        Self { dir, next: Instant::now() + EVERY, written: RefCell::default(), writer: Writer::new() }
    }

    /// Number of draft files handed to the writer since this was made (for tests).
    #[cfg(test)]
    fn writes(&self) -> usize {
        self.written.borrow().len()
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
        let h = hash(&name_of(path));
        Some(self.dir.as_ref()?.join(format!("{h:016x}.draft")))
    }

    /// Keeps `text` as the draft of `path` (written by a thread; nothing happens when it is what was written last).
    pub fn write(&self, path: &Path, text: &str) {
        let Some(file) = self.file(path) else { return };
        // The first line is the path: hashes may collide, and a person looking into the folder sees what is what.
        let all = format!("{}\n{text}", name_of(path));
        let h = hash(&all);
        if self.written.borrow_mut().insert(file.clone(), h) == Some(h) {
            return;
        }
        self.writer.send(file, all);
    }

    /// The draft of `path`, when there is one.
    pub fn read(&self, path: &Path) -> Option<String> {
        self.writer.wait();
        let all = std::fs::read_to_string(self.file(path)?).ok()?;
        let (name, text) = all.split_once('\n')?;
        (name == name_of(path)).then(|| text.to_string())
    }

    pub fn remove(&self, path: &Path) {
        if let Some(file) = self.file(path) {
            self.writer.wait();
            self.written.borrow_mut().remove(&file);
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

    #[test]
    fn an_unchanged_draft_is_not_written_again() {
        let dir = std::env::temp_dir().join(format!("spark-drafts-same-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let d = Drafts::at(Some(dir.clone()));
        let a = Path::new("/g/a.luau");
        d.write(a, "x");
        assert_eq!(d.read(a).as_deref(), Some("x"));
        // Someone removes the file behind the editor's back: an unchanged text does not write it again.
        std::fs::remove_file(d.file(a).unwrap()).unwrap();
        d.write(a, "x");
        assert!(d.read(a).is_none());
        d.write(a, "y");
        assert_eq!(d.read(a).as_deref(), Some("y"));
        // After a remove the same text is a new draft.
        d.remove(a);
        d.write(a, "y");
        assert_eq!(d.read(a).as_deref(), Some("y"));
        assert_eq!(d.writes(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
