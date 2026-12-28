//! The side panel's Library tab: the pieces kept in My Library, and the ways
//! in and out of it. Items go onto the timeline by dragging, double-clicking
//! or the row's add button, and come back in from the selection.

use std::path::PathBuf;

use gpui::{AnyElement, App, ExternalPaths, StyledImage as _};

use super::*;
use crate::editor_side_panel::PanelTab;
use crate::editor_timeline::TrackKind;
use crate::my_library::{LibraryItem, LibrarySegment, MyLibrary};

const ROW_HEIGHT: f32 = 44.;
const THUMB: (f32, f32) = (52., 30.);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LibraryDialog {
    Create,
    Rename { index: usize },
    Delete { index: usize },
    RenameLibrary,
}

/// A library item placed on the timeline to be changed. It lasts while the
/// selection still looks like the item, so saving never takes another
/// segment for it.
struct Editing {
    id: String,
    name: String,
    look: Vec<serde_json::Value>,
    /// The rows before the item was put on the timeline, to take an added one
    /// away again.
    lanes: timeline::TrackLanes,
}

#[derive(Default)]
pub(super) struct LibraryState {
    pub(super) open: bool,
    items: Vec<LibraryItem>,
    name: Option<String>,
    selected: Option<String>,
    editing: Option<Editing>,
    /// What the name dialog is about to keep.
    pending: Vec<LibrarySegment>,
    search: Option<Entity<ui::TextInputState>>,
    search_events: Option<gpui::Subscription>,
    query: String,
    scroll: gpui::ScrollHandle,
    /// Where on the timeline a file or item held over it would land.
    pub(super) drop_x: Option<f32>,
}

struct LibraryDrag {
    id: String,
    name: SharedString,
}

pub(super) struct DragPreview {
    pub(super) name: SharedString,
    pub(super) theme: crate::theme::Theme,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(Hsla::from(self.theme.editor.line_strong))
            .bg(Hsla::from(self.theme.editor.card_2))
            .text_size(px(12.5))
            .text_color(Hsla::from(self.theme.editor.text_1))
            .child(self.name.clone())
    }
}

fn matches_query(name: &str, query: &str) -> bool {
    name.to_lowercase().contains(&query.trim().to_lowercase())
}

fn segment_icon(segment: &LibrarySegment) -> &'static str {
    match segment {
        LibrarySegment::Text(_) => "icons/type.svg",
        LibrarySegment::Shape(segment) => timeline::shape_kind_icon(segment.kind),
        LibrarySegment::Mask(segment) => match segment.mask_type {
            cap_project::MaskKind::Sensitive => "icons/droplet.svg",
            cap_project::MaskKind::Highlight => "icons/focus.svg",
        },
        LibrarySegment::Image(_) => "icons/image.svg",
        LibrarySegment::Audio(_) => "icons/music.svg",
    }
}

/// The name offered for a new item: its words when it has some, else its
/// file's name, else what it is.
fn suggested_name(segments: &[LibrarySegment]) -> String {
    let first_line = |text: &str| {
        text.lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(|line| line.chars().take(40).collect::<String>())
    };
    segments
        .iter()
        .find_map(|segment| match segment {
            LibrarySegment::Text(segment) => first_line(&segment.content),
            LibrarySegment::Shape(segment) => first_line(&segment.text),
            LibrarySegment::Image(segment) => first_line(&segment.name),
            LibrarySegment::Audio(segment) => segment.name.as_deref().and_then(first_line),
            LibrarySegment::Mask(_) => None,
        })
        .or_else(|| {
            segments.first().map(|segment| match segment {
                LibrarySegment::Shape(segment) => {
                    timeline::shape_kind_label(segment.kind).to_string()
                }
                LibrarySegment::Mask(segment) => match segment.mask_type {
                    cap_project::MaskKind::Sensitive => {
                        crate::editor_panels::mask_effect(segment).label().into()
                    }
                    cap_project::MaskKind::Highlight => {
                        tr::editor::timeline::segment::highlight().into()
                    }
                },
                _ => tr::editor::library::title().into(),
            })
        })
        .unwrap_or_default()
}

impl EditorWindow {
    pub(crate) fn library_open(&self) -> bool {
        self.library.open
    }

