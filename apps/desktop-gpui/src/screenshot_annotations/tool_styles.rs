use super::*;
use crate::screenshot_tools::{SavedStyle, StyleEdit};

const LINE_ROW: f32 = 26.;
const LINE_SAMPLE: (f32, f32) = (92., 24.);
const LINE_BUTTON_SAMPLE: (f32, f32) = (44., 20.);
const STYLE_ROW: f32 = 38.;
const STYLE_SAMPLE: (f32, f32) = (76., 34.);
/// A style's sample is drawn at half size, so the least arrow head and outline
/// still fit in it.
const STYLE_SAMPLE_SCALE: f32 = 0.5;
/// What the popovers leave free above and below them.
const POPOVER_MARGIN: f32 = 100.;

fn line_style_sample(style: LineStyle, (width, height): (f32, f32), color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (middle, end) = (f64::from(height) / 2., f64::from(width));
            let line = vec![
                tools::Cmd::Move(1., middle),
                tools::Cmd::Line(end - 1., middle),
            ];
            let ink = gpui::Rgba::from(color);
            let rgb = [ink.r, ink.g, ink.b].map(|channel| (channel * 255.).round() as u8);
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                for op in tools::line_ops(line, style, (rgb, ink.a), 1.5, false, 1.) {
                    paint_op(&op, bounds.origin, 1., window);
                }
            });
        },
    )
    .w(px(width))
    .h(px(height))
    .flex_shrink_0()
    .into_any_element()
}

/// The object a saved style draws, sized for its sample.
fn sample_annotation(style: &SavedStyle, settings: &ToolSettings) -> Option<Annotation> {
    let mut settings = style.applied_to(settings);
    let (width, height) = (
        f64::from(STYLE_SAMPLE.0 / STYLE_SAMPLE_SCALE),
        f64::from(STYLE_SAMPLE.1 / STYLE_SAMPLE_SCALE),
    );
    settings.draw_shadow = false;
    settings.stroke_width = (settings.stroke_width.sqrt() * 2.).clamp(2., 9.);
    if settings.line_style != LineStyle::Solid {
        settings.stroke_width = settings.stroke_width.min(4.);
    }
    settings.text_size = settings.text_size.clamp(26., 44.);
    settings.callout_size = settings.callout_size.clamp(20., 26.);
    settings.counter_size = settings.counter_size.clamp(24., 34.);
    let mut sample = tools::new_annotation(
        style.tool,
        &settings,
        (width / 2., height / 2.),
        String::new(),
    )?;
    let (x, y) = (18., 14.);
    match style.tool {
        Tool::Arrow | Tool::Line => {
            (sample.x, sample.y) = (x, height - y - 4.);
            (sample.width, sample.height) = (width - x * 2., y * 2. + 8. - height);
        }
        Tool::Rectangle | Tool::FilledRectangle | Tool::Circle => {
            (sample.x, sample.y) = (x, y);
            (sample.width, sample.height) = (width - x * 2., height - y * 2.);
        }
        Tool::Shape => {
            let side = height - y;
            (sample.x, sample.y) = ((width - side) / 2., y / 2.);
            (sample.width, sample.height) = (side, side);
        }
        Tool::Draw | Tool::Highlighter => {
            sample.points = Some(
                (0..=16)
                    .map(|step| {
                        let along = f64::from(step) / 16.;
                        let wave = (along * std::f64::consts::TAU).sin();
                        [
                            x + along * (width - x * 2.),
                            height / 2. - wave * height * 0.18,
                        ]
                    })
                    .collect(),
            );
            if let Some(points) = sample.points.as_ref() {
                (sample.x, sample.y) = (points[0][0], points[0][1]);
            }
        }
        Tool::Callout => {
            sample.text = Some("Aa".into());
            (sample.width, sample.height) = (96., 40.);
            (sample.x, sample.y) = ((width - 96.) / 2., 4.);
        }
        Tool::Text => {
            sample.text = Some("Aa".into());
            sample.width = sample.height * 1.3;
            (sample.x, sample.y) = ((width - sample.width) / 2., (height - sample.height) / 2.);
        }
        Tool::Counter => {}
        Tool::Select | Tool::Mask | Tool::Spotlight => return None,
    }
    Some(sample)
}

