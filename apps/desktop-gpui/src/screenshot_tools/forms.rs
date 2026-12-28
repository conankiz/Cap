use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::{Arc, Mutex};

use cap_project::{Annotation, AnnotationKind, CalloutStyle, ShapeForm};
use unicode_segmentation::UnicodeSegmentation as _;

use super::{
    Cmd, Op, Rgba, contrast, ellipse_path, is_kind, line_ops, line_style_of, polygon_path,
    rounded_rect_path,
};
use crate::screenshot_annotations::{Rect, TEXT_FONT, normalized_rect, parse_css_rgba};

pub const CALLOUT_SIZES: [f64; 6] = [14., 18., 24., 32., 44., 64.];
pub const DEFAULT_CALLOUT_SIZE: f64 = 24.;
pub const CALLOUT_OUTLINE: f64 = 3.;
/// Where a new callout's tail points, from the box's centre in box sizes.
pub const DEFAULT_TAIL: [f64; 2] = [-0.28, 1.05];
pub const CALLOUT_LINE: f64 = 1.25;
const CALLOUT_PAD: (f64, f64) = (0.5, 0.35);
const CALLOUT_CLICK_SIZE: (f64, f64) = (9., 2.6);
const CALLOUT_MIN_TEXT: f64 = 2.;
const CLOUD_BUMPS: usize = 11;

pub fn callout_style_of(annotation: &Annotation) -> CalloutStyle {
    annotation
        .style
        .as_ref()
        .and_then(|style| style.callout_style)
        .unwrap_or(CalloutStyle::Rounded)
}

pub fn form_of(annotation: &Annotation) -> ShapeForm {
    annotation
        .style
        .as_ref()
        .and_then(|style| style.shape_form)
        .unwrap_or(ShapeForm::RoundedRectangle)
}

pub fn is_filled(annotation: &Annotation) -> bool {
    let chosen = annotation.style.as_ref().and_then(|style| style.filled);
    if is_kind(annotation, AnnotationKind::Callout) {
        return chosen.unwrap_or(true);
    }
    chosen.unwrap_or(false)
        || (is_kind(annotation, AnnotationKind::Shape) && solid_form(form_of(annotation)))
}

pub fn solid_form(form: ShapeForm) -> bool {
    matches!(form, ShapeForm::Check | ShapeForm::Cross)
}

pub fn callout_font_size(annotation: &Annotation) -> f64 {
    annotation
        .style
        .as_ref()
        .and_then(|style| style.font_size)
        .filter(|size| size.is_finite() && *size > 0.)
        .unwrap_or(DEFAULT_CALLOUT_SIZE)
}

pub fn scale_font(annotation: &mut Annotation, factor: f64) {
    if let Some(size) = annotation
        .style
        .as_mut()
        .and_then(|style| style.font_size.as_mut())
    {
        *size *= factor;
    }
}

pub fn tail_tip(annotation: &Annotation) -> (f64, f64) {
    let rect = normalized_rect(annotation);
    let [x, y] = annotation
        .style
        .as_ref()
        .and_then(|style| style.tail)
        .unwrap_or(DEFAULT_TAIL);
    (
        rect.x + rect.width * (0.5 + x),
        rect.y + rect.height * (0.5 + y),
    )
}

pub fn set_tail_tip(annotation: &mut Annotation, tip: (f64, f64)) {
    let rect = normalized_rect(annotation);
    annotation.style.get_or_insert_with(Default::default).tail = Some([
        (tip.0 - rect.x) / rect.width.max(1.) - 0.5,
        (tip.1 - rect.y) / rect.height.max(1.) - 0.5,
    ]);
}

/// The share of the box's sides that its text may use.
fn text_share(style: CalloutStyle) -> f64 {
    match style {
        CalloutStyle::Rounded | CalloutStyle::Square => 1.,
        CalloutStyle::Ellipse => 0.74,
        CalloutStyle::Cloud => 0.76,
    }
}

