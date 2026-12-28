use std::f64::consts::{PI, TAU};

use cap_project::{Annotation, LineStyle};

use super::{Cmd, Op, Rgba, flatten, is_filled, polygon_path};

type Dot = (f64, f64);

pub const LINE_STYLES: [LineStyle; 17] = [
    LineStyle::Solid,
    LineStyle::Dashed1,
    LineStyle::Dashed2,
    LineStyle::Dashed3,
    LineStyle::Dashed4,
    LineStyle::Dashed5,
    LineStyle::Dashed6,
    LineStyle::Cloud,
    LineStyle::FencelineCircle,
    LineStyle::FencelineSquare,
    LineStyle::Gas,
    LineStyle::HotWater,
    LineStyle::ZigZag,
    LineStyle::Insulation,
    LineStyle::Double,
    LineStyle::Tracks,
    LineStyle::Road,
];

/// Half the distance between the outer lines of a double line, in line widths.
const RAIL: f64 = 2.7;
const TIE: f64 = 3.6;
const SYMBOL: f64 = 2.1;
const LETTER_HEIGHT: f64 = 4.2;
const LETTER_GAP: f64 = 0.24;
const WAVE: f64 = 3.6;
/// How sharply a path has to turn, in radians, to count as a corner.
const CORNER: f64 = 0.5;

pub fn line_style_of(annotation: &Annotation) -> LineStyle {
    if is_filled(annotation) {
        return LineStyle::Solid;
    }
    annotation
        .style
        .as_ref()
        .and_then(|style| style.line_style)
        .unwrap_or(LineStyle::Solid)
}

/// How far a line reaches to each side of its path, in line widths.
fn reach(style: LineStyle) -> f64 {
    match style {
        LineStyle::Cloud => 5.8,
        LineStyle::FencelineCircle | LineStyle::FencelineSquare => SYMBOL + 0.5,
        LineStyle::Gas | LineStyle::HotWater => LETTER_HEIGHT / 2.,
        LineStyle::ZigZag | LineStyle::Insulation => WAVE + 0.5,
        LineStyle::Double | LineStyle::Road => RAIL + 0.5,
        LineStyle::Tracks => TIE,
        _ => 0.5,
    }
}

pub fn line_reach(annotation: &Annotation) -> f64 {
    reach(line_style_of(annotation)) * annotation.stroke_width.max(0.)
}

/// A path as straight pieces that can be measured and cut by distance.
struct Track {
    points: Vec<Dot>,
    /// The distance along the path at each point.
    at: Vec<f64>,
    closed: bool,
}

impl Track {
    fn new(points: Vec<Dot>, closed: bool) -> Option<Self> {
        let mut kept: Vec<Dot> = Vec::with_capacity(points.len() + 1);
        for point in points {
            if kept.last().is_none_or(|last| gap(*last, point) > 1e-6) {
                kept.push(point);
            }
        }
        if closed
            && let (Some(&first), Some(&last)) = (kept.first(), kept.last())
            && gap(first, last) > 1e-6
        {
            kept.push(first);
        }
        if kept.len() < 2 {
            return None;
        }
        let mut at = Vec::with_capacity(kept.len());
        let mut total = 0.;
        at.push(0.);
        for pair in kept.windows(2) {
            total += gap(pair[0], pair[1]);
            at.push(total);
        }
        Some(Self {
            points: kept,
            at,
            closed,
        })
    }

    fn of(path: &[Cmd]) -> Option<Self> {
        Self::new(flatten(path, 32), path.last() == Some(&Cmd::Close))
    }

    fn length(&self) -> f64 {
        self.at.last().copied().unwrap_or(0.)
    }

    fn wrapped(&self, distance: f64) -> f64 {
        if self.closed {
            distance.rem_euclid(self.length())
        } else {
            distance.clamp(0., self.length())
        }
    }

