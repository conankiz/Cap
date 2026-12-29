use super::*;
use crate::editor_edits::RowTarget;

/// A segment held over a row other than its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RowDrop {
    target: RowTarget,
    row: usize,
    start: f64,
    end: f64,
}

/// How far above the top row the pointer goes before a drop there makes a new
/// track.
const NEW_ROW_REACH: f32 = 4.;

impl EditorWindow {
    fn shared_row_segments(
        &self,
        row: TrackRow,
    ) -> (Vec<timeline::Segment>, Vec<(TrackRow, usize)>) {
        self.timeline
            .row_tracks(row)
            .flat_map(|track| {
                self.timeline
                    .segments(track.kind)
                    .iter()
                    .enumerate()
                    .filter(move |(_, segment)| segment.lane == track.lane)
                    .map(move |(index, segment)| {
                        (
                            timeline::Segment {
                                lane: 0,
                                ..segment.clone()
                            },
                            (track, index),
                        )
                    })
            })
            .unzip()
    }

    /// The segments on a row that `time` is in, each with its own kind.
    pub(super) fn row_segments_at(&self, row: TrackRow, time: f64) -> Vec<(TrackKind, usize)> {
        let (segments, owners) = self.shared_row_segments(row);
        segments
            .iter()
            .zip(owners)
            .filter(|(segment, _)| segment.start < time && time < segment.end)
            .map(|(_, (track, index))| (track.kind, index))
            .collect()
    }

    /// What the pointer is over on a row, and which of the row's tracks holds
    /// it.
    pub(super) fn row_hit(&self, row: TrackRow, x: f64, secs_per_pixel: f64) -> (TrackRow, Hit) {
        let position = self.view.transform.position;
        if !self.timeline.row_is_shared(row) {
            let segments = self.timeline.segments(row.kind);
            let drawn = timeline::drawn_segments(row.kind, segments, secs_per_pixel);
            return (
                row,
                edits::hit_test(&drawn, row.lane, x, position, secs_per_pixel),
            );
        }
        let (segments, owners) = self.shared_row_segments(row);
        match edits::hit_test(&segments, 0, x, position, secs_per_pixel) {
            Hit::Empty => (row, Hit::Empty),
            Hit::Body { index } => {
                let (track, index) = owners[index];
                (track, Hit::Body { index })
            }
            Hit::Handle { index, start } => {
                let (track, index) = owners[index];
                (track, Hit::Handle { index, start })
            }
        }
    }

    /// The segments a drag has to stay clear of: everything on the row, with
    /// the dragged one's index among them; `None` when it has the row to
    /// itself.
    pub(super) fn row_neighbours(
        &self,
        track: TrackRow,
        index: usize,
    ) -> Option<(Vec<timeline::Segment>, usize)> {
        let row = self.timeline.rows[self.timeline.row_index(track)?];
        if !self.timeline.row_is_shared(row) {
            return None;
        }
        let (segments, owners) = self.shared_row_segments(row);
        let at = owners.iter().position(|owner| *owner == (track, index))?;
        Some((segments, at))
    }

    pub(crate) fn track_locked(&self, kind: TrackKind, lane: u32) -> bool {
        kind.overlay_track(lane)
            .is_some_and(|track| self.project.track_locked(track))
            || kind
                .base_track(lane)
                .is_some_and(|track| self.project.locked_base_tracks.contains(&track))
    }

    /// `selection` without what sits on locked tracks.
    pub(super) fn without_locked(&self, mut selection: Selection) -> Option<Selection> {
        if let Some(timeline) = self.project.timeline.as_ref()
            && !(self.project.locked_tracks.is_empty()
                && self.project.locked_base_tracks.is_empty())
        {
            selection.indices.retain(|index| {
                edits::segment_lane(timeline, selection.track, *index)
                    .is_none_or(|lane| !self.track_locked(selection.track, lane))
            });
            if selection.indices.is_empty() {
                return None;
            }
        }
        Some(selection)
    }

    /// Whether the track is locked, or another kind on the same row is in the
    /// way of `start..end`.
    pub(crate) fn row_guest_blocks(
        &self,
        kind: TrackKind,
        lane: u32,
        start: f64,
        end: f64,
    ) -> bool {
        self.track_locked(kind, lane)
            || self
                .row_guest_spans(kind, lane)
                .iter()
                .any(|(from, to)| *from < end && start < *to)
    }

    pub(crate) fn row_guest_spans(&self, kind: TrackKind, lane: u32) -> Vec<(f64, f64)> {
        let track = TrackRow { kind, lane };
        let Some(row) = self.timeline.row_index(track) else {
            return Vec::new();
        };
        let (segments, owners) = self.shared_row_segments(self.timeline.rows[row]);
        segments
            .iter()
            .zip(owners)
            .filter(|(_, (owner, _))| *owner != track)
            .map(|(segment, _)| (segment.start, segment.end))
            .collect()
    }

