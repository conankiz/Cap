use std::borrow::Cow;

use cap_project::{EdgeCrop, ProjectConfiguration, XY};

use crate::{ProjectUniforms, RenderOptions, composite_frame::CompositeVideoFrameUniforms};

/// What one clip's own crop leaves of the recording's picture, 0 to 1 across
/// the whole recorded frame. A side the crop does not touch is left open, so
/// what overhangs the picture there, such as the cursor, still draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ClipWindow {
    left: Option<f64>,
    top: Option<f64>,
    right: Option<f64>,
    bottom: Option<f64>,
}

/// The part of the recorded frame the project's own crop keeps, 0 to 1.
pub(crate) fn recording_window(
    options: &RenderOptions,
    project: &ProjectConfiguration,
) -> [f64; 4] {
    let crop = ProjectUniforms::get_crop(options, project);
    let width = f64::from(options.screen_size.x).max(1.0);
    let height = f64::from(options.screen_size.y).max(1.0);
    let (x, y) = (f64::from(crop.position.x), f64::from(crop.position.y));
    [
        x / width,
        y / height,
        (x + f64::from(crop.size.x)) / width,
        (y + f64::from(crop.size.y)) / height,
    ]
}

impl ClipWindow {
    pub(crate) fn new(crop: EdgeCrop, recording: [f64; 4]) -> Option<Self> {
        let [x0, y0, x1, y1] = recording;
        let side =
            |hidden: f64, edge: f64, inward: f64| (hidden > 1e-6).then_some(edge + hidden * inward);
        let window = Self {
            left: side(crop.left, x0, x1 - x0),
            top: side(crop.top, y0, y1 - y0),
            right: side(crop.right, x1, x0 - x1),
            bottom: side(crop.bottom, y1, y0 - y1),
        };
        [window.left, window.top, window.right, window.bottom]
            .iter()
            .any(Option::is_some)
            .then_some(window)
    }

    /// The visible part of `display` as fractions of its box, `None` when the
    /// box shows nothing the crop keeps.
    fn part_of(self, display: &CompositeVideoFrameUniforms) -> Option<[f32; 4]> {
        let axis = |low: Option<f64>, high: Option<f64>, axis: usize| {
            let start = display.crop_bounds[axis];
            let size = (display.crop_bounds[axis + 2] - start).max(f32::EPSILON);
            let at = |edge: f64| (edge as f32 * display.frame_size[axis] - start) / size;
            let from = low.map_or(0.0, at).max(0.0);
            let to = high.map_or(1.0, at).min(1.0);
            (to - from > 1e-6).then_some((from, to))
        };
        let (x0, x1) = axis(self.left, self.right, 0)?;
        let (y0, y1) = axis(self.top, self.bottom, 1)?;
        Some([x0, y0, x1, y1])
    }
}

impl ProjectUniforms {
    /// The display as it is drawn: shrunk to what the clip's crop leaves, so
    /// its corners, border and shadow follow the cropped edges. Inside a
    /// decorative frame it keeps its size and the frame is cut with it.
    pub(crate) fn visible_display(&self) -> CompositeVideoFrameUniforms {
        let mut display = self.display;
        let Some(window) = self.clip_window.filter(|_| self.frame_chrome.is_none()) else {
            return display;
        };
        let Some([x0, y0, x1, y1]) = window.part_of(&display) else {
            display.opacity = 0.0;
            return display;
        };
        let part = |bounds: [f32; 4]| {
            let (width, height) = (bounds[2] - bounds[0], bounds[3] - bounds[1]);
            [
                bounds[0] + x0 * width,
                bounds[1] + y0 * height,
                bounds[0] + x1 * width,
                bounds[1] + y1 * height,
            ]
        };
        display.target_bounds = part(display.target_bounds);
        display.crop_bounds = part(display.crop_bounds);
        display.target_size = [
            display.target_bounds[2] - display.target_bounds[0],
            display.target_bounds[3] - display.target_bounds[1],
        ];
        display.rounding_px = display
            .rounding_px
            .min(display.target_size[0].min(display.target_size[1]) / 2.0);
        let (width, height) = (x1 - x0, y1 - y0);
        display.motion_blur_vector[0] /= width;
        display.motion_blur_vector[1] /= height;
        display.motion_blur_zoom_center = [
            (display.motion_blur_zoom_center[0] - x0) / width,
            (display.motion_blur_zoom_center[1] - y0) / height,
        ];
        display
    }

    /// The pixels of `target` the clip's crop leaves, as x, y, width and
    /// height. `None` when nothing is cropped.
    pub(crate) fn clip_scissor(&self, target: wgpu::Extent3d) -> Option<[u32; 4]> {
        let window = self.clip_window?;
        let at = |x: f64, y: f64| self.display.source_uv_to_target(XY::new(x, y));
        let pixel = |edge: f64, limit: u32| edge.round().clamp(0.0, f64::from(limit)) as u32;
        let x0 = window.left.map_or(0, |x| pixel(at(x, 0.0).x, target.width));
        let y0 = window.top.map_or(0, |y| pixel(at(0.0, y).y, target.height));
        let x1 = window
            .right
            .map_or(target.width, |x| pixel(at(x, 0.0).x, target.width));
        let y1 = window
            .bottom
            .map_or(target.height, |y| pixel(at(0.0, y).y, target.height));
        Some([x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)])
    }

    pub(crate) fn clip_frame(&self) -> [f32; 4] {
        let [x0, y0, x1, y1] = self.recording_window;
        let start = self.display.source_uv_to_target(XY::new(x0, y0));
        let end = self.display.source_uv_to_target(XY::new(x1, y1));
        [start.x as f32, start.y as f32, end.x as f32, end.y as f32]
    }

    /// These uniforms for the clip a transition is leaving, which has its own
    /// crop.
    pub(crate) fn for_outgoing_clip(&self) -> Cow<'_, Self> {
        if self.clip_window == self.outgoing_clip_window {
            return Cow::Borrowed(self);
        }
        let mut uniforms = self.clone();
        uniforms.clip_window = self.outgoing_clip_window;
        Cow::Owned(uniforms)
    }
}