    /// The point at a distance along the path, and the direction there.
    fn sample(&self, distance: f64) -> (Dot, Dot) {
        let distance = self.wrapped(distance);
        let index = self
            .at
            .partition_point(|at| *at <= distance)
            .clamp(1, self.points.len() - 1);
        let (a, b) = (self.points[index - 1], self.points[index]);
        let length = gap(a, b);
        let along = (distance - self.at[index - 1]) / length;
        let direction = ((b.0 - a.0) / length, (b.1 - a.1) / length);
        (
            (a.0 + (b.0 - a.0) * along, a.1 + (b.1 - a.1) * along),
            direction,
        )
    }

    /// The point `side` to the left of the path, seen along it.
    fn beside(&self, distance: f64, side: f64) -> Dot {
        let (point, (dx, dy)) = self.sample(distance);
        (point.0 + dy * side, point.1 - dx * side)
    }

    fn cut(&self, from: f64, to: f64) -> Vec<Dot> {
        let length = self.length();
        let (from, to) = if self.closed {
            (from, to.min(from + length))
        } else {
            (from.max(0.), to.min(length))
        };
        if to <= from {
            return Vec::new();
        }
        let mut points = vec![self.sample(from).0];
        let first_lap = (from / length).floor() as i64;
        let last_lap = (to / length).floor() as i64;
        for lap in first_lap..=last_lap {
            let start = lap as f64 * length;
            for (point, at) in self.points.iter().zip(&self.at).skip(1) {
                let at = start + at;
                if at > from + 1e-6 && at < to - 1e-6 {
                    points.push(*point);
                }
            }
        }
        // The end of a closed path is its start, so it needs the piece before it.
        points.push(if self.closed && (to % length).abs() < 1e-6 {
            self.points[0]
        } else {
            self.sample(to).0
        });
        points
    }

    fn corners(&self) -> Vec<f64> {
        let turn = |a: Dot, b: Dot, c: Dot| {
            let (one, two) = ((b.1 - a.1).atan2(b.0 - a.0), (c.1 - b.1).atan2(c.0 - b.0));
            (two - one + PI).rem_euclid(TAU) - PI
        };
        let mut corners: Vec<f64> = self
            .points
            .windows(3)
            .zip(&self.at[1..])
            .filter(|(three, _)| turn(three[0], three[1], three[2]).abs() > CORNER)
            .map(|(_, at)| *at)
            .collect();
        let count = self.points.len();
        if self.closed
            && count > 3
            && turn(self.points[count - 2], self.points[0], self.points[1]).abs() > CORNER
        {
            corners.push(0.);
        }
        corners
    }

    /// Where evenly spaced symbols go. Round a closed shape they are turned so
    /// that none sits on a corner if that can be helped.
    fn symbols(&self, spacing: f64) -> Vec<f64> {
        const TURNS: usize = 24;
        let length = self.length();
        let count = (length / spacing).round().max(1.);
        let step = length / count;
        let places = |shift: f64| -> Vec<f64> {
            (0..count as usize)
                .map(|index| (index as f64 + 0.5) * step + shift)
                .collect()
        };
        let corners = self.corners();
        if !self.closed || corners.is_empty() {
            return places(0.);
        }
        let clearance = |shift: f64| {
            places(shift)
                .iter()
                .flat_map(|place| {
                    corners.iter().map(move |corner| {
                        let apart = (place - corner).rem_euclid(length);
                        apart.min(length - apart)
                    })
                })
                .fold(f64::INFINITY, f64::min)
        };
        let mut best = (0., clearance(0.));
        for turn in 1..TURNS {
            let shift = step * turn as f64 / TURNS as f64;
            let room = clearance(shift);
            if room > best.1 + 1e-6 {
                best = (shift, room);
            }
        }
        places(best.0)
    }