    pub(crate) fn open_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library.open = true;
        let library = MyLibrary::open();
        self.library.items = library.items();
        self.library.name = library.name();
        if self.library.search.is_none() {
            let input = cx.new(|cx| {
                let mut input = ui::TextInputState::single_line(window, cx);
                input.set_placeholder(tr::editor::library::search());
                input
            });
            self.library.search_events = Some(cx.subscribe_in(
                &input,
                window,
                |this: &mut Self, input, event: &ui::TextInputEvent, window, cx| match event {
                    ui::TextInputEvent::Changed => {
                        this.library.query = input.read(cx).text().to_string();
                        cx.notify();
                    }
                    ui::TextInputEvent::Cancelled => {
                        input.update(cx, |input, cx| input.set_text(String::new(), cx));
                        this.library.query.clear();
                        this.focus_root(window, cx);
                        cx.notify();
                    }
                    _ => {}
                },
            ));
            self.library.search = Some(input);
        }
        cx.notify();
    }

    pub(crate) fn close_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library.open = false;
        self.focus_root(window, cx);
    }

    // -- Into the library ---------------------------------------------------

    /// The selected segments a library item can be made of.
    fn library_candidates(&self) -> Vec<LibrarySegment> {
        let Some(config) = self.project.timeline.as_ref() else {
            return Vec::new();
        };
        let selections: Vec<&Selection> = if self.range.group.is_empty() {
            self.selection.iter().collect()
        } else {
            self.range.group.iter().collect()
        };
        selections
            .into_iter()
            .flat_map(|selection| {
                let mut indices = selection.indices.clone();
                indices.sort_unstable();
                indices
                    .into_iter()
                    .filter_map(|index| library_segment(config, selection.track, index))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    pub(crate) fn can_save_to_library(&self) -> bool {
        !self.library_candidates().is_empty()
    }

    pub(crate) fn save_selection_to_library(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_field_edit(cx);
        let segments = self.library_candidates();
        self.name_library_item(segments, window, cx);
    }

    fn name_library_item(
        &mut self,
        segments: Vec<LibrarySegment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if segments.is_empty() {
            self.show_notice(tr::editor::library::select_first(), window, cx);
            return;
        }
        let name = suggested_name(&segments);
        self.library.pending = segments;
        self.open_library_dialog(LibraryDialog::Create, name, window, cx);
    }

    fn open_library_dialog(
        &mut self,
        dialog: LibraryDialog,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preset_dialog = Some(PresetDialog::Library(dialog));
        if !matches!(dialog, LibraryDialog::Delete { .. }) {
            self.preset_name_input.update(cx, |input, cx| {
                input.set_text(name, cx);
                input.focus_and_select_all(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn commit_library_dialog(
        &mut self,
        dialog: LibraryDialog,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if name.is_empty() && !matches!(dialog, LibraryDialog::Delete { .. }) {
            return false;
        }
        let library = MyLibrary::open();
        let id = |index: usize| self.library.items.get(index).map(|item| item.id.clone());
        let result = match dialog {
            LibraryDialog::Create => {
                let segments = std::mem::take(&mut self.library.pending);
                library
                    .add(name, segments, &self.project_path)
                    .map(|id| self.library.selected = Some(id))
            }
            LibraryDialog::Rename { index } => {
                id(index).map_or(Ok(()), |id| library.rename(&id, name))
            }
            LibraryDialog::Delete { index } => id(index).map_or(Ok(()), |id| library.remove(&id)),
            LibraryDialog::RenameLibrary => library.set_name(name),
        };
        self.library.items = library.items();
        self.library.name = library.name();
        match result {
            Ok(()) if dialog == LibraryDialog::Create => {
                self.show_notice(tr::editor::library::saved(name.to_string()), window, cx);
            }
            Ok(()) => {}
            Err(error) => self.library_failed(&error, window, cx),
        }
        true
    }

    fn library_failed(&mut self, error: &str, window: &mut Window, cx: &mut Context<Self>) {
        tracing::error!("My Library: {error}");
        self.show_notice(tr::editor::library::failed(), window, cx);
    }

    pub(super) fn library_dialog_parts(
        &self,
        dialog: LibraryDialog,
    ) -> (&'static str, &'static str, bool, AnyElement) {
        let theme = self.theme;
        let input = || {
            div()
                .child(
                    ui::TextInput::plain(&theme, "preset-name", &self.preset_name_input)
                        .padding_x(px(12.))
                        .height(px(36.))
                        .radius(px(8.))
                        .text_size(px(14.)),
                )
                .into_any_element()
        };
        match dialog {
            LibraryDialog::Create => (
                tr::editor::library::save_to(),
                tr::editor::library::save(),
                false,
                input(),
            ),
            LibraryDialog::Rename { .. } => (
                tr::editor::library::rename(),
                tr::editor::library::rename(),
                false,
                input(),
            ),
            LibraryDialog::RenameLibrary => (
                tr::editor::library::rename_library(),
                tr::editor::library::rename(),
                false,
                input(),
            ),
            LibraryDialog::Delete { index } => (
                tr::editor::library::delete(),
                tr::editor::library::delete(),
                true,
                div()
                    .text_size(px(14.))
                    .text_color(Hsla::from(theme.editor.text_2))
                    .child(SharedString::from(tr::editor::library::delete_confirm(
                        self.library
                            .items
                            .get(index)
                            .map(|item| item.name.clone())
                            .unwrap_or_default(),
                    )))
                    .into_any_element(),
            ),
        }
    }

    /// Whether a segment dragged off the timeline is over the open library.
    fn over_library(&self, position: Point<Pixels>, window: &Window) -> bool {
        if !self.library.open || self.panel_hidden() || self.in_timeline_window(window) {
            return false;
        }
        let viewport = window.viewport_size();
        let left = f32::from(viewport.width) - self.panel_width(f32::from(viewport.width));
        f32::from(position.x) >= left && !self.over_timeline(position, window)
    }

    /// Letting a dragged segment go over the library keeps a copy there and
    /// puts the segment back where it was.
    pub(super) fn drop_segment_in_library(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.drag else {
            return;
        };
        let DragKind::Move { start, end, .. } = drag.kind else {
            return;
        };
        if !self.over_library(position, window) {
            return;
        }
        let segment = self
            .project
            .timeline
            .as_ref()
            .and_then(|config| library_segment(config, drag.track, drag.index));
        let Some(segment) = segment else {
            return;
        };
        self.row_drop = None;
        if let Some(config) = self.project.timeline.as_mut()
            && edits::move_segment(config, drag.track, drag.index, start, end)
        {
            self.project_changed(window, cx);
        }
        self.name_library_item(vec![segment], window, cx);
    }

    // -- Out of the library -------------------------------------------------

    fn library_item(&self, id: &str) -> Option<LibraryItem> {
        self.library
            .items
            .iter()
            .find(|item| item.id == id)
            .cloned()
    }

    fn add_library_item(
        &mut self,
        id: &str,
        at: f64,
        edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut item) = self.library_item(id).filter(|_| self.project_ready()) else {
            return;
        };
        self.library.selected = Some(item.id.clone());
        crate::library::release_fresh_blank(&self.project_path, cx);
        let project = self.project_path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let copied = cx
                .background_executor()
                .spawn(async move {
                    let library = MyLibrary::open();
                    for segment in &mut item.segments {
                        let Some(source) = segment.asset().map(|path| library.asset_path(path))
                        else {
                            continue;
                        };
                        let path = match segment {
                            LibrarySegment::Audio(_) => import_audio_file(&project, &source)?.path,
                            _ => crate::import::import_editor_image(&project, &source)?.path,
                        };
                        segment.set_asset(path);
                    }
                    Ok::<_, String>(item)
                })
                .await;
            this.update_in(cx, |this, window, cx| match copied {
                Ok(item) => this.place_library_item(item, at, edit, window, cx),
                Err(error) => this.library_failed(&error, window, cx),
            })
            .ok();
        })
        .detach();
    }

    fn place_library_item(
        &mut self,
        item: LibraryItem,
        at: f64,
        edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !edits::ensure_timeline(&mut self.project, &self.clip_display_durations) {
            return;
        }
        let total = self.total_duration();
        let at = at.min(total - item.duration()).max(0.);
        let Some(mut config) = self.project.timeline.clone() else {
            return;
        };
        let mut placed: Vec<(TrackKind, f64, u32)> = Vec::new();
        for segment in &item.segments {
            let mut segment = segment.clone();
            let (start, end) = segment.span();
            let start = at + start;
            let mut end = at + end;
            if segment.track() != TrackKind::Audio && total - start >= MIN_PLACED_SECS {
                end = end.min(total);
            }
            segment.set_span(start, end);
            let lane = self.insert_library_segment(&mut config, segment.clone());
            placed.push((segment.track(), start, lane));
        }
        let Some((kind, ..)) = placed.first().copied() else {
            return;
        };
        let lanes = self.tracks;
        for (kind, _, lane) in &placed {
            let count = match kind {
                TrackKind::Text => &mut self.tracks.text,
                TrackKind::Shape => &mut self.tracks.shape,
                TrackKind::Mask => &mut self.tracks.mask,
                TrackKind::Image => &mut self.tracks.image,
                _ => &mut self.tracks.audio,
            };
            *count = (*count).max(lane + 1);
        }
        if self.playing {
            self.stop_playback(cx);
        }
        self.edit(
            |timeline| {
                *timeline = config;
                true
            },
            window,
            cx,
        );
        let segments = self.timeline.segments(kind);
        let indices: Vec<usize> = placed
            .iter()
            .filter(|(placed, ..)| *placed == kind)
            .filter_map(|(_, start, lane)| {
                segments
                    .iter()
                    .position(|segment| segment.lane == *lane && segment.start == *start)
            })
            .collect();
        self.library.editing = None;
        self.set_selection(
            Some(Selection {
                track: kind,
                indices,
            }),
            cx,
        );
        if edit {
            self.library.editing = Some(Editing {
                id: item.id,
                name: item.name,
                look: self.selection_look(),
                lanes,
            });
            self.set_panel_hidden(false, cx);
            self.reveal_style_panel(window, cx);
        }
        let shown = placed
            .iter()
            .map(|(_, start, _)| *start)
            .fold(f64::INFINITY, f64::min);
        if self.playhead < shown || self.playhead > shown + item.segments[0].span().1 {
            self.seek_to_time(shown + 0.5, cx);
        }
        self.note_edit("library-add", Some(kind));
        cx.notify();
    }

    fn insert_library_segment(
        &self,
        config: &mut TimelineConfiguration,
        segment: LibrarySegment,
    ) -> u32 {
        let (start, end) = segment.span();
        let blocked =
            |kind: TrackKind| move |lane: u32| self.row_guest_blocks(kind, lane, start, end);
        macro_rules! insert {
            ($segment:expr, $list:ident, $kind:expr, $insert:path) => {{
                let mut segment = $segment;
                let lane = edits::free_lane_beside(&config.$list, start, end, blocked($kind));
                segment.track = lane;
                $insert(config, segment);
                lane
            }};
        }
        match segment {
            LibrarySegment::Text(segment) => insert!(
                segment,
                text_segments,
                TrackKind::Text,
                edits::insert_text_segment
            ),
            LibrarySegment::Shape(segment) => insert!(
                segment,
                shape_segments,
                TrackKind::Shape,
                edits::insert_shape_segment
            ),
            LibrarySegment::Mask(segment) => insert!(
                segment,
                mask_segments,
                TrackKind::Mask,
                edits::insert_mask_segment
            ),
            LibrarySegment::Image(segment) => insert!(
                segment,
                image_segments,
                TrackKind::Image,
                edits::insert_image_segment
            ),
            LibrarySegment::Audio(segment) => insert!(
                segment,
                audio_segments,
                TrackKind::Audio,
                edits::insert_audio_segment
            ),
        }
    }

    // -- Editing an item ----------------------------------------------------

    fn selection_look(&self) -> Vec<serde_json::Value> {
        self.library_candidates()
            .iter()
            .map(LibrarySegment::look)
            .collect()
    }

    /// Follows the edited item through a change to the project.
    pub(super) fn track_library_edit(&mut self) {
        if self.library.editing.is_none() || self.selection.is_none() {
            return;
        }
        let look = self.selection_look();
        if let Some(editing) = self.library.editing.as_mut()
            && look.len() == editing.look.len()
        {
            editing.look = look;
        }
    }

    /// Ends the item's edit once something else is selected; the item stays
    /// on the timeline as an ordinary segment.
    pub(super) fn check_library_edit(&mut self) {
        if self.selection.is_some()
            && let Some(editing) = self.library.editing.as_ref()
            && editing.look != self.selection_look()
        {
            self.library.editing = None;
        }
    }

    pub(super) fn holding_library_edit(&mut self, change: impl FnOnce(&mut Self)) {
        let editing = self.library.editing.take();
        change(self);
        self.library.editing = editing;
    }

    fn finish_library_edit(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.end_field_edit(cx);
        let Some(editing) = self.library.editing.take() else {
            return;
        };
        if save {
            let library = MyLibrary::open();
            let result =
                library.replace(&editing.id, self.library_candidates(), &self.project_path);
            self.library.items = library.items();
            if let Err(error) = result {
                self.library.editing = Some(editing);
                self.library_failed(&error, window, cx);
                return;
            }
            self.show_notice(tr::editor::library::saved(editing.name.clone()), window, cx);
        }
        self.delete_selection(window, cx);
        let used = timeline::TrackLanes::from_project(&self.project, false);
        let before = editing.lanes;
        for (count, used, before) in [
            (&mut self.tracks.text, used.text, before.text),
            (&mut self.tracks.shape, used.shape, before.shape),
            (&mut self.tracks.mask, used.mask, before.mask),
            (&mut self.tracks.image, used.image, before.image),
            (&mut self.tracks.audio, used.audio, before.audio),
        ] {
            *count = (*count).min(used.max(before));
        }
        self.rebuild_timeline();
        self.set_panel_tab(PanelTab::Library, window, cx);
        cx.notify();
    }

    /// Over the selected segment's settings: the bar that saves an item being
    /// edited, or the button that keeps the segment in the library.
    pub(crate) fn render_library_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.can_save_to_library() {
            return None;
        }
        let theme = self.theme;
        let Some(editing) = self.library.editing.as_ref() else {
            return Some(
                ui::EditorButton::plain(&theme, "library-save-selection")
                    .text(&theme)
                    .left_icon("icons/folder-plus.svg")
                    .label(tr::editor::library::save_to())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save_selection_to_library(window, cx);
                    }))
                    .into_any_element(),
            );
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(Hsla::from(theme.editor.accent))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(Hsla::from(theme.editor.text_1))
                        .child(SharedString::from(tr::editor::library::editing(
                            editing.name.clone(),
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            ui::EditorButton::plain(&theme, "library-edit-save")
                                .text(&theme)
                                .left_icon("icons/check.svg")
                                .label(tr::editor::library::save_changes())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.finish_library_edit(true, window, cx);
                                })),
                        )
                        .child(
                            ui::EditorButton::plain(&theme, "library-edit-cancel")
                                .label(tr::common::cancel())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.finish_library_edit(false, window, cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    // -- The tab --------------------------------------------------------------

    pub(super) fn render_library_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let shown: Vec<(usize, &LibraryItem)> = self
            .library
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| matches_query(&item.name, &self.library.query))
            .collect();
        let header = crate::editor_side_panel::panel_header(
            &theme,
            self.library_name(),
            (!self.library.items.is_empty())
                .then(|| SharedString::from(self.library.items.len().to_string())),
            self.library_actions(cx),
        );
        let panel = div()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_hidden()
            .child(header);
        if self.library.items.is_empty() {
            return panel
                .child(crate::editor_side_panel::panel_empty_state(
                    &theme,
                    "icons/folder-plus.svg",
                    tr::editor::library::empty_title(),
                    tr::editor::library::add_hint(),
                ))
                .into_any_element();
        }
        panel
            .children(self.library.search.as_ref().map(|input| {
                div().flex_none().px(px(12.)).pt(px(10.)).child(
                    ui::TextInput::plain(&theme, "library-search", input)
                        .padding_x(px(10.))
                        .height(px(30.))
                        .radius(px(8.))
                        .text_size(px(12.5)),
                )
            }))
            .child(
                div()
                    .id("library-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.library.scroll)
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(
                        shown
                            .into_iter()
                            .map(|(index, item)| self.render_library_row(index, item, cx)),
                    ),
            )
            .into_any_element()
    }

    fn library_name(&self) -> SharedString {
        self.library
            .name
            .clone()
            .map_or_else(|| tr::editor::library::title().into(), SharedString::from)
    }

    fn library_actions(&self, cx: &mut Context<Self>) -> gpui::Div {
        let theme = self.theme;
        div()
            .flex()
            .flex_row()
            .items_center()
            .child(
                ui::EditorButton::plain(&theme, "library-rename")
                    .left_icon("icons/pencil.svg")
                    .tooltip(&theme, tr::editor::library::rename_library())
                    .on_click(cx.listener(|this, _, window, cx| {
                        let name = this.library_name().to_string();
                        this.open_library_dialog(LibraryDialog::RenameLibrary, name, window, cx);
                    })),
            )
            .child(
                ui::EditorButton::plain(&theme, "library-import")
                    .left_icon("icons/import.svg")
                    .tooltip(&theme, tr::editor::library::import())
                    .on_click(cx.listener(|this, _, window, cx| this.import_library(window, cx))),
            )
            .child(
                ui::EditorButton::plain(&theme, "library-export")
                    .left_icon("icons/upload-arrow.svg")
                    .tooltip(&theme, tr::editor::library::export())
                    .disabled(self.library.items.is_empty())
                    .on_click(cx.listener(|this, _, window, cx| this.export_library(window, cx))),
            )
            .child(
                ui::EditorButton::plain(&theme, "library-add-selected")
                    .left_icon("icons/circle-plus.svg")
                    .label(tr::editor::library::add_selected())
                    .tooltip(&theme, tr::editor::library::add_hint())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save_selection_to_library(window, cx);
                    })),
            )
    }

    fn export_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = dirs::document_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let name = sanitize_filename::sanitize(format!(
            "{}.{}",
            self.library_name(),
            crate::my_library::PACK_EXTENSION
        ));
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let path = path.with_extension(crate::my_library::PACK_EXTENSION);
            let target = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { MyLibrary::open().export(&target) })
                .await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(count) => {
                    tracing::info!(count, "My Library exported");
                    let file = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    this.show_notice(tr::editor::library::exported(file), window, cx);
                }
                Err(error) => {
                    tracing::error!("exporting My Library failed: {error}");
                    this.show_notice(tr::editor::library::export_failed(), window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn import_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                this.import_library_file(path, window, cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn import_library_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { MyLibrary::open().import(&path) })
                .await;
            this.update_in(cx, |this, window, cx| {
                let library = MyLibrary::open();
                this.library.items = library.items();
                this.library.name = library.name();
                let message = match result {
                    Ok(crate::my_library::Imported {
                        added: 0,
                        updated: 0,
                    }) => tr::editor::library::import_nothing().to_string(),
                    Ok(imported) => tr::editor::library::imported(imported.added, imported.updated),
                    Err(error) => {
                        tracing::error!("importing a library failed: {error}");
                        tr::editor::library::import_failed().to_string()
                    }
                };
                this.show_notice(message, window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_library_row(
        &self,
        index: usize,
        item: &LibraryItem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let selected = self.library.selected.as_deref() == Some(item.id.as_str());
        let group = SharedString::from(format!("library-row-{index}"));
        let name = SharedString::from(item.name.clone());
        let press = item.id.clone();
        let action = |name: &'static str, icon: &'static str, label: &'static str| {
            div()
                .id(SharedString::from(format!("library-{name}-{index}")))
                .role(gpui::Role::Button)
                .aria_label(label)
                .size(px(24.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|style| style.bg(Hsla::from(theme.editor.ctl_active)))
                .tooltip_show_delay(ui::TOOLTIP_SHOW_DELAY)
                .tooltip(move |_, cx| ui::Tooltip::new(&theme, label).view(cx))
                .child(
                    svg()
                        .path(icon)
                        .size(px(14.))
                        .text_color(Hsla::from(theme.editor.text_2)),
                )
        };
        let (add, edit) = (item.id.clone(), item.id.clone());
        let rename = item.name.clone();
        div()
            .id(SharedString::from(format!("library-item-{}", item.id)))
            .group(group.clone())
            .h(px(ROW_HEIGHT))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .when(selected, |row| row.bg(Hsla::from(theme.editor.ctl_active)))
            .hover(|row| row.bg(Hsla::from(theme.editor.ctl_hover)))
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    this.library.selected = Some(press.clone());
                    if event.click_count() == 2 {
                        let at = this.playhead;
                        this.add_library_item(&press, at, false, window, cx);
                    }
                    cx.notify();
                }),
            )
            .on_drag(
                LibraryDrag {
                    id: item.id.clone(),
                    name: name.clone(),
                },
                move |drag, _, _, cx| {
                    let name = drag.name.clone();
                    cx.new(|_| DragPreview { name, theme })
                },
            )
            .child(render_thumb(&theme, item))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(Hsla::from(theme.editor.text_1))
                    .child(name),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .when(!selected, |actions| {
                        actions
                            .opacity(0.)
                            .group_hover(group, |actions| actions.opacity(1.))
                    })
                    .child(
                        action(
                            "add",
                            "icons/plus.svg",
                            tr::editor::library::add_to_timeline(),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                let at = this.playhead;
                                this.add_library_item(&add, at, false, window, cx);
                            },
                        )),
                    )
                    .child(
                        action(
                            "edit",
                            "icons/sliders-horizontal.svg",
                            tr::editor::library::edit(),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                let at = this.playhead;
                                this.add_library_item(&edit, at, true, window, cx);
                            },
                        )),
                    )
                    .child(
                        action("rename", "icons/pencil.svg", tr::editor::library::rename())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_library_dialog(
                                    LibraryDialog::Rename { index },
                                    rename.clone(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        action("delete", "icons/trash.svg", tr::editor::library::delete())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_library_dialog(
                                    LibraryDialog::Delete { index },
                                    String::new(),
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
            .into_any_element()
    }

    // -- Dropping onto the editor -------------------------------------------

    fn over_timeline(&self, position: Point<Pixels>, window: &Window) -> bool {
        let height = f32::from(window.viewport_size().height);
        self.timeline_card_height(window)
            .is_some_and(|card| f32::from(position.y) >= height - card - 8.)
    }

    fn drop_time(&self, position: Point<Pixels>, window: &Window) -> f64 {
        if self.over_timeline(position, window) {
            self.time_at(f32::from(position.x), self.timeline_width(window))
        } else {
            self.playhead
        }
    }

    /// The start or end of a clip within reach of the pointer at `at`, else
    /// `at` itself.
    fn near_cut(&self, at: f64, window: &Window) -> f64 {
        let width = self.timeline_width(window);
        let left = timeline::content_left();
        let reach =
            self.time_at(left + edits::SPLIT_SNAP_PX as f32, width) - self.time_at(left, width);
        self.timeline
            .clips
            .iter()
            .flat_map(|clip| [clip.start, clip.end])
            .filter(|cut| (cut - at).abs() <= reach)
            .min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()))
            .unwrap_or(at)
    }

    fn drag_over_editor(
        &mut self,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let x = (self.project_ready()
            && !self.blank_start_shown()
            && self.over_timeline(position, window))
        .then(|| f32::from(position.x).max(timeline::content_left()));
        if self.library.drop_x != x {
            self.library.drop_x = x;
            cx.notify();
        }
    }

    /// Files from outside the app and library items land where they are let
    /// go: at that moment on the timeline, at the playhead anywhere else.
    pub(super) fn with_drop_target(&self, root: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        root.on_drag_move::<ExternalPaths>(cx.listener(
            |this, event: &gpui::DragMoveEvent<ExternalPaths>, window, cx| {
                this.drag_over_editor(event.event.position, window, cx);
            },
        ))
        .on_drag_move::<LibraryDrag>(cx.listener(
            |this, event: &gpui::DragMoveEvent<LibraryDrag>, window, cx| {
                this.drag_over_editor(event.event.position, window, cx);
            },
        ))
        .on_drag_move::<super::media_panel::MediaDrag>(cx.listener(
            |this, event: &gpui::DragMoveEvent<super::media_panel::MediaDrag>, window, cx| {
                this.drag_over_editor(event.event.position, window, cx);
            },
        ))
        .on_drop(
            cx.listener(|this, drag: &super::media_panel::MediaDrag, window, cx| {
                this.library.drop_x = None;
                let position = window.mouse_position();
                if this.over_timeline(position, window) {
                    let at = this.drop_time(position, window);
                    let near = this.near_cut(at, window);
                    this.add_media(drag.index, Some(near), window, cx);
                }
                cx.notify();
            }),
        )
        .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
            this.library.drop_x = None;
            let at = this.drop_time(window.mouse_position(), window);
            let near = this.near_cut(at, window);
            this.drop_files_in_main(paths.paths().to_vec(), at, near, window, cx);
        }))
        .on_drop(cx.listener(|this, drag: &LibraryDrag, window, cx| {
            this.library.drop_x = None;
            let position = window.mouse_position();
            if !this.over_library(position, window) {
                let at = this.drop_time(position, window);
                this.add_library_item(&drag.id, at, false, window, cx);
            }
            cx.notify();
        }))
    }

    pub(super) fn render_drop_line(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let x = self.library.drop_x.filter(|_| cx.has_active_drag())?;
        let height = self.timeline_card_height(window)?;
        Some(
            div()
                .absolute()
                .left(px(x - 1.))
                .bottom(px(8.))
                .w(px(2.))
                .h(px(height - 8.))
                .bg(gpui::rgb(timeline::track_color::SELECTED))
                .into_any_element(),
        )
    }

    pub(super) fn drop_files(
        &mut self,
        paths: &[PathBuf],
        at: f64,
        near_cut: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blank_start_shown() || !self.project_ready() {
            return;
        }
        if let Some(library) = paths.iter().find(|path| {
            path.extension()
                .is_some_and(|extension| extension == crate::my_library::PACK_EXTENSION)
        }) {
            self.import_library_file(library.clone(), window, cx);
            return;
        }
        let files = blank_start::sort_dropped(paths);
        if files.is_empty() {
            self.show_notice(
                tr::editor::window::blank_start::drop_unsupported(),
                window,
                cx,
            );
            return;
        }
        if let Some(recording) = files.recording {
            let name = recording
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.import_recording_at(recording, Some(near_cut), window, cx);
            self.show_notice(tr::editor::library::importing_video(name), window, cx);
        }
        self.import_media(files.images, files.audio, at, window, cx);
    }
}

