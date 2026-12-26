use super::*;

/// The steps the zoom menu offers, as fractions of the canvas' own size.
pub(super) const CANVAS_ZOOM_STEPS: [f32; 11] =
    [0.25, 0.5, 0.75, 1., 2., 3., 4., 8., 12., 16., 20.];
const CANVAS_ZOOM_MIN: f32 = 0.1;
const CANVAS_ZOOM_MAX: f32 = 20.;
/// What 100% measures along the frame's longer side.
const CANVAS_LONG_SIDE: f32 = 1920.;
/// How much of the frame a pan always leaves in sight.
const CANVAS_PAN_MARGIN: f32 = 48.;
/// The longest side worth rendering a preview at, however far in the view is.
const CANVAS_MAX_RENDER: f32 = 3840.;
const WHEEL_LINE_PX: f32 = 40.;
const WHEEL_ZOOM_PX: f32 = 400.;

/// How the preview sits in its stage: fitted, or at a zoom of its own.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct CanvasView {
    zoom: Option<f32>,
    /// The frame's centre from the stage's, in logical pixels.
    offset: (f32, f32),
}

#[derive(Default)]
pub(super) struct CanvasControls {
    pub(super) view: Rc<Cell<CanvasView>>,
    hand: bool,
    pan: Option<(Point<Pixels>, (f32, f32))>,
}

impl CanvasView {
    fn frame_size(self, stage: (f32, f32), frame: (f32, f32)) -> (f32, f32) {
        let fitted = letterbox(
            (
                (stage.0 - STAGE_INSET * 2.).max(0.),
                (stage.1 - STAGE_INSET * 2.).max(0.),
            ),
            frame,
        );
        match self.zoom {
            Some(zoom) if fitted.0 > 0. && fitted.1 > 0. => {
                let scale = zoom * CANVAS_LONG_SIDE / fitted.0.max(fitted.1);
                (fitted.0 * scale, fitted.1 * scale)
            }
            _ => fitted,
        }
    }

    pub(super) fn place(self, stage: Bounds<Pixels>, frame: (f32, f32)) -> Bounds<Pixels> {
        let (stage_width, stage_height) =
            (f32::from(stage.size.width), f32::from(stage.size.height));
        let (width, height) = self.frame_size((stage_width, stage_height), frame);
        Bounds {
            origin: point(
                stage.origin.x + px((stage_width - width) / 2. + self.offset.0),
                stage.origin.y + px((stage_height - height) / 2. + self.offset.1),
            ),
            size: gpui::size(px(width), px(height)),
        }
    }

    fn zoom_level(self, stage: (f32, f32), frame: (f32, f32)) -> f32 {
        let (width, height) = self.frame_size(stage, frame);
        width.max(height) / CANVAS_LONG_SIDE
    }

    /// Zooms so the point `anchor`, measured from the stage's centre, stays
    /// where it is.
    fn zoomed(self, zoom: f32, anchor: (f32, f32), stage: (f32, f32), frame: (f32, f32)) -> Self {
        let before = self.zoom_level(stage, frame);
        let zoom = zoom.clamp(CANVAS_ZOOM_MIN, CANVAS_ZOOM_MAX);
        let ratio = if before > 0. { zoom / before } else { 1. };
        Self {
            zoom: Some(zoom),
            offset: (
                anchor.0 - (anchor.0 - self.offset.0) * ratio,
                anchor.1 - (anchor.1 - self.offset.1) * ratio,
            ),
        }
        .kept_in_sight(stage, frame)
    }

    fn kept_in_sight(self, stage: (f32, f32), frame: (f32, f32)) -> Self {
        let (width, height) = self.frame_size(stage, frame);
        let limit = |stage: f32, frame: f32| ((stage + frame) / 2. - CANVAS_PAN_MARGIN).max(0.);
        let (x, y) = (limit(stage.0, width), limit(stage.1, height));
        Self {
            offset: (self.offset.0.clamp(-x, x), self.offset.1.clamp(-y, y)),
            ..self
        }
    }
}

/// The device pixels to render the preview at for a frame drawn this large.
pub(super) fn canvas_render_px(size: gpui::Size<Pixels>, scale: f32) -> [u32; 2] {
    let (width, height) = (
        f32::from(size.width) * scale,
        f32::from(size.height) * scale,
    );
    let shrink = (CANVAS_MAX_RENDER / width.max(height).max(1.)).min(1.);
    [
        (width * shrink).round() as u32,
        (height * shrink).round() as u32,
    ]
}

fn zoom_label(zoom: f32) -> String {
    format!("{}%", (zoom * 100.).round() as u32)
}

