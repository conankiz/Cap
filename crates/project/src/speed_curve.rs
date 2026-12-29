//! A clip's speed curve: the speed rises and falls through the clip along a
//! line drawn through a few points.
//!
//! The editor keeps the clip whole, its `timescale` being the curve's average,
//! so it is as long as it plays. The renderer, the audio and the captions get
//! [`TimelineConfiguration::with_speed_curves_applied`]: the clip cut into
//! pieces short enough that each can play at one speed.

use std::{borrow::Cow, sync::Arc};

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{ClipSpeedAudioMode, TimelineConfiguration, TimelineSegment};

pub const MIN_CURVE_SPEED: f64 = 0.25;
pub const MAX_CURVE_SPEED: f64 = 8.0;
/// The least two points of a curve may be apart, as a share of the clip.
pub const MIN_CURVE_POINT_GAP: f64 = 0.02;

const CELLS: usize = 512;
/// How far, as a ratio, the speed may drift within one piece.
const PIECE_SPEED_RATIO: f64 = 1.06;
const MIN_PIECE_SECS: f64 = 1. / 30.;

/// One point of a speed curve: how far into the clip's footage it is, from 0
/// to 1, and the speed there.
#[derive(Type, Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpeedPoint {
    pub position: f64,
    pub speed: f64,
}

/// The curve ready to use: its points checked, and how much play time has
/// passed at each step through the footage.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeedCurve {
    points: Vec<SpeedPoint>,
    /// `elapsed[i]` is the play time, for footage one second long, up to
    /// `i / CELLS`.
    elapsed: Vec<f64>,
}

impl SpeedCurve {
    /// `None` for fewer than two usable points.
    pub fn new(points: &[SpeedPoint]) -> Option<Self> {
        let mut points: Vec<SpeedPoint> = points
            .iter()
            .filter(|point| point.position.is_finite() && point.speed.is_finite())
            .map(|point| SpeedPoint {
                position: point.position.clamp(0., 1.),
                speed: point.speed.clamp(MIN_CURVE_SPEED, MAX_CURVE_SPEED),
            })
            .collect();
        points.sort_by(|a, b| a.position.total_cmp(&b.position));
        points.dedup_by(|next, previous| next.position - previous.position < 1e-9);
        if points.len() < 2 {
            return None;
        }
        let mut elapsed = Vec::with_capacity(CELLS + 1);
        let mut total = 0.;
        elapsed.push(total);
        for cell in 0..CELLS {
            total += 1. / (speed_at(&points, (cell as f64 + 0.5) / CELLS as f64) * CELLS as f64);
            elapsed.push(total);
        }
        Some(Self { points, elapsed })
    }

    pub fn points(&self) -> &[SpeedPoint] {
        &self.points
    }

    pub fn speed_at(&self, position: f64) -> f64 {
        speed_at(&self.points, position.clamp(0., 1.))
    }

    /// The one speed that would play the clip in the same time.
    pub fn average_speed(&self) -> f64 {
        1. / self.elapsed[CELLS]
    }

    /// The share of the play time gone when the footage is at `position`.
    pub fn played_at(&self, position: f64) -> f64 {
        let cell = position.clamp(0., 1.) * CELLS as f64;
        let index = (cell as usize).min(CELLS - 1);
        let (from, to) = (self.elapsed[index], self.elapsed[index + 1]);
        (from + (to - from) * (cell - index as f64)) / self.elapsed[CELLS]
    }

    /// Where the footage is when `played` of the play time is gone.
    pub fn position_at(&self, played: f64) -> f64 {
        let time = played.clamp(0., 1.) * self.elapsed[CELLS];
        let index = self
            .elapsed
            .partition_point(|elapsed| *elapsed <= time)
            .clamp(1, CELLS);
        let (from, to) = (self.elapsed[index - 1], self.elapsed[index]);
        ((index - 1) as f64 + (time - from) / (to - from)) / CELLS as f64
    }

