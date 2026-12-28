//! What the editor's Media tab knows about a project's recordings beyond the
//! recording itself: the name given to one, when it was recorded, and whether
//! it was deleted from the project. Entries go by the recording's video file,
//! which keeps its place when other recordings are removed.

use std::{
    collections::BTreeMap,
    io::Write as _,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

const FILE: &str = "media-bin.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Entry {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// Milliseconds since the epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    recorded_at: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    deleted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Index {
    media: BTreeMap<String, Entry>,
}

pub struct MediaBin {
    project: PathBuf,
    index: Index,
}

fn key(video: &str) -> String {
    video.replace('\\', "/")
}

pub fn modified_at(path: &Path) -> Option<i64> {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(millis)
}

fn millis(time: SystemTime) -> Option<i64> {
    let since = time.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(since.as_millis()).ok()
}

impl MediaBin {
    pub fn load(project: &Path) -> Self {
        let index = match std::fs::read(project.join(FILE)) {
            Ok(raw) => serde_json::from_slice(&raw).unwrap_or_else(|error| {
                tracing::warn!(%error, "the project's media list could not be read");
                Index::default()
            }),
            Err(_) => Index::default(),
        };
        Self {
            project: project.to_path_buf(),
            index,
        }
    }

    pub fn name(&self, video: &str) -> Option<&str> {
        self.index.media.get(&key(video))?.name.as_deref()
    }

    /// When a recording was made, or when its file was last written for one
    /// the list has no entry for.
    pub fn recorded_at(&self, video: &str) -> Option<i64> {
        self.index
            .media
            .get(&key(video))
            .and_then(|entry| entry.recorded_at)
            .or_else(|| modified_at(&self.project.join(video)))
    }

    pub fn is_deleted(&self, video: &str) -> bool {
        self.index
            .media
            .get(&key(video))
            .is_some_and(|entry| entry.deleted)
    }

    pub fn set_name(&mut self, video: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        self.change(video, |entry| {
            entry.name = (!name.is_empty()).then(|| name.to_string());
        })
    }

    pub fn set_recorded_at(&mut self, video: &str, at: i64) -> Result<(), String> {
        self.change(video, |entry| entry.recorded_at = Some(at))
    }

    pub fn delete(&mut self, video: &str) -> Result<(), String> {
        self.change(video, |entry| entry.deleted = true)
    }

    fn change(&mut self, video: &str, change: impl FnOnce(&mut Entry)) -> Result<(), String> {
        let mut index = self.index.clone();
        change(index.media.entry(key(video)).or_default());
        self.write(&index).map_err(|error| error.to_string())?;
        self.index = index;
        Ok(())
    }

    fn write(&self, index: &Index) -> std::io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.project)?;
        file.write_all(&serde_json::to_vec_pretty(index)?)?;
        file.persist(self.project.join(FILE))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: &str = "content/segments/segment-1/display.mp4";

    #[test]
    fn what_is_known_about_a_recording_is_there_after_a_restart() {
        let project = tempfile::tempdir().unwrap();
        let mut bin = MediaBin::load(project.path());
        assert_eq!(bin.name(VIDEO), None);
        assert_eq!(bin.recorded_at(VIDEO), None);
        bin.set_name(VIDEO, " Intro ").unwrap();
        bin.set_recorded_at(VIDEO, 1_000).unwrap();

        let mut bin = MediaBin::load(project.path());
        assert_eq!(bin.name(VIDEO), Some("Intro"));
        assert_eq!(bin.name(&VIDEO.replace('/', "\\")), Some("Intro"));
        assert_eq!(bin.recorded_at(VIDEO), Some(1_000));
        assert!(!bin.is_deleted(VIDEO));
        bin.delete(VIDEO).unwrap();
        bin.set_name(VIDEO, "").unwrap();

        let bin = MediaBin::load(project.path());
        assert!(bin.is_deleted(VIDEO));
        assert_eq!(bin.name(VIDEO), None);
    }

    #[test]
    fn a_recording_without_an_entry_goes_by_its_file() {
        let project = tempfile::tempdir().unwrap();
        let video = project.path().join(VIDEO);
        std::fs::create_dir_all(video.parent().unwrap()).unwrap();
        std::fs::write(&video, b"video").unwrap();
        let bin = MediaBin::load(project.path());
        assert_eq!(bin.recorded_at(VIDEO), modified_at(&video));
        assert!(bin.recorded_at(VIDEO).is_some());
    }

    #[test]
    fn a_broken_list_reads_as_empty() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join(FILE), b"{ nope").unwrap();
        assert!(!MediaBin::load(project.path()).is_deleted(VIDEO));
    }
}
