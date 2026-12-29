use cap_project::{CanvasSize, ProjectConfiguration, XY};
use cap_rendering::{ProjectUniforms, RenderOptions};
use gpui::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement as _, Styled, Window, div, point,
    prelude::FluentBuilder, px, svg,
};

use super::EditorWindow;
use crate::{i18n::tr, ui};

const PANEL_WIDTH: f32 = 292.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Horizontal,
    Square,
    Vertical,
}

impl Group {
    const ALL: [Self; 3] = [Self::Horizontal, Self::Square, Self::Vertical];

    fn label(self) -> &'static str {
        match self {
            Self::Horizontal => tr::editor::window::video_size::horizontal(),
            Self::Square => tr::editor::window::video_size::square(),
            Self::Vertical => tr::editor::window::video_size::vertical(),
        }
    }
}

#[derive(Clone, Copy)]
enum Name {
    Plain(&'static str),
    Small(&'static str),
    Large(&'static str),
}

impl Name {
    fn label(self) -> SharedString {
        match self {
            Self::Plain(name) => name.into(),
            Self::Small(ratio) => tr::editor::window::video_size::small(ratio).into(),
            Self::Large(ratio) => tr::editor::window::video_size::large(ratio).into(),
        }
    }
}

/// Every size is one the encoders take as it is, so 600 x 315 is 600 x 316.
const PRESETS: [(Group, Name, u32, u32); 12] = [
    (Group::Horizontal, Name::Plain("AD"), 600, 316),
    (Group::Horizontal, Name::Plain("SD"), 640, 480),
    (Group::Horizontal, Name::Plain("HD"), 1280, 720),
    (Group::Horizontal, Name::Plain("FHD"), 1920, 1080),
    (Group::Horizontal, Name::Plain("2K"), 2048, 1080),
    (Group::Horizontal, Name::Plain("QHD"), 2560, 1440),
    (Group::Horizontal, Name::Plain("4K UHD"), 3840, 2160),
    (Group::Square, Name::Small("1:1"), 600, 600),
    (Group::Square, Name::Large("1:1"), 1080, 1080),
    (Group::Vertical, Name::Small("4:5"), 600, 750),
    (Group::Vertical, Name::Large("4:5"), 1080, 1350),
    (
        Group::Vertical,
        Name::Plain("9:16 (TikTok, Reels, Shorts)"),
        1080,
        1920,
    ),
];

#[derive(Default)]
pub(super) struct CanvasControls {
    open: bool,
    trigger_bounds: ui::SliderTrack,
    fields: Option<[Entity<ui::TextInputState>; 2]>,
    linked: bool,
    /// The size the fields were last written with. A field that was just left
    /// holds a number that is not taken yet, so they are only written again
    /// once the size changes.
    synced: Option<XY<u32>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Width,
    Height,
}

impl Side {
    const ALL: [Self; 2] = [Self::Width, Self::Height];

    fn index(self) -> usize {
        match self {
            Self::Width => 0,
            Self::Height => 1,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Width => tr::editor::window::video_size::width(),
            Self::Height => tr::editor::window::video_size::height(),
        }
    }

    fn of(self, size: XY<u32>) -> u32 {
        match self {
            Self::Width => size.x,
            Self::Height => size.y,
        }
    }
}

/// The size after typing `text` into one of the two fields. `None` when it is
/// not a number or changes nothing.
fn typed_size(current: XY<u32>, side: Side, text: &str, linked: bool) -> Option<XY<u32>> {
    let value = text
        .trim()
        .trim_end_matches("px")
        .trim_end()
        .parse::<u32>()
        .ok()
        .filter(|value| *value > 0 && *value != side.of(current))?;
    let other = |from: u32, to: u32| {
        if linked {
            (f64::from(to) * f64::from(value) / f64::from(from.max(1))).round() as u32
        } else {
            to
        }
    };
    let size = match side {
        Side::Width => XY::new(value, other(current.x, current.y)),
        Side::Height => XY::new(other(current.y, current.x), value),
    };
    Some(CanvasSize::new(size.x, size.y).size())
}

/// Puts the project on another canvas and moves what was placed on the old one
/// along with it.
fn change_canvas(
    project: &mut ProjectConfiguration,
    canvas: Option<CanvasSize>,
    options: Option<&RenderOptions>,
) -> bool {
    if project.canvas_size == canvas && (canvas.is_some() || project.aspect_ratio.is_none()) {
        return false;
    }
    let before = options.map(|options| ProjectUniforms::canvas_placement(options, project));
    project.set_canvas_size(canvas);
    if let (Some(before), Some(options)) = (before, options) {
        let after = ProjectUniforms::canvas_placement(options, project);
        project.refit_overlays(&before, &after);
    }
    true
}

/// What to point out after a change of canvas: blurs hide things, so those
/// come first.
fn canvas_notice(project: &ProjectConfiguration) -> Option<&'static str> {
    if !project.canvas_size.is_some_and(|canvas| canvas.fill) {
        return None;
    }
    let timeline = project.timeline.as_ref()?;
    if !timeline.mask_segments.is_empty() {
        return Some(tr::editor::window::video_size::check_blurs());
    }
    timeline
        .shape_segments
        .iter()
        .any(|shape| {
            let rect = shape.rect();
            rect.x + rect.w <= 0. || rect.y + rect.h <= 0. || rect.x >= 1. || rect.y >= 1.
        })
        .then(tr::editor::window::video_size::shapes_outside)
}

impl EditorWindow {
    pub(crate) fn canvas_render_options(&self) -> Option<RenderOptions> {
        let segment = self.summary()?.recordings.segments.first()?;
        Some(RenderOptions {
            camera_size: segment
                .camera
                .as_ref()
                .map(|camera| XY::new(camera.width, camera.height)),
            screen_size: XY::new(segment.display.width, segment.display.height),
            preserve_screen_alpha: false,
        })
    }

    pub(super) fn canvas_controls_open(&self) -> bool {
        self.canvas_controls.open
    }

    pub(super) fn dismiss_canvas_controls(&mut self) {
        self.canvas_controls.open = false;
        self.canvas_controls.synced = None;
    }

    pub(super) fn close_canvas_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.canvas_controls.open {
            return;
        }
        self.canvas_controls.open = false;
        self.canvas_controls.synced = None;
        self.focus_root(window, cx);
        cx.notify();
    }

    /// The size the fields show: the canvas, or without one the size the
    /// recording's own shape comes to.
    fn shown_canvas_size(&self) -> XY<u32> {
        if let Some(canvas) = self.project.canvas_size {
            return canvas.size();
        }
        self.canvas_render_options()
            .map(|options| ProjectUniforms::get_base_size(&options, &self.project))
            .map_or(XY::new(1920, 1080), |(width, height)| {
                XY::new(width, height)
            })
    }

    fn choose_canvas(
        &mut self,
        canvas: Option<CanvasSize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = self.canvas_render_options();
        let before = self.project.canvas_size;
        self.edit_project("canvas-size", window, cx, move |project| {
            change_canvas(project, canvas, options.as_ref())
        });
        if self.project.canvas_size != before
            && let Some(notice) = canvas_notice(&self.project)
        {
            self.show_notice(notice, window, cx);
        }
        self.sync_canvas_fields(None, cx);
        cx.notify();
        window.refresh();
    }

    fn choose_canvas_size(&mut self, size: XY<u32>, window: &mut Window, cx: &mut Context<Self>) {
        let fill = self.project.canvas_size.is_some_and(|canvas| canvas.fill);
        let canvas = CanvasSize::new(size.x, size.y).with_fill(fill);
        self.choose_canvas(Some(canvas), window, cx);
    }

    fn sync_canvas_fields(&mut self, focused: Option<Side>, cx: &mut Context<Self>) {
        let size = self.shown_canvas_size();
        self.canvas_controls.synced = Some(size);
        let Some(fields) = &self.canvas_controls.fields else {
            return;
        };
        for side in Side::ALL {
            if focused == Some(side) {
                continue;
            }
            let text = side.of(size).to_string();
            fields[side.index()].update(cx, |input, cx| {
                if input.text() != text {
                    input.set_text(text, cx);
                }
            });
        }
    }

    pub(super) fn prepare_canvas_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.canvas_controls.open {
            return;
        }
        if self.canvas_controls.fields.is_none() {
            self.canvas_controls.fields = Some(Side::ALL.map(|side| {
                let input = cx.new(|cx| ui::TextInputState::single_line(window, cx));
                let subscription =
                    cx.subscribe_in(&input, window, move |this, input, event, window, cx| {
                        this.on_canvas_field_event(side, input, event, window, cx);
                    });
                self.push_text_subscription(subscription);
                input
            }));
        }
        if self.canvas_controls.synced == Some(self.shown_canvas_size()) {
            return;
        }
        let focused = self.canvas_controls.fields.as_ref().and_then(|fields| {
            Side::ALL
                .into_iter()
                .find(|side| fields[side.index()].read(cx).is_focused(window))
        });
        self.sync_canvas_fields(focused, cx);
    }