    /// The path moved sideways, with its corners kept sharp.
    fn offset(&self, side: f64) -> Vec<Cmd> {
        const LONGEST_MITER: f64 = 3.;
        let count = self.points.len();
        let normal = |a: Dot, b: Dot| {
            let length = gap(a, b);
            ((b.1 - a.1) / length, (a.0 - b.0) / length)
        };
        let last = if self.closed { count - 1 } else { count };
        let moved: Vec<Dot> = (0..last)
            .map(|index| {
                let point = self.points[index];
                let before = if index > 0 {
                    Some(normal(self.points[index - 1], point))
                } else {
                    self.closed.then(|| normal(self.points[count - 2], point))
                };
                let after = (index + 1 < count).then(|| normal(point, self.points[index + 1]));
                let (one, two) = match (before, after) {
                    (Some(one), Some(two)) => (one, two),
                    (Some(only), None) | (None, Some(only)) => (only, only),
                    (None, None) => return point,
                };
                let middle = (one.0 + two.0, one.1 + two.1);
                let length = middle.0.hypot(middle.1);
                if length < 1e-6 {
                    return (point.0 + one.0 * side, point.1 + one.1 * side);
                }
                let stretch = (2. / length).min(LONGEST_MITER);
                (
                    point.0 + middle.0 / length * side * stretch,
                    point.1 + middle.1 / length * side * stretch,
                )
            })
            .collect();
        let mut path = open_path(&moved);
        if self.closed {
            path.push(Cmd::Close);
        }
        path
    }
}

fn gap(a: Dot, b: Dot) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn open_path(points: &[Dot]) -> Vec<Cmd> {
    points
        .iter()
        .enumerate()
        .map(|(index, (x, y))| {
            if index == 0 {
                Cmd::Move(*x, *y)
            } else {
                Cmd::Line(*x, *y)
            }
        })
        .collect()
}

/// Dash and gap lengths in turn, in line widths.
fn dashes(style: LineStyle) -> Option<&'static [f64]> {
    Some(match style {
        LineStyle::Dashed1 => &[1.4, 1.4],
        LineStyle::Dashed2 => &[3., 2.2],
        LineStyle::Dashed3 => &[5., 4.],
        LineStyle::Dashed4 => &[4.5, 2.4, 1.4, 2.4],
        LineStyle::Dashed5 => &[14., 2.6, 4., 2.6],
        LineStyle::Dashed6 => &[8., 4.],
        _ => return None,
    })
}

fn dashed(track: &Track, pattern: &[f64], width: f64) -> Vec<Cmd> {
    let length = track.length();
    let period = pattern.iter().sum::<f64>() * width;
    // An open line ends with a dash, so its last gap falls outside it.
    let spare = if track.closed {
        0.
    } else {
        pattern.last().copied().unwrap_or(0.) * width
    };
    let count = ((length + spare) / period).round().max(1.);
    let stretch = length / (count * period - spare);
    // Round a closed shape the first dash covers the corner it starts from.
    let mut at = if track.closed {
        -pattern[0] * width * stretch / 2.
    } else {
        0.
    };
    let mut path = Vec::new();
    for _ in 0..count as usize {
        for pair in pattern.chunks(2) {
            let dash = pair[0] * width * stretch;
            path.extend(open_path(&track.cut(at, at + dash)));
            at += dash + pair.get(1).copied().unwrap_or(0.) * width * stretch;
        }
    }
    path
}

/// Everything of the path outside `half` to each side of the symbols.
fn between_symbols(track: &Track, symbols: &[f64], half: f64) -> Vec<Cmd> {
    let mut path = Vec::new();
    if track.closed {
        for (index, symbol) in symbols.iter().enumerate() {
            let next = symbols
                .get(index + 1)
                .copied()
                .unwrap_or(symbols[0] + track.length());
            path.extend(open_path(&track.cut(symbol + half, next - half)));
        }
        return path;
    }
    let mut from = 0.;
    for symbol in symbols {
        path.extend(open_path(&track.cut(from, symbol - half)));
        from = symbol + half;
    }
    path.extend(open_path(&track.cut(from, track.length())));
    path
}