pub fn callout_text_rect(annotation: &Annotation) -> Rect {
    let rect = normalized_rect(annotation);
    let share = text_share(callout_style_of(annotation));
    let size = callout_font_size(annotation);
    let width = (rect.width * share - size * CALLOUT_PAD.0 * 2.).max(size * 0.5);
    let height = (rect.height * share - size * CALLOUT_PAD.1 * 2.).max(0.);
    Rect {
        x: rect.x + (rect.width - width) / 2.,
        y: rect.y + (rect.height - height) / 2.,
        width,
        height,
    }
}

type WrapKey = (String, u64);
static WRAPPED: Mutex<Option<HashMap<WrapKey, Arc<Vec<String>>>>> = Mutex::new(None);
const WRAP_CACHE: usize = 256;
const WRAP_MEASURE_SIZE: f32 = 100.;

/// The callout's lines, broken with the export's own font measurements at one
/// fixed size, so the canvas and the exported image always break alike.
pub fn callout_lines(annotation: &Annotation) -> Arc<Vec<String>> {
    let text = annotation.text.as_deref().unwrap_or_default();
    let ems = callout_text_rect(annotation).width / callout_font_size(annotation);
    let key = (text.to_string(), (ems * 1000.).round() as u64);
    if let Ok(cache) = WRAPPED.lock()
        && let Some(lines) = cache.as_ref().and_then(|cache| cache.get(&key))
    {
        return lines.clone();
    }
    let limit = key.1 as f64 / 1000.;
    let lines = Arc::new(wrap(text, limit, |run| {
        crate::screenshot_export::measure_run(run, TEXT_FONT, true, WRAP_MEASURE_SIZE)
            / f64::from(WRAP_MEASURE_SIZE)
    }));
    if let Ok(mut cache) = WRAPPED.lock() {
        let cache = cache.get_or_insert_with(HashMap::new);
        if cache.len() >= WRAP_CACHE {
            cache.clear();
        }
        cache.insert(key, lines.clone());
    }
    lines
}

pub fn wrap(text: &str, limit: f64, measure: impl Fn(&str) -> f64) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_inclusive(char::is_whitespace) {
            let candidate = format!("{line}{word}");
            if measure(candidate.trim_end()) <= limit {
                line = candidate;
                continue;
            }
            if !line.trim().is_empty() {
                lines.push(line.trim_end().to_string());
            }
            line = String::new();
            if measure(word.trim_end()) <= limit {
                line = word.to_string();
                continue;
            }
            for grapheme in word.graphemes(true) {
                let candidate = format!("{line}{grapheme}");
                if !line.is_empty() && measure(candidate.trim_end()) > limit {
                    lines.push(std::mem::take(&mut line));
                    line = grapheme.to_string();
                } else {
                    line = candidate;
                }
            }
        }
        lines.push(line.trim_end().to_string());
    }
    lines
}

/// The box a new callout gets from a click: its tail points at the click, on
/// whichever side keeps the box inside `bounds`.
pub fn place_callout(annotation: &mut Annotation, point: (f64, f64), bounds: Rect) {
    let size = callout_font_size(annotation);
    let share = text_share(callout_style_of(annotation));
    let (width, height) = (
        size * CALLOUT_CLICK_SIZE.0 / share,
        size * CALLOUT_CLICK_SIZE.1,
    );
    let [mut across, mut down] = DEFAULT_TAIL;
    if point.0 + width * (0.5 - across) > bounds.x + bounds.width {
        across = -across;
    }
    if point.1 - height * (0.5 + down) < bounds.y {
        down = -down;
    }
    annotation.width = width;
    annotation.height = height;
    annotation.x = point.0 - width * (0.5 + across);
    annotation.y = point.1 - height * (0.5 + down);
    // Beside a corner the box also slides sideways; the tail leans to the click.
    let furthest = (bounds.x + bounds.width - width).max(bounds.x);
    annotation.x = annotation.x.clamp(bounds.x, furthest);
    set_tail_tip(annotation, point);
}

