//! The timeline in a window of its own, for working on two screens: the
//! preview keeps the editor window, the timeline takes the other one. Both
//! windows draw the same [`EditorWindow`], so nothing is copied or synced.

use std::sync::Mutex;

use gpui::{AnyWindowHandle, App, WindowOptions, size};

use super::*;

pub(super) struct Detached {
    window: AnyWindowHandle,
    width: f32,
}

/// Where the timeline's window was, and the project it was left open for: an
/// editor that reloads itself puts it back.
struct Remembered {
    bounds: Bounds<Pixels>,
    reopen: Option<PathBuf>,
}

static REMEMBERED: Mutex<Option<Remembered>> = Mutex::new(None);

fn remember(bounds: Bounds<Pixels>, reopen: Option<PathBuf>) {
    if let Ok(mut remembered) = REMEMBERED.lock() {
        *remembered = Some(Remembered { bounds, reopen });
    }
}

pub(crate) struct TimelineWindow {
    editor: WeakEntity<EditorWindow>,
    _subscriptions: [Subscription; 3],
}

impl TimelineWindow {
    fn new(editor: &Entity<EditorWindow>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::theme::bind_window(window, cx);
        let weak = editor.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let bounds = window.bounds();
            weak.update(cx, |editor, cx| editor.timeline_window_closed(bounds, cx))
                .ok();
            true
        });
        Self {
            editor: editor.downgrade(),
            _subscriptions: [
                cx.observe(editor, |_, _, cx| cx.notify()),
                cx.observe_release_in(editor, window, |_, editor, window, _| {
                    if editor.detached.is_some() {
                        remember(window.bounds(), Some(editor.project_path.clone()));
                    }
                    window.remove_window();
                }),
                cx.observe_window_activation(window, |this, window, cx| {
                    if !window.is_window_active() {
                        this.editor
                            .update(cx, |editor, cx| editor.cancel_timeline_drags(cx))
                            .ok();
                    }
                }),
            ],
        }
    }

    pub(crate) fn attach(&self, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.attach_timeline(cx))
            .ok();
    }
}

impl Render for TimelineWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(editor) = self.editor.upgrade() else {
            return div().into_any_element();
        };
        editor.update(cx, |editor, cx| editor.render_timeline_window(window, cx))
    }
}

fn opening_bounds(
    main: Bounds<Pixels>,
    screen: Option<gpui::DisplayId>,
    cx: &App,
) -> Bounds<Pixels> {
    let displays = cx.displays();
    if let Some(remembered) = REMEMBERED.lock().ok().and_then(|remembered| {
        remembered
            .as_ref()
            .map(|remembered| remembered.bounds)
            .filter(|bounds| {
                displays
                    .iter()
                    .any(|display| display.visible_bounds().contains(&bounds.center()))
            })
    }) {
        return remembered;
    }
    match displays
        .iter()
        .find(|display| screen.is_some_and(|screen| display.id() != screen))
    {
        Some(other) => {
            let area = other.visible_bounds();
            Bounds::centered_at(
                area.center(),
                size(area.size.width * 0.92, area.size.height * 0.6),
            )
        }
        None => {
            let height = px(420.).min(main.size.height);
            Bounds {
                origin: point(main.left(), main.bottom() - height),
                size: size(main.size.width, height),
            }
        }
    }
}

impl EditorWindow {
    pub(super) fn in_timeline_window(&self, window: &Window) -> bool {
        self.detached
            .as_ref()
            .is_some_and(|detached| detached.window == window.window_handle())
    }

    /// The width of the window the timeline is in, whichever window asks.
    pub(super) fn timeline_width(&self, window: &Window) -> f32 {
        match &self.detached {
            Some(detached) if detached.window != window.window_handle() => detached.width,
            _ => window.viewport_size().width.into(),
        }
    }

    /// The height of the timeline card at the bottom of `window`, if it is in
    /// that one.
    pub(super) fn timeline_card_height(&self, window: &Window) -> Option<f32> {
        let height = f32::from(window.viewport_size().height);
        if self.in_timeline_window(window) {
            Some((height - PLAYER_BAR_HEIGHT - 8.).max(0.))
        } else if self.detached.is_some() {
            None
        } else {
            Some(self.clamp_timeline_height(self.preferred_timeline_height(), height))
        }
    }