    /// The curve of the footage between two positions, for a clip cut there.
    pub fn part(&self, from: f64, to: f64) -> Vec<SpeedPoint> {
        let (from, to) = (from.clamp(0., 1.), to.clamp(0., 1.));
        let width = (to - from).max(1e-9);
        let mut positions = vec![from, to];
        positions.extend(
            self.points
                .iter()
                .map(|point| point.position)
                .filter(|position| *position > from && *position < to),
        );
        // A bend cut through keeps its shape with a point in the middle of
        // what is left of it.
        for cut in [from, to] {
            let next = self.points.partition_point(|point| point.position <= cut);
            if let (Some(a), Some(b)) = (
                next.checked_sub(1).and_then(|index| self.points.get(index)),
                self.points.get(next),
            ) && (a.speed - b.speed).abs() > 1e-9
                && cut - a.position > MIN_CURVE_POINT_GAP
                && b.position - cut > MIN_CURVE_POINT_GAP
            {
                let (left, right) = (a.position.max(from), b.position.min(to));
                if right - left > 2. * MIN_CURVE_POINT_GAP * width {
                    positions.push((left + right) / 2.);
                }
            }
        }
        positions.sort_by(f64::total_cmp);
        positions.dedup_by(|next, previous| *next - *previous < 1e-9);
        positions
            .into_iter()
            .map(|position| SpeedPoint {
                position: (position - from) / width,
                speed: self.speed_at(position),
            })
            .collect()
    }

    /// Positions to cut the footage at so each piece can play at one speed.
    /// `edges` is the least share of the play time the first and last piece
    /// take, which a transition over them needs.
    fn cuts(&self, play_secs: f64, edges: (f64, f64)) -> Vec<f64> {
        let shortest = MIN_PIECE_SECS / play_secs.max(1e-9);
        let last_from = 1. - edges.1;
        let mut cuts = vec![0.];
        let mut from = 0.;
        let (mut low, mut high) = (f64::INFINITY, 0_f64);
        for cell in 0..CELLS {
            let position = cell as f64 / CELLS as f64;
            let speed = self.speed_at((cell as f64 + 0.5) / CELLS as f64);
            let played = self.played_at(position);
            if cell > 0
                && high.max(speed) / low.min(speed) > PIECE_SPEED_RATIO
                && played - from >= shortest
                && played >= edges.0
                && played <= last_from
                && 1. - played >= shortest
            {
                cuts.push(position);
                from = played;
                (low, high) = (f64::INFINITY, 0.);
            }
            low = low.min(speed);
            high = high.max(speed);
        }
        cuts.push(1.);
        cuts
    }
}

fn speed_at(points: &[SpeedPoint], position: f64) -> f64 {
    let next = points.partition_point(|point| point.position <= position);
    match (
        next.checked_sub(1).map(|index| points[index]),
        points.get(next),
    ) {
        (Some(a), Some(b)) => {
            let t = (position - a.position) / (b.position - a.position);
            let eased = t * t * (3. - 2. * t);
            (a.speed.ln() + (b.speed.ln() - a.speed.ln()) * eased).exp()
        }
        (Some(only), None) => only.speed,
        (None, Some(only)) => only.speed,
        (None, None) => 1.,
    }
}

/// How a clip's footage goes by as it plays, at one speed or along a curve.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPace {
    timescale: f64,
    length: f64,
    curve: Option<Arc<SpeedCurve>>,
}

impl ClipPace {
    pub fn constant(timescale: f64) -> Self {
        Self {
            timescale,
            length: 0.,
            curve: None,
        }
    }

    /// Seconds until the clip has played `footage` seconds of its footage.
    pub fn time_to(&self, footage: f64) -> f64 {
        match &self.curve {
            Some(curve) => self.length / self.timescale * curve.played_at(footage / self.length),
            None => footage / self.timescale,
        }
    }

    /// Seconds of footage gone by `elapsed` seconds into the clip.
    pub fn footage_after(&self, elapsed: f64) -> f64 {
        match &self.curve {
            Some(curve) => self.length * curve.position_at(elapsed * self.timescale / self.length),
            None => elapsed * self.timescale,
        }
    }

    pub fn slowest(&self) -> f64 {
        self.curve.as_ref().map_or(self.timescale, |curve| {
            curve
                .points
                .iter()
                .map(|point| point.speed)
                .fold(f64::INFINITY, f64::min)
        })
    }
}

impl TimelineSegment {
    pub fn curve(&self) -> Option<SpeedCurve> {
        SpeedCurve::new(self.speed_curve.as_deref()?)
    }

    pub fn pace(&self) -> ClipPace {
        let length = self.end - self.start;
        ClipPace {
            timescale: self.timescale,
            length,
            curve: self
                .curve()
                .filter(|_| length > 0. && self.duration() > 0.)
                .map(Arc::new),
        }
    }

    /// The footage time shown `elapsed` seconds into the clip.
    pub fn source_time_at(&self, elapsed: f64) -> f64 {
        self.start + self.pace().footage_after(elapsed)
    }

