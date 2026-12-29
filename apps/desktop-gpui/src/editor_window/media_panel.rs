//! The Media tab's list of everything recorded or imported into the project,
//! in the order it was added. A recording stays here when its clips leave the
//! timeline, so it can go back on later.

use std::collections::HashMap;

use cap_project::TimelineSegment;
use gpui::{AnyElement, StyledImage as _};

use super::*;
use crate::{editor_clips, media_bin::MediaBin};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MediaDialog {
    Rename { index: usize },
    Delete { index: usize },
}

#[derive(Default)]
pub(crate) struct MediaState {
    /// The tab shows the clips on the timeline rather than the media.
    pub(crate) clips: bool,
    bin: Option<MediaBin>,
    times: HashMap<usize, Option<i64>>,
    newest_first: bool,
    selected: Option<usize>,
    /// The editor was reloaded for media just added: bring it into view.
    reveal_added: bool,
    scroll: gpui::ScrollHandle,
}

struct MediaItem {
    index: usize,
    name: SharedString,
    detail: SharedString,
    pieces: usize,
}

pub(super) struct MediaDrag {
    pub(super) index: usize,
    name: SharedString,
}

fn recorded_label(at: i64) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(at).map(|at| {
        at.with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string()
    })
}

fn pieces_of(timeline: &TimelineConfiguration, media: usize) -> Vec<usize> {
    timeline
        .segments
        .iter()
        .enumerate()
        .filter(|(_, segment)| segment.recording_clip as usize == media)
        .map(|(index, _)| index)
        .collect()
}

impl EditorWindow {
    /// The video file of each recording in the project, by its index. A blank
    /// project's first one is its hidden canvas and is left out.
    fn media_videos(&self) -> Vec<(usize, String)> {
        let Some(studio) = self
            .instance
            .as_ref()
            .and_then(|instance| instance.meta().studio_meta())
        else {
            return Vec::new();
        };
        match studio {
            cap_project::StudioRecordingMeta::SingleSegment { segment } => {
                vec![(0, segment.display.path.as_str().to_string())]
            }
            cap_project::StudioRecordingMeta::MultipleSegments { inner } => inner
                .segments
                .iter()
                .enumerate()
                .skip(usize::from(inner.blank))
                .map(|(index, segment)| (index, segment.display.path.as_str().to_string()))
                .collect(),
        }
    }

    fn media_video(&self, index: usize) -> Option<String> {
        self.media_videos()
            .into_iter()
            .find_map(|(at, video)| (at == index).then_some(video))
    }

    fn media_pieces(&self, index: usize) -> Vec<usize> {
        self.project
            .timeline
            .as_ref()
            .map(|timeline| pieces_of(timeline, index))
            .unwrap_or_default()
    }

    /// The recordings deleted from the project, whose files can go once no
    /// clip uses them.
    pub(super) fn deleted_media(&self) -> Vec<usize> {
        let bin = MediaBin::load(&self.project_path);
        self.media_videos()
            .into_iter()
            .filter(|(_, video)| bin.is_deleted(video))
            .map(|(index, _)| index)
            .collect()
    }