/// Grows a callout whose text no longer fits, keeping its tail where it
/// points and, when `keep_bottom`, its bottom edge where it is.
pub fn fit_callout(annotation: &mut Annotation, keep_bottom: bool) -> bool {
    let rect = normalized_rect(annotation);
    let tip = tail_tip(annotation);
    let size = callout_font_size(annotation);
    let share = text_share(callout_style_of(annotation));
    annotation.x = rect.x;
    annotation.y = rect.y;
    annotation.width = rect
        .width
        .max(size * (CALLOUT_MIN_TEXT + CALLOUT_PAD.0 * 2.) / share);
    let lines = callout_lines(annotation).len() as f64;
    let needed = size * (lines * CALLOUT_LINE + CALLOUT_PAD.1 * 2.) / share;
    annotation.height = rect.height.max(needed);
    if keep_bottom {
        annotation.y = rect.y + rect.height - annotation.height;
    }
    let grown = annotation.width != rect.width || annotation.height != rect.height;
    if grown {
        set_tail_tip(annotation, tip);
    }
    grown
}

/// Fits a callout to new text or a new look, growing away from its tail.
pub fn refit_callout(annotation: &mut Annotation) -> bool {
    let rect = normalized_rect(annotation);
    let tail_below = tail_tip(annotation).1 > rect.y + rect.height;
    fit_callout(annotation, tail_below)
}

pub fn callout_ink(annotation: &Annotation) -> Option<Rgba> {
    let (rgb, alpha) = parse_css_rgba(&annotation.stroke_color, annotation.opacity)?;
    Some((
        if is_filled(annotation) {
            contrast(rgb)
        } else {
            rgb
        },
        alpha,
    ))
}

/// Each line with the middle of its baseline.
pub fn callout_text(annotation: &Annotation) -> Vec<(String, (f64, f64))> {
    let rect = normalized_rect(annotation);
    let size = callout_font_size(annotation);
    let lines = callout_lines(annotation);
    let center = (rect.x + rect.width / 2., rect.y + rect.height / 2.);
    let first = center.1 - (lines.len() as f64 - 1.) * size * CALLOUT_LINE / 2.
        + size * f64::from(super::COUNTER_BASELINE);
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.is_empty())
        .map(|(index, line)| {
            (
                line.clone(),
                (center.0, first + index as f64 * size * CALLOUT_LINE),
            )
        })
        .collect()
}

pub fn callout_ops(annotation: &Annotation, unit: f64) -> Vec<Op> {
    let Some(color) = parse_css_rgba(&annotation.stroke_color, annotation.opacity) else {
        return Vec::new();
    };
    let rect = normalized_rect(annotation);
    if rect.width <= 0. || rect.height <= 0. {
        return Vec::new();
    }
    let size = callout_font_size(annotation);
    let tip = tail_tip(annotation);
    let paths = match callout_style_of(annotation) {
        CalloutStyle::Rounded => vec![box_with_tail(rect, size * 0.55, tip, size)],
        CalloutStyle::Square => vec![box_with_tail(rect, 0., tip, size)],
        CalloutStyle::Ellipse => vec![ellipse_with_tail(rect, tip)],
        CalloutStyle::Cloud => cloud_with_bubbles(rect, tip, size),
    };
    let filled = is_filled(annotation);
    let fill = if filled {
        color
    } else {
        ([255, 255, 255], color.1)
    };
    let mut ops = Vec::with_capacity(paths.len() * 2);
    for path in paths {
        ops.push(Op::Fill {
            path: path.clone(),
            color: fill,
        });
        if !filled {
            ops.push(Op::Stroke {
                path,
                color,
                width: annotation.stroke_width.max(unit),
                round: true,
            });
        }
    }
    ops
}

fn inside(rect: Rect, point: (f64, f64)) -> bool {
    point.0 >= rect.x
        && point.0 <= rect.x + rect.width
        && point.1 >= rect.y
        && point.1 <= rect.y + rect.height
}

