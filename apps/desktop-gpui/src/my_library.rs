//! My Library: annotations, logos and sounds kept outside any project, so
//! they can be put into the next one without being made again.
//!
//! `library.json` lists the items; the pictures and sounds they use are
//! copied beside it, so an item outlives the project it came from.

use std::{
    io::{Read as _, Seek as _, Write as _},
    path::{Path, PathBuf},
};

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
    /// When it was last changed, in milliseconds: of the same item in two
    /// libraries, the newer one is kept.
    #[serde(default)]
    pub updated: u64,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default)]
    items: Vec<Entry>,
}

/// An exported library starts with this, then the length of the JSON that
/// lists the items and files, then that JSON, then the files one after another.
const PACK_MAGIC: &[u8; 8] = b"CAPLIB1\n";
const PACK_HEAD_MAX: u64 = 64 * 1024 * 1024;
pub const PACK_EXTENSION: &str = "caplibrary";

#[derive(Debug, Serialize, Deserialize)]
struct PackedFile {
    path: String,
    size: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct Packed {
    #[serde(default)]
    name: Option<String>,
    items: Vec<LibraryItem>,
    files: Vec<PackedFile>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Imported {
    pub added: usize,
    pub updated: usize,
}

fn read_pack_head(file: &mut std::fs::File, total: u64) -> Result<Packed, String> {
    let not_ours = || "This is not an exported library".to_string();
    let mut magic = [0; 8];
    let mut length = [0; 8];
    file.read_exact(&mut magic).map_err(|_| not_ours())?;
    file.read_exact(&mut length).map_err(|_| not_ours())?;
    let length = u64::from_le_bytes(length);
    if &magic != PACK_MAGIC || length > PACK_HEAD_MAX || length > total {
        return Err(not_ours());
    }
    let mut head = Vec::new();
    file.take(length)
        .read_to_end(&mut head)
        .map_err(|error| error.to_string())?;
    serde_json::from_slice(&head).map_err(|error| error.to_string())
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

    /// What the person calls the library, once they have named it.
    pub fn name(&self) -> Option<String> {
        self.read().ok()?.name
    }

    pub fn set_name(&self, name: &str) -> Result<(), String> {
        let mut index = self.read()?;
        index.name = Some(clean_name(name)).filter(|name| !name.is_empty());
        self.write(&index)
    }

    /// Writes the whole library, with the pictures and sounds it uses, into
    /// one file another computer can import. Returns how many items it holds.
    pub fn export(&self, target: &Path) -> Result<usize, String> {
        let index = self.read()?;
        let items: Vec<LibraryItem> = index
            .items
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Item(item) => Some(item),
                Entry::Unknown(_) => None,
            })
            .collect();
        let mut files = Vec::new();
        for path in items
            .iter()
            .flat_map(|item| &item.segments)
            .filter_map(LibrarySegment::asset)
        {
            let source = self.root.join(path);
            let size = std::fs::metadata(&source)
                .map_err(|error| format!("{}: {error}", source.display()))?
                .len();
            files.push(PackedFile {
                path: path.to_string(),
                size,
            });
        }
        let count = items.len();
        let head = serde_json::to_vec(&Packed {
            name: index.name,
            items,
            files,
        })
        .map_err(|error| error.to_string())?;
        let packed: Packed = serde_json::from_slice(&head).map_err(|error| error.to_string())?;
        let folder = target.parent().ok_or("There is no folder to save in")?;
        let mut staged =
            tempfile::NamedTempFile::new_in(folder).map_err(|error| error.to_string())?;
        let mut write = || -> std::io::Result<()> {
            staged.write_all(PACK_MAGIC)?;
            staged.write_all(&(head.len() as u64).to_le_bytes())?;
            staged.write_all(&head)?;
            for file in &packed.files {
                let mut source = std::fs::File::open(self.root.join(&file.path))?;
                if std::io::copy(&mut source, &mut staged)? != file.size {
                    return Err(std::io::Error::other("A library file changed while saving"));
                }
            }
            staged.flush()
        };
        write().map_err(|error| error.to_string())?;
        staged.persist(target).map_err(|error| error.to_string())?;
        Ok(count)
    }