const MIN_PLACED_SECS: f64 = 0.5;

fn library_segment(
    config: &TimelineConfiguration,
    kind: TrackKind,
    index: usize,
) -> Option<LibrarySegment> {
    Some(match kind {
        TrackKind::Text => LibrarySegment::Text(config.text_segments.get(index)?.clone()),
        TrackKind::Shape => LibrarySegment::Shape(config.shape_segments.get(index)?.clone()),
        TrackKind::Mask => LibrarySegment::Mask(config.mask_segments.get(index)?.clone()),
        TrackKind::Image => LibrarySegment::Image(config.image_segments.get(index)?.clone()),
        TrackKind::Audio => LibrarySegment::Audio(config.audio_segments.get(index)?.clone()),
        _ => return None,
    })
}

fn render_thumb(theme: &crate::theme::Theme, item: &LibraryItem) -> gpui::Div {
    let tile = div()
        .w(px(THUMB.0))
        .h(px(THUMB.1))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(4.))
        .bg(gpui::rgb(timeline::track_color::SURFACE));
    let words = |text: &str, color: Hsla| {
        div()
            .max_w_full()
            .px(px(3.))
            .truncate()
            .text_size(px(8.))
            .text_color(color)
            .child(SharedString::from(text.trim().replace('\n', " ")))
    };
    let color = |hex: &str| timeline::parse_hex_color(hex).unwrap_or_else(gpui::white);
    let Some(segment) = item.segments.first() else {
        return tile;
    };
    match segment {
        LibrarySegment::Image(segment) => tile.child(
            gpui::img(MyLibrary::open().asset_path(&segment.path))
                .size_full()
                .object_fit(gpui::ObjectFit::Contain),
        ),
        LibrarySegment::Text(segment) => tile.child(words(&segment.content, color(&segment.color))),
        LibrarySegment::Shape(segment) if !segment.text.trim().is_empty() => tile.child(
            div()
                .max_w(px(THUMB.0 - 6.))
                .py(px(3.))
                .rounded(px(4.))
                .bg(timeline::shape_swatch(segment))
                .child(words(&segment.text, gpui::white())),
        ),
        LibrarySegment::Shape(shape) => tile.child(
            svg()
                .path(segment_icon(segment))
                .size(px(18.))
                .text_color(timeline::shape_swatch(shape)),
        ),
        _ => tile.child(
            svg()
                .path(segment_icon(segment))
                .size(px(16.))
                .text_color(Hsla::from(theme.editor.text_3)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_item_is_named_after_its_words() {
        let mut text = edits::default_text_segment(0., 1., 0);
        text.content = "\n  Subscribe now \nplease".into();
        assert_eq!(
            suggested_name(&[LibrarySegment::Text(text)]),
            "Subscribe now"
        );
        let mask = edits::default_mask_segment(0., 1., 0);
        assert!(!suggested_name(&[LibrarySegment::Mask(mask)]).is_empty());
    }

    #[test]
    fn search_ignores_case_and_edges() {
        assert!(matches_query("E&F Logo", " logo "));
        assert!(matches_query("Logo", ""));
        assert!(!matches_query("Logo", "intro"));
    }
}