fn box_with_tail(rect: Rect, radius: f64, tip: (f64, f64), size: f64) -> Vec<Cmd> {
    let plain = rounded_rect_path(rect, radius);
    if inside(rect, tip) {
        return plain;
    }
    let radius = radius.min(rect.width / 2.).min(rect.height / 2.).max(0.);
    let (left, top) = (rect.x, rect.y);
    let (right, bottom) = (rect.x + rect.width, rect.y + rect.height);
    let center = (rect.x + rect.width / 2., rect.y + rect.height / 2.);
    let (dx, dy) = (tip.0 - center.0, tip.1 - center.1);
    let vertical = dy.abs() / rect.height >= dx.abs() / rect.width;
    // The middle of the tail's root on its side, and the clockwise direction there.
    let (from, to, along) = if vertical {
        let at = center.0 + dx * (rect.height / 2.) / dy.abs();
        if dy < 0. {
            (left + radius, right - radius, at)
        } else {
            (right - radius, left + radius, at)
        }
    } else {
        let at = center.1 + dy * (rect.width / 2.) / dx.abs();
        if dx > 0. {
            (top + radius, bottom - radius, at)
        } else {
            (bottom - radius, top + radius, at)
        }
    };
    let side = (to - from).abs();
    let half = (size * 0.45).min(side / 2.);
    let direction = if to >= from { 1. } else { -1. };
    let (low, high) = (from.min(to) + half, from.max(to) - half);
    let along = along.clamp(low.min(high), high.max(low));
    let root = |offset: f64| {
        let at = along + direction * offset;
        if vertical {
            (at, if dy < 0. { top } else { bottom })
        } else {
            (if dx > 0. { right } else { left }, at)
        }
    };
    let (start, end) = (root(-half), root(half));
    let mut out = Vec::with_capacity(plain.len() + 3);
    let mut at = (0., 0.);
    let mut placed = false;
    for cmd in plain {
        if let Cmd::Line(x, y) = cmd {
            let on_side = if vertical {
                (at.1 - start.1).abs() < 1e-6 && (y - start.1).abs() < 1e-6
            } else {
                (at.0 - start.0).abs() < 1e-6 && (x - start.0).abs() < 1e-6
            };
            if on_side && !placed {
                out.extend(tail(start, tip, end));
                placed = true;
            }
            at = (x, y);
        } else if let Cmd::Move(x, y) | Cmd::Cubic(_, _, _, _, x, y) = cmd {
            at = (x, y);
        } else if cmd == Cmd::Close && !placed {
            // A square box's left side is the closing line.
            out.extend(tail(start, tip, end));
        }
        out.push(cmd);
    }
    out
}

fn tail(start: (f64, f64), tip: (f64, f64), end: (f64, f64)) -> [Cmd; 3] {
    [
        Cmd::Line(start.0, start.1),
        Cmd::Line(tip.0, tip.1),
        Cmd::Line(end.0, end.1),
    ]
}

fn ellipse_with_tail(rect: Rect, tip: (f64, f64)) -> Vec<Cmd> {
    const STEPS: usize = 8;
    const HALF: f64 = 0.24;
    let (rx, ry) = (rect.width / 2., rect.height / 2.);
    let center = (rect.x + rx, rect.y + ry);
    let toward = ((tip.0 - center.0) / rx, (tip.1 - center.1) / ry);
    if toward.0.hypot(toward.1) <= 1. {
        return ellipse_path(rect);
    }
    let angle = toward.1.atan2(toward.0);
    let step = (TAU - HALF * 2.) / STEPS as f64;
    let pull = 4. / 3. * (step / 4.).tan();
    let on = |angle: f64| (center.0 + rx * angle.cos(), center.1 + ry * angle.sin());
    let slope = |angle: f64| (-rx * angle.sin() * pull, ry * angle.cos() * pull);
    let first = on(angle + HALF);
    let mut path = vec![Cmd::Move(first.0, first.1)];
    for index in 0..STEPS {
        let (a, b) = (
            angle + HALF + step * index as f64,
            angle + HALF + step * (index + 1) as f64,
        );
        let (start, end, out, back) = (on(a), on(b), slope(a), slope(b));
        path.push(Cmd::Cubic(
            start.0 + out.0,
            start.1 + out.1,
            end.0 - back.0,
            end.1 - back.1,
            end.0,
            end.1,
        ));
    }
    path.push(Cmd::Line(tip.0, tip.1));
    path.push(Cmd::Close);
    path
}