fn letter(character: char) -> (f64, Vec<Cmd>) {
    use Cmd::{Cubic, Line, Move};
    match character {
        'G' => (
            0.8,
            vec![
                Move(0.78, 0.24),
                Cubic(0.7, 0.08, 0.58, 0., 0.42, 0.),
                Cubic(0.16, 0., 0., 0.2, 0., 0.5),
                Cubic(0., 0.8, 0.16, 1., 0.42, 1.),
                Cubic(0.62, 1., 0.8, 0.88, 0.8, 0.7),
                Line(0.8, 0.54),
                Line(0.46, 0.54),
            ],
        ),
        'A' => (
            0.84,
            vec![
                Move(0., 1.),
                Line(0.42, 0.),
                Line(0.84, 1.),
                Move(0.15, 0.66),
                Line(0.69, 0.66),
            ],
        ),
        'S' => (
            0.68,
            vec![
                Move(0.65, 0.23),
                Cubic(0.61, 0.08, 0.5, 0., 0.34, 0.),
                Cubic(0.16, 0., 0.03, 0.1, 0.03, 0.26),
                Cubic(0.03, 0.42, 0.18, 0.46, 0.35, 0.5),
                Cubic(0.55, 0.54, 0.68, 0.6, 0.68, 0.75),
                Cubic(0.68, 0.9, 0.54, 1., 0.35, 1.),
                Cubic(0.16, 1., 0.04, 0.91, 0., 0.75),
            ],
        ),
        'H' => (
            0.72,
            vec![
                Move(0., 0.),
                Line(0., 1.),
                Move(0.72, 0.),
                Line(0.72, 1.),
                Move(0., 0.5),
                Line(0.72, 0.5),
            ],
        ),
        _ => (
            1.1,
            vec![
                Move(0., 0.),
                Line(0.27, 1.),
                Line(0.55, 0.08),
                Line(0.83, 1.),
                Line(1.1, 0.),
            ],
        ),
    }
}

fn word_width(word: &str) -> f64 {
    word.chars()
        .map(|character| letter(character).0 + LETTER_GAP)
        .sum::<f64>()
        - LETTER_GAP
}

/// A word drawn with single strokes, centred on a point of the path and never
/// upside down.
fn word_on(track: &Track, place: f64, word: &str, height: f64) -> Vec<Cmd> {
    let (center, (mut dx, mut dy)) = track.sample(place);
    if dx < -1e-6 || (dx.abs() <= 1e-6 && dy > 0.) {
        (dx, dy) = (-dx, -dy);
    }
    let mut left = -word_width(word) / 2.;
    let mut path = Vec::new();
    for character in word.chars() {
        let (width, glyph) = letter(character);
        let at = |x: f64, y: f64| {
            let (x, y) = ((left + x) * height, (y - 0.5) * height);
            (center.0 + dx * x - dy * y, center.1 + dy * x + dx * y)
        };
        path.extend(glyph.into_iter().map(|cmd| match cmd {
            Cmd::Move(x, y) => {
                let to = at(x, y);
                Cmd::Move(to.0, to.1)
            }
            Cmd::Line(x, y) => {
                let to = at(x, y);
                Cmd::Line(to.0, to.1)
            }
            Cmd::Quad(cx, cy, x, y) => {
                let (control, to) = (at(cx, cy), at(x, y));
                Cmd::Quad(control.0, control.1, to.0, to.1)
            }
            Cmd::Cubic(ax, ay, bx, by, x, y) => {
                let (a, b, to) = (at(ax, ay), at(bx, by), at(x, y));
                Cmd::Cubic(a.0, a.1, b.0, b.1, to.0, to.1)
            }
            Cmd::Close => Cmd::Close,
        }));
        left += width + LETTER_GAP;
    }
    path
}

fn symbol_on(track: &Track, place: f64, half: f64, square: bool) -> Vec<Cmd> {
    let (center, (dx, dy)) = track.sample(place);
    let steps = if square { 4 } else { 28 };
    let radius = if square { half * 2_f64.sqrt() } else { half };
    let points: Vec<Dot> = (0..steps)
        .map(|step| {
            let angle = TAU * (step as f64 + 0.5) / steps as f64;
            let (x, y) = (angle.cos() * radius, angle.sin() * radius);
            (center.0 + dx * x - dy * y, center.1 + dy * x + dx * y)
        })
        .collect();
    polygon_path(&points)
}

