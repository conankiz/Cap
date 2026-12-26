//! My Library: annotations, logos and sounds kept outside any project, so
//! they can be put into the next one without being made again.
//!
//! `library.json` lists the items; the pictures and sounds they use are
//! copied beside it, so an item outlives the project it came from.

use std::path::{Path, PathBuf};

use cap_project::{AudioTrackSegment, ImageSegment, MaskSegment, ShapeSegment, TextSegment};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::editor_timeline::TrackKind;

const FOLDER: &str = "my-library";
const INDEX: &str = "library.json";
const ASSETS: &str = "assets";
pub const NAME_MAX_CHARS: usize = 80;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", content = "segment", rename_all = "camelCase")]
pub enum LibrarySegment {
    Text(TextSegment),
    Shape(ShapeSegment),
    Mask(MaskSegment),
    Image(ImageSegment),
    Audio(AudioTrackSegment),
}

macro_rules! each {
    ($segment:expr, $inner:ident => $body:expr) => {
        match $segment {
            LibrarySegment::Text($inner) => $body,
            LibrarySegment::Shape($inner) => $body,
            LibrarySegment::Mask($inner) => $body,
            LibrarySegment::Image($inner) => $body,
            LibrarySegment::Audio($inner) => $body,
        }
    };
}

impl LibrarySegment {
    pub fn track(&self) -> TrackKind {
        match self {
            Self::Text(_) => TrackKind::Text,
            Self::Shape(_) => TrackKind::Shape,
            Self::Mask(_) => TrackKind::Mask,
            Self::Image(_) => TrackKind::Image,
            Self::Audio(_) => TrackKind::Audio,
        }
    }

    pub fn span(&self) -> (f64, f64) {
        each!(self, segment => (segment.start, segment.end))
    }

    pub fn set_span(&mut self, start: f64, end: f64) {
        each!(self, segment => {
            segment.start = start;
            segment.end = end;
        })
    }

    pub fn set_lane(&mut self, lane: u32) {
        each!(self, segment => segment.track = lane)
    }

    /// The picture or sound file the segment plays.
    pub fn asset(&self) -> Option<&str> {
        match self {
            Self::Image(segment) => Some(&segment.path),
            Self::Audio(segment) => Some(&segment.path),
            _ => None,
        }
    }

    pub fn set_asset(&mut self, path: String) {
        match self {
            Self::Image(segment) => segment.path = path,
            Self::Audio(segment) => segment.path = path,
            _ => {}
        }
    }

    /// Everything about the segment but where it sits on the timeline.
    pub fn look(&self) -> Value {
        let mut segment = self.clone();
        segment.set_span(0., 0.);
        segment.set_lane(0);
        serde_json::to_value(&segment).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryItem {
    pub id: String,
    pub name: String,
    pub segments: Vec<LibrarySegment>,
}

impl LibraryItem {
    /// How long the item plays, its first segment starting at zero.
    pub fn duration(&self) -> f64 {
        self.segments
            .iter()
            .map(|segment| segment.span().1)
            .fold(0., f64::max)
    }
}

/// An entry another version of the app wrote is kept as it is.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum Entry {
    Item(LibraryItem),
    Unknown(Value),
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Index {
    #[serde(default)]
    items: Vec<Entry>,
}

pub struct MyLibrary {
    root: PathBuf,
}

impl MyLibrary {
    pub fn open() -> Self {
        Self::at(crate::store::app_data_dir().join(FOLDER))
    }

    fn at(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn asset_path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    pub fn items(&self) -> Vec<LibraryItem> {
        match self.read() {
            Ok(index) => index
                .items
                .into_iter()
                .filter_map(|entry| match entry {
                    Entry::Item(item) if !item.segments.is_empty() => Some(item),
                    _ => None,
                })
                .collect(),
            Err(error) => {
                tracing::warn!("reading My Library failed: {error}");
                Vec::new()
            }
        }
    }

    pub fn add(
        &self,
        name: &str,
        segments: Vec<LibrarySegment>,
        project: &Path,
    ) -> Result<String, String> {
        let mut index = self.read()?;
        let id = new_id();
        let segments = self.store_segments(&id, segments, project)?;
        index.items.insert(
            0,
            Entry::Item(LibraryItem {
                id: id.clone(),
                name: clean_name(name),
                segments,
            }),
        );
        self.write(&index)?;
        Ok(id)
    }

    pub fn replace(
        &self,
        id: &str,
        segments: Vec<LibrarySegment>,
        project: &Path,
    ) -> Result<(), String> {
        let mut index = self.read()?;
        let item = find(&mut index, id).ok_or("The library item is gone")?;
        let old = std::mem::replace(
            &mut item.segments,
            self.store_segments(&new_id(), segments, project)?,
        );
        self.write(&index)?;
        self.remove_assets(&old);
        Ok(())
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<(), String> {
        let mut index = self.read()?;
        find(&mut index, id).ok_or("The library item is gone")?.name = clean_name(name);
        self.write(&index)
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let mut index = self.read()?;
        let Some(at) = index
            .items
            .iter()
            .position(|entry| matches!(entry, Entry::Item(item) if item.id == id))
        else {
            return Ok(());
        };
        let removed = index.items.remove(at);
        self.write(&index)?;
        if let Entry::Item(item) = removed {
            self.remove_assets(&item.segments);
        }
        Ok(())
    }

    /// Moves the segments to start at zero and copies the files they use in
    /// from the project.
    fn store_segments(
        &self,
        prefix: &str,
        mut segments: Vec<LibrarySegment>,
        project: &Path,
    ) -> Result<Vec<LibrarySegment>, String> {
        let first = segments
            .iter()
            .map(|segment| segment.span().0)
            .fold(f64::INFINITY, f64::min);
        for (position, segment) in segments.iter_mut().enumerate() {
            let (start, end) = segment.span();
            segment.set_span(start - first, end - first);
            let Some(source) = segment.asset().map(|path| project.join(path)) else {
                continue;
            };
            let extension = source
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("bin")
                .to_ascii_lowercase();
            let relative = format!("{ASSETS}/{prefix}-{position}.{extension}");
            std::fs::create_dir_all(self.root.join(ASSETS)).map_err(|error| error.to_string())?;
            std::fs::copy(&source, self.root.join(&relative))
                .map_err(|error| format!("{}: {error}", source.display()))?;
            segment.set_asset(relative);
        }
        Ok(segments)
    }

    fn remove_assets(&self, segments: &[LibrarySegment]) {
        for path in segments.iter().filter_map(LibrarySegment::asset) {
            let relative = Path::new(path);
            let ours = relative.parent() == Some(Path::new(ASSETS))
                && relative
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)));
            if ours && let Err(error) = std::fs::remove_file(self.root.join(relative)) {
                tracing::warn!("removing a library file failed: {error}");
            }
        }
    }

    fn read(&self) -> Result<Index, String> {
        match std::fs::read(self.root.join(INDEX)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Index::default()),
            Err(error) => Err(error.to_string()),
        }
    }