    /// Adds what an exported file holds. An item that is here already is
    /// replaced only by a newer one, so the same file can be imported again.
    pub fn import(&self, source: &Path) -> Result<Imported, String> {
        let mut index = self.read()?;
        let mut file = std::fs::File::open(source).map_err(|error| error.to_string())?;
        let total = file.metadata().map_err(|error| error.to_string())?.len();
        let packed = read_pack_head(&mut file, total)?;
        let held: u64 = packed.files.iter().map(|file| file.size).sum();
        if file.stream_position().map_err(|error| error.to_string())? + held != total {
            return Err("The library file is incomplete".into());
        }
        let staging = tempfile::tempdir().map_err(|error| error.to_string())?;
        let mut staged = std::collections::HashMap::new();
        for (position, packed) in packed.files.iter().enumerate() {
            let path = staging.path().join(position.to_string());
            let mut target = std::fs::File::create(&path).map_err(|error| error.to_string())?;
            std::io::copy(&mut (&mut file).take(packed.size), &mut target)
                .map_err(|error| error.to_string())?;
            staged.insert(packed.path.clone(), path);
        }

        let mut imported = Imported::default();
        let mut replaced = Vec::new();
        let mut added = Vec::new();
        for mut item in packed.items {
            if item.segments.is_empty() {
                continue;
            }
            let current = find(&mut index, &item.id);
            if current
                .as_ref()
                .is_some_and(|current| current.updated >= item.updated)
            {
                continue;
            }
            self.unpack_segments(&mut item, &staged)?;
            match current {
                Some(current) => {
                    replaced.push(std::mem::replace(current, item));
                    imported.updated += 1;
                }
                None => {
                    added.push(Entry::Item(item));
                    imported.added += 1;
                }
            }
        }
        index.items.splice(0..0, added);
        if index.name.is_none() {
            index.name = packed.name.map(|name| clean_name(&name));
        }
        self.write(&index)?;
        for item in &replaced {
            self.remove_assets(&item.segments);
        }
        Ok(imported)
    }

    fn unpack_segments(
        &self,
        item: &mut LibraryItem,
        staged: &std::collections::HashMap<String, PathBuf>,
    ) -> Result<(), String> {
        item.name = clean_name(&item.name);
        let prefix = new_id();
        for (position, segment) in item.segments.iter_mut().enumerate() {
            let Some(path) = segment.asset() else {
                continue;
            };
            let source = staged.get(path).ok_or("The library file is incomplete")?;
            let relative = self.asset_name(&prefix, position, Path::new(path));
            std::fs::create_dir_all(self.root.join(ASSETS)).map_err(|error| error.to_string())?;
            std::fs::copy(source, self.root.join(&relative)).map_err(|error| error.to_string())?;
            segment.set_asset(relative);
        }
        Ok(())
    }

    fn asset_name(&self, prefix: &str, position: usize, source: &Path) -> String {
        let extension = source
            .extension()
            .and_then(|extension| extension.to_str())
            .filter(|extension| {
                extension
                    .chars()
                    .all(|letter| letter.is_ascii_alphanumeric())
            })
            .unwrap_or("bin")
            .to_ascii_lowercase();
        format!("{ASSETS}/{prefix}-{position}.{extension}")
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
                updated: now_millis(),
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
        item.updated = now_millis();
        self.write(&index)?;
        self.remove_assets(&old);
        Ok(())
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<(), String> {
        let mut index = self.read()?;
        let item = find(&mut index, id).ok_or("The library item is gone")?;
        item.name = clean_name(name);
        item.updated = now_millis();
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
            let relative = self.asset_name(prefix, position, &source);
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

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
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
    fn an_exported_library_opens_the_same_on_another_computer() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("logo.png"), b"logo").unwrap();
        let mac = MyLibrary::at(dir.path().join("mac"));
        let windows = MyLibrary::at(dir.path().join("windows"));
        let file = dir.path().join("mine.caplibrary");
        let id = mac.add("Logo", vec![logo("logo.png")], dir.path()).unwrap();
        mac.add("Title", vec![text(0., 2.)], dir.path()).unwrap();
        mac.set_name(" MyLi ").unwrap();
        windows
            .add("Only here", vec![text(0., 1.)], dir.path())
            .unwrap();

        assert_eq!(mac.export(&file).unwrap(), 2);
        let both = Imported {
            added: 2,
            updated: 0,
        };
        assert_eq!(windows.import(&file).unwrap(), both);
        assert_eq!(windows.name().as_deref(), Some("MyLi"));
        let names = |library: &MyLibrary| -> Vec<String> {
            library.items().into_iter().map(|item| item.name).collect()
        };
        assert_eq!(names(&windows), ["Title", "Logo", "Only here"]);
        let asset = windows.asset_path(windows.items()[1].segments[0].asset().unwrap());
        assert_eq!(std::fs::read(asset).unwrap(), b"logo");

        assert_eq!(windows.import(&file).unwrap(), Imported::default());
        mac.rename(&id, "Company logo").unwrap();
        let mut index = mac.read().unwrap();
        find(&mut index, &id).unwrap().updated += 1000;
        mac.write(&index).unwrap();
        mac.export(&file).unwrap();
        let renamed = Imported {
            added: 0,
            updated: 1,
        };
        assert_eq!(windows.import(&file).unwrap(), renamed);
        assert_eq!(names(&windows), ["Title", "Company logo", "Only here"]);
        assert_eq!(
            std::fs::read_dir(windows.root.join(ASSETS))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn a_file_that_is_not_a_library_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let library = MyLibrary::at(dir.path().join("library"));
        library.add("Hi", vec![text(0., 1.)], dir.path()).unwrap();
        let file = dir.path().join("x.caplibrary");
        library.export(&file).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        for broken in [&b"hello"[..], &bytes[..bytes.len() - 1], &[]] {
            std::fs::write(&file, broken).unwrap();
            assert!(library.import(&file).is_err());
        }
        assert_eq!(library.items().len(), 1);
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