    /// How far into the clip the footage time `source` is shown.
    pub fn elapsed_at(&self, source: f64) -> f64 {
        self.pace().time_to(source - self.start)
    }

    /// The part of the clip between two footage times inside it, with its
    /// part of the curve; it plays exactly as long as it did in the whole.
    pub fn part(&self, from: f64, to: f64) -> Self {
        let mut part = self.clone();
        (part.start, part.end) = (from, to);
        if let Some(curve) = self.curve() {
            let length = (self.end - self.start).max(1e-9);
            let share = |source: f64| (source - self.start) / length;
            let plays = self.elapsed_at(to) - self.elapsed_at(from);
            if plays > 0. {
                part.timescale = (to - from) / plays;
            }
            part.speed_curve = Some(curve.part(share(from), share(to)));
        }
        part
    }

    fn pieces(&self, incoming: f64, outgoing: f64) -> Vec<Self> {
        let whole = |speed_curve| {
            let mut whole = self.clone();
            whole.speed_curve = speed_curve;
            vec![whole]
        };
        let Some(curve) = self.curve() else {
            return whole(None);
        };
        let play_secs = self.duration();
        if !play_secs.is_finite() || play_secs <= 0. {
            return whole(None);
        }
        let audio = self
            .speed_audio_mode
            .unwrap_or(ClipSpeedAudioMode::default());
        let edge = |transition: f64| (transition * 2. + 1e-3) / play_secs;
        let edges = if incoming > 0. || outgoing > 0. {
            (
                if incoming > 0. { edge(incoming) } else { 0. },
                if outgoing > 0. { edge(outgoing) } else { 0. },
            )
        } else {
            (0., 0.)
        };
        let length = self.end - self.start;
        curve
            .cuts(play_secs, edges)
            .windows(2)
            .map(|cut| {
                let mut piece = self.clone();
                piece.speed_curve = None;
                piece.speed_audio_mode = Some(audio);
                piece.start = self.start + length * cut[0];
                piece.end = if cut[1] >= 1. {
                    self.end
                } else {
                    self.start + length * cut[1]
                };
                piece.timescale = (piece.end - piece.start)
                    / (play_secs * (curve.played_at(cut[1]) - curve.played_at(cut[0])));
                // Exactly 1x takes another path through the audio engine,
                // which would be heard as a jump between two pieces.
                if piece.timescale == 1. {
                    piece.timescale = 1. + 1e-9;
                }
                piece
            })
            .collect()
    }
}