    pub(crate) fn show_added_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.media.reveal_added = true;
        self.switch_panel_tab(crate::editor_side_panel::PanelTab::Clips, window, cx);
    }

    fn media_name(&self, index: usize, video: &str) -> String {
        if let Some(name) = self.media.bin.as_ref().and_then(|bin| bin.name(video)) {
            return name.to_string();
        }
        self.media_clip_name(index)
            .unwrap_or_else(|| editor_clips::clip_label(index))
    }

    fn media_clip_name(&self, index: usize) -> Option<String> {
        let timeline = self.project.timeline.as_ref()?;
        let first = *pieces_of(timeline, index).first()?;
        let name = timeline.segments[first].name.as_deref()?.trim();
        (!name.is_empty()).then(|| name.to_string())
    }

    fn load_media(&mut self) -> Vec<MediaItem> {
        let videos = self.media_videos();
        let project = &self.project_path;
        let bin = self
            .media
            .bin
            .get_or_insert_with(|| MediaBin::load(project));
        for (index, video) in &videos {
            self.media
                .times
                .entry(*index)
                .or_insert_with(|| bin.recorded_at(video));
        }
        let items: Vec<MediaItem> = videos
            .into_iter()
            .filter_map(|(index, video)| {
                let pieces = self.media_pieces(index).len();
                let deleted = self
                    .media
                    .bin
                    .as_ref()
                    .is_some_and(|bin| bin.is_deleted(&video));
                if deleted && pieces == 0 {
                    return None;
                }
                let duration = editor_clips::format_clip_duration(
                    self.clip_display_durations
                        .get(index)
                        .copied()
                        .unwrap_or_default(),
                );
                let detail = match self
                    .media
                    .times
                    .get(&index)
                    .copied()
                    .flatten()
                    .and_then(recorded_label)
                {
                    Some(at) => format!("{at} · {duration}"),
                    None => duration,
                };
                Some(MediaItem {
                    index,
                    name: self.media_name(index, &video).into(),
                    detail: detail.into(),
                    pieces,
                })
            })
            .collect();
        if self.media.reveal_added
            && let Some(last) = items.last()
        {
            self.media.reveal_added = false;
            self.media.selected = Some(last.index);
            self.media.scroll.scroll_to_bottom();
        }
        items
    }

    /// Puts a recording on the timeline whole: at the cut nearest `at`, inside
    /// the clip there, or after the last clip.
    pub(super) fn add_media(
        &mut self,
        index: usize,
        at: Option<f64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.project_ready() || self.clip_import_running() {
            return;
        }
        let Some((video, duration)) = self
            .media_video(index)
            .zip(self.clip_display_durations.get(index).copied())
            .filter(|(_, duration)| duration.is_finite() && *duration > 0.)
        else {
            return;
        };
        let name = MediaBin::load(&self.project_path)
            .name(&video)
            .map(str::to_string);
        if self.playing {
            self.stop_playback(cx);
        }
        let place = at.map(|at| editor_clips::ClipPlace::at(&self.timeline.clips, at));
        let durations = self.clip_display_durations.clone();
        let mut added = None;
        self.edit_project("media-add", window, cx, |project| {
            if !edits::ensure_timeline(project, &durations) {
                return false;
            }
            let Some(timeline) = project.timeline.as_mut() else {
                return false;
            };
            added = Some(editor_clips::insert_clip(
                timeline,
                TimelineSegment {
                    recording_clip: index as u32,
                    timescale: 1.0,
                    start: 0.0,
                    end: duration,
                    name,
                    speed_audio_mode: None,
                    hide_cursor: None,
                    voice_eq: None,
                    volume: None,
                    speed_curve: None,
                    crop: None,
                },
                place.unwrap_or_default(),
            ));
            true
        });
        self.media.selected = Some(index);
        if let Some(added) = added {
            self.select_clip_from_panel(added, cx);
        }
        cx.notify();
    }

    /// Takes every clip of a recording off the timeline. The recording stays
    /// in the project's media.
    pub(super) fn take_media_off_timeline(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pieces = self.media_pieces(index);
        if pieces.is_empty() {
            return;
        }
        if pieces.len()
            == self
                .project
                .timeline
                .as_ref()
                .map_or(0, |timeline| timeline.segments.len())
        {
            self.show_notice(tr::editor::media::last_clip(), window, cx);
            return;
        }
        if let Some((video, name)) = self.media_video(index).zip(self.media_clip_name(index)) {
            let bin = self
                .media
                .bin
                .get_or_insert_with(|| MediaBin::load(&self.project_path));
            if bin.name(&video).is_none()
                && let Err(error) = bin.set_name(&video, &name)
            {
                tracing::warn!("the clip's name could not be kept: {error}");
            }
        }
        if self.playing {
            self.stop_playback(cx);
        }
        self.edit_project("media-remove", window, cx, |project| {
            project
                .timeline
                .as_mut()
                .is_some_and(|timeline| edits::delete_clip_segments(timeline, &pieces))
        });
        self.set_selection(None, cx);
        self.media.selected = Some(index);
        cx.notify();
    }

    fn press_media(
        &mut self,
        index: usize,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.media.selected = Some(index);
        match self.media_pieces(index).first() {
            Some(first) => self.select_clip_from_panel(*first, cx),
            None if clicks == 2 => self.add_media(index, None, window, cx),
            None => {}
        }
        cx.notify();
    }

    // -- Renaming and deleting ----------------------------------------------

    fn open_media_dialog(
        &mut self,
        dialog: MediaDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preset_dialog = Some(PresetDialog::Media(dialog));
        if let MediaDialog::Rename { index } = dialog {
            let name = self
                .media_video(index)
                .map(|video| self.media_name(index, &video))
                .unwrap_or_default();
            self.preset_name_input.update(cx, |input, cx| {
                input.set_text(name, cx);
                input.focus_and_select_all(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn commit_media_dialog(
        &mut self,
        dialog: MediaDialog,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (MediaDialog::Rename { index } | MediaDialog::Delete { index }) = dialog;
        let Some(video) = self.media_video(index) else {
            return true;
        };
        let bin = self
            .media
            .bin
            .get_or_insert_with(|| MediaBin::load(&self.project_path));
        let kept = match dialog {
            MediaDialog::Rename { .. } if name.is_empty() => return false,
            MediaDialog::Rename { .. } => bin.set_name(&video, name),
            MediaDialog::Delete { .. } => bin.delete(&video),
        };
        if let Err(error) = kept {
            tracing::error!("the project's media list could not be saved: {error}");
            self.show_notice(tr::editor::media::failed(), window, cx);
            return true;
        }
        if matches!(dialog, MediaDialog::Rename { .. })
            && let Some(first) = self.media_pieces(index).first().copied()
        {
            self.edit_project("media-rename", window, cx, |project| {
                let segment = project
                    .timeline
                    .as_mut()
                    .and_then(|timeline| timeline.segments.get_mut(first));
                segment.is_some_and(|segment| {
                    let next = Some(name.to_string());
                    let changed = segment.name != next;
                    segment.name = next;
                    changed
                })
            });
        }
        true
    }

    pub(super) fn media_dialog_parts(
        &self,
        dialog: MediaDialog,
    ) -> (&'static str, &'static str, bool, AnyElement) {
        let theme = self.theme;
        match dialog {
            MediaDialog::Rename { .. } => (
                tr::editor::media::rename(),
                tr::editor::media::rename(),
                false,
                ui::TextInput::plain(&theme, "preset-name", &self.preset_name_input)
                    .padding_x(px(12.))
                    .height(px(36.))
                    .radius(px(8.))
                    .text_size(px(14.))
                    .into_any_element(),
            ),
            MediaDialog::Delete { index } => {
                let name = self
                    .media_video(index)
                    .map(|video| self.media_name(index, &video))
                    .unwrap_or_default();
                (
                    tr::editor::media::delete(),
                    tr::editor::media::delete(),
                    true,
                    div()
                        .text_size(px(14.))
                        .text_color(Hsla::from(theme.editor.text_2))
                        .child(SharedString::from(tr::editor::media::delete_confirm(name)))
                        .into_any_element(),
                )
            }
        }
    }

    // -- Drawing ------------------------------------------------------------

    /// The row under the tab's header: media or clips, and the media's order.
    pub(crate) fn render_media_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let clips = self.media.clips;
        let newest_first = self.media.newest_first;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .pt(px(10.))
            .child(
                div().flex_1().min_w_0().child(
                    ui::SegmentedControl::editor(
                        &theme,
                        "media-switch",
                        vec![
                            ui::SegmentOption::new(tr::editor::media::bin(), !clips),
                            ui::SegmentOption::new(tr::editor::media::on_timeline(), clips),
                        ],
                    )
                    .stretch()
                    .on_select(cx.listener(
                        |this, index: &usize, window, cx| {
                            this.commit_clip_rename(window, cx);
                            this.media.clips = *index == 1;
                            cx.notify();
                        },
                    )),
                ),
            )
            .when(!clips, |row| {
                row.child(
                    ui::EditorButton::plain(&theme, "media-order")
                        .left_icon("icons/arrow-down.svg")
                        .label(if newest_first {
                            tr::editor::media::newest_first()
                        } else {
                            tr::editor::media::oldest_first()
                        })
                        .tooltip(&theme, tr::editor::media::order())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.media.newest_first = !this.media.newest_first;
                            cx.notify();
                        })),
                )
            })
    }

    pub(crate) fn media_count(&mut self) -> usize {
        self.load_media().len()
    }

    pub(crate) fn render_media_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut items = self.load_media();
        if items.is_empty() {
            return crate::editor_side_panel::panel_empty_state(
                &self.theme,
                "icons/clapperboard.svg",
                tr::editor::clips::empty_title(),
                tr::editor::clips::empty_description(),
            )
            .into_any_element();
        }
        for item in &items {
            if !self.clip_is_audio_only(item.index as u32) {
                self.request_clip_thumbnail((item.index as u32, 0), 0., cx);
            }
        }
        if self.media.newest_first {
            items.reverse();
        }
        div()
            .id("media-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.media.scroll)
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(items.iter().map(|item| self.render_media_row(item, cx)))
            .into_any_element()
    }

    fn render_media_row(&self, item: &MediaItem, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let index = item.index;
        let on_timeline = item.pieces > 0;
        let selected = self.media.selected == Some(index);
        let accent = Hsla::from(theme.editor.accent);
        let group = SharedString::from(format!("media-row-{index}"));
        let action = |name: &'static str, icon: &'static str, label: &'static str| {
            div()
                .id(SharedString::from(format!("media-{name}-{index}")))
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
        div()
            .id(SharedString::from(format!("media-item-{index}")))
            .group(group.clone())
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(8.))
            .rounded(px(8.))
            .border_1()
            .cursor_pointer()
            .map(|row| {
                if selected {
                    row.border_color(accent.opacity(0.7))
                        .bg(accent.opacity(0.08))
                } else {
                    row.border_color(Hsla::from(theme.editor.line))
                        .hover(|row| row.bg(Hsla::from(theme.editor.ctl_hover)))
                }
            })
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    this.press_media(index, event.click_count(), window, cx);
                }),
            )
            .on_drag(
                MediaDrag {
                    index,
                    name: item.name.clone(),
                },
                move |drag, _, _, cx| {
                    let name = drag.name.clone();
                    cx.new(|_| library_panel::DragPreview { name, theme })
                },
            )
            .child(self.render_media_thumb(index))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Hsla::from(theme.editor.text_1))
                            .child(item.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(Hsla::from(theme.editor.text_3))
                            .child(item.detail.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(if on_timeline {
                                accent
                            } else {
                                Hsla::from(theme.editor.text_3)
                            })
                            .child(if on_timeline {
                                tr::editor::media::on_timeline()
                            } else {
                                tr::editor::media::off_timeline()
                            }),
                    ),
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
                        action("add", "icons/plus.svg", tr::editor::media::add()).on_click(
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.add_media(index, None, window, cx);
                            }),
                        ),
                    )
                    .child(
                        action("rename", "icons/pencil.svg", tr::editor::media::rename()).on_click(
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_media_dialog(MediaDialog::Rename { index }, window, cx);
                            }),
                        ),
                    )
                    .child(if on_timeline {
                        action("take-off", "icons/minus.svg", tr::editor::media::take_off())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.take_media_off_timeline(index, window, cx);
                            }))
                    } else {
                        action("delete", "icons/trash.svg", tr::editor::media::delete()).on_click(
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_media_dialog(MediaDialog::Delete { index }, window, cx);
                            }),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_media_thumb(&self, index: usize) -> gpui::Div {
        let theme = self.theme;
        let audio_only = self.clip_is_audio_only(index as u32);
        div()
            .relative()
            .overflow_hidden()
            .w(px(96.))
            .h(px(54.))
            .flex_none()
            .rounded(px(6.))
            .bg(Hsla::from(theme.gray_4))
            .flex()
            .items_center()
            .justify_center()
            .when(audio_only, |well| {
                well.child(
                    svg()
                        .path("icons/audio-lines.svg")
                        .size(px(22.))
                        .text_color(Hsla::from(theme.editor.text_3)),
                )
            })
            .children(self.clip_thumbnail((index as u32, 0)).map(|image| {
                gpui::img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover)
            }))
    }

    /// The header's Record button: records another clip into this project.
    pub(super) fn render_record_button(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let editor = theme.editor;
        let ready = self.project_ready() && !self.clip_import_running();
        div()
            .id("editor-record")
            .role(gpui::Role::Button)
            .aria_label(tr::editor::clips::record_new())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .px(px(8.))
            .rounded(px(7.))
            .text_size(px(13.))
            .text_color(Hsla::from(editor.text_1))
            .when(!ready, |button| button.opacity(0.5))
            .when(ready, |button| {
                button
                    .cursor_pointer()
                    .hover(move |style| style.bg(Hsla::from(editor.ctl_hover)))
                    .active(move |style| style.bg(Hsla::from(editor.ctl_active)))
                    .on_click(cx.listener(|this, _, _, cx| this.record_new_clip(cx)))
            })
            .tooltip_show_delay(ui::TOOLTIP_SHOW_DELAY)
            .tooltip(move |_, cx| {
                ui::Tooltip::new(&theme, tr::editor::clips::record_new()).view(cx)
            })
            .child(
                div()
                    .flex_none()
                    .size(px(10.))
                    .rounded_full()
                    .bg(Hsla::from(editor.playhead)),
            )
            .when(!compact, |button| button.child(tr::editor::clips::record()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_piece_of_a_recording_is_found() {
        let timeline: TimelineConfiguration = serde_json::from_value(serde_json::json!({
            "segments": [
                { "recordingSegment": 1, "timescale": 1.0, "start": 0.0, "end": 2.0 },
                { "recordingSegment": 0, "timescale": 1.0, "start": 0.0, "end": 4.0 },
                { "recordingSegment": 1, "timescale": 1.0, "start": 2.0, "end": 5.0 }
            ],
            "zoomSegments": []
        }))
        .unwrap();
        assert_eq!(pieces_of(&timeline, 1), [0, 2]);
        assert_eq!(pieces_of(&timeline, 0), [1]);
        assert!(pieces_of(&timeline, 2).is_empty());
    }
}
