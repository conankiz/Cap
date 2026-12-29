use serde::{Deserialize, Deserializer, Serialize};
use specta::Type;

use crate::{AspectRatio, ProjectConfiguration, TextLayout, XY};

pub const MIN_CANVAS_SIDE: u32 = 64;
/// The largest side every H.264 encoder Cap ships with accepts.
pub const MAX_CANVAS_SIDE: u32 = 4096;

pub const MIN_DISPLAY_SCALE: f64 = 0.1;
pub const MAX_DISPLAY_SCALE: f64 = 8.0;

/// The video's exact size in pixels, for when a ratio is not enough: a
/// 1080 x 1920 vertical video, a 600 x 750 post. [`AspectRatio`] keeps the
/// nearest ratio beside it, which is what a Cap that does not know this field
/// opens the project with.
#[derive(Type, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CanvasSize {
    pub width: u32,
    pub height: u32,
    /// The recording covers the whole canvas, cutting off what does not fit,
    /// instead of fitting inside it.
    pub fill: bool,
}

impl<'de> Deserialize<'de> for CanvasSize {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Stored {
            width: u32,
            height: u32,
            #[serde(default)]
            fill: bool,
        }
        let stored = Stored::deserialize(deserializer)?;
        Ok(Self {
            fill: stored.fill,
            ..Self::new(stored.width, stored.height)
        })
    }
}

impl CanvasSize {
    /// Rounds to a size the encoders take: a width in fours and a height in
    /// twos.
    pub fn new(width: u32, height: u32) -> Self {
        let round = |side: u32, step: u32| {
            (side.clamp(MIN_CANVAS_SIDE, MAX_CANVAS_SIDE) + step / 2) / step * step
        };
        Self {
            width: round(width, 4),
            height: round(height, 2),
            fill: false,
        }
    }

    pub fn with_fill(self, fill: bool) -> Self {
        Self { fill, ..self }
    }

    pub fn aspect(&self) -> f64 {
        f64::from(self.width) / f64::from(self.height.max(1))
    }

    pub fn size(&self) -> XY<u32> {
        XY::new(self.width, self.height)
    }

    pub fn nearest_ratio(&self) -> AspectRatio {
        let wanted = self.aspect().ln();
        let distance = |ratio: &AspectRatio| (ratio.value().ln() - wanted).abs();
        AspectRatio::ALL
            .into_iter()
            .min_by(|left, right| distance(left).total_cmp(&distance(right)))
            .unwrap_or_default()
    }
}

/// Where the recording sits on a canvas, in fractions of the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasPlacement {
    pub origin: XY<f64>,
    pub size: XY<f64>,
    /// The size the layout gives the recording when it fits inside the canvas,
    /// before `fill` or a display scale changes it.
    pub fitted: XY<f64>,
    pub fill: bool,
}

impl CanvasPlacement {
    fn is_usable(&self) -> bool {
        [self.origin, self.size, self.fitted]
            .iter()
            .all(|value| value.x.is_finite() && value.y.is_finite())
            && [self.size, self.fitted]
                .iter()
                .all(|size| size.x > 1e-6 && size.y > 1e-6)
    }

    fn map(from: &Self, to: &Self, point: XY<f64>) -> XY<f64> {
        XY::new(
            to.origin.x + (point.x - from.origin.x) / from.size.x * to.size.x,
            to.origin.y + (point.y - from.origin.y) / from.size.y * to.size.y,
        )
    }

    /// The area text and pictures keep their place in. A filled canvas crops
    /// the recording, so there they follow the canvas and stay in view.
    fn overlay_area(&self) -> Self {
        if self.fill {
            Self {
                origin: XY::new(0.0, 0.0),
                size: XY::new(1.0, 1.0),
                ..*self
            }
        } else {
            *self
        }
    }
}

fn kept_in_view(center: XY<f64>, size: XY<f64>) -> XY<f64> {
    let axis = |center: f64, size: f64| {
        if (0.0..=1.0).contains(&center) {
            return center;
        }
        let half = (size / 2.0).min(0.5);
        center.clamp(half, 1.0 - half)
    };
    XY::new(axis(center.x, size.x), axis(center.y, size.y))
}

impl ProjectConfiguration {
    /// How much the recording is enlarged on the canvas. A filled canvas never
    /// goes below 1, which is where its edges would show.
    pub fn display_scale(&self) -> f64 {
        let least = if self.canvas_size.is_some_and(|canvas| canvas.fill) {
            1.0
        } else {
            MIN_DISPLAY_SCALE
        };
        self.background
            .display_scale
            .filter(|scale| scale.is_finite())
            .unwrap_or(1.0)
            .clamp(least, MAX_DISPLAY_SCALE)
    }

