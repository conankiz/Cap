//! The speed curve of a clip: a line dragged up where the clip should go fast
//! and down where it should go slow. It opens from the clip menu and stays up
//! while the timeline and the preview are used.

use super::*;
use cap_project::{MAX_CURVE_SPEED, MIN_CURVE_POINT_GAP, MIN_CURVE_SPEED, SpeedCurve, SpeedPoint};
use gpui::size;

const PANEL_WIDTH: f32 = 408.;
const PANEL_HEIGHT: f32 = 352.;
const GRAPH_HEIGHT: f32 = 148.;
const GRAPH_INSET: f32 = 12.;
const POINT_SIZE: f32 = 12.;
const POINT_HIT: f32 = 13.;
/// A point this close to normal speed snaps to it, as a share of the graph.
const NORMAL_SPEED_SNAP: f64 = 0.03;
const GRID_SPEEDS: [f64; 6] = [0.25, 0.5, 1., 2., 4., 8.];
const THUMBNAIL_WIDTH: f32 = 46.;
const THUMBNAIL_HEIGHT: f32 = 26.;

type ClipKey = (u32, u64, u64);

pub(super) struct SpeedCurvePanel {
    index: usize,
    clip: ClipKey,
    left: Pixels,
    anchor: ClipMenuAnchor,
    selected: Option<usize>,
    drag: Option<CurveDrag>,
    graph: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// A point on its way: every step starts from the timeline as it was at the
/// press, so what sits over the clip moves once and not a little each time.
struct CurveDrag {
    base: TimelineConfiguration,
    points: Vec<SpeedPoint>,
    point: usize,
    from: Point<Pixels>,
    moved: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CurvePreset {
    Flat,
    Montage,
    Hero,
    Bullet,
    JumpCut,
    FlashIn,
    FlashOut,
}

impl CurvePreset {
    const ALL: [Self; 7] = [
        Self::Flat,
        Self::Montage,
        Self::Hero,
        Self::Bullet,
        Self::JumpCut,
        Self::FlashIn,
        Self::FlashOut,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Flat => tr::editor::window::speed_curve::flat(),
            Self::Montage => tr::editor::window::speed_curve::montage(),
            Self::Hero => tr::editor::window::speed_curve::hero(),
            Self::Bullet => tr::editor::window::speed_curve::bullet(),
            Self::JumpCut => tr::editor::window::speed_curve::jump_cut(),
            Self::FlashIn => tr::editor::window::speed_curve::flash_in(),
            Self::FlashOut => tr::editor::window::speed_curve::flash_out(),
        }
    }