fn style_sample(style: &SavedStyle, settings: &ToolSettings, theme: Theme) -> AnyElement {
    let frame = div()
        .w(px(STYLE_SAMPLE.0))
        .h(px(STYLE_SAMPLE.1))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .overflow_hidden()
        .bg(theme.gray_4);
    let Some(sample) = sample_annotation(style, settings) else {
        return frame
            .child(
                svg()
                    .path(style.tool.icon())
                    .size(px(icon_px(style.tool)))
                    .text_color(theme.gray_12),
            )
            .into_any_element();
    };
    let label = (style.tool == Tool::Counter).then(|| {
        let style = sample
            .style
            .as_ref()
            .and_then(|style| style.counter_style)
            .unwrap_or(CounterStyle::Numbers);
        tools::counter_label(style, 1)
    });
    frame
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                        paint_styled(
                            &sample,
                            label.as_deref(),
                            false,
                            bounds.origin,
                            STYLE_SAMPLE_SCALE,
                            window,
                            cx,
                        );
                    });
                },
            )
            .size_full(),
        )
        .into_any_element()
}

impl ScreenshotEditorWindow {
    pub(super) fn init_saved_styles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.annotation_state.saved_styles = tools::load_styles();
        let input = cx.new(|cx| ui::TextInputState::single_line(window, cx));
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this: &mut Self, _input, event: &ui::TextInputEvent, window, cx| match event {
                ui::TextInputEvent::Confirmed | ui::TextInputEvent::Blurred => {
                    this.finish_style_rename(cx);
                    if matches!(event, ui::TextInputEvent::Confirmed) {
                        let focus = this.focus.clone();
                        window.focus(&focus, cx);
                    }
                }
                ui::TextInputEvent::Cancelled => {
                    this.annotation_state.renamed_style = None;
                    let focus = this.focus.clone();
                    window.focus(&focus, cx);
                    cx.notify();
                }
                ui::TextInputEvent::Changed => {}
            },
        );
        self.text_subscriptions.push(subscription);
        self.annotation_state.style_input = Some(input);
    }

    /// Filled shapes have no outline to style.
    pub(super) fn line_style_applies(&self) -> bool {
        match self.options_tool() {
            Tool::Circle => !self.fill_chosen(),
            Tool::Shape => !self.fill_chosen() && !tools::solid_form(self.shown_form()),
            _ => true,
        }
    }

    fn shown_line_style(&self) -> LineStyle {
        self.selected()
            .filter(|annotation| {
                tools::controls(tools::tool_for_annotation(annotation))
                    .contains(&Control::LineStyle)
            })
            .map_or(
                self.annotation_state.tools.line_style,
                tools::chosen_line_style,
            )
    }

    pub(super) fn set_line_style(
        &mut self,
        style: LineStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.annotation_state.tools.line_style = style;
        self.save_tools();
        if tools::controls(self.options_tool()).contains(&Control::LineStyle) {
            self.edit_selected(
                move |annotation| {
                    if tools::chosen_line_style(annotation) == style {
                        return false;
                    }
                    annotation
                        .style
                        .get_or_insert_with(Default::default)
                        .line_style = (style != LineStyle::Solid).then_some(style);
                    true
                },
                window,
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn line_style_button(&self, cx: &mut Context<Self>) -> AnyElement {
        self.control_button(
            "screenshot-tool-line-style",
            ToolPopover::LineStyle,
            tr::screenshot_tools::control::line_style(),
            line_style_sample(
                self.shown_line_style(),
                LINE_BUTTON_SAMPLE,
                self.theme.gray_12.into(),
            ),
            cx,
        )
    }

    pub(super) fn render_line_popover(
        &self,
        viewport: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let current = self.shown_line_style();
        let mut column = div().flex().flex_col();
        for style in tools::LINE_STYLES {
            column = column.child(
                self.popover_row(
                    SharedString::from(format!("screenshot-tool-line-{style:?}")),
                    LINE_ROW,
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .w_full()
                        .px(px(8.))
                        .child(
                            div()
                                .w(px(14.))
                                .when(style == current, |this| this.child("✓")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(line_style_label(style)),
                        )
                        .child(line_style_sample(style, LINE_SAMPLE, theme.gray_12.into()))
                        .into_any_element(),
                    move |this, window, cx| {
                        this.fade_out_tool_popover(cx);
                        this.set_line_style(style, window, cx);
                    },
                    cx,
                ),
            );
        }
        div()
            .id("screenshot-tool-line-styles")
            .max_h((viewport - px(POPOVER_MARGIN)).max(px(120.)))
            .overflow_y_scroll()
            .child(column)
            .into_any_element()
    }

    /// The look a new object, or the selected one, has now.
    fn current_look(&self) -> ToolSettings {
        let settings = &self.annotation_state.tools;
        match self.selected() {
            Some(annotation) => tools::settings_of(annotation, settings),
            None => settings.clone(),
        }
    }

    pub(super) fn add_style(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tool = self.options_tool();
        if tool == Tool::Select {
            return;
        }
        if self.annotation_state.tool_popover != Some(ToolPopover::Styles) {
            self.toggle_tool_popover(ToolPopover::Styles, window, cx);
        }
        self.finish_style_rename(cx);
        let number = 1 + self
            .annotation_state
            .saved_styles
            .iter()
            .filter(|style| style.tool == tool)
            .count();
        let name =
            tr::screenshot_tools::styles::default_name(tool.label(), number as i64).to_string();
        let style = SavedStyle::new(
            crate::store::new_uuid_v4(),
            name,
            tool,
            &self.current_look(),
        );
        let known = self
            .annotation_state
            .saved_styles
            .iter()
            .find(|saved| saved.same_look(&style))
            .map(|saved| saved.id.clone());
        let id = match known {
            Some(id) => id,
            None => {
                let id = style.id.clone();
                if !self.edit_saved_styles(StyleEdit::Add(style), cx) {
                    return;
                }
                id
            }
        };
        self.start_style_rename(id, window, cx);
    }

    fn edit_saved_styles(&mut self, edit: StyleEdit, cx: &mut Context<Self>) -> bool {
        let saved = tools::save_style_edit(&self.annotation_state.saved_styles, &edit);
        let done = saved.is_some();
        match saved {
            Some(styles) => self.annotation_state.saved_styles = styles,
            None => {
                tracing::error!("a screenshot style could not be saved");
                self.annotation_state.saved_styles = tools::load_styles();
            }
        }
        cx.notify();
        done
    }

    fn start_style_rename(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_style_rename(cx);
        let name = self
            .annotation_state
            .saved_styles
            .iter()
            .find(|style| style.id == id)
            .map(|style| style.name.clone());
        let (Some(name), Some(input)) = (name, self.annotation_state.style_input.clone()) else {
            return;
        };
        self.annotation_state.renamed_style = Some(id);
        input.update(cx, |input, cx| {
            input.set_text(name, cx);
            input.focus_and_select_all(window, cx);
        });
        cx.notify();
    }

    fn finish_style_rename(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.annotation_state.renamed_style.take() else {
            return;
        };
        let name = self
            .annotation_state
            .style_input
            .as_ref()
            .map(|input| input.read(cx).text().trim().to_string())
            .unwrap_or_default();
        let changed = self
            .annotation_state
            .saved_styles
            .iter()
            .any(|style| style.id == id && style.name != name);
        if changed && !name.is_empty() {
            self.edit_saved_styles(StyleEdit::Rename(id, name), cx);
        }
        cx.notify();
    }

    /// A style changes the selected object if it is of the same kind, and
    /// otherwise picks its tool for the next one.
    pub(super) fn use_style(
        &mut self,
        style: &SavedStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = style.applied_to(&self.annotation_state.tools);
        if !self.selection_is(style.tool) {
            self.select_tool(style.tool, cx);
        }
        self.annotation_state.tools = ToolSettings {
            tool: self.annotation_state.tools.tool,
            ..settings.clone()
        };
        self.save_tools();
        match style.tool {
            Tool::Text => {
                self.edit_selected_text(
                    move |annotation| tools::restyle(annotation, &settings),
                    window,
                    cx,
                );
            }
            // The page's redactions share one style, its spotlights one dim and
            // its counters one numbering.
            Tool::Mask | Tool::Spotlight | Tool::Counter => {
                let (tool, selected) = (style.tool, self.selected_annotation.clone());
                let (_, start) = self.counter_choice();
                self.edit_project(
                    move |project| {
                        let mut changed = match tool {
                            Tool::Mask => tools::restyle_redactions(
                                &mut project.annotations,
                                settings.redact_style,
                            ),
                            Tool::Counter => tools::restyle_counters(
                                &mut project.annotations,
                                settings.counter_style,
                                start,
                            ),
                            _ => false,
                        };
                        for annotation in &mut project.annotations {
                            if Some(&annotation.id) == selected.as_ref() {
                                changed |= tools::restyle(annotation, &settings);
                            } else if tool == Tool::Spotlight
                                && tools::is_kind(annotation, AnnotationKind::Spotlight)
                            {
                                changed |= annotation.opacity != settings.spotlight_dim;
                                annotation.opacity = settings.spotlight_dim;
                            }
                        }
                        changed
                    },
                    window,
                    cx,
                );
            }
            _ => self.edit_selected(
                move |annotation| tools::restyle(annotation, &settings),
                window,
                cx,
            ),
        }
        cx.notify();
    }

    pub(super) fn render_style_buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let can_add = self.options_tool() != Tool::Select;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .flex_shrink_0()
            .when(can_add, |this| {
                this.child(
                    div()
                        .id("screenshot-tool-add-style")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.))
                        .h(px(CONTROL_SIZE.1))
                        .px(px(10.))
                        .rounded(px(CONTROL_SIZE.1 / 2.))
                        .bg(theme.gray_3)
                        .hover(|style| style.bg(theme.gray_4))
                        .text_color(theme.gray_12)
                        .whitespace_nowrap()
                        .child(
                            svg()
                                .path("icons/plus.svg")
                                .size(px(12.))
                                .text_color(theme.gray_12),
                        )
                        .child(tr::screenshot_tools::styles::add())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.add_style(window, cx);
                        })),
                )
            })
            .child(
                self.control_button(
                    "screenshot-tool-styles",
                    ToolPopover::Styles,
                    tr::screenshot_tools::styles::tooltip(),
                    div()
                        .text_color(theme.gray_12)
                        .whitespace_nowrap()
                        .child(tr::screenshot_tools::styles::title())
                        .into_any_element(),
                    cx,
                ),
            )
            .into_any_element()
    }

    pub(super) fn render_styles_popover(
        &self,
        viewport: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let settings = &self.annotation_state.tools;
        let styles = &self.annotation_state.saved_styles;
        if styles.is_empty() {
            return div()
                .p(px(10.))
                .text_size(px(12.))
                .text_color(theme.gray_11)
                .child(tr::screenshot_tools::styles::empty())
                .into_any_element();
        }
        let mut column = div().flex().flex_col().gap(px(2.));
        for style in styles {
            let renaming = self.annotation_state.renamed_style.as_ref() == Some(&style.id);
            let field = self
                .annotation_state
                .style_input
                .as_ref()
                .filter(|_| renaming);
            let (chosen, renamed, removed) = (style.clone(), style.id.clone(), style.id.clone());
            let row = div()
                .id(SharedString::from(format!(
                    "screenshot-tool-style-{}",
                    style.id
                )))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .w_full()
                .h(px(STYLE_ROW))
                .px(px(4.))
                .rounded(px(5.))
                .text_size(px(13.))
                .text_color(theme.gray_12)
                .hover(|row| row.bg(theme.gray_4))
                .child(style_sample(style, settings, theme))
                .child(match field {
                    Some(input) => div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            ui::TextInput::plain(&theme, "screenshot-tool-style-name", input)
                                .height(px(24.))
                                .text_size(px(12.)),
                        )
                        .into_any_element(),
                    None => div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(style.name.clone()))
                        .into_any_element(),
                });
            let small_button = |id: &str, icon: &'static str, tooltip: &'static str| {
                div()
                    .id(SharedString::from(format!("{id}-{}", style.id)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(22.))
                    .flex_shrink_0()
                    .rounded(px(5.))
                    .hover(|button| button.bg(theme.gray_6))
                    .child(svg().path(icon).size(px(12.)).text_color(theme.gray_11))
                    .tooltip(move |_window, cx| ToolTooltip::view(tooltip, theme, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            };
            column = column.child(if renaming {
                row.into_any_element()
            } else {
                row.child(
                    small_button(
                        "screenshot-tool-style-rename",
                        "icons/pencil.svg",
                        tr::screenshot_tools::styles::rename(),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.start_style_rename(renamed.clone(), window, cx);
                    })),
                )
                .child(
                    small_button(
                        "screenshot-tool-style-delete",
                        "icons/trash.svg",
                        tr::screenshot_tools::color::delete(),
                    )
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        cx.stop_propagation();
                        this.finish_style_rename(cx);
                        this.edit_saved_styles(StyleEdit::Remove(removed.clone()), cx);
                    })),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.fade_out_tool_popover(cx);
                    this.use_style(&chosen, window, cx);
                }))
                .into_any_element()
            });
        }
        div()
            .id("screenshot-tool-saved-styles")
            .max_h((viewport - px(POPOVER_MARGIN)).max(px(120.)))
            .overflow_y_scroll()
            .child(column)
            .into_any_element()
    }
}