    /// Sets the canvas, keeping the nearest plain ratio in step with it.
    /// `None` goes back to the recording's own shape.
    pub fn set_canvas_size(&mut self, canvas: Option<CanvasSize>) {
        let filled = |canvas: Option<CanvasSize>| canvas.is_some_and(|canvas| canvas.fill);
        if filled(self.canvas_size) != filled(canvas) {
            self.background.display_position = None;
            self.background.display_scale = None;
        }
        self.aspect_ratio = canvas.as_ref().map(CanvasSize::nearest_ratio);
        self.canvas_size = canvas;
    }

    /// Moves what was placed on the old canvas to the matching spot on the new
    /// one. Shapes and masks stay on the part of the recording they were drawn
    /// over; text and pictures also stay in view.
    pub fn refit_overlays(&mut self, from: &CanvasPlacement, to: &CanvasPlacement) {
        if from == to || !from.is_usable() || !to.is_usable() {
            return;
        }
        self.refit_shapes_and_masks(from, to, !to.fill, |_| true);
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        let scale = XY::new(to.fitted.x / from.fitted.x, to.fitted.y / from.fitted.y);
        let (from_area, to_area) = (from.overlay_area(), to.overlay_area());
        for text in &mut timeline.text_segments {
            text.font_size *= scale.y as f32;
            text.stroke_width *= scale.y as f32;
            text.letter_spacing *= scale.y as f32;
            if text.layout != TextLayout::Overlay {
                continue;
            }
            text.size = XY::new(text.size.x * scale.x, text.size.y * scale.y);
            text.center = kept_in_view(
                CanvasPlacement::map(&from_area, &to_area, text.center),
                text.size,
            );
        }
        for image in &mut timeline.image_segments {
            image.size = XY::new(image.size.x * scale.x, image.size.y * scale.y);
            image.center = kept_in_view(
                CanvasPlacement::map(&from_area, &to_area, image.center),
                image.size,
            );
        }
    }

    /// Moves the shapes and masks that sit on the recording along when it is
    /// dragged or resized on its canvas. What was drawn beside it stays.
    pub fn move_with_recording(&mut self, from: &CanvasPlacement, to: &CanvasPlacement) {
        let within = |value: f64, start: f64, side: f64| (start..=start + side).contains(&value);
        let (origin, size, fill) = (from.origin, from.size, from.fill);
        self.refit_shapes_and_masks(from, to, false, |center| {
            fill || (within(center.x, origin.x, size.x) && within(center.y, origin.y, size.y))
        });
    }