fn cloud_with_bubbles(rect: Rect, tip: (f64, f64), size: f64) -> Vec<Vec<Cmd>> {
    const INSET: f64 = 0.87;
    const BULGE: f64 = 1.27;
    let (rx, ry) = (rect.width / 2., rect.height / 2.);
    let center = (rect.x + rx, rect.y + ry);
    let on = |index: usize, reach: f64| {
        let angle = TAU * (index % CLOUD_BUMPS) as f64 / CLOUD_BUMPS as f64 + TAU / 4.;
        (
            center.0 + rx * reach * angle.cos(),
            center.1 + ry * reach * angle.sin(),
        )
    };
    let first = on(0, INSET);
    let mut cloud = vec![Cmd::Move(first.0, first.1)];
    for index in 0..CLOUD_BUMPS {
        let (out, back, end) = (
            on(index, INSET * BULGE),
            on(index + 1, INSET * BULGE),
            on(index + 1, INSET),
        );
        cloud.push(Cmd::Cubic(out.0, out.1, back.0, back.1, end.0, end.1));
    }
    cloud.push(Cmd::Close);
    let mut paths = vec![cloud];
    let (dx, dy) = (tip.0 - center.0, tip.1 - center.1);
    let reach = (dx / rx).hypot(dy / ry);
    if reach <= 1. {
        return paths;
    }
    let edge = (center.0 + dx / reach, center.1 + dy / reach);
    for (along, radius) in [(0.22, 0.34), (0.62, 0.23), (1., 0.14)] {
        let radius = size * radius;
        let at = (
            edge.0 + (tip.0 - edge.0) * along,
            edge.1 + (tip.1 - edge.1) * along,
        );
        paths.push(ellipse_path(Rect {
            x: at.0 - radius,
            y: at.1 - radius,
            width: radius * 2.,
            height: radius * 2.,
        }));
    }
    paths
}

pub fn form_path(form: ShapeForm, rect: Rect) -> Vec<Cmd> {
    let place = |points: &[(f64, f64)]| {
        let points: Vec<(f64, f64)> = points
            .iter()
            .map(|(x, y)| (rect.x + x * rect.width, rect.y + y * rect.height))
            .collect();
        polygon_path(&points)
    };
    match form {
        ShapeForm::RoundedRectangle => rounded_rect_path(rect, rect.width.min(rect.height) * 0.18),
        ShapeForm::Triangle => place(&[(0.5, 0.), (1., 1.), (0., 1.)]),
        ShapeForm::Diamond => place(&[(0.5, 0.), (1., 0.5), (0.5, 1.), (0., 0.5)]),
        ShapeForm::Pentagon => place(&star_points(5, 1.)),
        ShapeForm::Hexagon => place(&[
            (0.25, 0.),
            (0.75, 0.),
            (1., 0.5),
            (0.75, 1.),
            (0.25, 1.),
            (0., 0.5),
        ]),
        ShapeForm::Star => place(&star_points(5, 0.42)),
        ShapeForm::Heart => {
            let at = |x: f64, y: f64| (rect.x + x * rect.width, rect.y + y * rect.height);
            let curve = |a: (f64, f64), b: (f64, f64), end: (f64, f64)| {
                let (a, b, end) = (at(a.0, a.1), at(b.0, b.1), at(end.0, end.1));
                Cmd::Cubic(a.0, a.1, b.0, b.1, end.0, end.1)
            };
            let start = at(0.5, 0.22);
            vec![
                Cmd::Move(start.0, start.1),
                curve((0.58, 0.07), (0.67, 0.), (0.76, 0.)),
                curve((0.9, 0.), (1., 0.12), (1., 0.3)),
                curve((1., 0.6), (0.72, 0.8), (0.5, 1.)),
                curve((0.28, 0.8), (0., 0.6), (0., 0.3)),
                curve((0., 0.12), (0.1, 0.), (0.24, 0.)),
                curve((0.33, 0.), (0.42, 0.07), (0.5, 0.22)),
                Cmd::Close,
            ]
        }
        ShapeForm::Check => place(&[
            (0., 0.56),
            (0.13, 0.41),
            (0.36, 0.66),
            (0.87, 0.05),
            (1., 0.19),
            (0.37, 0.95),
        ]),
        ShapeForm::Cross => {
            let t = 0.17;
            place(&[
                (t, 0.),
                (0.5, 0.5 - t),
                (1. - t, 0.),
                (1., t),
                (0.5 + t, 0.5),
                (1., 1. - t),
                (1. - t, 1.),
                (0.5, 0.5 + t),
                (t, 1.),
                (0., 1. - t),
                (0.5 - t, 0.5),
                (0., t),
            ])
        }
    }
}

