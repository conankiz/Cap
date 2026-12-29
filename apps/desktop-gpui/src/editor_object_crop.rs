//! Cropping one object on the canvas: the selected image, or the selected
//! clips' picture. The whole-video crop is [`crate::editor_crop`].

use cap_project::{EdgeCrop, MIN_CROP_VISIBLE, ProjectConfiguration, XY};
use gpui::{
    AnyElement, Context, CursorStyle, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, SharedString, Styled, Window,
    div, px,
};

use crate::editor_canvas::{CanvasSelection, NormRect, norm_rect, rotate_point};
use crate::editor_edits::Selection;
use crate::i18n::tr;
use crate::ui;
use crate::{editor_timeline::TrackKind, editor_window::EditorWindow};

const HANDLE: f64 = 14.;
/// How near a side, in canvas pixels, a press takes hold of it.
const EDGE_REACH: f64 = 6.;
/// The least of the object, in canvas pixels, a drag leaves visible.
const LEAST_VISIBLE_PX: f64 = 16.;

#[derive(Default)]
pub(crate) struct ObjectCrop {
    pub(crate) drag: Option<ObjectCropDrag>,
}

#[derive(Clone)]
pub(crate) struct ObjectCropDrag {
    /// The side or corner held, -1, 0 or 1 on each axis. The middle moves the
    /// visible part over the object.
    direction: (i8, i8),
    view: CropView,
    down: Point<Pixels>,
    moved: bool,
}

/// The object being cropped, as it lies on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CropView {
    /// The whole object before its crop, normalised to the canvas.
    full: NormRect,
    rotation: f64,
    flips: (bool, bool),
    /// The crop as seen, with the object's flips applied.
    crop: EdgeCrop,
}

impl CropView {
    /// How much of each side lies off the canvas, where no handle can be
    /// reached, in [`EdgeCrop`]'s order.
    fn beyond_canvas(&self) -> EdgeCrop {
        if self.rotation.rem_euclid(360.) > 0.01 {
            return EdgeCrop::default();
        }
        let axis = |start: f64, side: f64| {
            let side = side.max(1e-9);
            let most = 1. - MIN_CROP_VISIBLE;
            (
                (-start / side).clamp(0., most),
                ((start + side - 1.) / side).clamp(0., most),
            )
        };
        let (left, right) = axis(self.full.x, self.full.w);
        let (top, bottom) = axis(self.full.y, self.full.h);
        EdgeCrop {
            left,
            top,
            right,
            bottom,
        }
    }

    /// The visible part's edges as far as they can be seen on the canvas,
    /// `[x0, y0, x1, y1]` across the object.
    fn shown(&self) -> [f64; 4] {
        let beyond = self.beyond_canvas();
        EdgeCrop {
            left: self.crop.left.max(beyond.left),
            top: self.crop.top.max(beyond.top),
            right: self.crop.right.max(beyond.right),
            bottom: self.crop.bottom.max(beyond.bottom),
        }
        .visible()
    }

    /// A point of the object, 0 to 1 across it, in canvas pixels.
    fn point(&self, at: (f64, f64), canvas: (f64, f64)) -> (f64, f64) {
        let offset = rotate_point(
            (
                (at.0 - 0.5) * self.full.w * canvas.0,
                (at.1 - 0.5) * self.full.h * canvas.1,
            ),
            self.rotation,
        );
        (
            (self.full.x + self.full.w / 2.) * canvas.0 + offset.0,
            (self.full.y + self.full.h / 2.) * canvas.1 + offset.1,
        )
    }