    fn write(&self, index: &Index) -> Result<(), String> {
        std::fs::create_dir_all(&self.root).map_err(|error| error.to_string())?;
        let bytes = serde_json::to_vec_pretty(index).map_err(|error| error.to_string())?;
        let staged = self
            .root
            .join(format!("{INDEX}.{}.tmp", std::process::id()));
        std::fs::write(&staged, bytes)
            .and_then(|()| std::fs::rename(&staged, self.root.join(INDEX)))
            .map_err(|error| error.to_string())
    }
}

fn find<'a>(index: &'a mut Index, id: &str) -> Option<&'a mut LibraryItem> {
    index.items.iter_mut().find_map(|entry| match entry {
        Entry::Item(item) if item.id == id => Some(item),
        _ => None,
    })
}

fn clean_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(NAME_MAX_CHARS)
        .collect()
}

fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!(
        "{stamp:x}-{:x}-{:x}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(start: f64, end: f64) -> LibrarySegment {
        let mut segment = crate::editor_edits::default_text_segment(start, end, 2);
        segment.content = "Subscribe".into();
        LibrarySegment::Text(segment)
    }

    fn logo(path: &str) -> LibrarySegment {
        LibrarySegment::Image(ImageSegment {
            start: 6.,
            end: 9.,
            path: path.into(),
            ..Default::default()
        })
    }

    #[test]
    fn an_item_outlives_the_project_it_came_from() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("a.cap");
        std::fs::create_dir_all(project.join("content/images")).unwrap();
        std::fs::write(project.join("content/images/logo.png"), b"logo").unwrap();
        let library = MyLibrary::at(dir.path().join("library"));

        let id = library
            .add(
                "  My   intro ",
                vec![text(5., 8.), logo("content/images/logo.png")],
                &project,
            )
            .unwrap();
        std::fs::remove_dir_all(&project).unwrap();

        let items = library.items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "My intro");
        assert_eq!(items[0].segments[0].span(), (0., 3.));
        assert_eq!(items[0].segments[1].span(), (1., 4.));
        assert_eq!(items[0].duration(), 4.);
        let asset = library.asset_path(items[0].segments[1].asset().unwrap());
        assert_eq!(std::fs::read(&asset).unwrap(), b"logo");

        library.rename(&id, "Outro").unwrap();
        assert_eq!(library.items()[0].name, "Outro");
        library
            .replace(&id, vec![text(1., 2.)], dir.path())
            .unwrap();
        assert_eq!(library.items()[0].segments.len(), 1);
        assert!(!asset.exists(), "the replaced logo is cleaned up");
        library.remove(&id).unwrap();
        assert!(library.items().is_empty());
    }

    #[test]
    fn a_missing_file_adds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let library = MyLibrary::at(dir.path().join("library"));
        assert!(
            library
                .add("Logo", vec![logo("gone.png")], dir.path())
                .is_err()
        );
        assert!(library.items().is_empty());
    }

    #[test]
    fn entries_from_another_version_are_kept_and_a_broken_file_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let library = MyLibrary::at(dir.path().into());
        let index = dir.path().join(INDEX);
        std::fs::write(&index, br#"{"items":[{"id":"x","future":true}]}"#).unwrap();
        library.add("Hi", vec![text(0., 1.)], dir.path()).unwrap();
        assert_eq!(library.items().len(), 1);
        assert!(std::fs::read_to_string(&index).unwrap().contains("future"));

        std::fs::write(&index, b"{broken").unwrap();
        assert!(library.add("Hi", vec![text(0., 1.)], dir.path()).is_err());
        assert_eq!(std::fs::read(&index).unwrap(), b"{broken");
    }

    #[test]
    fn a_look_ignores_where_the_segment_sits() {
        assert_eq!(text(0., 1.).look(), text(4., 9.).look());
        let mut other = text(0., 1.);
        if let LibrarySegment::Text(segment) = &mut other {
            segment.content = "Other".into();
        }
        assert_ne!(other.look(), text(0., 1.).look());
    }
}