    pub(super) fn update_row_drop(
        &mut self,
        position: Point<Pixels>,
        snap_disabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drop = self.row_drop_at(position, snap_disabled, window);
        if drop.is_some()
            && let Some(drag) = self.drag.as_mut()
        {
            drag.moved = true;
            drag.origin_x.get_or_insert(drag.down_x);
        }
        if self.row_drop != drop {
            self.row_drop = drop;
            cx.notify();
        }
    }

    fn row_drop_at(
        &self,
        position: Point<Pixels>,
        snap_disabled: bool,
        window: &Window,
    ) -> Option<RowDrop> {
        let drag = self.drag?;
        let DragKind::Move { start, end, .. } = drag.kind else {
            return None;
        };
        let lane = self.timeline.segments(drag.track).get(drag.index)?.lane;
        drag.track.overlay_track(lane)?;
        let own_row = self.timeline.row_index(TrackRow {
            kind: drag.track,
            lane,
        })?;

        let bounds = self.timeline_scroll.bounds();
        let y = f32::from(position.y - bounds.top());
        let secs_per_pixel = self.secs_per_pixel(self.timeline_width(window));
        let origin_x = drag.origin_x.unwrap_or(drag.down_x);
        let raw = f64::from(f32::from(position.x) - origin_x) * secs_per_pixel;
        let shift = if snap_disabled {
            raw
        } else {
            self.drag_snap_targets
                .move_adjustment(start + raw, end + raw, DRAG_SNAP_PX * secs_per_pixel)
                .map_or(raw, |(adjustment, _)| raw + adjustment)
        };
        let length = end - start;

        if y < -NEW_ROW_REACH {
            let own = self.timeline.rows[own_row];
            let alone = !self.timeline.row_is_shared(own)
                && self
                    .timeline
                    .segments(drag.track)
                    .iter()
                    .filter(|segment| segment.lane == lane)
                    .count()
                    == 1;
            if own_row == 0 && alone {
                return None;
            }
            let start = (start + shift).max(0.);
            return Some(RowDrop {
                target: RowTarget::New(0),
                row: 0,
                start,
                end: start + length,
            });
        }

        let stride = self.timeline.track_height() + TRACK_ROW_GAP;
        let content_y = (y - f32::from(self.timeline_scroll.offset().y)).max(0.);
        let row_index = (content_y / stride) as usize;
        let row = *self.timeline.rows.get(row_index)?;
        if row_index == own_row {
            return None;
        }
        let track = row.kind.overlay_track(row.lane)?;
        if self.row_locked(row) {
            return None;
        }
        let taken: Vec<(f64, f64)> = self
            .shared_row_segments(row)
            .0
            .iter()
            .map(|segment| (segment.start, segment.end))
            .collect();
        let start = edits::nearest_free_start(&taken, start + shift, length);
        Some(RowDrop {
            target: RowTarget::Existing(track),
            row: row_index,
            start,
            end: start + length,
        })
    }