    fn corners(&self, [x0, y0, x1, y1]: [f64; 4], canvas: (f64, f64)) -> [(f64, f64); 4] {
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|at| self.point(at, canvas))
    }

    /// Canvas pixels as a distance across the object.
    fn across(&self, delta: (f64, f64), canvas: (f64, f64)) -> (f64, f64) {
        let delta = rotate_point(delta, -self.rotation);
        (
            delta.0 / (self.full.w * canvas.0).max(1.),
            delta.1 / (self.full.h * canvas.1).max(1.),
        )
    }

    /// Whether a canvas point is within `edges` of the object.
    fn contains(&self, [x0, y0, x1, y1]: [f64; 4], point: (f64, f64), canvas: (f64, f64)) -> bool {
        let middle = self.point((0.5, 0.5), canvas);
        let (x, y) = self.across((point.0 - middle.0, point.1 - middle.1), canvas);
        (x0..=x1).contains(&(x + 0.5)) && (y0..=y1).contains(&(y + 0.5))
    }

    /// What a press at a canvas point takes hold of: a side anywhere along
    /// its length, the visible part, or nothing.
    fn held_at(&self, point: (f64, f64), canvas: (f64, f64)) -> Option<(i8, i8)> {
        let middle = self.point((0.5, 0.5), canvas);
        let (x, y) = self.across((point.0 - middle.0, point.1 - middle.1), canvas);
        let axis = |at: f64, low: f64, high: f64, side: f64| {
            let reach = EDGE_REACH / side.max(1.);
            let at = at + 0.5;
            if at < low - reach || at > high + reach {
                None
            } else if (at - low).abs() <= reach {
                Some(-1)
            } else if (at - high).abs() <= reach {
                Some(1)
            } else {
                Some(0)
            }
        };
        let [x0, y0, x1, y1] = self.shown();
        Some((
            axis(x, x0, x1, self.full.w * canvas.0)?,
            axis(y, y0, y1, self.full.h * canvas.1)?,
        ))
    }

    /// The crop after the held handle has been dragged by `delta` canvas
    /// pixels.
    fn dragged(&self, direction: (i8, i8), delta: (f64, f64), canvas: (f64, f64)) -> EdgeCrop {
        let (dx, dy) = self.across(delta, canvas);
        let beyond = self.beyond_canvas();
        let axis = |low: f64, high: f64, off: (f64, f64), direction: i8, delta: f64, side: f64| {
            let least = (LEAST_VISIBLE_PX / side.max(1.)).clamp(MIN_CROP_VISIBLE, 1.);
            // Reaching the canvas's edge restores what lies past it.
            let edge = |held: f64, off: f64, moved: f64, other: f64| {
                let next = held.max(off) + moved;
                if next <= off {
                    0.
                } else {
                    next.min((1. - other - least).max(0.))
                }
            };
            match direction {
                -1 => (edge(low, off.0, delta, high), high),
                1 => (low, edge(high, off.1, -delta, low)),
                _ => (low, high),
            }
        };
        let crop = self.crop;
        if direction == (0, 0) {
            let dx = dx.clamp(-crop.left, crop.right);
            let dy = dy.clamp(-crop.top, crop.bottom);
            return EdgeCrop {
                left: crop.left + dx,
                top: crop.top + dy,
                right: crop.right - dx,
                bottom: crop.bottom - dy,
            };
        }
        let (left, right) = axis(
            crop.left,
            crop.right,
            (beyond.left, beyond.right),
            direction.0,
            dx,
            self.full.w * canvas.0,
        );
        let (top, bottom) = axis(
            crop.top,
            crop.bottom,
            (beyond.top, beyond.bottom),
            direction.1,
            dy,
            self.full.h * canvas.1,
        );
        EdgeCrop {
            left,
            top,
            right,
            bottom,
        }
    }
}

/// Crops the selected images or clips. Returns whether anything changed.
pub(crate) fn set_object_crop(
    project: &mut ProjectConfiguration,
    selection: &Selection,
    crop: Option<EdgeCrop>,
    canvas: XY<f64>,
) -> bool {
    let crop = crop.and_then(EdgeCrop::sanitized);
    let Some(timeline) = project.timeline.as_mut() else {
        return false;
    };
    let mut changed = false;
    for index in &selection.indices {
        match selection.track {
            TrackKind::Clip => {
                if let Some(clip) = timeline.segments.get_mut(*index)
                    && clip.crop != crop
                {
                    clip.crop = crop;
                    changed = true;
                }
            }
            TrackKind::Image => {
                if let Some(image) = timeline.image_segments.get_mut(*index)
                    && image.active_crop() != crop
                {
                    image.set_crop(crop, canvas);
                    changed = true;
                }
            }
            _ => {}
        }
    }
    changed
}

impl EditorWindow {
    fn canvas_pixels(&self) -> XY<f64> {
        self.frame_layout.map_or(XY::new(1920., 1080.), |layout| {
            XY::new(
                f64::from(layout.output_size[0]).max(1.),
                f64::from(layout.output_size[1]).max(1.),
            )
        })
    }