    fn on_canvas_field_event(
        &mut self,
        side: Side,
        input: &Entity<ui::TextInputState>,
        event: &ui::TextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ui::TextInputEvent::Changed => {}
            ui::TextInputEvent::Confirmed | ui::TextInputEvent::Blurred => {
                if !self.canvas_controls.open {
                    return;
                }
                let typed = input.read(cx).text().to_owned();
                match typed_size(
                    self.shown_canvas_size(),
                    side,
                    &typed,
                    self.canvas_controls.linked,
                ) {
                    Some(size) => self.choose_canvas_size(size, window, cx),
                    None => self.sync_canvas_fields(None, cx),
                }
            }
            ui::TextInputEvent::Cancelled => self.close_canvas_controls(window, cx),
        }
    }

    fn canvas_button_label(&self) -> SharedString {
        let project = self
            .preparing_seed
            .as_ref()
            .map_or(&self.project, |seed| &seed.project);
        match project.canvas_size {
            Some(canvas) => size_label(canvas.size()),
            None => Self::aspect_ratio_label(project.aspect_ratio.as_ref()).into(),
        }
    }

    pub(super) fn render_canvas_button(
        &self,
        labelled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let bounds = self.canvas_controls.trigger_bounds.clone();
        div()
            .relative()
            .flex_none()
            .child(
                ui::EditorButton::plain(&self.theme, "aspect-ratio")
                    .text(&self.theme)
                    .left_icon("icons/layout.svg")
                    .right_icon("icons/chevron-down.svg")
                    .when(labelled, |button| button.label(self.canvas_button_label()))
                    .tooltip(&self.theme, tr::editor::window::video_size::heading())
                    .disabled(!self.project_ready())
                    .pressed(self.canvas_controls.open)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.canvas_controls.open {
                            this.close_canvas_controls(window, cx);
                            return;
                        }
                        this.dismiss_frame_controls(cx);
                        this.focus_root(window, cx);
                        this.toolbar_menu = None;
                        this.add_track = None;
                        this.canvas_controls.open = true;
                        cx.notify();
                    })),
            )
            .child(
                gpui::canvas(move |rect, _, _| bounds.set(Some(rect)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
    }

    fn canvas_row(
        &self,
        id: usize,
        label: SharedString,
        detail: SharedString,
        selected: bool,
        canvas: Option<XY<u32>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = self.theme;
        div()
            .id(("canvas-size", id))
            .tab_index(0)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(26.))
            .px(px(8.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(|row| row.bg(theme.gray(3)))
            .focus_visible(|row| row.bg(theme.gray(3)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .size(px(14.))
                    .when(selected, |mark| {
                        mark.child(
                            svg()
                                .path("icons/check.svg")
                                .size(px(14.))
                                .text_color(theme.blue_9),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(theme.gray(12))
                    .child(label),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(theme.editor.text_3)
                    .child(detail),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus_root(window, cx);
                match canvas {
                    Some(size) => this.choose_canvas_size(size, window, cx),
                    None => this.choose_canvas(None, window, cx),
                }
            }))
    }

    fn render_canvas_size_fields(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let theme = self.theme;
        let fields = self.canvas_controls.fields.as_ref()?;
        let field = |side: Side| {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.editor.text_3)
                        .child(side.label()),
                )
                .child(
                    ui::TextInput::plain(
                        &theme,
                        ("canvas-side", side.index()),
                        &fields[side.index()],
                    )
                    .height(px(30.))
                    .radius(px(8.))
                    .bg(theme.gray(2)),
                )
        };
        let linked = self.canvas_controls.linked;
        Some(
            div()
                .flex()
                .items_end()
                .gap(px(6.))
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "tab" && this.step_canvas_field(window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .child(field(Side::Width))
                .child(
                    ui::EditorButton::plain(&theme, "canvas-link")
                        .text(&theme)
                        .left_icon(if linked {
                            "icons/lock.svg"
                        } else {
                            "icons/lock-open.svg"
                        })
                        .tooltip(
                            &theme,
                            if linked {
                                tr::editor::window::video_size::unlock_ratio()
                            } else {
                                tr::editor::window::video_size::lock_ratio()
                            },
                        )
                        .pressed(linked)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.canvas_controls.linked = !this.canvas_controls.linked;
                            cx.notify();
                        })),
                )
                .child(field(Side::Height)),
        )
    }

    pub(super) fn render_canvas_controls(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.canvas_controls.open {
            return None;
        }
        let bounds = self.canvas_controls.trigger_bounds.get()?;
        let theme = self.theme;
        let canvas = self.project.canvas_size;
        let size = canvas.map(|canvas| canvas.size());
        let fill = canvas.is_some_and(|canvas| canvas.fill);
        let preset = PRESETS
            .iter()
            .position(|(_, _, width, height)| size == Some(XY::new(*width, *height)));
        let mut rows = div().flex().flex_col().p(px(6.)).child(self.canvas_row(
            PRESETS.len(),
            tr::editor::window::video_size::auto().into(),
            SharedString::default(),
            canvas.is_none() && self.project.aspect_ratio.is_none(),
            None,
            cx,
        ));
        for group in Group::ALL {
            rows = rows.child(
                div()
                    .px(px(8.))
                    .pt(px(8.))
                    .pb(px(2.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.editor.text_3)
                    .child(group.label()),
            );
            for (index, (_, name, width, height)) in PRESETS
                .iter()
                .enumerate()
                .filter(|(_, (of, ..))| *of == group)
            {
                let size = XY::new(*width, *height);
                rows = rows.child(self.canvas_row(
                    index,
                    name.label(),
                    size_label(size),
                    preset == Some(index),
                    Some(size),
                    cx,
                ));
            }
        }
        let footer = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(10.))
            .p(px(12.))
            .border_t_1()
            .border_color(theme.gray(3))
            .children(self.render_canvas_size_fields(cx))
            .when(canvas.is_some(), |footer| {
                footer
                    .child(
                        ui::SegmentedControl::editor(
                            &theme,
                            "canvas-fit",
                            vec![
                                ui::SegmentOption::new(
                                    tr::editor::window::video_size::fit(),
                                    !fill,
                                ),
                                ui::SegmentOption::new(
                                    tr::editor::window::video_size::fill(),
                                    fill,
                                ),
                            ],
                        )
                        .stretch()
                        .item_height(px(26.))
                        .on_select(cx.listener(
                            |this, index: &usize, window, cx| {
                                let canvas = this
                                    .project
                                    .canvas_size
                                    .map(|canvas| canvas.with_fill(*index == 1));
                                this.focus_root(window, cx);
                                this.choose_canvas(canvas, window, cx);
                            },
                        )),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.editor.text_3)
                            .child(if fill {
                                tr::editor::window::video_size::fill_hint()
                            } else {
                                tr::editor::window::video_size::fit_hint()
                            }),
                    )
            });
        let viewport = window.viewport_size();
        let panel = div()
            .id("canvas-popover")
            .occlude()
            .flex()
            .flex_col()
            .w(px(PANEL_WIDTH).min(viewport.width - px(24.)))
            .max_h(viewport.height - px(24.))
            .rounded(px(12.))
            .border_1()
            .border_color(theme.editor.pop_line())
            .bg(theme.editor.pop_bg())
            .shadow(theme.editor.pop_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("canvas-popover-sizes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(rows),
            )
            .child(footer);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(
                    div()
                        .id("canvas-backdrop")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.commit_canvas_fields(window, cx);
                                this.close_canvas_controls(window, cx);
                                cx.stop_propagation();
                            }),
                        ),
                )
                .child(
                    gpui::anchored()
                        .anchor(gpui::Anchor::TopLeft)
                        .position(point(bounds.left(), bounds.bottom() + px(8.)))
                        .snap_to_window_with_margin(px(12.))
                        .child(panel),
                )
                .into_any_element(),
        )
    }

    /// Tab goes from one field to the other. Leaving a field takes its number.
    fn step_canvas_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(fields) = self.canvas_controls.fields.clone() else {
            return false;
        };
        let Some(side) = Side::ALL
            .into_iter()
            .find(|side| fields[side.index()].read(cx).is_focused(window))
        else {
            return false;
        };
        fields[1 - side.index()].update(cx, |input, cx| input.focus_and_select_all(window, cx));
        true
    }

    /// Takes the number still being typed when a click outside closes the
    /// panel, which hides the field before it can report losing focus.
    fn commit_canvas_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = self.canvas_controls.fields.clone() else {
            return;
        };
        for side in Side::ALL {
            let input = &fields[side.index()];
            if input.read(cx).is_focused(window) {
                self.on_canvas_field_event(side, input, &ui::TextInputEvent::Blurred, window, cx);
            }
        }
    }
}