/// `inner` is the radius between points; 1 gives a regular polygon.
fn star_points(points: usize, inner: f64) -> Vec<(f64, f64)> {
    let count = if inner < 1. { points * 2 } else { points };
    let raw: Vec<(f64, f64)> = (0..count)
        .map(|index| {
            let angle = TAU * index as f64 / count as f64 - TAU / 4.;
            let radius = if inner < 1. && index % 2 == 1 {
                inner
            } else {
                1.
            };
            (radius * angle.cos(), radius * angle.sin())
        })
        .collect();
    let span = |pick: fn(&(f64, f64)) -> f64| {
        let low = raw.iter().map(pick).fold(f64::INFINITY, f64::min);
        let high = raw.iter().map(pick).fold(f64::NEG_INFINITY, f64::max);
        (low, high - low)
    };
    let (x, y) = (span(|point| point.0), span(|point| point.1));
    raw.iter()
        .map(|point| ((point.0 - x.0) / x.1, (point.1 - y.0) / y.1))
        .collect()
}

pub fn form_ops(annotation: &Annotation, unit: f64) -> Vec<Op> {
    let Some(color) = parse_css_rgba(&annotation.stroke_color, annotation.opacity) else {
        return Vec::new();
    };
    let path = form_path(form_of(annotation), normalized_rect(annotation));
    if is_filled(annotation) {
        vec![Op::Fill { path, color }]
    } else if annotation.stroke_width > 0. {
        line_ops(
            path,
            line_style_of(annotation),
            color,
            annotation.stroke_width,
            false,
            unit,
        )
    } else {
        Vec::new()
    }
}

fn flattened(path: &[Cmd]) -> Vec<(f64, f64)> {
    flatten(path, 10)
}

/// `path` as one run of straight pieces, `steps` to a curve.
pub(super) fn flatten(path: &[Cmd], steps: u32) -> Vec<(f64, f64)> {
    let mut at = (0., 0.);
    let mut points = Vec::new();
    for cmd in path {
        match *cmd {
            Cmd::Move(x, y) | Cmd::Line(x, y) => {
                at = (x, y);
                points.push(at);
            }
            Cmd::Quad(cx, cy, x, y) => {
                for step in 1..=steps {
                    let t = f64::from(step) / f64::from(steps);
                    points.push(super::quad_point(at, (cx, cy), (x, y), t));
                }
                at = (x, y);
            }
            Cmd::Cubic(ax, ay, bx, by, x, y) => {
                for step in 1..=steps {
                    let t = f64::from(step) / f64::from(steps);
                    let u = 1. - t;
                    let blend = |p0: f64, p1: f64, p2: f64, p3: f64| {
                        u * u * u * p0 + 3. * u * u * t * p1 + 3. * u * t * t * p2 + t * t * t * p3
                    };
                    points.push((blend(at.0, ax, bx, x), blend(at.1, ay, by, y)));
                }
                at = (x, y);
            }
            Cmd::Close => {}
        }
    }
    points
}

fn outline_gap(points: &[(f64, f64)], point: (f64, f64)) -> f64 {
    (0..points.len())
        .map(|index| {
            super::distance_to_segment(point, points[index], points[(index + 1) % points.len()])
        })
        .fold(f64::INFINITY, f64::min)
}

pub fn form_outline_distance(annotation: &Annotation, point: (f64, f64)) -> f64 {
    let path = form_path(form_of(annotation), normalized_rect(annotation));
    outline_gap(&flattened(&path), point)
}

pub fn hit_form(annotation: &Annotation, point: (f64, f64), tolerance: f64) -> bool {
    let points = flattened(&form_path(form_of(annotation), normalized_rect(annotation)));
    outline_gap(&points, point) <= tolerance
        || (is_filled(annotation) && super::point_in_polygon(point, &points))
}

pub fn hit_callout(annotation: &Annotation, point: (f64, f64), tolerance: f64) -> bool {
    inside(normalized_rect(annotation), point)
        || callout_ops(annotation, 1.).iter().any(|op| {
            let points = flattened(op.path());
            super::point_in_polygon(point, &points) || outline_gap(&points, point) <= tolerance
        })
}