    /// The selection a crop would act on: one image, or any clips.
    fn croppable_selection(&self) -> Option<&Selection> {
        let timeline = self.project.timeline.as_ref()?;
        self.selection.as_ref().filter(|selection| {
            !selection.indices.is_empty()
                && match selection.track {
                    TrackKind::Image => {
                        selection.indices.len() == 1
                            && selection.indices[0] < timeline.image_segments.len()
                    }
                    TrackKind::Clip => selection
                        .indices
                        .iter()
                        .all(|index| *index < timeline.segments.len()),
                    _ => false,
                }
        })
    }

    /// The selected clip under `time`.
    fn cropped_clip_at(&self, selection: &Selection, time: f64) -> Option<usize> {
        selection.indices.iter().copied().find(|index| {
            self.timeline
                .clips
                .get(*index)
                .is_some_and(|clip| time >= clip.start && time < clip.end)
        })
    }

    fn object_crop_view(&self) -> Option<CropView> {
        let time = self.preview_or_playhead();
        let layout = self.frame_layout.as_ref()?;
        let selection = self.croppable_selection()?;
        let timeline = self.project.timeline.as_ref()?;
        if selection.track == TrackKind::Image {
            let image = timeline.image_segments.get(*selection.indices.first()?)?;
            if !image.is_active_at(time) {
                return None;
            }
            let (center, size) = image.uncropped_placement(self.canvas_pixels());
            let flips = (image.flip_x, image.flip_y);
            return Some(CropView {
                full: NormRect {
                    x: center.x - size.x / 2.,
                    y: center.y - size.y / 2.,
                    w: size.x,
                    h: size.y,
                },
                rotation: f64::from(image.rotation),
                flips,
                crop: image
                    .active_crop()
                    .unwrap_or_default()
                    .flipped(flips.0, flips.1),
            });
        }
        let clip = timeline
            .segments
            .get(self.cropped_clip_at(selection, time)?)?;
        Some(CropView {
            full: norm_rect(layout.clip_frame, layout),
            rotation: 0.,
            flips: (false, false),
            crop: clip.active_crop().unwrap_or_default(),
        })
    }

    pub(crate) fn object_crop_active(&self) -> bool {
        self.object_crop.is_some()
    }