    fn points(self) -> Vec<SpeedPoint> {
        let points: &[(f64, f64)] = match self {
            Self::Flat => return flat_points(1.),
            Self::Montage => &[
                (0., 0.7),
                (0.15, 0.7),
                (0.35, 5.),
                (0.55, 0.5),
                (0.8, 0.5),
                (1., 1.),
            ],
            Self::Hero => &[
                (0., 3.5),
                (0.3, 3.5),
                (0.45, 0.5),
                (0.6, 0.5),
                (0.75, 3.5),
                (1., 3.5),
            ],
            Self::Bullet => &[(0., 5.), (0.35, 5.), (0.5, 0.5), (0.65, 5.), (1., 5.)],
            Self::JumpCut => &[(0., 0.7), (0.35, 0.7), (0.5, 7.), (0.65, 0.7), (1., 0.7)],
            Self::FlashIn => &[(0., 6.), (0.3, 6.), (0.55, 1.), (1., 1.)],
            Self::FlashOut => &[(0., 1.), (0.45, 1.), (0.7, 6.), (1., 6.)],
        };
        points
            .iter()
            .map(|&(position, speed)| SpeedPoint { position, speed })
            .collect()
    }
}

fn flat_points(speed: f64) -> Vec<SpeedPoint> {
    [0., 0.25, 0.5, 0.75, 1.]
        .map(|position| SpeedPoint { position, speed })
        .to_vec()
}

fn clip_key(timeline: &TimelineConfiguration, index: usize) -> Option<ClipKey> {
    let segment = timeline.segments.get(index)?;
    Some((
        segment.recording_clip,
        segment.start.to_bits(),
        segment.end.to_bits(),
    ))
}

/// The points the panel shows: a clip at one speed is a level line that is
/// ready to be bent.
fn shown_points(segment: &cap_project::TimelineSegment) -> Vec<SpeedPoint> {
    segment.curve().map_or_else(
        || flat_points(segment.timescale),
        |curve| curve.points().to_vec(),
    )
}

/// How high a speed is drawn, 0 at the slowest and 1 at the fastest. Twice as
/// fast is the same step up everywhere.
fn speed_height(speed: f64) -> f64 {
    ((speed / MIN_CURVE_SPEED).ln() / (MAX_CURVE_SPEED / MIN_CURVE_SPEED).ln()).clamp(0., 1.)
}

fn speed_at_height(height: f64) -> f64 {
    let normal = speed_height(1.);
    if (height - normal).abs() < NORMAL_SPEED_SNAP {
        return 1.;
    }
    MIN_CURVE_SPEED * (MAX_CURVE_SPEED / MIN_CURVE_SPEED).powf(height.clamp(0., 1.))
}

fn graph_point(bounds: Bounds<Pixels>, inset: f32, point: SpeedPoint) -> Point<Pixels> {
    let width = f32::from(bounds.size.width) - inset * 2.;
    let height = f32::from(bounds.size.height) - inset * 2.;
    gpui::point(
        bounds.left() + px(inset + width * point.position as f32),
        bounds.top() + px(inset + height * (1. - speed_height(point.speed) as f32)),
    )
}

fn point_under(bounds: Bounds<Pixels>, at: Point<Pixels>) -> SpeedPoint {
    let width = f32::from(bounds.size.width) - GRAPH_INSET * 2.;
    let height = f32::from(bounds.size.height) - GRAPH_INSET * 2.;
    let x = (f32::from(at.x - bounds.left()) - GRAPH_INSET) / width.max(1.);
    let y = (f32::from(at.y - bounds.top()) - GRAPH_INSET) / height.max(1.);
    SpeedPoint {
        position: f64::from(x).clamp(0., 1.),
        speed: speed_at_height(1. - f64::from(y)),
    }
}

/// `points` with one of them moved to `to`. It stays between its neighbours,
/// and the first and last stay at the ends of the clip.
fn move_point(points: &[SpeedPoint], index: usize, to: SpeedPoint) -> Vec<SpeedPoint> {
    let mut moved = points.to_vec();
    let last = points.len().saturating_sub(1);
    let position = if index == 0 {
        0.
    } else if index >= last {
        1.
    } else {
        let low = points[index - 1].position + MIN_CURVE_POINT_GAP;
        let high = points[index + 1].position - MIN_CURVE_POINT_GAP;
        to.position.min(high).max(low)
    };
    if let Some(point) = moved.get_mut(index) {
        *point = SpeedPoint {
            position,
            speed: to.speed.clamp(MIN_CURVE_SPEED, MAX_CURVE_SPEED),
        };
    }
    moved
}

/// A new point on the line at `position`, and where it went. `None` when it
/// would crowd another point.
fn add_point(points: &[SpeedPoint], position: f64) -> Option<(Vec<SpeedPoint>, usize)> {
    let curve = SpeedCurve::new(points)?;
    let index = points.partition_point(|point| point.position < position);
    let crowded = points
        .iter()
        .any(|point| (point.position - position).abs() < MIN_CURVE_POINT_GAP);
    if crowded || index == 0 || index >= points.len() {
        return None;
    }
    let mut added = points.to_vec();
    added.insert(
        index,
        SpeedPoint {
            position,
            speed: curve.speed_at(position),
        },
    );
    Some((added, index))
}

fn remove_point(points: &[SpeedPoint], index: usize) -> Option<Vec<SpeedPoint>> {
    (index > 0 && index + 1 < points.len()).then(|| {
        let mut left = points.to_vec();
        left.remove(index);
        left
    })
}

fn paint_curve(
    bounds: Bounds<Pixels>,
    inset: f32,
    curve: &SpeedCurve,
    color: Hsla,
    width: f32,
    window: &mut Window,
) {
    let steps = (f32::from(bounds.size.width) / 2.).max(8.) as usize;
    let mut line = gpui::PathBuilder::stroke(px(width));
    for step in 0..=steps {
        let position = step as f64 / steps as f64;
        let at = graph_point(
            bounds,
            inset,
            SpeedPoint {
                position,
                speed: curve.speed_at(position),
            },
        );
        if step == 0 {
            line.move_to(at);
        } else {
            line.line_to(at);
        }
    }
    if let Ok(path) = line.build() {
        window.paint_path(path, color);
    }
}

fn speed_text(speed: f64) -> String {
    format!("{}x", crate::i18n::decimal((speed * 100.).round() / 100.))
}

fn seconds_text(seconds: f64) -> String {
    tr::editor::window::clip_menu::transition_seconds(crate::i18n::decimal(
        (seconds * 10.).round() / 10.,
    ))
}

impl EditorWindow {
    pub(super) fn open_speed_curve(
        &mut self,
        menu: ClipSpeedMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = self
            .project
            .timeline
            .as_ref()
            .and_then(|timeline| clip_key(timeline, menu.index))
        else {
            return;
        };
        let focus = self.focus_handle_for_menu();
        window.focus(&focus, cx);
        let viewport = window.viewport_size();
        let (width, height) = (f32::from(viewport.width), f32::from(viewport.height));
        let highest = (height - PANEL_HEIGHT - 12.).max(12.);
        self.clip_speed = None;
        self.transition_popover = None;
        self.speed_curve = Some(SpeedCurvePanel {
            index: menu.index,
            clip,
            left: px(f32::from(menu.left).min(width - PANEL_WIDTH - 12.).max(12.)),
            anchor: match menu.anchor {
                ClipMenuAnchor::Above { bottom } => ClipMenuAnchor::Above {
                    bottom: px(f32::from(bottom).min(highest)),
                },
                ClipMenuAnchor::Below { top } => ClipMenuAnchor::Below {
                    top: px(f32::from(top).min(highest)),
                },
            },
            selected: None,
            drag: None,
            graph: Rc::default(),
        });
        cx.notify();
    }