impl EditorWindow {
    /// The stage and the frame's own size, once a frame has been drawn.
    fn canvas_stage(&self, cx: &gpui::App) -> Option<(Bounds<Pixels>, (f32, f32))> {
        let stage = self.player_frame_rect.get()?.container;
        Some((stage, self.preview.read(cx).frame_size))
    }

    fn set_canvas_view(
        &mut self,
        change: impl FnOnce(CanvasView, (f32, f32), (f32, f32)) -> CanvasView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((stage, frame)) = self.canvas_stage(cx) else {
            return;
        };
        let size = (f32::from(stage.size.width), f32::from(stage.size.height));
        let view = change(self.canvas.view.get(), size, frame);
        if view == self.canvas.view.get() {
            return;
        }
        self.canvas.view.set(view);
        self.player_frame_rect
            .set(Some(crate::editor_canvas::PlayerFrame {
                container: stage,
                frame: view.place(stage, frame),
            }));
        self.preview.update(cx, |_, cx| cx.notify());
        cx.notify();
        window.refresh();
    }

    fn canvas_anchor(&self, position: Point<Pixels>) -> (f32, f32) {
        self.player_frame_rect.get().map_or((0., 0.), |player| {
            let from_centre = position - player.container.center();
            (f32::from(from_centre.x), f32::from(from_centre.y))
        })
    }

    pub(super) fn canvas_wheel(
        &mut self,
        event: &gpui::ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.canvas_drag.is_some() || self.shape_drag.is_some() || self.canvas.pan.is_some() {
            return;
        }
        let delta = event.delta.pixel_delta(px(WHEEL_LINE_PX));
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        if event.modifiers.shift {
            let dx = if dx == 0. { dy } else { dx };
            self.set_canvas_view(
                |view, stage, frame| {
                    CanvasView {
                        offset: (view.offset.0 + dx, view.offset.1),
                        ..view
                    }
                    .kept_in_sight(stage, frame)
                },
                window,
                cx,
            );
            return;
        }
        if dy != 0. {
            self.zoom_canvas_by((dy / WHEEL_ZOOM_PX).exp(), event.position, window, cx);
        }
    }

    pub(super) fn zoom_canvas_by(
        &mut self,
        factor: f32,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let anchor = self.canvas_anchor(position);
        self.set_canvas_view(
            |view, stage, frame| {
                let zoom = view.zoom_level(stage, frame) * factor;
                view.zoomed(zoom, anchor, stage, frame)
            },
            window,
            cx,
        );
    }

    pub(super) fn canvas_zoom_items(&self) -> Vec<ui::MenuItem> {
        let zoom = self.canvas.view.get().zoom;
        std::iter::once(ui::MenuItem::new(
            tr::editor::window::canvas::fit(),
            zoom.is_none(),
        ))
        .chain(CANVAS_ZOOM_STEPS.iter().map(|step| {
            ui::MenuItem::new(
                zoom_label(*step),
                zoom.is_some_and(|zoom| (zoom - step).abs() < 0.005),
            )
        }))
        .chain([ui::MenuItem::new(
            tr::editor::window::canvas::center(),
            false,
        )])
        .collect()
    }

    pub(super) fn choose_canvas_zoom(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index == 0 {
            self.set_canvas_view(|_, _, _| CanvasView::default(), window, cx);
        } else if let Some(zoom) = CANVAS_ZOOM_STEPS.get(index - 1) {
            self.set_canvas_view(
                |view, stage, frame| view.zoomed(*zoom, (0., 0.), stage, frame),
                window,
                cx,
            );
        } else {
            self.set_canvas_view(
                |view, _, _| CanvasView {
                    offset: (0., 0.),
                    ..view
                },
                window,
                cx,
            );
        }
    }

    pub(super) fn begin_canvas_pan(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.canvas.pan = Some((position, self.canvas.view.get().offset));
        cx.notify();
    }