/// Bumps on the outer side of a closed shape, and on the upper side of a line.
fn cloud(track: &Track, width: f64) -> Vec<Cmd> {
    const STEPS: usize = 14;
    const PERIOD: f64 = 7.4;
    let length = track.length();
    let count = (length / (PERIOD * width)).round().max(1.);
    let period = length / count;
    let side = match (track.closed, track.points.first(), track.points.last()) {
        (false, Some(first), Some(last)) if last.0 < first.0 => -1.,
        _ => 1.,
    };
    let radius = period * 0.55;
    let (from, to) = (PI + 0.5, 0.44);
    let mut path = Vec::new();
    for bump in 0..count as usize {
        let points: Vec<Dot> = (0..=STEPS)
            .map(|step| {
                let angle = from + (to - from) * step as f64 / STEPS as f64;
                let along = (bump as f64 + 0.5) * period + radius * angle.cos();
                // Past the ends of an open line the bump goes straight on.
                let over = if track.closed {
                    0.
                } else {
                    along - along.clamp(0., length)
                };
                let point = track.beside(along, side * (radius * angle.sin() + radius * 0.3));
                let (_, direction) = track.sample(along);
                (point.0 + direction.0 * over, point.1 + direction.1 * over)
            })
            .collect();
        path.extend(open_path(&points));
    }
    path
}

fn zig_zag(track: &Track, width: f64) -> Vec<Cmd> {
    // Smaller teeth keep the outline of a closed shape readable.
    let (period, height) = if track.closed { (7., 2.) } else { (12., WAVE) };
    let length = track.length();
    let count = (length / (period * width)).round().max(1.) as usize;
    let quarter = length / (count * 4) as f64;
    let mut points = Vec::with_capacity(count * 2 + 2);
    if !track.closed {
        points.push(track.sample(0.).0);
    }
    for index in 0..count * 2 {
        let side = if index % 2 == 0 { height } else { -height };
        points.push(track.beside((index * 2 + 1) as f64 * quarter, side * width));
    }
    if track.closed {
        return polygon_path(&points);
    }
    points.push(track.sample(length).0);
    open_path(&points)
}

/// One curve that loops back on itself at the top and at the bottom.
fn insulation(track: &Track, width: f64) -> Vec<Cmd> {
    const STEPS: usize = 24;
    const LOOP: f64 = 0.5;
    let length = track.length();
    let count = (length / (4.2 * width)).round().max(1.) as usize;
    let period = length / count as f64;
    let points: Vec<Dot> = (0..=count * STEPS)
        .map(|step| {
            let turn = TAU * step as f64 / STEPS as f64;
            let along = period * (turn / TAU - LOOP * (turn * 2.).sin());
            track.beside(along, WAVE * width * turn.cos())
        })
        .collect();
    open_path(&points)
}

fn rails(track: &Track, width: f64) -> Vec<Cmd> {
    let mut path = track.offset(RAIL * width);
    path.extend(track.offset(-RAIL * width));
    path
}

fn ties(track: &Track, width: f64) -> Vec<Cmd> {
    let length = track.length();
    let count = (length / (7.2 * width)).round().max(1.);
    (0..count as usize)
        .flat_map(|index| {
            let at = (index as f64 + 0.5) * length / count;
            let (from, to) = (
                track.beside(at, TIE * width),
                track.beside(at, -TIE * width),
            );
            [Cmd::Move(from.0, from.1), Cmd::Line(to.0, to.1)]
        })
        .collect()
}