impl TimelineConfiguration {
    /// The timeline as it plays: every clip with a speed curve cut into
    /// pieces of one speed each. It is as long as this one.
    pub fn with_speed_curves_applied(&self) -> Cow<'_, Self> {
        if self
            .segments
            .iter()
            .all(|segment| segment.speed_curve.is_none())
        {
            return Cow::Borrowed(self);
        }
        let mut applied = self.clone();
        applied.segments.clear();
        let mut first_piece = Vec::with_capacity(self.segments.len());
        let transition = |index: usize| {
            self.effective_transition(index)
                .map_or(0., |transition| transition.duration)
        };
        for (index, segment) in self.segments.iter().enumerate() {
            first_piece.push(applied.segments.len() as u32);
            applied
                .segments
                .extend(segment.pieces(transition(index), transition(index + 1)));
        }
        applied.transitions.retain_mut(|transition| {
            let index = transition.segment_index as usize;
            let (Some(first), Some(effective)) =
                (first_piece.get(index), self.effective_transition(index))
            else {
                return false;
            };
            transition.segment_index = *first;
            transition.duration = effective.duration;
            true
        });
        Cow::Owned(applied)
    }

    pub fn apply_speed_curves(&mut self) {
        if let Cow::Owned(applied) = self.with_speed_curves_applied() {
            *self = applied;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(points: &[(f64, f64)]) -> Vec<SpeedPoint> {
        points
            .iter()
            .map(|&(position, speed)| SpeedPoint { position, speed })
            .collect()
    }

    fn timeline(clips: &[(f64, f64, &[(f64, f64)])]) -> TimelineConfiguration {
        let mut timeline: TimelineConfiguration =
            serde_json::from_value(serde_json::json!({ "segments": [], "zoomSegments": [] }))
                .unwrap();
        for (start, end, curve) in clips {
            let curve = points(curve);
            timeline.segments.push(TimelineSegment {
                start: *start,
                end: *end,
                timescale: SpeedCurve::new(&curve).map_or(1., |curve| curve.average_speed()),
                speed_curve: (!curve.is_empty()).then_some(curve),
                crop: None,
                ..Default::default()
            });
        }
        timeline
    }

    const BULLET: &[(f64, f64)] = &[(0., 5.), (0.35, 5.), (0.5, 0.5), (0.65, 5.), (1., 5.)];

    #[test]
    fn position_and_played_undo_each_other() {
        let curve = SpeedCurve::new(&points(BULLET)).unwrap();
        for step in 0..=20 {
            let position = f64::from(step) / 20.;
            assert!((curve.position_at(curve.played_at(position)) - position).abs() < 1e-6);
        }
        let flat = SpeedCurve::new(&points(&[(0., 2.), (1., 2.)])).unwrap();
        assert!((flat.average_speed() - 2.).abs() < 1e-9);
        assert!((flat.played_at(0.25) - 0.25).abs() < 1e-9);
    }

    #[test]
    fn a_curve_plays_as_long_in_pieces_as_whole() {
        let whole = timeline(&[(2., 12., BULLET), (0., 3., &[])]);
        let applied = whole.with_speed_curves_applied();
        assert!((applied.duration() - whole.duration()).abs() < 1e-6);
        assert!(applied.segments.len() > 10 && applied.segments.len() < 200);
        assert_eq!(applied.segments[0].start, 2.);
        for pair in applied.segments[..applied.segments.len() - 1].windows(2) {
            assert_eq!(pair[0].end, pair[1].start, "no footage is lost at a cut");
            assert!(pair[0].speed_audio_muted());
        }
        let clip = &whole.segments[0];
        for step in 1..40 {
            let time = clip.duration() * f64::from(step) / 40.;
            let (source, _) = applied.get_segment_time(time).unwrap();
            assert!((source - clip.source_time_at(time)).abs() < 0.05);
        }
    }

    #[test]
    fn pieces_leave_transitions_their_length() {
        let mut whole = timeline(&[(0., 4., &[]), (0., 8., BULLET), (0., 4., &[])]);
        whole.transitions = serde_json::from_value(serde_json::json!([
            { "segmentIndex": 1, "type": "cross-fade", "duration": 0.4 },
            { "segmentIndex": 2, "type": "cross-fade", "duration": 0.5 }
        ]))
        .unwrap();
        let applied = whole.with_speed_curves_applied();
        assert!((applied.duration() - whole.duration()).abs() < 1e-6);
        let last = applied.segments.len() - 1;
        assert_eq!(applied.effective_transition(1).unwrap().duration, 0.4);
        assert_eq!(applied.effective_transition(last).unwrap().duration, 0.5);
    }

    #[test]
    fn the_parts_of_a_cut_clip_play_as_long_as_it_did() {
        let whole = &timeline(&[(1., 9., BULLET)]).segments[0];
        let cut = whole.source_time_at(whole.duration() * 0.4);
        let (left, right) = (whole.part(1., cut), whole.part(cut, 9.));
        assert!((left.duration() - whole.duration() * 0.4).abs() < 1e-6);
        assert!((right.duration() - whole.duration() * 0.6).abs() < 1e-6);
        let time = left.duration() * 0.5;
        assert!((left.source_time_at(time) - whole.source_time_at(time)).abs() < 0.1);
    }

    #[test]
    fn a_caption_over_a_curve_stays_one_and_follows_it() {
        let whole = timeline(&[(0., 10., BULLET)]);
        let caption = crate::CaptionSegment {
            id: "caption".into(),
            start: 3.,
            end: 7.,
            text: "Slow".into(),
            words: Vec::new(),
            recording_clip: None,
        };
        let track = crate::derive_caption_track_segments(&[caption], &whole, &[10.]);
        assert_eq!(track.len(), 1);
        let clip = &whole.segments[0];
        assert!((track[0].start - clip.elapsed_at(3.)).abs() < 1e-3);
        assert!((track[0].end - clip.elapsed_at(7.)).abs() < 1e-3);
    }

    #[test]
    fn a_damaged_curve_is_not_used() {
        assert!(SpeedCurve::new(&points(&[(0., 1.)])).is_none());
        assert!(SpeedCurve::new(&points(&[(0., f64::NAN), (1., 2.)])).is_none());
        let wild = SpeedCurve::new(&points(&[(0., 0.), (1., 900.)])).unwrap();
        assert_eq!(wild.speed_at(0.), MIN_CURVE_SPEED);
        assert_eq!(wild.speed_at(1.), MAX_CURVE_SPEED);
    }
}