    pub(super) fn canvas_pan_layer(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        self.canvas.pan?;
        let end = |this: &mut Self, cx: &mut Context<Self>| {
            this.canvas.pan = None;
            cx.notify();
        };
        Some(
            div()
                .id("canvas-pan-drag")
                .absolute()
                .inset_0()
                .occlude()
                .cursor(gpui::CursorStyle::ClosedHand)
                .on_mouse_move(
                    cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                        let Some((from, offset)) = this.canvas.pan else {
                            return;
                        };
                        if event.pressed_button.is_none() {
                            end(this, cx);
                            return;
                        }
                        let moved = event.position - from;
                        this.set_canvas_view(
                            |view, stage, frame| {
                                CanvasView {
                                    offset: (
                                        offset.0 + f32::from(moved.x),
                                        offset.1 + f32::from(moved.y),
                                    ),
                                    ..view
                                }
                                .kept_in_sight(stage, frame)
                            },
                            window,
                            cx,
                        );
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| end(this, cx)),
                )
                .on_mouse_up(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| end(this, cx)),
                )
                .into_any_element(),
        )
    }

    /// With the hand tool on, a layer over the stage that pans instead of
    /// selecting.
    pub(super) fn canvas_hand_layer(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        self.canvas.hand.then(|| {
            div()
                .id("canvas-hand")
                .absolute()
                .inset_0()
                .cursor(gpui::CursorStyle::OpenHand)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.begin_canvas_pan(event.position, cx);
                    }),
                )
                .into_any_element()
        })
    }

    pub(super) fn render_canvas_zoom(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let label = self.canvas.view.get().zoom.map_or_else(
            || SharedString::from(tr::editor::window::canvas::fit()),
            |zoom| zoom_label(zoom).into(),
        );
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .child(
                ui::EditorButton::plain(&theme, "canvas-hand-tool")
                    .text(&theme)
                    .left_icon("icons/hand.svg")
                    .tooltip(&theme, tr::editor::window::canvas::hand())
                    .disabled(!self.project_ready())
                    .pressed(self.canvas.hand)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.canvas.hand = !this.canvas.hand;
                        cx.notify();
                    })),
            )
            .child(
                ui::EditorButton::plain(&theme, "canvas-zoom")
                    .text(&theme)
                    .label(label)
                    .right_icon("icons/chevron-down.svg")
                    .tooltip(&theme, tr::editor::window::canvas::zoom())
                    .disabled(!self.project_ready())
                    .pressed(
                        self.toolbar_menu
                            .as_ref()
                            .is_some_and(|menu| menu.kind == ToolbarMenu::CanvasZoom),
                    )
                    .on_open(cx.listener(|this, bounds: &Bounds<Pixels>, window, cx| {
                        this.open_toolbar_menu(ToolbarMenu::CanvasZoom, *bounds, window, cx);
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE: (f32, f32) = (800., 600.);
    const FRAME: (f32, f32) = (960., 540.);

    fn stage() -> Bounds<Pixels> {
        Bounds::new(point(px(10.), px(20.)), gpui::size(px(800.), px(600.)))
    }

    #[test]
    fn a_fitted_view_is_centred_and_a_zoom_is_a_share_of_the_canvas() {
        let fitted = CanvasView::default().place(stage(), FRAME);
        assert_eq!(fitted.center(), stage().center());
        let half = CanvasView::default().zoomed(0.5, (0., 0.), STAGE, FRAME);
        let placed = half.place(stage(), FRAME);
        assert!((f32::from(placed.size.width) - 960.).abs() < 0.01);
        assert!((f32::from(placed.size.height) - 540.).abs() < 0.01);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let anchor = (120., -60.);
        let under = |view: CanvasView| {
            let frame = view.place(stage(), FRAME);
            let centre = stage().center();
            (
                (f32::from(centre.x) + anchor.0 - f32::from(frame.origin.x))
                    / f32::from(frame.size.width),
                (f32::from(centre.y) + anchor.1 - f32::from(frame.origin.y))
                    / f32::from(frame.size.height),
            )
        };
        let mut view = CanvasView::default();
        let before = under(view);
        for zoom in [0.6, 1.3, 3.] {
            view = view.zoomed(zoom, anchor, STAGE, FRAME);
            let after = under(view);
            assert!((after.0 - before.0).abs() < 1e-3 && (after.1 - before.1).abs() < 1e-3);
        }
    }

    #[test]
    fn a_pan_never_loses_the_frame_and_zoom_stops_at_its_limits() {
        let view = CanvasView {
            zoom: Some(1.),
            offset: (9_000., -9_000.),
        }
        .kept_in_sight(STAGE, FRAME);
        let placed = view.place(stage(), FRAME);
        assert!(placed.intersects(&stage()));
        assert_eq!(
            view.zoomed(99., (0., 0.), STAGE, FRAME).zoom,
            Some(CANVAS_ZOOM_MAX)
        );
        assert_eq!(
            view.zoomed(0., (0., 0.), STAGE, FRAME).zoom,
            Some(CANVAS_ZOOM_MIN)
        );
    }

    #[test]
    fn a_deep_zoom_does_not_ask_for_a_huge_render() {
        let size = gpui::size(px(38_400.), px(21_600.));
        assert_eq!(canvas_render_px(size, 2.), [3840, 2160]);
        assert_eq!(
            canvas_render_px(gpui::size(px(640.), px(360.)), 2.),
            [1280, 720]
        );
    }
}
