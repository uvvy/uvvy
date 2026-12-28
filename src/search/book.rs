use super::Scope;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io, path::PathBuf};

#[derive(Default, Serialize, Deserialize, Clone)]
pub struct Book {
    pub labels: BTreeMap<String, String>,
    pub saved: Vec<(String, Scope, String)>,
    pub favorites: Vec<String>,
    pub recent: Vec<String>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl Book {
    pub fn load(path: PathBuf) -> io::Result<Self> {
        let mut book: Self = match std::fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e),
        };
        book.path = Some(path);
        Ok(book)
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_added_extension(format!("{}.tmp", std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        let result = (|| {
            serde_json::to_writer(&mut file, self)?;
            file.sync_all()?;
            std::fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        result
    }
}

// Only complete preference snapshots are queued. A slow sync to disk can
// consume at most one in-flight snapshot and one newer replacement.
use super::{Mail, Messenger};
use std::sync::{Arc, Mutex, mpsc};
pub(super) struct Writer {
    latest: Arc<Mutex<Option<Book>>>,
    wake: Option<mpsc::SyncSender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Writer {
    pub fn start(book: &Book, address: Messenger<Mail>) -> Option<Self> {
        book.path.as_ref()?;
        let (wake, rx) = mpsc::sync_channel(1);
        let latest = Arc::new(Mutex::new(None::<Book>));
        let next = latest.clone();
        let worker = std::thread::spawn(move || {
            while rx.recv().is_ok() {
                let snapshot = next.lock().unwrap().take();
                if let Some(snapshot) = snapshot {
                    let ok = snapshot.save().is_ok();
                    let _ = address.send(Mail::SettingsSaved(ok));
                }
            }
        });
        Some(Self {
            latest,
            wake: Some(wake),
            worker: Some(worker),
        })
    }
    pub fn submit(&self, book: &Book) {
        *self.latest.lock().unwrap() = Some(book.clone());
        // A pending wake also covers the replacement snapshot.
        let _ = self.wake.as_ref().unwrap().try_send(());
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.wake.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closing_drains_the_newest_settings_snapshot() {
        let path = std::env::temp_dir().join(format!(
            "uvvy-writer-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut book = Book::load(path.clone()).unwrap();
        let mailbox = syna::messaging::Looper::new(1, || {});
        let worker = Writer::start(&book, mailbox.messenger()).unwrap();
        for n in 0..50 {
            book.labels.insert("test".into(), n.to_string());
            worker.submit(&book);
        }
        drop(worker);
        assert_eq!(Book::load(path.clone()).unwrap().labels["test"], "49");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
                0
            );
        }
        std::fs::remove_file(path).unwrap();
    }
}