pub fn line_ops(
    path: Vec<Cmd>,
    style: LineStyle,
    color: Rgba,
    width: f64,
    round: bool,
    unit: f64,
) -> Vec<Op> {
    let stroke = |path: Vec<Cmd>, width: f64, round: bool| Op::Stroke {
        path,
        color,
        width,
        round,
    };
    if style == LineStyle::Solid {
        return vec![stroke(path, width, round)];
    }
    let Some(track) = Track::of(&path) else {
        return vec![stroke(path, width, round)];
    };
    // Patterns of a hairline stay large enough to tell apart.
    let size = width.max(1.5 * unit);
    let length = track.length();
    if let Some(pattern) = dashes(style) {
        if length <= pattern[0] * size {
            return vec![stroke(path, width, round)];
        }
        return vec![stroke(dashed(&track, pattern, size), width, false)];
    }
    match style {
        LineStyle::FencelineCircle | LineStyle::FencelineSquare => {
            let half = SYMBOL * size;
            if length <= half * 4. {
                return vec![stroke(path, width, round)];
            }
            let symbols = track.symbols((24. * size).max(48. * unit));
            let square = style == LineStyle::FencelineSquare;
            let mut line = between_symbols(&track, &symbols, half);
            for symbol in &symbols {
                line.extend(symbol_on(&track, *symbol, half, square));
            }
            vec![stroke(line, width, false)]
        }
        LineStyle::Gas | LineStyle::HotWater => {
            let word = if style == LineStyle::Gas { "GAS" } else { "HW" };
            let height = (LETTER_HEIGHT * size).max(9. * unit);
            let half = (word_width(word) / 2. + 0.45) * height;
            if length <= half * 2.6 {
                return vec![stroke(path, width, round)];
            }
            let symbols = track.symbols((34. * size).max(half * 4.));
            let letters = symbols
                .iter()
                .flat_map(|symbol| word_on(&track, *symbol, word, height))
                .collect();
            vec![
                stroke(between_symbols(&track, &symbols, half), width, false),
                stroke(letters, height * 0.14, false),
            ]
        }
        LineStyle::Cloud => vec![stroke(cloud(&track, size), width, true)],
        LineStyle::ZigZag => vec![stroke(zig_zag(&track, size), width, true)],
        LineStyle::Insulation => vec![stroke(insulation(&track, size), width * 0.8, true)],
        LineStyle::Double => vec![stroke(rails(&track, size), width, false)],
        LineStyle::Tracks => {
            let mut line = rails(&track, size);
            line.extend(ties(&track, size));
            vec![stroke(line, width, false)]
        }
        LineStyle::Road => vec![
            stroke(rails(&track, size), width, false),
            stroke(dashed(&track, &[3., 2.6], size), width * 0.8, false),
        ],
        _ => vec![stroke(path, width, round)],
    }
}

/// An arrow whose shaft has a line style: the shaft stops where its solid
/// heads begin.
pub fn styled_arrow(
    shaft: &[Cmd],
    style: LineStyle,
    both_ends: bool,
    color: Rgba,
    width: f64,
    unit: f64,
) -> Vec<Op> {
    let Some(track) = Track::of(shaft) else {
        return Vec::new();
    };
    let width = width.max(unit);
    let length = track.length();
    let half = (width * (reach(style) + 1.6)).max(8. * unit);
    let room = if both_ends { 0.4 } else { 0.7 };
    let head = (half * 2.1).max(18. * unit).min(length * room);
    let half = half.min(head * 0.6);
    let from = if both_ends { head } else { 0. };
    let mut ops = line_ops(
        open_path(&track.cut(from, length - head)),
        style,
        color,
        width,
        false,
        unit,
    );
    let mut tip = |end: f64, base: f64| {
        let (end, base) = (track.sample(end).0, track.sample(base).0);
        let span = gap(end, base).max(f64::EPSILON);
        let (px, py) = (
            -(end.1 - base.1) / span * half,
            (end.0 - base.0) / span * half,
        );
        ops.push(Op::Fill {
            path: polygon_path(&[(base.0 + px, base.1 + py), end, (base.0 - px, base.1 - py)]),
            color,
        });
    };
    tip(length, length - head);
    if both_ends {
        tip(0., head);
    }
    ops
}
