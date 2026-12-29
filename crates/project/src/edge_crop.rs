use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{ImageSegment, TimelineSegment, XY};

/// The least of an object's width or height a crop leaves visible.
pub const MIN_CROP_VISIBLE: f64 = 0.02;

/// How much is hidden from each side of one object, as fractions of its full
/// width and height.
#[derive(Type, Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct EdgeCrop {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl EdgeCrop {
    /// The crop with every side in range and some of the object left, or
    /// `None` when it hides nothing.
    pub fn sanitized(self) -> Option<Self> {
        let pair = |start: f64, end: f64| {
            let side = |value: f64| {
                if value.is_finite() {
                    value.clamp(0.0, 1.0 - MIN_CROP_VISIBLE)
                } else {
                    0.0
                }
            };
            let start = side(start);
            (start, side(end).min(1.0 - MIN_CROP_VISIBLE - start))
        };
        let (left, right) = pair(self.left, self.right);
        let (top, bottom) = pair(self.top, self.bottom);
        [left, top, right, bottom]
            .iter()
            .any(|side| *side > 1e-6)
            .then_some(Self {
                left,
                top,
                right,
                bottom,
            })
    }

    /// What stays visible as `[x0, y0, x1, y1]`, 0 to 1 across the object.
    pub fn visible(self) -> [f64; 4] {
        [self.left, self.top, 1.0 - self.right, 1.0 - self.bottom]
    }

    pub fn visible_size(self) -> XY<f64> {
        XY::new(1.0 - self.left - self.right, 1.0 - self.top - self.bottom)
    }

    /// The same crop on the object seen flipped.
    pub fn flipped(self, x: bool, y: bool) -> Self {
        let (left, right) = if x {
            (self.right, self.left)
        } else {
            (self.left, self.right)
        };
        let (top, bottom) = if y {
            (self.bottom, self.top)
        } else {
            (self.top, self.bottom)
        };
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
}

impl TimelineSegment {
    pub fn active_crop(&self) -> Option<EdgeCrop> {
        self.crop.and_then(EdgeCrop::sanitized)
    }
}

impl ImageSegment {
    pub fn active_crop(&self) -> Option<EdgeCrop> {
        self.crop.and_then(EdgeCrop::sanitized)
    }

    /// Where the middle of the visible part sits from the middle of the whole
    /// image, as fractions of the canvas.
    fn crop_offset(&self, crop: EdgeCrop, full: XY<f64>, canvas: XY<f64>) -> XY<f64> {
        let crop = crop.flipped(self.flip_x, self.flip_y);
        let x = (crop.left - crop.right) / 2.0 * full.x * canvas.x;
        let y = (crop.top - crop.bottom) / 2.0 * full.y * canvas.y;
        let (sin, cos) = f64::from(self.rotation).to_radians().sin_cos();
        XY::new(
            (x * cos - y * sin) / canvas.x,
            (x * sin + y * cos) / canvas.y,
        )
    }

    /// The centre and size the image would have with nothing cropped off, on
    /// a canvas of `canvas` pixels.
    pub fn uncropped_placement(&self, canvas: XY<f64>) -> (XY<f64>, XY<f64>) {
        let Some(crop) = self.active_crop() else {
            return (self.center, self.size);
        };
        let visible = crop.visible_size();
        let full = XY::new(self.size.x / visible.x, self.size.y / visible.y);
        let offset = self.crop_offset(crop, full, canvas);
        (
            XY::new(self.center.x - offset.x, self.center.y - offset.y),
            full,
        )
    }

