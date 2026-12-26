//! What a browser has for a page, as the tests of a page have it: the drafts it keeps, and a folder
//! that was chosen.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use voxstrata_studio::builder::draft::{Draft, Drafts, Unfit};
use voxstrata_studio::builder::gather::{Entry, Room, Shelf, Unread};
use voxstrata_studio::zip::{Part as Bytes, joined};

/// A draft that is kept: its number and its bytes.
pub type Kept = (u64, Vec<u8>);

/// The drafts a browser keeps, the newest last, by their bytes; its note, and what it refuses.
#[derive(Clone, Default)]
pub struct Browser {
    pub kept: Arc<Mutex<Vec<Kept>>>,
    pub note: Arc<Mutex<Option<Vec<u8>>>>,
    pub refuses: Arc<Mutex<Option<String>>>,
    pub puts: Arc<AtomicUsize>,
}

impl Drafts for Browser {
    fn put(&self, draft: Draft) -> voxstrata_data::BoxFuture<'static, Result<(), String>> {
        let it = self.clone();
        Box::pin(async move {
            if let Some(why) = it.refuses.lock().unwrap().clone() {
                return Err(why);
            }
            it.puts.fetch_add(1, Ordering::SeqCst);
            assert!(draft.is_whole());
            let mut kept = it.kept.lock().unwrap();
            kept.retain(|(id, _)| *id != draft.id);
            kept.push((draft.id, joined(&draft.parts())));
            Ok(())
        })
    }

    fn newest(
        &self,
        skip: Vec<u64>,
    ) -> voxstrata_data::BoxFuture<'static, Result<Option<Draft>, Unfit>> {
        let mut kept = self.kept.lock().unwrap();
        if let Some(note) = self.note.lock().unwrap().take() {
            let mut note = Draft::read(&note).unwrap();
            if let Some(at) = kept.iter().position(|(id, _)| *id == note.id) {
                note = note.joined(Draft::read(&kept.remove(at).1).unwrap());
            }
            assert!(note.is_whole());
            kept.push((note.id, joined(&note.parts())));
        }
        let newest = kept.iter().rev().find(|(id, _)| !skip.contains(id));
        let newest = newest.map(|(id, bytes)| {
            let id = Some(*id);
            Draft::read(bytes).map_err(|why| Unfit { id, why })
        });
        Box::pin(std::future::ready(newest.transpose()))
    }

    fn clear(&self, id: u64) -> voxstrata_data::BoxFuture<'static, Result<(), String>> {
        let kept = self.kept.clone();
        Box::pin(async move {
            kept.lock().unwrap().retain(|(of, _)| *of != id);
            Ok(())
        })
    }

    fn note(&self, draft: &Draft) -> bool {
        let refuses = self.refuses.lock().unwrap().is_some();
        if !refuses {
            *self.note.lock().unwrap() = Some(joined(&draft.parts()));
        }
        !refuses
    }
}

impl Browser {
    /// Whether it keeps a draft.
    pub fn keeps(&self) -> bool {
        !self.kept.lock().unwrap().is_empty()
    }
}

/// The folders of this machine, as a browser gives one that was chosen.
pub struct Folder(pub std::path::PathBuf);

impl Shelf for Folder {
    fn read<'a>(
        &'a self,
        path: &'a str,
        room: Room<'a>,
    ) -> voxstrata_data::BoxFuture<'a, Result<Bytes, Unread>> {
        let read = match std::fs::read(self.0.join(path)) {
            Err(_) => Err(Unread::Missing),
            Ok(bytes) if !room(bytes.len() as u64) => Err(Unread::NoRoom),
            Ok(bytes) => Ok(bytes.into()),
        };
        Box::pin(std::future::ready(read))
    }

    fn list<'a>(
        &'a self,
        path: &'a str,
    ) -> voxstrata_data::BoxFuture<'a, Result<Option<Vec<Entry>>, Unread>> {
        let entries = std::fs::read_dir(self.0.join(path)).map(|entries| {
            let entries = entries.map(|entry| entry.unwrap());
            let entry = |e: std::fs::DirEntry| Entry {
                name: e.file_name().into_string().unwrap(),
                folder: e.path().is_dir(),
            };
            entries.map(entry).collect()
        });
        Box::pin(std::future::ready(
            entries.map(Some).map_err(|_| Unread::Missing),
        ))
    }
}