    pub(crate) fn detach_timeline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.detached.is_some() {
            return;
        }
        let editor = cx.entity().downgrade();
        let main = window.window_handle();
        cx.defer(move |cx| {
            let Some(editor) = editor.upgrade() else {
                return;
            };
            let Ok((bounds, screen)) = main.update(cx, |_, window, cx| {
                (
                    window.bounds(),
                    window.display(cx).map(|display| display.id()),
                )
            }) else {
                return;
            };
            let bounds = opening_bounds(bounds, screen, cx);
            let name = editor
                .read(cx)
                .name_input
                .read(cx)
                .text()
                .trim()
                .to_string();
            let opened = cx.open_window(
                WindowOptions {
                    #[cfg(target_os = "linux")]
                    app_id: Some(crate::app_windows::app_id().into()),
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    titlebar: Some(gpui::TitlebarOptions {
                        title: Some(tr::editor::window::detach::title(name).into()),
                        ..Default::default()
                    }),
                    window_min_size: Some(size(px(560.), px(220.))),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| TimelineWindow::new(&editor, window, cx)),
            );
            match opened {
                Ok(handle) => {
                    editor.update(cx, |editor, cx| {
                        editor.detached = Some(Detached {
                            window: handle.into(),
                            width: bounds.size.width.into(),
                        });
                        editor.menu_window = None;
                        editor.close_timeline_menus(cx);
                    });
                    handle
                        .update(cx, |_, window, cx| {
                            crate::platform::kick_display_link(window);
                            let focus = editor.read(cx).focus.clone();
                            window.focus(&focus, cx);
                        })
                        .ok();
                }
                Err(error) => tracing::error!("the timeline window failed to open: {error:#}"),
            }
        });
    }

    pub(crate) fn attach_timeline(&mut self, cx: &mut Context<Self>) {
        let Some(window) = self.detached.as_ref().map(|detached| detached.window) else {
            return;
        };
        let editor = cx.entity().downgrade();
        cx.defer(move |cx| {
            let Ok(bounds) = window.update(cx, |_, window, _| {
                let bounds = window.bounds();
                window.remove_window();
                bounds
            }) else {
                return;
            };
            editor
                .update(cx, |editor, cx| editor.timeline_window_closed(bounds, cx))
                .ok();
        });
    }

    fn timeline_window_closed(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        remember(bounds, None);
        self.cancel_timeline_drags(cx);
        self.detached = None;
        self.menu_window = None;
        self.close_timeline_menus(cx);
    }

    /// A video import reloads the editor in a new window; a timeline that had
    /// its own gets it back.
    pub(super) fn reattach_after_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reattach_checked || !self.project_ready() {
            return;
        }
        self.reattach_checked = true;
        let reopen = REMEMBERED.lock().ok().and_then(|mut remembered| {
            remembered
                .as_mut()
                .and_then(|remembered| remembered.reopen.take())
        });
        if reopen.as_ref() == Some(&self.project_path) {
            self.detach_timeline(window, cx);
        }
    }

    pub(super) fn cancel_timeline_drags(&mut self, cx: &mut Context<Self>) {
        self.cancel_clip_body(cx);
        if self.lane_reorder.is_some() {
            self.cancel_lane_reorder(cx);
        }
        if self.minimap_drag.take().is_some() {
            cx.notify();
        }
    }

    /// Files are added from the editor window, which a video import reloads.
    pub(super) fn drop_files_in_main(
        &mut self,
        paths: Vec<PathBuf>,
        at: f64,
        near_cut: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.main_window.filter(|_| self.in_timeline_window(window)) {
            Some(main) => cx.defer(move |cx| {
                main.update(cx, |editor, window, cx| {
                    editor.drop_files(&paths, at, near_cut, window, cx);
                })
                .ok();
            }),
            None => self.drop_files(&paths, at, near_cut, window, cx),
        }
    }

    // -- Menus over two windows ---------------------------------------------

    /// Menus are placed in the coordinates of the window they were opened
    /// from, so only that one draws them.
    pub(super) fn owns_menus(&self, window: &Window) -> bool {
        self.detached.is_none()
            || match self.menu_window {
                Some(id) => id == window.window_handle().window_id(),
                None => !self.in_timeline_window(window),
            }
    }

    pub(super) fn menu_window_pressed(
        &mut self,
        _: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.owns_menus(window) || self.preset_dialog.is_some() {
            return;
        }
        self.close_timeline_menus(cx);
        self.menu_window = Some(window.window_handle().window_id());
    }

    fn close_timeline_menus(&mut self, cx: &mut Context<Self>) {
        self.dismiss_transient_menus();
        self.toolbar_menu = None;
        self.add_track = None;
        self.clip_speed = None;
        self.speed_curve = None;
        self.transition_popover = None;
        self.markers.close_popovers();
        cx.notify();
    }

    pub(super) fn render_detach_button(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let detached = self.detached.is_some();
        ui::EditorButton::plain(
            &theme,
            if detached {
                "attach-timeline"
            } else {
                "detach-timeline"
            },
        )
        .text(&theme)
        .left_icon("icons/app-window.svg")
        .when(detached && !compact, |button| {
            button.label(tr::editor::window::detach::attach())
        })
        .tooltip(
            &theme,
            if detached {
                tr::editor::window::detach::attach_hint()
            } else {
                tr::editor::window::detach::detach()
            },
        )
        .disabled(!self.project_ready())
        .on_click(cx.listener(move |this, _, window, cx| {
            if detached {
                this.attach_timeline(cx);
            } else {
                this.detach_timeline(window, cx);
            }
        }))
    }

    // -- The timeline, in either window --------------------------------------

    pub(super) fn render_timeline_card(&self, cx: &gpui::App) -> gpui::Div {
        div()
            .size_full()
            // Invisible, but kept: the timeline's
            // hit-testing still offsets by
            // `TIMELINE_CARD_BORDER`.
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(px(8.))
            .bg(gpui::rgb(timeline::track_color::SURFACE))
            .overflow_hidden()
            .child(self.timeline_rows_element(cx))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .child(self.timeline_overlay_element(cx)),
            )
    }

    fn timeline_drag_cursor(&self) -> Option<gpui::CursorStyle> {
        self.drag
            .map(|drag| match drag.kind {
                DragKind::Move { .. } => gpui::CursorStyle::ClosedHand,
                DragKind::ClipBody(body) => body.cursor(),
                DragKind::TrimStart { .. }
                | DragKind::TrimEnd { .. }
                | DragKind::ClipTrimStart { .. }
                | DragKind::ClipTrimEnd { .. }
                | DragKind::TransitionDuration { .. } => gpui::CursorStyle::ResizeLeftRight,
                DragKind::CreateZoom { .. } => gpui::CursorStyle::Arrow,
            })
            .or(self
                .lane_reorder
                .filter(|reorder| reorder.dragging)
                .map(|_| gpui::CursorStyle::ClosedHand))
            .or((self.scrub == Some(Scrub::Ruler)).then_some(gpui::CursorStyle::ResizeLeftRight))
    }

    pub(super) fn timeline_drag_cursor_layer(&self) -> Option<gpui::Stateful<gpui::Div>> {
        self.timeline_drag_cursor().map(|cursor| {
            div()
                .id("timeline-active-drag-cursor")
                .absolute()
                .inset_0()
                .cursor(cursor)
        })
    }

    /// The zoom slider's and the minimap's window-wide drag layers: gpui has
    /// no pointer capture, and a narrow row would otherwise lose the drag the
    /// moment the pointer left it.
    pub(super) fn timeline_drag_layers(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut layers = Vec::new();
        layers.extend(
            self.zoom_slider_drag
                .then(|| {
                    ui::Slider::drag_layer(
                        "timeline-zoom-drag",
                        cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                            this.apply_zoom_slider(event.position, window, cx);
                        }),
                        cx.listener(|this, _: &MouseUpEvent, _window, cx| {
                            this.zoom_slider_drag = false;
                            cx.notify();
                        }),
                    )
                })
                .map(IntoElement::into_any_element),
        );
        layers.extend(
            self.minimap_drag
                .map(|drag| {
                    div()
                        .id("timeline-minimap-drag")
                        .absolute()
                        .inset_0()
                        .cursor(match drag.kind {
                            timeline::MinimapDragKind::Move => gpui::CursorStyle::ClosedHand,
                            timeline::MinimapDragKind::Left | timeline::MinimapDragKind::Right => {
                                gpui::CursorStyle::ResizeLeftRight
                            }
                        })
                })
                .map(IntoElement::into_any_element),
        );
        layers
    }

    /// A drag continues while the pointer is anywhere -- including
    /// *outside the window*, which is what `createEventListenerMap(
    /// window, {mousemove, mouseup})` gives the source
    /// (`TL/index.tsx:938-955`). gpui element listeners are
    /// hitbox-gated, so a release past the window edge would never
    /// land and the drag would stay armed; window-level listeners are
    /// not gated, and macOS keeps routing drag events to the mouse-down
    /// window wherever the pointer is.
    /// A fast drag can finish before the next frame, so its listeners
    /// must already exist when the mouse-down arms it.
    pub(super) fn timeline_drag_listeners(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let move_editor = cx.entity().downgrade();
        let up_editor = cx.entity().downgrade();
        gpui::canvas(
            |_bounds, _window, _cx| (),
            move |_bounds, (), window, _cx| {
                let editor = move_editor.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Bubble {
                        return;
                    }
                    let event = event.clone();
                    editor
                        .update(cx, |this, cx| {
                            if this.mask_drag.is_some() {
                                this.move_mask_drag(&event, cx);
                                return;
                            }
                            if this.scrub.is_none()
                                && this.drag.is_none()
                                && this.lane_reorder.is_none()
                                && this.minimap_drag.is_none()
                                && this.markers.drag.is_none()
                            {
                                return;
                            }
                            if !event.dragging() {
                                // The release happened somewhere the
                                // window never heard about (another
                                // app, a system gesture): settle the
                                // drag at its last state.
                                this.marker_drag_up(window, cx);
                                this.window_mouse_up(cx);
                                this.cancel_clip_body(cx);
                                this.drag_mouse_up(window, cx);
                                this.cancel_lane_reorder(cx);
                                if this.minimap_drag.take().is_some() {
                                    cx.notify();
                                }
                                return;
                            }
                            if this.lane_reorder.is_some() {
                                this.update_lane_reorder(event.position, window, cx);
                                return;
                            }
                            if this.markers.drag.is_some() {
                                this.marker_drag_move(f32::from(event.position.x), window, cx);
                                return;
                            }
                            if let Some(drag) = this.minimap_drag {
                                this.view.transform =
                                    drag.update(f32::from(event.position.x), this.total_duration());
                                this.view.preview_time = None;
                                cx.notify();
                                return;
                            }
                            this.move_timeline_pointer(&event, window, cx);
                        })
                        .ok();
                });
                let editor = up_editor.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Bubble || event.button != MouseButton::Left {
                        return;
                    }
                    editor
                        .update(cx, |this, cx| {
                            if this.mask_drag.is_some() {
                                this.finish_mask_drag(event.position, window, cx);
                                return;
                            }
                            if this.scrub.is_none()
                                && this.drag.is_none()
                                && this.lane_reorder.is_none()
                                && this.minimap_drag.is_none()
                                && this.markers.drag.is_none()
                            {
                                return;
                            }
                            this.marker_drag_up(window, cx);
                            this.window_mouse_up(cx);
                            this.release_timeline_pointer(event, window, cx);
                            this.finish_lane_reorder(window, cx);
                            if this.minimap_drag.take().is_some() {
                                this.note_transform("minimap", None);
                                cx.notify();
                            }
                        })
                        .ok();
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn render_timeline_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if let Some(detached) = self.detached.as_mut() {
            detached.width = window.viewport_size().width.into();
        }
        self.settle_timeline_playhead();
        let menus = self.owns_menus(window);
        let theme = self.theme;
        let busy = self.export.is_some() || self.crop.is_some();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .font_family(crate::theme::UI_FONT)
            .locale_font()
            .bg(self.root_bg())
            .text_color(Hsla::from(theme.gray_12))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::capture_playback_key))
            .on_key_down(cx.listener(Self::on_key))
            .capture_any_mouse_down(cx.listener(Self::menu_window_pressed))
            .map(|root| self.with_timeline_actions(root, cx))
            .map(|root| self.with_drop_target(root, cx))
            .child(self.timeline_drag_listeners(cx))
            .child(
                div().flex_none().w_full().h(px(PLAYER_BAR_HEIGHT)).child(
                    self.timeline_transport
                        .clone()
                        .cached(StyleRefinement::default().w_full().h_full()),
                ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(8.))
                    .pb(px(8.))
                    .child(self.render_timeline_card(cx)),
            )
            .children(self.timeline_drag_cursor_layer())
            .children(self.render_drop_line(window, cx))
            .children(self.timeline_drag_layers(cx))
            .when(menus, |root| {
                root.children(self.render_toolbar_menu(cx))
                    .children(self.render_text_menu(cx))
                    .children(self.render_add_track_popover(cx))
                    .children(self.render_clip_speed_popover(cx))
                    .children(self.render_speed_curve(cx))
                    .children(self.render_timeline_menu(cx))
                    .children(self.render_transition_popover(cx))
                    .children(self.render_preset_dialog(cx))
                    .children(self.render_marker_overlays(window, cx))
            })
            // Export and crop take over the editor window; the timeline waits.
            .when(busy, |root| {
                root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(gpui::black().opacity(0.4)),
                )
            })
            .into_any_element()
    }
}