    /// Crops the image without moving or resizing what stays visible.
    pub fn set_crop(&mut self, crop: Option<EdgeCrop>, canvas: XY<f64>) {
        let (center, full) = self.uncropped_placement(canvas);
        self.crop = crop.and_then(EdgeCrop::sanitized);
        let shown = self.crop.unwrap_or_default();
        let visible = shown.visible_size();
        let offset = self.crop_offset(shown, full, canvas);
        self.size = XY::new(full.x * visible.x, full.y * visible.y);
        self.center = XY::new(center.x + offset.x, center.y + offset.y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: XY<f64> = XY {
        x: 1920.0,
        y: 1080.0,
    };

    fn crop(left: f64, top: f64, right: f64, bottom: f64) -> EdgeCrop {
        EdgeCrop {
            left,
            top,
            right,
            bottom,
        }
    }

    fn near(a: XY<f64>, b: XY<f64>) -> bool {
        (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9
    }

    #[test]
    fn a_damaged_crop_always_leaves_something_visible() {
        assert_eq!(EdgeCrop::default().sanitized(), None);
        assert_eq!(crop(f64::NAN, -3.0, 0.0, 0.0).sanitized(), None);
        for damaged in [
            crop(1.0, 1.0, 1.0, 1.0),
            crop(9.0, 0.6, 0.0, 0.6),
            crop(f64::INFINITY, 0.0, 0.7, 0.0),
        ] {
            let visible = damaged.sanitized().unwrap().visible_size();
            assert!(visible.x >= MIN_CROP_VISIBLE - 1e-9, "{damaged:?}");
            assert!(visible.y >= MIN_CROP_VISIBLE - 1e-9, "{damaged:?}");
        }
    }

    #[test]
    fn cropping_an_image_keeps_the_rest_of_it_in_place() {
        let mut image = ImageSegment {
            center: XY::new(0.5, 0.5),
            size: XY::new(0.4, 0.4),
            ..Default::default()
        };
        image.set_crop(Some(crop(0.25, 0.0, 0.0, 0.5)), CANVAS);
        assert!(near(image.size, XY::new(0.3, 0.2)));
        assert!(near(image.center, XY::new(0.55, 0.4)));
        image.set_crop(Some(crop(0.0, 0.0, 0.5, 0.0)), CANVAS);
        assert!(near(image.size, XY::new(0.2, 0.4)));
        assert!(near(image.center, XY::new(0.4, 0.5)));
        image.set_crop(None, CANVAS);
        assert_eq!(image.crop, None);
        assert!(near(image.size, XY::new(0.4, 0.4)));
        assert!(near(image.center, XY::new(0.5, 0.5)));
    }

    #[test]
    fn a_turned_or_flipped_image_crops_from_its_own_sides() {
        let mut turned = ImageSegment {
            rotation: 90.0,
            size: XY::new(0.4, 0.4),
            ..Default::default()
        };
        turned.set_crop(Some(crop(0.5, 0.0, 0.0, 0.0)), CANVAS);
        assert!((turned.center.x - 0.5).abs() < 1e-9);
        assert!((turned.center.y - (0.5 + 0.1 * 1920.0 / 1080.0)).abs() < 1e-9);
        let (center, size) = turned.uncropped_placement(CANVAS);
        assert!(near(center, XY::new(0.5, 0.5)));
        assert!(near(size, XY::new(0.4, 0.4)));

        let mut flipped = ImageSegment {
            flip_x: true,
            size: XY::new(0.4, 0.4),
            ..Default::default()
        };
        flipped.set_crop(Some(crop(0.5, 0.0, 0.0, 0.0)), CANVAS);
        assert!(near(flipped.center, XY::new(0.4, 0.5)));
    }

    #[test]
    fn crops_are_only_saved_when_set_and_a_broken_one_is_dropped() {
        let clip: TimelineSegment = serde_json::from_value(serde_json::json!({
            "timescale": 1.0, "start": 0.0, "end": 2.0, "crop": "wide"
        }))
        .unwrap();
        assert_eq!(clip.crop, None);
        assert!(serde_json::to_value(&clip).unwrap().get("crop").is_none());
        let image = serde_json::to_value(ImageSegment::default()).unwrap();
        assert!(image.get("crop").is_none());

        let cropped = ImageSegment {
            crop: Some(crop(0.1, 0.2, 0.0, 0.0)),
            ..Default::default()
        };
        let read: ImageSegment =
            serde_json::from_value(serde_json::to_value(&cropped).unwrap()).unwrap();
        assert_eq!(read.crop, cropped.crop);
    }

    #[test]
    fn both_halves_of_a_split_clip_keep_the_crop() {
        let clip = TimelineSegment {
            timescale: 1.0,
            start: 0.0,
            end: 4.0,
            crop: Some(crop(0.0, 0.2, 0.0, 0.1)),
            ..Default::default()
        };
        assert_eq!(clip.part(0.0, 1.0).crop, clip.crop);
        assert_eq!(clip.part(1.0, 4.0).crop, clip.crop);
    }
}