    pub(super) fn finish_row_drop(
        &mut self,
        kind: TrackKind,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drop) = self.row_drop.take() else {
            return;
        };
        let available = self.timeline.overlay_tracks();
        let Some(index) = edits::move_segment_to_row(
            &mut self.project,
            &available,
            kind,
            index,
            drop.target,
            (drop.start, drop.end),
        ) else {
            return;
        };
        if let Some(timeline) = self.project.timeline.as_ref() {
            match kind {
                TrackKind::Text => {
                    self.tracks.text = edits::used_lane_count(&timeline.text_segments)
                }
                TrackKind::Shape => {
                    self.tracks.shape = edits::used_lane_count(&timeline.shape_segments)
                }
                TrackKind::Image => {
                    self.tracks.image = edits::used_lane_count(&timeline.image_segments)
                }
                TrackKind::Mask => {
                    self.tracks.mask = edits::used_lane_count(&timeline.mask_segments)
                }
                _ => {}
            }
        }
        self.holding_library_edit(|this| {
            this.project_changed(window, cx);
            this.set_selection(Some(Selection::single(kind, index)), cx);
        });
        self.note_edit("move-to-track", Some(kind));
    }

    /// The drop's preview on row `index`: where the held segment would land.
    pub(super) fn render_row_drop(
        &self,
        index: usize,
        viewport_width: f32,
    ) -> Option<gpui::AnyElement> {
        let drop = self.row_drop.filter(|drop| drop.row == index)?;
        let accent = gpui::rgb(timeline::track_color::SELECTED);
        if matches!(drop.target, RowTarget::New(_)) {
            return Some(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(3.))
                    .rounded_full()
                    .bg(accent)
                    .into_any_element(),
            );
        }
        let secs_per_pixel = self.secs_per_pixel(viewport_width);
        let x = ((drop.start - self.view.transform.position) / secs_per_pixel) as f32;
        let width = ((drop.end - drop.start) / secs_per_pixel) as f32;
        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(TRACK_GUTTER))
                .right_0()
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(x))
                        .w(px(width))
                        .rounded(px(3.))
                        .border(px(2.))
                        .border_color(accent)
                        .bg(Hsla::from(accent).opacity(0.25)),
                )
                .into_any_element(),
        )
    }

    /// The row's show or hide toggle, for rows whose segments can be switched
    /// off.
    pub(super) fn render_row_visibility(
        &self,
        row: TrackRow,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let config = self.project.timeline.as_ref()?;
        let tracks: Vec<cap_project::OverlayTrack> = self
            .timeline
            .row_tracks(row)
            .filter_map(|track| track.kind.overlay_track(track.lane))
            .collect();
        let states: Vec<bool> = tracks
            .iter()
            .filter_map(|track| edits::overlay_lane_enabled(config, *track))
            .collect();
        if states.is_empty() {
            return None;
        }
        let shown = states.contains(&true);
        let theme = crate::theme::Theme::dark();
        let label = if shown {
            tr::editor::timeline::track::hide()
        } else {
            tr::editor::timeline::track::show()
        };
        Some(
            div()
                .id(gpui::ElementId::NamedInteger(
                    "track-visibility".into(),
                    (row.kind as usize as u64) << 16 | row.lane as u64,
                ))
                .absolute()
                .left(px(TRACK_GUTTER - 48.))
                .top(px((self.timeline.track_height() - 20.) / 2.))
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|style| style.bg(Hsla::from(theme.editor.ctl_hover)))
                .tooltip_show_delay(ui::TOOLTIP_SHOW_DELAY)
                .tooltip(move |_, cx| ui::Tooltip::new(&theme, label).view(cx))
                .child(
                    svg()
                        .path(if shown {
                            "icons/eye.svg"
                        } else {
                            "icons/eye-off.svg"
                        })
                        .size(px(13.))
                        .text_color(Hsla::from(theme.editor.text_3)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.edit(
                            |timeline| {
                                tracks.iter().fold(false, |changed, track| {
                                    edits::set_overlay_lane_enabled(timeline, *track, !shown)
                                        || changed
                                })
                            },
                            window,
                            cx,
                        );
                        this.note_edit("toggle-track", Some(row.kind));
                    }),
                )
                .into_any_element(),
        )
    }

    pub(super) fn row_locked(&self, row: TrackRow) -> bool {
        self.timeline
            .row_tracks(row)
            .any(|track| self.track_locked(track.kind, track.lane))
    }

    pub(super) fn toggle_row_lock(
        &mut self,
        row: TrackRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let locked = !self.row_locked(row);
        let rows: Vec<TrackRow> = self.timeline.row_tracks(row).collect();
        let tracks: Vec<cap_project::OverlayTrack> = rows
            .iter()
            .filter_map(|track| track.kind.overlay_track(track.lane))
            .collect();
        let base: Vec<cap_project::BaseTrack> = rows
            .iter()
            .filter_map(|track| track.kind.base_track(track.lane))
            .collect();
        if row.kind == TrackKind::Clip {
            self.clip_speed = None;
            self.transition_popover = None;
        }
        let held = self.held_selections().to_vec();
        self.edit_timeline_project(
            |project| {
                project
                    .locked_base_tracks
                    .retain(|track| !base.contains(track));
                if locked {
                    project.locked_base_tracks.extend_from_slice(&base);
                }
                project.set_tracks_locked(&tracks, locked);
                true
            },
            window,
            cx,
        );
        self.hold_selections(held, cx);
        self.note_edit("lock-track", Some(row.kind));
    }

    /// Whether the clip track is locked, saying so when it is.
    pub(crate) fn refuse_locked_clip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let locked = self.track_locked(TrackKind::Clip, 0);
        if locked {
            self.show_notice(tr::editor::timeline::track::locked(), window, cx);
        }
        locked
    }

    /// The row's lock, beside its show or hide toggle.
    pub(super) fn render_row_lock(
        &self,
        row: TrackRow,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        self.timeline
            .row_tracks(row)
            .any(|track| {
                self.timeline
                    .segments(track.kind)
                    .iter()
                    .any(|segment| segment.lane == track.lane)
            })
            .then_some(())?;
        let locked = self.row_locked(row);
        let theme = crate::theme::Theme::dark();
        let label = if locked {
            tr::editor::timeline::track::unlock()
        } else {
            tr::editor::timeline::track::lock()
        };
        let (kind, lane) = (row.kind, row.lane);
        Some(
            div()
                .id(gpui::ElementId::NamedInteger(
                    "track-lock".into(),
                    (kind as usize as u64) << 16 | lane as u64,
                ))
                .debug_selector(move || format!("track-lock-{kind:?}-{lane}"))
                .absolute()
                .left(px(TRACK_GUTTER - 68.))
                .top(px((self.timeline.track_height() - 20.) / 2.))
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|style| style.bg(Hsla::from(theme.editor.ctl_hover)))
                .tooltip_show_delay(ui::TOOLTIP_SHOW_DELAY)
                .tooltip(move |_, cx| ui::Tooltip::new(&theme, label).view(cx))
                .child(
                    svg()
                        .path(if locked {
                            "icons/lock.svg"
                        } else {
                            "icons/lock-open.svg"
                        })
                        .size(px(13.))
                        .text_color(if locked {
                            Hsla::from(theme.editor.accent)
                        } else {
                            Hsla::from(theme.editor.text_3)
                        }),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.toggle_row_lock(row, window, cx);
                    }),
                )
                .into_any_element(),
        )
    }
}