    /// Whether the panel was up.
    pub(super) fn close_speed_curve(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.finish_curve_drag(window, cx);
        let open = self.speed_curve.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// An edit that trims, cuts or renumbers the clip takes the panel away
    /// instead of leaving it on another one.
    pub(super) fn drop_stale_speed_curve(&mut self) {
        let Some(panel) = self.speed_curve.as_ref() else {
            return;
        };
        let clip = self
            .project
            .timeline
            .as_ref()
            .and_then(|timeline| clip_key(timeline, panel.index));
        if clip != Some(panel.clip) {
            if panel.drag.as_ref().is_some_and(|drag| drag.moved) {
                self.history.resume(&self.project);
            }
            self.speed_curve = None;
        }
    }

    fn curve_points(&self) -> Option<(usize, Vec<SpeedPoint>)> {
        let index = self.speed_curve.as_ref()?.index;
        let segment = self.project.timeline.as_ref()?.segments.get(index)?;
        Some((index, shown_points(segment)))
    }

    fn set_speed_curve(
        &mut self,
        index: usize,
        points: &[SpeedPoint],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.project.timeline.as_mut() else {
            return;
        };
        if !edits::set_clip_speed_curve(timeline, index, points) {
            return;
        }
        self.project_changed(window, cx);
        self.note_edit("clip-speed-curve", Some(TrackKind::Clip));
    }

    /// Delete while a point of the curve is chosen removes the point, not the
    /// clip under it.
    pub(super) fn delete_curve_point(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(selected) = self
            .speed_curve
            .as_mut()
            .and_then(|panel| panel.selected.take())
        else {
            return false;
        };
        if let Some((index, points)) = self.curve_points()
            && let Some(points) = remove_point(&points, selected)
        {
            self.set_speed_curve(index, &points, window, cx);
        }
        cx.notify();
        true
    }

    fn press_curve(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, mut points)) = self.curve_points() else {
            return;
        };
        let Some(bounds) = self
            .speed_curve
            .as_ref()
            .and_then(|panel| panel.graph.get())
        else {
            return;
        };
        let distance = |point: &SpeedPoint| {
            let at = graph_point(bounds, GRAPH_INSET, *point);
            f32::from(at.x - event.position.x).hypot(f32::from(at.y - event.position.y))
        };
        let hit = points
            .iter()
            .enumerate()
            .map(|(index, point)| (index, distance(point)))
            .filter(|(_, distance)| *distance <= POINT_HIT)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index);
        if let (Some(index), 2..) = (hit, event.click_count) {
            if let Some(panel) = self.speed_curve.as_mut() {
                panel.selected = Some(index);
            }
            self.delete_curve_point(window, cx);
            return;
        }
        let point = match hit {
            Some(index) => index,
            None => {
                let position = point_under(bounds, event.position).position;
                let Some((added, index)) = add_point(&points, position) else {
                    return;
                };
                if let Some((clip, _)) = self.curve_points() {
                    self.set_speed_curve(clip, &added, window, cx);
                }
                points = added;
                index
            }
        };
        let Some(base) = self.project.timeline.clone() else {
            return;
        };
        if let Some(panel) = self.speed_curve.as_mut() {
            panel.selected = Some(point);
            panel.drag = Some(CurveDrag {
                base,
                points,
                point,
                from: event.position,
                moved: false,
            });
        }
        cx.notify();
    }

    fn drag_curve(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !event.dragging() {
            self.finish_curve_drag(window, cx);
            return;
        }
        let Some(panel) = self.speed_curve.as_mut() else {
            return;
        };
        let (Some(bounds), Some(drag)) = (panel.graph.get(), panel.drag.as_mut()) else {
            return;
        };
        if !drag.moved {
            let travel = event.position - drag.from;
            if f32::from(travel.x).hypot(f32::from(travel.y)) < 2. {
                return;
            }
            drag.moved = true;
            self.history.pause();
        }
        let points = move_point(
            &drag.points,
            drag.point,
            point_under(bounds, event.position),
        );
        let mut next = drag.base.clone();
        edits::set_clip_speed_curve(&mut next, panel.index, &points);
        self.project.timeline = Some(next);
        self.synchronize_caption_track(false);
        self.transcript.dirty = true;
        crate::library::release_fresh_blank(&self.project_path, cx);
        self.history.record(&self.project);
        self.rebuild_timeline();
        self.publish_project();
        cx.notify();
    }

    fn finish_curve_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self
            .speed_curve
            .as_mut()
            .and_then(|panel| panel.drag.take())
        else {
            return;
        };
        if drag.moved {
            self.history.resume(&self.project);
            self.schedule_save(window, cx);
            self.note_edit("clip-speed-curve", Some(TrackKind::Clip));
        }
        cx.notify();
    }

    fn curve_drag_listeners(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let move_editor = cx.entity().downgrade();
        let up_editor = cx.entity().downgrade();
        gpui::canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Bubble {
                        move_editor
                            .update(cx, |this, cx| {
                                if this
                                    .speed_curve
                                    .as_ref()
                                    .is_some_and(|panel| panel.drag.is_some())
                                {
                                    this.drag_curve(event, window, cx);
                                }
                            })
                            .ok();
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Bubble && event.button == MouseButton::Left {
                        up_editor
                            .update(cx, |this, cx| this.finish_curve_drag(window, cx))
                            .ok();
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn render_curve_graph(
        &self,
        panel: &SpeedCurvePanel,
        curve: SpeedCurve,
        playhead: Option<f64>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let measured = panel.graph.clone();
        let (line, grid, normal, accent) = (
            Hsla::from(theme.editor.accent),
            Hsla::from(theme.editor.line),
            Hsla::from(theme.editor.text_3),
            Hsla::from(theme.editor.text_1),
        );
        let drawn = curve.clone();
        let width = PANEL_WIDTH - 2. * 9.;
        let spot = |point: SpeedPoint| {
            graph_point(
                Bounds::new(
                    gpui::point(px(0.), px(0.)),
                    size(px(width), px(GRAPH_HEIGHT)),
                ),
                GRAPH_INSET,
                point,
            )
        };
        div()
            .id("speed-curve-graph")
            .debug_selector(|| "speed-curve-graph".into())
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(GRAPH_HEIGHT))
            .rounded(px(8.))
            .bg(Hsla::from(theme.editor.ctl))
            .cursor_crosshair()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.press_curve(event, window, cx);
                }),
            )
            .child(
                gpui::canvas(
                    move |bounds, _, _| measured.set(Some(bounds)),
                    move |bounds, (), window, _| {
                        for speed in GRID_SPEEDS {
                            let left = graph_point(
                                bounds,
                                GRAPH_INSET,
                                SpeedPoint {
                                    position: 0.,
                                    speed,
                                },
                            );
                            window.paint_quad(gpui::fill(
                                Bounds::new(
                                    left,
                                    size(bounds.size.width - px(GRAPH_INSET * 2.), px(1.)),
                                ),
                                if speed == 1. { normal } else { grid },
                            ));
                        }
                        if let Some(position) = playhead {
                            let top = graph_point(
                                bounds,
                                GRAPH_INSET,
                                SpeedPoint {
                                    position,
                                    speed: MAX_CURVE_SPEED,
                                },
                            );
                            window.paint_quad(gpui::fill(
                                Bounds::new(
                                    top,
                                    size(px(1.), bounds.size.height - px(GRAPH_INSET * 2.)),
                                ),
                                accent,
                            ));
                        }
                        paint_curve(bounds, GRAPH_INSET, &drawn, line, 2., window);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .children([8., 1., 0.25].map(|speed| {
                let at = spot(SpeedPoint {
                    position: 0.,
                    speed,
                });
                div()
                    .absolute()
                    .right(px(GRAPH_INSET))
                    .top(at.y + px(1.))
                    .text_size(px(9.5))
                    .text_color(Hsla::from(theme.editor.text_3))
                    .child(speed_text(speed))
            }))
            .children(curve.points().iter().enumerate().map(|(index, point)| {
                let at = spot(*point);
                let selected = panel.selected == Some(index);
                div()
                    .absolute()
                    .left(at.x - px(POINT_SIZE / 2.))
                    .top(at.y - px(POINT_SIZE / 2.))
                    .size(px(POINT_SIZE))
                    .rounded_full()
                    .border_2()
                    .border_color(line)
                    .bg(if selected {
                        line
                    } else {
                        Hsla::from(theme.editor.card)
                    })
                    .cursor_pointer()
            }))
    }

    fn render_curve_preset(
        &self,
        index: usize,
        preset: CurvePreset,
        shown: &[SpeedPoint],
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let theme = self.theme;
        let points = preset.points();
        let selected = points == shown;
        let curve = SpeedCurve::new(&points)?;
        let color = Hsla::from(if selected {
            theme.editor.accent
        } else {
            theme.editor.text_2
        });
        Some(
            div()
                .id(SharedString::from(format!("speed-curve-{preset:?}")))
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(3.))
                .py(px(4.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|this| this.bg(Hsla::from(theme.editor.ctl_hover)))
                .when(selected, |this| {
                    this.bg(Hsla::from(theme.editor.ctl_active))
                })
                .child(
                    gpui::canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            paint_curve(bounds, 3., &curve, color, 1.5, window);
                        },
                    )
                    .w(px(THUMBNAIL_WIDTH))
                    .h(px(THUMBNAIL_HEIGHT)),
                )
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_size(px(10.))
                        .text_color(Hsla::from(if selected {
                            theme.editor.text_1
                        } else {
                            theme.editor.text_2
                        }))
                        .child(preset.label()),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(panel) = this.speed_curve.as_mut() {
                        panel.selected = None;
                    }
                    this.set_speed_curve(index, &preset.points(), window, cx);
                    cx.notify();
                })),
        )
    }

    pub(super) fn render_speed_curve(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let panel = self.speed_curve.as_ref()?;
        let theme = self.theme;
        let timeline = self.project.timeline.as_ref()?;
        let index = panel.index;
        let segment = timeline.segments.get(index)?;
        let points = shown_points(segment);
        let curve = SpeedCurve::new(&points)?;
        let playhead = edits::clip_at_output(timeline, self.playhead)
            .filter(|(clip, _)| *clip == index)
            .and_then(|_| {
                let elapsed = timeline.source_for_output_time(self.playhead)?.1 - segment.start;
                Some((elapsed / (segment.end - segment.start)).clamp(0., 1.))
            });
        let chosen = panel
            .selected
            .and_then(|selected| points.get(selected))
            .map(|point| speed_text(point.speed));
        let lengths = format!(
            "{} → {}",
            seconds_text(segment.end - segment.start),
            seconds_text(segment.duration())
        );
        // At one normal speed the clip is heard whatever is picked here.
        let plain = segment.speed_curve.is_none() && segment.timescale == 1.;
        let audio_mode = segment.speed_audio_mode.unwrap_or_default();
        let audio_modes = [
            (
                ClipSpeedAudioMode::Mute,
                tr::editor::window::clip_menu::mute(),
            ),
            (
                ClipSpeedAudioMode::MaintainPitch,
                tr::editor::window::clip_menu::keep_pitch(),
            ),
            (
                ClipSpeedAudioMode::MatchSpeed,
                tr::editor::window::clip_menu::match_speed(),
            ),
        ];
        let small = |color| {
            div()
                .flex_none()
                .text_size(px(11.))
                .text_color(Hsla::from(color))
        };

        let card = div()
            .id("speed-curve-panel")
            .debug_selector(|| "speed-curve-panel".into())
            .absolute()
            .left(panel.left)
            .w(px(PANEL_WIDTH))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(12.))
            .border_1()
            .border_color(theme.editor.pop_line())
            .bg(theme.editor.pop_bg())
            .p(px(8.))
            .shadow(theme.editor.pop_shadow())
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .map(|card| match panel.anchor {
                ClipMenuAnchor::Above { bottom } => card.bottom(bottom),
                ClipMenuAnchor::Below { top } => card.top(top),
            })
            .child(self.curve_drag_listeners(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .pl(px(4.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Hsla::from(theme.editor.text_1))
                            .child(tr::editor::window::speed_curve::title()),
                    )
                    .child(
                        ui::EditorButton::plain(&theme, "speed-curve-reset")
                            .text(&theme)
                            .left_icon("icons/rotate-ccw.svg")
                            .label(tr::editor::window::speed_curve::reset())
                            .disabled(segment.speed_curve.is_none())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(panel) = this.speed_curve.as_mut() {
                                    panel.selected = None;
                                }
                                this.set_clip_timescale(index, 1., window, cx);
                            })),
                    )
                    .child(
                        ui::EditorButton::plain(&theme, "speed-curve-close")
                            .text(&theme)
                            .left_icon("icons/x.svg")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_speed_curve(window, cx);
                            })),
                    ),
            )
            .child(self.render_curve_graph(panel, curve, playhead, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(4.))
                    .child(small(theme.editor.text_2).child(
                        tr::editor::window::speed_curve::average(speed_text(segment.timescale)),
                    ))
                    .child(small(theme.editor.text_3).child(lengths))
                    .child(div().flex_1())
                    .children(chosen.map(|speed| {
                        small(theme.editor.text_1)
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr::editor::window::speed_curve::point(speed))
                    })),
            )
            .child(
                div()
                    .px(px(4.))
                    .text_size(px(10.5))
                    .text_color(Hsla::from(theme.editor.text_3))
                    .child(tr::editor::window::speed_curve::hint()),
            )
            .child(
                div().flex().gap(px(2.)).children(
                    CurvePreset::ALL
                        .into_iter()
                        .filter_map(|preset| self.render_curve_preset(index, preset, &points, cx)),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .rounded(px(8.))
                    .bg(Hsla::from(theme.editor.ctl))
                    .p(px(2.))
                    .children(audio_modes.into_iter().map(|(mode, label)| {
                        let selected = !plain && audio_mode == mode;
                        div()
                            .id(SharedString::from(format!("speed-curve-audio-{mode:?}")))
                            .flex_1()
                            .rounded(px(6.))
                            .px(px(6.))
                            .py(px(4.))
                            .text_size(px(11.5))
                            .text_center()
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .when(selected, |this| {
                                this.bg(theme.editor.pill_fill())
                                    .shadow(theme.editor.pill_shadow())
                            })
                            .text_color(Hsla::from(if selected {
                                theme.editor.text_1
                            } else {
                                theme.editor.text_2
                            }))
                            .hover(|this| this.text_color(Hsla::from(theme.editor.text_1)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_clip_speed_audio_mode(index, mode, window, cx);
                            }))
                    })),
            );
        Some(card.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds() -> Bounds<Pixels> {
        Bounds::new(
            gpui::point(px(100.), px(50.)),
            size(px(390.), px(GRAPH_HEIGHT)),
        )
    }

    #[test]
    fn a_point_is_found_where_it_is_drawn() {
        for speed in [0.25, 0.5, 1., 3., 8.] {
            let point = SpeedPoint {
                position: 0.4,
                speed,
            };
            let back = point_under(bounds(), graph_point(bounds(), GRAPH_INSET, point));
            assert!((back.position - 0.4).abs() < 1e-4);
            assert!((back.speed / speed - 1.).abs() < 1e-3, "{speed}x");
        }
    }

    #[test]
    fn points_keep_their_order_and_the_ends_stay() {
        let points = CurvePreset::Bullet.points();
        let far = SpeedPoint {
            position: 0.95,
            speed: 20.,
        };
        let moved = move_point(&points, 2, far);
        assert!((moved[2].position - (0.65 - MIN_CURVE_POINT_GAP)).abs() < 1e-9);
        assert_eq!(moved[2].speed, MAX_CURVE_SPEED);
        assert_eq!(move_point(&points, 0, far)[0].position, 0.);
        assert_eq!(move_point(&points, 4, points[1])[4].position, 1.);
    }

    #[test]
    fn a_new_point_lies_on_the_line_and_the_ends_cannot_go() {
        let points = CurvePreset::Bullet.points();
        let before = SpeedCurve::new(&points).unwrap().speed_at(0.42);
        let (added, index) = add_point(&points, 0.42).unwrap();
        assert_eq!(index, 2);
        assert!((added[2].speed - before).abs() < 1e-9);
        assert_eq!(remove_point(&added, 2), Some(points.clone()));
        assert!(add_point(&points, 0.5).is_none());
        assert!(remove_point(&points, 0).is_none());
        assert!(remove_point(&points, 4).is_none());
    }

    #[test]
    fn every_preset_is_a_usable_curve() {
        for preset in CurvePreset::ALL {
            let points = preset.points();
            let curve = SpeedCurve::new(&points).unwrap();
            assert_eq!(curve.points(), points, "{preset:?}");
            assert!((MIN_CURVE_SPEED..=MAX_CURVE_SPEED).contains(&curve.average_speed()));
        }
    }
}