    /// The toolbar's Crop: the selected image or clip, and the whole video
    /// when neither is selected.
    pub(crate) fn toggle_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.object_crop_active() {
            self.end_object_crop(window, cx);
            return;
        }
        if self.croppable_selection().is_none()
            && self.selection.is_none()
            && self.canvas_selection == Some(CanvasSelection::Display)
        {
            let time = self.preview_or_playhead();
            let under = self
                .timeline
                .clips
                .iter()
                .position(|clip| time >= clip.start && time < clip.end);
            if let Some(index) = under {
                self.set_selection(Some(Selection::single(TrackKind::Clip, index)), cx);
            }
        }
        if !self.begin_object_crop(window, cx) {
            self.open_crop(window, cx);
        }
    }

    pub(crate) fn crop_clip(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selection.as_ref().is_some_and(|selection| {
            selection.track == TrackKind::Clip && selection.indices.contains(&index)
        });
        if !selected {
            self.set_selection(Some(Selection::single(TrackKind::Clip, index)), cx);
        }
        self.begin_object_crop(window, cx);
        cx.notify();
    }

    /// Whether a clip has a picture to crop.
    pub(crate) fn clip_croppable(&self, index: usize) -> bool {
        !self.track_locked(TrackKind::Clip, 0)
            && self
                .timeline
                .clips
                .get(index)
                .is_some_and(|clip| !self.blank_canvas_at((clip.start + clip.end) / 2.))
    }

    pub(crate) fn begin_object_crop(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(selection) = self.croppable_selection().cloned() else {
            return false;
        };
        let time = self.preview_or_playhead();
        let seek = match selection.track {
            TrackKind::Image => self
                .project
                .timeline
                .as_ref()
                .and_then(|timeline| timeline.image_segments.get(selection.indices[0]))
                .filter(|image| !image.is_active_at(time))
                .map(|image| image.start),
            _ => {
                if !selection
                    .indices
                    .iter()
                    .all(|index| self.clip_croppable(*index))
                {
                    return false;
                }
                match self.cropped_clip_at(&selection, time) {
                    Some(_) => None,
                    None => self
                        .timeline
                        .clips
                        .get(selection.indices[0])
                        .map(|clip| (clip.start + 0.1).min((clip.start + clip.end) / 2.)),
                }
            }
        };
        self.end_field_edit(cx);
        self.close_color_picker(cx);
        self.dismiss_frame_controls(cx);
        self.canvas_mouse_up(window, cx);
        if self.playing {
            self.toggle_play_from_crop(cx);
        }
        if let Some(time) = seek {
            self.view.preview_time = None;
            self.seek_to_time(time, cx);
        }
        self.object_crop = Some(ObjectCrop::default());
        self.publish_project();
        cx.notify();
        window.refresh();
        true
    }

    pub(crate) fn end_object_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.object_crop_up(window, cx);
        self.drop_object_crop(cx);
        window.refresh();
    }

    /// Leaves the crop mode when what it was cropping is no longer selected.
    pub(crate) fn drop_object_crop(&mut self, cx: &mut Context<Self>) {
        let Some(mode) = self.object_crop.take() else {
            return;
        };
        if mode.drag.is_some() {
            self.history.resume(&self.project);
        }
        self.publish_project();
        cx.notify();
    }

    fn reset_object_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.object_crop_up(window, cx);
        self.clear_selected_crop(window, cx);
    }

    pub(crate) fn clear_selected_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let canvas = self.canvas_pixels();
        let Some(selection) = self.croppable_selection().cloned() else {
            return;
        };
        if set_object_crop(&mut self.project, &selection, None, canvas) {
            self.project_changed(window, cx);
            self.note_edit("crop-reset", Some(selection.track));
        }
    }

    /// While cropping, the preview shows the whole object; the part that will
    /// go is dimmed over it.
    pub(crate) fn preview_uncropped(&self, config: &mut ProjectConfiguration) {
        if !self.object_crop_active() {
            return;
        }
        if let Some(selection) = self.croppable_selection() {
            set_object_crop(config, selection, None, self.canvas_pixels());
        }
    }

    pub(crate) fn object_crop_down(
        &mut self,
        direction: (i8, i8),
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.object_crop_view() else {
            return;
        };
        self.object_crop_up(window, cx);
        let Some(mode) = self.object_crop.as_mut() else {
            return;
        };
        mode.drag = Some(ObjectCropDrag {
            direction,
            view,
            down: event.position,
            moved: false,
        });
        self.history.pause();
        cx.notify();
        window.refresh();
    }

    pub(crate) fn object_crop_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(bounds) = self.canvas_bounds() else {
            return;
        };
        let Some(drag) = self
            .object_crop
            .as_mut()
            .and_then(|mode| mode.drag.as_mut())
        else {
            return;
        };
        let delta = (
            f64::from(f32::from(event.position.x - drag.down.x)),
            f64::from(f32::from(event.position.y - drag.down.y)),
        );
        if !drag.moved && delta.0.hypot(delta.1) < 2. {
            return;
        }
        drag.moved = true;
        let canvas = (
            f64::from(f32::from(bounds.size.width)),
            f64::from(f32::from(bounds.size.height)),
        );
        let view = drag.view;
        let crop = view
            .dragged(drag.direction, delta, canvas)
            .flipped(view.flips.0, view.flips.1);
        let pixels = self.canvas_pixels();
        let Some(selection) = self.croppable_selection().cloned() else {
            return;
        };
        if set_object_crop(&mut self.project, &selection, Some(crop), pixels) {
            self.project_changed_live(cx);
        }
    }

    pub(crate) fn object_crop_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.object_crop.as_mut().and_then(|mode| mode.drag.take()) else {
            return;
        };
        self.history.resume(&self.project);
        if drag.moved {
            self.schedule_save(window, cx);
            let track = self.selection.as_ref().map(|selection| selection.track);
            self.note_edit("object-crop", track);
        }
        cx.notify();
    }

    /// Escape and Enter leave the crop; the arrows must not move what is
    /// being cropped.
    pub(crate) fn object_crop_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.object_crop_active() || ui::text_input_has_focus(window, cx) {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" | "enter" => {
                if !event.is_held {
                    self.end_object_crop(window, cx);
                }
                true
            }
            "left" | "right" | "up" | "down" => true,
            _ => false,
        }
    }

    pub(crate) fn render_object_crop_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.object_crop.as_ref()?;
        if self.playing || self.crop.is_some() {
            return None;
        }
        let view = self.object_crop_view()?;
        let player = self.player_frame_rect.get()?;
        let canvas = (
            f64::from(f32::from(player.frame.size.width)),
            f64::from(f32::from(player.frame.size.height)),
        );
        let shown = view.shown();
        let outer = view.corners([0., 0., 1., 1.], canvas);
        let inner = view.corners(view.crop.visible(), canvas);
        let seen = view.corners(shown, canvas);
        let accent = Hsla::from(self.theme.blue_9);
        let mut layer = div()
            .id("object-crop")
            .absolute()
            .left(player.frame.origin.x - player.container.origin.x)
            .top(player.frame.origin.y - player.container.origin.y)
            .w(player.frame.size.width)
            .h(player.frame.size.height)
            .overflow_hidden()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let Some(bounds) = this.canvas_bounds() else {
                        return;
                    };
                    let point = (
                        f64::from(f32::from(event.position.x - bounds.origin.x)),
                        f64::from(f32::from(event.position.y - bounds.origin.y)),
                    );
                    if let Some(direction) = view.held_at(point, canvas) {
                        this.object_crop_down(direction, event, window, cx);
                    } else if !view.contains([0., 0., 1., 1.], point, canvas) {
                        this.end_object_crop(window, cx);
                    }
                }),
            )
            .child(
                gpui::canvas(
                    |bounds, _, _| bounds,
                    move |_, bounds, window, _| {
                        let at = |(x, y): (f64, f64)| {
                            gpui::point(
                                bounds.origin.x + px(x as f32),
                                bounds.origin.y + px(y as f32),
                            )
                        };
                        let shade = gpui::hsla(0., 0., 0., 0.6);
                        for side in 0..4 {
                            let next = (side + 1) % 4;
                            let mut path = gpui::PathBuilder::fill();
                            path.move_to(at(outer[side]));
                            path.line_to(at(outer[next]));
                            path.line_to(at(inner[next]));
                            path.line_to(at(inner[side]));
                            path.close();
                            if let Ok(path) = path.build() {
                                window.paint_path(path, shade);
                            }
                        }
                        for (corners, width, color) in
                            [(outer, 1., gpui::hsla(0., 0., 1., 0.7)), (seen, 2., accent)]
                        {
                            let mut path = gpui::PathBuilder::stroke(px(width));
                            path.move_to(at(corners[0]));
                            for corner in &corners[1..] {
                                path.line_to(at(*corner));
                            }
                            path.close();
                            if let Ok(path) = path.build() {
                                window.paint_path(path, color);
                            }
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        let turned = view.rotation.rem_euclid(180.) > 45. && view.rotation.rem_euclid(180.) < 135.;
        for (dir_x, dir_y) in [
            (0_i8, -1_i8),
            (1, 0),
            (0, 1),
            (-1, 0),
            (-1, -1),
            (1, -1),
            (1, 1),
            (-1, 1),
        ] {
            let along = |direction: i8, low: f64, high: f64| match direction {
                -1 => low,
                1 => high,
                _ => (low + high) / 2.,
            };
            let (x, y) = view.point(
                (
                    along(dir_x, shown[0], shown[2]),
                    along(dir_y, shown[1], shown[3]),
                ),
                canvas,
            );
            let inside = |value: f64, side: f64| {
                (value - HANDLE / 2.).clamp(0., (side - HANDLE).max(0.)) as f32
            };
            let cursor = match (dir_x, dir_y) {
                (0, _) if turned => CursorStyle::ResizeLeftRight,
                (0, _) => CursorStyle::ResizeUpDown,
                (_, 0) if turned => CursorStyle::ResizeUpDown,
                (_, 0) => CursorStyle::ResizeLeftRight,
                (x, y) if (x == y) != turned => CursorStyle::ResizeUpLeftDownRight,
                _ => CursorStyle::ResizeUpRightDownLeft,
            };
            layer = layer.child(
                div()
                    .id(SharedString::from(format!("object-crop-{dir_x}-{dir_y}")))
                    .absolute()
                    .left(px(inside(x, canvas.0)))
                    .top(px(inside(y, canvas.1)))
                    .size(px(HANDLE as f32))
                    .rounded(px(3.))
                    .border_2()
                    .border_color(accent)
                    .bg(gpui::white())
                    .cursor(cursor)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.object_crop_down((dir_x, dir_y), event, window, cx);
                        }),
                    ),
            );
        }
        Some(layer.into_any_element())
    }

    /// The toolbar's left cluster while an object is being cropped.
    pub(crate) fn render_object_crop_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let cropped = self
            .croppable_selection()
            .zip(self.project.timeline.as_ref())
            .is_some_and(|(selection, timeline)| {
                selection.indices.iter().any(|index| match selection.track {
                    TrackKind::Image => timeline.image_segments[*index].active_crop().is_some(),
                    _ => timeline.segments[*index].active_crop().is_some(),
                })
            });
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .flex_none()
            .child(
                ui::EditorButton::plain(&theme, "object-crop-done")
                    .text(&theme)
                    .left_icon("icons/crop.svg")
                    .label(tr::editor::object_crop::done())
                    .tooltip(&theme, tr::editor::object_crop::help())
                    .pressed(true)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.end_object_crop(window, cx);
                    })),
            )
            .child(
                ui::EditorButton::plain(&theme, "object-crop-reset")
                    .text(&theme)
                    .label(tr::editor::object_crop::reset())
                    .disabled(!cropped)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.reset_object_crop(window, cx);
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: (f64, f64) = (400., 200.);

    fn view(full: NormRect, crop: EdgeCrop) -> CropView {
        CropView {
            full,
            rotation: 0.,
            flips: (false, false),
            crop,
        }
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NormRect {
        NormRect { x, y, w, h }
    }

    fn sides(crop: EdgeCrop) -> [f64; 4] {
        [crop.left, crop.top, crop.right, crop.bottom].map(|side| (side * 1e6).round() / 1e6)
    }

    #[test]
    fn each_handle_only_moves_its_own_sides() {
        let start = view(rect(0.25, 0.25, 0.5, 0.5), EdgeCrop::default());
        let drag = |direction, delta| sides(start.dragged(direction, delta, CANVAS));
        assert_eq!(drag((-1, 0), (50., 30.)), [0.25, 0., 0., 0.]);
        assert_eq!(drag((1, 0), (-50., 30.)), [0., 0., 0.25, 0.]);
        assert_eq!(drag((0, -1), (50., 30.)), [0., 0.3, 0., 0.]);
        assert_eq!(drag((0, 1), (50., -30.)), [0., 0., 0., 0.3]);
        assert_eq!(drag((1, 1), (-50., -30.)), [0., 0., 0.25, 0.3]);
        assert_eq!(drag((-1, 0), (-500., 0.)), [0.; 4]);
        assert_eq!(drag((-1, 0), (500., 0.)), [0.92, 0., 0., 0.]);
    }

    #[test]
    fn dragging_the_middle_moves_the_visible_part_over_the_object() {
        let crop = EdgeCrop {
            left: 0.2,
            top: 0.,
            right: 0.3,
            bottom: 0.,
        };
        let start = view(rect(0.25, 0.25, 0.5, 0.5), crop);
        assert_eq!(
            sides(start.dragged((0, 0), (20., 20.), CANVAS)),
            [0.3, 0., 0.2, 0.]
        );
        assert_eq!(
            sides(start.dragged((0, 0), (900., 0.), CANVAS)),
            [0.5, 0., 0., 0.]
        );
    }

    #[test]
    fn a_side_off_the_canvas_is_cropped_from_where_its_handle_shows() {
        let start = view(rect(-0.5, 0., 2., 1.), EdgeCrop::default());
        assert_eq!(
            start.shown().map(|edge| (edge * 100.).round()),
            [25., 0., 75., 100.]
        );
        assert_eq!(
            sides(start.dragged((-1, 0), (80., 0.), CANVAS)),
            [0.35, 0., 0., 0.]
        );
        assert_eq!(sides(start.dragged((-1, 0), (-5., 0.), CANVAS)), [0.; 4]);
    }

    #[test]
    fn a_side_can_be_held_anywhere_along_it() {
        let crop = EdgeCrop {
            left: 0.2,
            ..Default::default()
        };
        let start = view(rect(0.25, 0.25, 0.5, 0.5), crop);
        let at = |x, y| start.held_at((x, y), CANVAS);
        assert_eq!(at(142., 70.), Some((-1, 0)));
        assert_eq!(at(180., 52.), Some((0, -1)));
        assert_eq!(at(302., 148.), Some((1, 1)));
        assert_eq!(at(200., 100.), Some((0, 0)));
        assert_eq!(at(120., 100.), None);
    }

    #[test]
    fn a_turned_image_crops_along_its_own_sides() {
        let mut start = view(rect(0.25, 0.25, 0.5, 0.5), EdgeCrop::default());
        start.rotation = 90.;
        let cropped = start.dragged((-1, 0), (0., 50.), CANVAS);
        assert_eq!(sides(cropped), [0.25, 0., 0., 0.]);
        assert!(start.contains([0., 0., 1., 1.], (200., 190.), CANVAS));
        assert!(!start.contains([0., 0., 1., 1.], (290., 100.), CANVAS));
    }
}