    fn refit_shapes_and_masks(
        &mut self,
        from: &CanvasPlacement,
        to: &CanvasPlacement,
        keep_in_view: bool,
        moves: impl Fn(XY<f64>) -> bool,
    ) {
        if from == to || !from.is_usable() || !to.is_usable() {
            return;
        }
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        let scale = XY::new(to.size.x / from.size.x, to.size.y / from.size.y);
        let map = |point| CanvasPlacement::map(from, to, point);
        let middle = |shape: &crate::ShapeSegment| {
            let rect = shape.rect();
            XY::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
        };
        for shape in &mut timeline.shape_segments {
            if !moves(middle(shape)) {
                continue;
            }
            shape.from = map(shape.from);
            shape.to = map(shape.to);
            shape.tail = map(shape.tail);
            let unit = scale.y as f32;
            shape.stroke_width *= unit;
            shape.corner_radius *= unit;
            shape.font_size *= unit;
            if !keep_in_view {
                continue;
            }
            let rect = shape.rect();
            let center = middle(shape);
            let kept = kept_in_view(center, XY::new(rect.w, rect.h));
            shape.translate(kept.x - center.x, kept.y - center.y);
        }
        for mask in &mut timeline.mask_segments {
            if !moves(mask.center) {
                continue;
            }
            mask.center = map(mask.center);
            mask.size = XY::new(mask.size.x * scale.x, mask.size.y * scale.y);
            for key in &mut mask.keyframes.position {
                let point = map(XY::new(key.x, key.y));
                (key.x, key.y) = (point.x, point.y);
            }
            for key in &mut mask.keyframes.size {
                key.x *= scale.x;
                key.y *= scale.y;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ImageSegment, MaskSegment, ShapeSegment, TextSegment, TimelineConfiguration};

    const WHOLE: CanvasPlacement = CanvasPlacement {
        origin: XY { x: 0.0, y: 0.0 },
        size: XY { x: 1.0, y: 1.0 },
        fitted: XY { x: 1.0, y: 1.0 },
        fill: false,
    };

    fn vertical(fill: bool) -> CanvasPlacement {
        let band = (9.0 / 16.0) * (9.0 / 16.0);
        let fitted = XY::new(1.0, band);
        if fill {
            let wide = 1.0 / band;
            CanvasPlacement {
                origin: XY::new((1.0 - wide) / 2.0, 0.0),
                size: XY::new(wide, 1.0),
                fitted,
                fill,
            }
        } else {
            CanvasPlacement {
                origin: XY::new(0.0, (1.0 - band) / 2.0),
                size: fitted,
                fitted,
                fill,
            }
        }
    }

    fn project() -> ProjectConfiguration {
        let text: TextSegment = serde_json::from_value(serde_json::json!({
            "start": 0.0, "end": 2.0, "center": { "x": 0.2, "y": 0.9 },
            "size": { "x": 0.3, "y": 0.1 }, "fontSize": 64.0,
        }))
        .unwrap();
        let mask: MaskSegment = serde_json::from_value(serde_json::json!({
            "start": 0.0, "end": 2.0, "maskType": "sensitive",
            "center": { "x": 0.1, "y": 0.5 }, "size": { "x": 0.1, "y": 0.2 },
            "keyframes": { "position": [{ "time": 0.0, "x": 0.1, "y": 0.5 }],
                "size": [{ "time": 0.0, "x": 0.1, "y": 0.2 }], "intensity": [] },
        }))
        .unwrap();
        ProjectConfiguration {
            timeline: Some(TimelineConfiguration {
                segments: Vec::new(),
                transitions: Vec::new(),
                zoom_segments: Vec::new(),
                scene_segments: Vec::new(),
                mask_segments: vec![mask],
                text_segments: vec![text],
                caption_segments: Vec::new(),
                keyboard_segments: Vec::new(),
                audio_segments: Vec::new(),
                style_segments: Vec::new(),
                image_segments: vec![ImageSegment {
                    center: XY::new(0.9, 0.1),
                    size: XY::new(0.1, 0.1),
                    ..ImageSegment::default()
                }],
                shape_segments: vec![ShapeSegment {
                    from: XY::new(0.4, 0.4),
                    to: XY::new(0.6, 0.6),
                    ..ShapeSegment::default()
                }],
                camera3d_segments: Vec::new(),
            }),
            ..ProjectConfiguration::default()
        }
    }

    fn close(left: XY<f64>, right: XY<f64>) {
        assert!(
            (left.x - right.x).abs() < 1e-6 && (left.y - right.y).abs() < 1e-6,
            "{left:?} is not {right:?}"
        );
    }

    #[test]
    fn a_canvas_is_rounded_to_what_the_encoders_take() {
        assert_eq!(CanvasSize::new(1080, 1920).size(), XY::new(1080, 1920));
        assert_eq!(CanvasSize::new(601, 315).size(), XY::new(600, 316));
        assert_eq!(CanvasSize::new(0, 90_000).size(), XY::new(64, 4096));
    }

    #[test]
    fn the_nearest_ratio_goes_with_the_canvas() {
        for (width, height, name) in [
            (1080, 1920, "vertical"),
            (3840, 2160, "wide"),
            (2048, 1080, "wide"),
            (600, 750, "fourByFive"),
            (640, 480, "classic"),
            (1080, 1080, "square"),
        ] {
            let ratio = CanvasSize::new(width, height).nearest_ratio();
            assert_eq!(serde_json::to_value(ratio).unwrap(), name);
        }
    }

    #[test]
    fn a_canvas_survives_the_project_file_and_a_broken_one_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let mut project = ProjectConfiguration::default();
        project.set_canvas_size(Some(CanvasSize::new(600, 750).with_fill(true)));
        project.write(dir.path()).unwrap();
        let loaded = ProjectConfiguration::load(dir.path()).unwrap();
        assert_eq!(loaded.canvas_size, project.canvas_size);
        assert!(matches!(loaded.aspect_ratio, Some(AspectRatio::FourByFive)));

        let file = dir.path().join("project-config.json");
        let mut value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(value["aspectRatio"], "tall");
        value["canvasSize"] = serde_json::json!("wide");
        std::fs::write(&file, value.to_string()).unwrap();
        let loaded = ProjectConfiguration::load(dir.path()).unwrap();
        assert_eq!(loaded.canvas_size, None);

        let plain = serde_json::to_value(ProjectConfiguration::default()).unwrap();
        assert!(plain.get("canvasSize").is_none());
    }

    #[test]
    fn a_canvas_without_its_ratio_gets_one_when_loaded() {
        let dir = tempfile::tempdir().unwrap();
        ProjectConfiguration {
            canvas_size: Some(CanvasSize::new(1080, 1920)),
            ..ProjectConfiguration::default()
        }
        .write(dir.path())
        .unwrap();
        let loaded = ProjectConfiguration::load(dir.path()).unwrap();
        assert!(matches!(loaded.aspect_ratio, Some(AspectRatio::Vertical)));
    }

    #[test]
    fn fitting_a_wide_video_into_a_vertical_one_keeps_everything_on_its_spot() {
        let mut project = project();
        let to = vertical(false);
        project.refit_overlays(&WHOLE, &to);
        let timeline = project.timeline.as_ref().unwrap();
        let shape = &timeline.shape_segments[0];
        close(shape.from, XY::new(0.4, to.origin.y + 0.4 * to.size.y));
        close(shape.to, XY::new(0.6, to.origin.y + 0.6 * to.size.y));
        let text = &timeline.text_segments[0];
        close(text.center, XY::new(0.2, to.origin.y + 0.9 * to.size.y));
        assert!((f64::from(text.font_size) - 64.0 * to.size.y).abs() < 1e-3);
        let mask = &timeline.mask_segments[0];
        close(mask.size, XY::new(0.1, 0.2 * to.size.y));
        close(
            XY::new(mask.keyframes.position[0].x, mask.keyframes.position[0].y),
            mask.center,
        );
    }

    #[test]
    fn filling_keeps_text_in_view_and_masks_on_the_recording() {
        let mut project = project();
        let to = vertical(true);
        project.refit_overlays(&WHOLE, &to);
        let timeline = project.timeline.as_ref().unwrap();
        close(timeline.text_segments[0].center, XY::new(0.2, 0.9));
        close(timeline.image_segments[0].center, XY::new(0.9, 0.1));
        let mask = &timeline.mask_segments[0];
        close(mask.center, XY::new(to.origin.x + 0.1 * to.size.x, 0.5));
        assert!(mask.center.x < 0.0, "that part of the recording is cut off");
    }

    #[test]
    fn going_vertical_and_back_changes_nothing() {
        for fill in [false, true] {
            let original = project();
            let mut project = original.clone();
            project.refit_overlays(&WHOLE, &vertical(fill));
            project.refit_overlays(&vertical(fill), &WHOLE);
            let (before, after) = (
                original.timeline.as_ref().unwrap(),
                project.timeline.as_ref().unwrap(),
            );
            close(
                before.text_segments[0].center,
                after.text_segments[0].center,
            );
            close(before.text_segments[0].size, after.text_segments[0].size);
            close(
                before.image_segments[0].center,
                after.image_segments[0].center,
            );
            close(
                before.mask_segments[0].center,
                after.mask_segments[0].center,
            );
            close(before.mask_segments[0].size, after.mask_segments[0].size);
            close(before.shape_segments[0].from, after.shape_segments[0].from);
            close(before.shape_segments[0].to, after.shape_segments[0].to);
        }
    }

    #[test]
    fn text_added_below_the_video_comes_back_into_view() {
        let mut project = project();
        let text = &mut project.timeline.as_mut().unwrap().text_segments[0];
        text.center = XY::new(0.5, 0.95);
        project.refit_overlays(&vertical(false), &WHOLE);
        let text = &project.timeline.as_ref().unwrap().text_segments[0];
        assert!(text.center.y + text.size.y / 2.0 <= 1.0 + 1e-9);
    }

    #[test]
    fn what_covers_the_recording_moves_with_it_and_the_rest_stays() {
        let place = |x: f64, y: f64, w: f64, h: f64| CanvasPlacement {
            origin: XY::new(x, y),
            size: XY::new(w, h),
            fitted: XY::new(1.0, 0.3),
            fill: false,
        };
        let mask = |x: f64, y: f64| {
            serde_json::json!({
                "start": 0.0, "end": 1.0, "maskType": "sensitive",
                "center": { "x": x, "y": y }, "size": { "x": 0.1, "y": 0.1 }
            })
        };
        let mut project = ProjectConfiguration {
            timeline: serde_json::from_value(serde_json::json!({
                "segments": [],
                "zoomSegments": [],
                "maskSegments": [mask(0.5, 0.5), mask(0.25, 0.4), mask(0.5, 0.9)]
            }))
            .unwrap(),
            ..Default::default()
        };
        let before = place(0.0, 0.35, 1.0, 0.3);
        let after = place(-0.5, 0.2, 2.0, 0.6);
        project.move_with_recording(&before, &after);
        let masks = |project: &ProjectConfiguration| {
            project
                .timeline
                .as_ref()
                .unwrap()
                .mask_segments
                .iter()
                .map(|mask| (mask.center, mask.size))
                .collect::<Vec<_>>()
        };
        let moved = masks(&project);
        let close = |a: XY<f64>, x: f64, y: f64| (a.x - x).abs() < 1e-9 && (a.y - y).abs() < 1e-9;
        assert!(close(moved[0].0, 0.5, 0.5) && close(moved[0].1, 0.2, 0.2));
        assert!(close(moved[1].0, 0.0, 0.3));
        assert!(close(moved[2].0, 0.5, 0.9) && close(moved[2].1, 0.1, 0.1));
        project.move_with_recording(&after, &before);
        assert!(close(masks(&project)[1].0, 0.25, 0.4));
    }
}