fn size_label(size: XY<u32>) -> SharedString {
    format!("{} × {}", size.x, size.y).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide() -> RenderOptions {
        RenderOptions {
            camera_size: None,
            screen_size: XY::new(1920, 1080),
            preserve_screen_alpha: false,
        }
    }

    #[test]
    fn every_preset_is_a_size_the_encoders_take() {
        for (group, name, width, height) in PRESETS {
            let size = CanvasSize::new(width, height).size();
            assert_eq!(size, XY::new(width, height), "{}", name.label());
            let expected = match width.cmp(&height) {
                std::cmp::Ordering::Greater => Group::Horizontal,
                std::cmp::Ordering::Equal => Group::Square,
                std::cmp::Ordering::Less => Group::Vertical,
            };
            assert_eq!(group, expected, "{}", name.label());
        }
    }

    #[test]
    fn a_typed_side_brings_the_other_along_only_when_linked() {
        let current = XY::new(1920, 1080);
        let typed = |side, text, linked| typed_size(current, side, text, linked);
        assert_eq!(typed(Side::Width, "1080", false), Some(XY::new(1080, 1080)));
        assert_eq!(
            typed(Side::Width, "1280 px", true),
            Some(XY::new(1280, 720))
        );
        assert_eq!(typed(Side::Height, "540", true), Some(XY::new(960, 540)));
        assert_eq!(
            typed(Side::Height, "1081", false),
            Some(XY::new(1920, 1082))
        );
        for text in ["", "wide", "0", "-5", "1920"] {
            assert_eq!(typed(Side::Width, text, true), None, "{text}");
        }
    }

    #[test]
    fn going_vertical_moves_shapes_with_the_recording_and_auto_puts_them_back() {
        let mut project = ProjectConfiguration::default();
        let mut timeline: cap_project::TimelineConfiguration =
            serde_json::from_value(serde_json::json!({ "segments": [], "zoomSegments": [] }))
                .unwrap();
        timeline.shape_segments.push(cap_project::ShapeSegment {
            from: XY::new(0., 0.),
            to: XY::new(0.1, 0.1),
            ..Default::default()
        });
        project.timeline = Some(timeline);
        let from = |project: &ProjectConfiguration| {
            project.timeline.as_ref().unwrap().shape_segments[0].from
        };
        let options = wide();
        let vertical = CanvasSize::new(1080, 1920);
        assert!(change_canvas(&mut project, Some(vertical), Some(&options)));
        assert!(!change_canvas(&mut project, Some(vertical), Some(&options)));
        assert!((from(&project).y - 0.3418).abs() < 1e-3);
        assert_eq!(canvas_notice(&project), None);

        let filled = vertical.with_fill(true);
        assert!(change_canvas(&mut project, Some(filled), Some(&options)));
        assert!(from(&project).x < -1.);
        assert_eq!(
            canvas_notice(&project),
            Some(tr::editor::window::video_size::shapes_outside())
        );

        assert!(change_canvas(&mut project, None, Some(&options)));
        assert!(project.aspect_ratio.is_none());
        assert!(from(&project).x.abs() < 1e-6 && from(&project).y.abs() < 1e-6);
    }
}
