//! The editor's menu bar on Windows and Linux.
//!
//! macOS draws `menus::build_menus` at the top of the screen. gpui keeps that
//! model on the other platforms but never draws it, so the editor's title bar
//! draws the same menus here. A window too narrow for the titles gets one
//! button that opens every menu in a single list.

use std::{cell::Cell, rc::Rc};

use gpui::{
    Action, Bounds, Context, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement, Pixels, Point, StatefulInteractiveElement, Styled, Subscription,
    Window, div, point, prelude::FluentBuilder, px,
};

use super::{EditorWindow, HEADER_HEIGHT, timeline_tools::TimelineCommand};
use crate::{i18n::tr, menus, ui};

const MENU_COUNT: usize = 6;
const TITLE_PADDING: f32 = 8.;
/// What the rest of the header needs beside the titles: the project name, its
/// two buttons, the action cluster and the caption controls.
const HEADER_RESERVED_WIDTH: f32 = 720.;
const ROW_HEIGHT: f32 = 26.;

type TriggerBounds = Rc<Cell<Option<Bounds<Pixels>>>>;

struct OpenMenu {
    menu: usize,
    highlighted: Option<usize>,
    _keyboard: Subscription,
}

#[derive(Default)]
pub(super) struct MenuBar {
    open: Option<OpenMenu>,
    triggers: [TriggerBounds; MENU_COUNT],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditCommand {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl EditCommand {
    fn field_action(self) -> Box<dyn Action> {
        match self {
            Self::Undo => Box::new(ui::text_input::Undo),
            Self::Redo => Box::new(ui::text_input::Redo),
            Self::Cut => Box::new(ui::text_input::Cut),
            Self::Copy => Box::new(ui::text_input::Copy),
            Self::Paste => Box::new(ui::text_input::Paste),
            Self::SelectAll => Box::new(ui::text_input::SelectAll),
        }
    }
}

enum Command {
    App(Box<dyn Action>),
    Edit(EditCommand),
    Timeline(TimelineCommand),
}

struct Item {
    label: &'static str,
    keys: &'static str,
    enabled: bool,
    command: Command,
}

enum Row {
    Separator,
    Heading(&'static str),
    Item(Item),
}

impl Row {
    fn enabled(&self) -> bool {
        matches!(self, Self::Item(item) if item.enabled)
    }
}

/// What decides the rows that can be chosen.
#[derive(Clone, Copy, Default)]
struct Available {
    field: bool,
    undo: bool,
    redo: bool,
    copy: bool,
    paste: bool,
    select_all: bool,
    timeline: bool,
    range: bool,
    fullscreen: bool,
    maximized: bool,
}

fn titles() -> [&'static str; MENU_COUNT] {
    [
        tr::menu::file::title(),
        tr::menu::edit::title(),
        tr::menu::timeline::title(),
        tr::menu::view::title(),
        tr::menu::window::title(),
        tr::menu::help::title(),
    ]
}

fn titles_width(titles: &[&str]) -> f32 {
    titles
        .iter()
        .map(|title| {
            title
                .chars()
                .map(|letter| if u32::from(letter) < 0x2e80 { 7.5 } else { 13. })
                .sum::<f32>()
                + 2. * TITLE_PADDING
        })
        .sum()
}

fn collapsed(viewport_width: f32) -> bool {
    viewport_width < titles_width(&titles()) + HEADER_RESERVED_WIDTH
}

fn rows(menu: usize, available: Available) -> Vec<Row> {
    let app = |label, action: Box<dyn Action>| {
        Row::Item(Item {
            label,
            keys: "",
            enabled: true,
            command: Command::App(action),
        })
    };
    let edit = |label, keys, enabled, command| {
        Row::Item(Item {
            label,
            keys,
            enabled: available.field || enabled,
            command: Command::Edit(command),
        })
    };
    let timeline = |label, keys, enabled, command| {
        Row::Item(Item {
            label,
            keys,
            enabled: available.timeline && enabled,
            command: Command::Timeline(command),
        })
    };
    match menu {
        0 => vec![
            app(
                tr::menu::file::new_blank_project(),
                Box::new(menus::NewBlankProject),
            ),
            app(tr::menu::file::open_file(), Box::new(menus::OpenFile)),
            app(tr::menu::file::import_media(), Box::new(menus::ImportMedia)),
            Row::Separator,
            Row::Item(Item {
                label: tr::menu::app::settings(),
                keys: "Ctrl+,",
                enabled: true,
                command: Command::App(Box::new(menus::OpenSettings)),
            }),
            Row::Separator,
            app(tr::menu::file::close_window(), Box::new(menus::CloseWindow)),
            app(tr::menu::app::quit(), Box::new(menus::Quit)),
        ],
        1 => vec![
            edit(
                tr::menu::edit::undo(),
                "Ctrl+Z",
                available.undo,
                EditCommand::Undo,
            ),
            edit(
                tr::menu::edit::redo(),
                "Ctrl+Y",
                available.redo,
                EditCommand::Redo,
            ),
            Row::Separator,
            edit(tr::menu::edit::cut(), "Ctrl+X", false, EditCommand::Cut),
            edit(
                tr::menu::edit::copy(),
                "Ctrl+C",
                available.copy,
                EditCommand::Copy,
            ),
            edit(
                tr::menu::edit::paste(),
                "Ctrl+V",
                available.paste,
                EditCommand::Paste,
            ),
            edit(
                tr::menu::edit::select_all(),
                "Ctrl+A",
                available.select_all,
                EditCommand::SelectAll,
            ),
        ],
        2 => vec![
            timeline(
                tr::menu::timeline::split(),
                "E",
                true,
                TimelineCommand::Split,
            ),
            timeline(
                tr::menu::timeline::trim_start(),
                "Q",
                true,
                TimelineCommand::TrimStart,
            ),
            timeline(
                tr::menu::timeline::trim_end(),
                "Shift+]",
                true,
                TimelineCommand::TrimEnd,
            ),
            Row::Separator,
            timeline(
                tr::menu::timeline::mark_in(),
                "I",
                true,
                TimelineCommand::MarkIn,
            ),
            timeline(
                tr::menu::timeline::mark_out(),
                "O",
                true,
                TimelineCommand::MarkOut,
            ),
            timeline(
                tr::menu::timeline::clear_range(),
                "Alt+X",
                available.range,
                TimelineCommand::ClearRange,
            ),
            timeline(
                tr::menu::timeline::delete_range(),
                "",
                available.range,
                TimelineCommand::DeleteRange,
            ),
            timeline(
                tr::menu::timeline::select_tool(),
                "R",
                true,
                TimelineCommand::SelectTool,
            ),
            Row::Separator,
            timeline(
                tr::menu::timeline::zoom_in(),
                "2",
                true,
                TimelineCommand::ZoomIn,
            ),
            timeline(
                tr::menu::timeline::zoom_out(),
                "1",
                true,
                TimelineCommand::ZoomOut,
            ),
            timeline(
                tr::menu::timeline::zoom_to_fit(),
                "3",
                true,
                TimelineCommand::ZoomToFit,
            ),
        ],
        3 => vec![app(
            if available.fullscreen {
                tr::menu::view::exit_full_screen()
            } else {
                tr::menu::view::enter_full_screen()
            },
            Box::new(menus::ToggleFullscreen),
        )],
        4 => vec![
            app(tr::menu::window::minimize(), Box::new(menus::Minimize)),
            app(
                if available.maximized {
                    tr::ui::caption::restore()
                } else {
                    tr::ui::caption::maximize()
                },
                Box::new(menus::Zoom),
            ),
            Row::Separator,
            app(
                tr::menu::window::close_window(),
                Box::new(menus::CloseWindow),
            ),
        ],
        _ => vec![
            app(tr::menu::help::feedback(), Box::new(menus::HelpFeedback)),
            app(tr::menu::help::changelog(), Box::new(menus::Changelog)),
            Row::Separator,
            app(tr::menu::help::dashboard(), Box::new(menus::HelpDashboard)),
            app(tr::menu::help::documentation(), Box::new(menus::HelpDocs)),
            app(tr::menu::help::faq(), Box::new(menus::HelpFaq)),
            app(
                tr::menu::help::self_hosting(),
                Box::new(menus::HelpSelfHosting),
            ),
            app(tr::menu::help::help_center(), Box::new(menus::HelpCenter)),
            app(tr::menu::help::system_status(), Box::new(menus::HelpStatus)),
            app(tr::menu::help::discord(), Box::new(menus::HelpDiscord)),
        ],
    }
}

fn all_rows(available: Available) -> Vec<Row> {
    titles()
        .into_iter()
        .enumerate()
        .flat_map(|(menu, title)| {
            (menu > 0)
                .then_some(Row::Separator)
                .into_iter()
                .chain([Row::Heading(title)])
                .chain(rows(menu, available))
        })
        .collect()
}

/// The next row that can be chosen, wrapping at both ends.
fn step(rows: &[Row], from: Option<usize>, down: bool) -> Option<usize> {
    let count = rows.len();
    let start = match (from, down) {
        (Some(index), true) => index + 1,
        (Some(index), false) => index + count - 1,
        (None, true) => 0,
        (None, false) => count.saturating_sub(1),
    };
    (0..count)
        .map(|offset| {
            if down {
                (start + offset) % count
            } else {
                (start + count - offset) % count
            }
        })
        .find(|&index| rows[index].enabled())
}

impl EditorWindow {
    pub(super) fn menu_bar_open(&self) -> bool {
        self.menu_bar.open.is_some()
    }

    pub(super) fn close_menu_bar(&mut self, cx: &mut Context<Self>) {
        if self.menu_bar.open.take().is_some() {
            cx.notify();
        }
    }

    fn menu_bar_available(&self, window: &Window, cx: &gpui::App) -> Available {
        let ready = self.project_ready();
        Available {
            field: ui::text_input_has_focus(window, cx),
            undo: ready && self.history.can_undo(),
            redo: ready && self.history.can_redo(),
            copy: ready && !self.selected_shape_indices().is_empty(),
            paste: ready && !self.shape_clipboard.is_empty(),
            select_all: ready && self.selection.is_some(),
            timeline: self.visual_ready() && !self.voiceover_open() && self.transport.is_some(),
            range: self.timeline_range().is_some(),
            fullscreen: window.is_fullscreen(),
            maximized: window.is_maximized(),
        }
    }

    fn menu_bar_rows(&self, menu: usize, window: &Window, cx: &gpui::App) -> Vec<Row> {
        let available = self.menu_bar_available(window, cx);
        if collapsed(f32::from(window.viewport_size().width)) {
            all_rows(available)
        } else {
            rows(menu, available)
        }
    }

    /// The focus stays where it is, so Cut and Copy still find the field they
    /// are for. The menu reads its keys ahead of whatever has the focus.
    fn open_menu_bar(&mut self, menu: usize, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.weak_entity();
        let owner = window.window_handle().window_id();
        let keyboard = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != owner {
                return;
            }
            let key = event.keystroke.key.clone();
            editor
                .update(cx, |this, cx| this.menu_bar_key(&key, window, cx))
                .ok();
        });
        self.toolbar_menu = None;
        self.range.menu = None;
        self.menu_bar.open = Some(OpenMenu {
            menu,
            highlighted: None,
            _keyboard: keyboard,
        });
        cx.notify();
    }

    fn switch_menu_bar(&mut self, menu: usize, cx: &mut Context<Self>) {
        if let Some(open) = self.menu_bar.open.as_mut()
            && open.menu != menu
        {
            open.menu = menu;
            open.highlighted = None;
            cx.notify();
        }
    }

    fn menu_bar_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.menu_bar.open.as_ref() else {
            return;
        };
        let (menu, highlighted) = (open.menu, open.highlighted);
        let single = collapsed(f32::from(window.viewport_size().width));
        cx.stop_propagation();
        match key {
            "escape" => self.close_menu_bar(cx),
            "up" | "down" => {
                let next = step(
                    &self.menu_bar_rows(menu, window, cx),
                    highlighted,
                    key == "down",
                );
                if let Some(open) = self.menu_bar.open.as_mut() {
                    open.highlighted = next;
                }
                cx.notify();
            }
            "right" if !single => self.switch_menu_bar((menu + 1) % MENU_COUNT, cx),
            "left" if !single => {
                self.switch_menu_bar((menu + MENU_COUNT - 1) % MENU_COUNT, cx);
            }
            "enter" | "space" => {
                if let Some(index) = highlighted {
                    self.choose_menu_bar_row(menu, index, window, cx);
                }
            }
            _ => {}
        }
    }

    fn choose_menu_bar_row(
        &mut self,
        menu: usize,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Row::Item(item)) = self.menu_bar_rows(menu, window, cx).into_iter().nth(index)
        else {
            return;
        };
        if !item.enabled {
            return;
        }
        self.close_menu_bar(cx);
        tracing::info!(row = item.label, "editor menu bar row chosen");
        match item.command {
            Command::App(action) => window.dispatch_action(action, cx),
            Command::Edit(command) if ui::text_input_has_focus(window, cx) => {
                window.dispatch_action(command.field_action(), cx);
            }
            Command::Edit(command) => match command {
                EditCommand::Undo => {
                    self.run_timeline_command(TimelineCommand::Undo, window, cx);
                }
                EditCommand::Redo => {
                    self.run_timeline_command(TimelineCommand::Redo, window, cx);
                }
                EditCommand::SelectAll => {
                    self.run_timeline_command(TimelineCommand::SelectAll, window, cx);
                }
                EditCommand::Copy => {
                    self.copy_shapes();
                }
                EditCommand::Paste => {
                    self.paste_shapes(window, cx);
                }
                EditCommand::Cut => {}
            },
            Command::Timeline(command) => {
                self.focus_root(window, cx);
                self.run_timeline_command(command, window, cx);
            }
        }
        window.refresh();
    }

    fn menu_bar_trigger_at(&self, position: Point<Pixels>, single: bool) -> Option<usize> {
        self.menu_bar
            .triggers
            .iter()
            .take(if single { 1 } else { MENU_COUNT })
            .position(|bounds| {
                bounds
                    .get()
                    .is_some_and(|bounds| bounds.contains(&position))
            })
    }

    pub(super) fn render_menu_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if cfg!(target_os = "macos") {
            return None;
        }
        let theme = self.theme;
        let single = collapsed(f32::from(window.viewport_size().width));
        let open = self.menu_bar.open.as_ref().map(|open| open.menu);
        let titles = titles();
        let shown: &[&'static str] = if single { &titles[..1] } else { &titles };
        let hover = Hsla::from(theme.editor.ctl_hover);
        Some(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .when(cfg!(target_os = "windows"), |bar| bar.occlude())
                .children(shown.iter().enumerate().map(|(index, title)| {
                    let measured = self.menu_bar.triggers[index].clone();
                    let label = if single {
                        tr::main::header::menu()
                    } else {
                        title
                    };
                    div()
                        .id(("editor-menu-bar", index))
                        .debug_selector(move || format!("editor-menu-bar-{index}"))
                        .role(gpui::Role::Button)
                        .aria_label(label)
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(26.))
                        .px(px(TITLE_PADDING))
                        .rounded(px(6.))
                        .text_size(px(13.))
                        .text_color(Hsla::from(theme.editor.text_1))
                        .hover(move |style| style.bg(hover))
                        .when(open == Some(index), |title| title.bg(hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.open_menu_bar(index, window, cx);
                            }),
                        )
                        .map(|trigger| {
                            if single {
                                trigger.child(
                                    gpui::svg()
                                        .path("icons/header-menu.svg")
                                        .size(px(16.))
                                        .text_color(Hsla::from(theme.editor.text_1)),
                                )
                            } else {
                                trigger.child(*title)
                            }
                        })
                        .child(
                            gpui::canvas(
                                move |bounds, _, _| measured.set(Some(bounds)),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                })),
        )
    }

    /// Covers the whole window while a menu is open: moving along the titles
    /// changes the menu, and a press anywhere else closes it.
    pub(super) fn render_menu_bar_popover(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let open = self.menu_bar.open.as_ref()?;
        let theme = self.theme;
        let viewport = window.viewport_size();
        let single = collapsed(f32::from(viewport.width));
        let menu = if single { 0 } else { open.menu };
        let highlighted = open.highlighted;
        let trigger = self.menu_bar.triggers[menu].get()?;
        let hover = Hsla::from(theme.editor.ctl_hover);
        let panel = div()
            .id("editor-menu-bar-panel")
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(220.))
            .max_h((viewport.height - px(HEADER_HEIGHT + 12.)).max(px(ROW_HEIGHT)))
            .overflow_y_scroll()
            .p(px(4.))
            .rounded(px(10.))
            .border_1()
            .border_color(Hsla::from(theme.editor.line_strong))
            .bg(Hsla::from(if theme.is_dark() {
                theme.editor.card_2
            } else {
                theme.editor.card
            }))
            .shadow(theme.editor.pop_shadow())
            .text_size(px(12.5))
            .text_color(Hsla::from(theme.editor.text_1))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .children(
                self.menu_bar_rows(menu, window, cx)
                    .into_iter()
                    .enumerate()
                    .map(|(index, row)| match row {
                        Row::Separator => div()
                            .flex_none()
                            .h(px(1.))
                            .my(px(4.))
                            .mx(px(6.))
                            .bg(Hsla::from(theme.editor.line))
                            .into_any_element(),
                        Row::Heading(title) => div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(px(ROW_HEIGHT))
                            .px(px(8.))
                            .text_size(px(11.))
                            .text_color(Hsla::from(theme.editor.text_3))
                            .child(title)
                            .into_any_element(),
                        Row::Item(item) => div()
                            .id(("editor-menu-bar-row", index))
                            .debug_selector(move || format!("editor-menu-bar-row-{index}"))
                            .flex()
                            .flex_row()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .gap(px(24.))
                            .h(px(ROW_HEIGHT))
                            .px(px(8.))
                            .rounded(px(6.))
                            .whitespace_nowrap()
                            .when(!item.enabled, |row| row.opacity(0.4))
                            .when(item.enabled, |row| {
                                row.hover(move |style| style.bg(hover))
                                    .when(highlighted == Some(index), |row| row.bg(hover))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.choose_menu_bar_row(menu, index, window, cx);
                                    }))
                            })
                            .child(item.label)
                            .child(
                                div()
                                    .text_color(Hsla::from(theme.editor.text_3))
                                    .child(item.keys),
                            )
                            .into_any_element(),
                    }),
            );
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(
                    div()
                        .id("editor-menu-bar-backdrop")
                        .absolute()
                        .size_full()
                        .occlude()
                        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                            if !single
                                && let Some(menu) = this.menu_bar_trigger_at(event.position, single)
                            {
                                this.switch_menu_bar(menu, cx);
                            }
                        }))
                        .on_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.close_menu_bar(cx);
                        })),
                )
                .child(
                    gpui::anchored()
                        .position(trigger.bottom_left() + point(px(0.), px(4.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(panel),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(menu: usize) -> Vec<&'static str> {
        rows(menu, Available::default())
            .into_iter()
            .filter_map(|row| match row {
                Row::Item(item) => Some(item.label),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_menus_hold_every_row_of_the_macos_menu_bar() {
        let status = crate::updates::UpdateStatus::Idle;
        let macos = menus::build_menus(&status, true);
        // The Cap menu's rows are macOS's own, but for Settings and Quit.
        for (menu, macos) in macos.iter().skip(1).enumerate() {
            assert_eq!(titles()[menu], macos.name.as_ref());
            for item in &macos.items {
                if let gpui::MenuItem::Action { name, .. } = item
                    && name.as_ref() != tr::menu::window::zoom()
                {
                    assert!(labels(menu).contains(&name.as_ref()), "{name}");
                }
            }
        }
        assert!(labels(0).contains(&tr::menu::app::settings()));
        assert!(labels(0).contains(&tr::menu::app::quit()));
    }

    #[test]
    fn arrows_skip_what_cannot_be_chosen_and_wrap() {
        let available = Available {
            undo: true,
            paste: true,
            ..Default::default()
        };
        let rows = rows(1, available);
        let undo = step(&rows, None, true);
        assert_eq!(undo, Some(0));
        let paste = step(&rows, undo, true);
        assert_eq!(paste, Some(5));
        assert_eq!(step(&rows, paste, true), undo);
        assert_eq!(step(&rows, undo, false), paste);
        assert_eq!(
            step(&super::rows(2, Available::default()), None, true),
            None
        );
    }

    #[test]
    fn a_focused_field_takes_the_whole_edit_menu() {
        let field = Available {
            field: true,
            ..Default::default()
        };
        assert!(
            rows(1, field)
                .iter()
                .all(|row| matches!(row, Row::Separator) || row.enabled())
        );
        assert!(!rows(1, Available::default()).iter().any(Row::enabled));
    }

    #[test]
    fn a_narrow_window_puts_every_menu_in_one_list() {
        assert!(!collapsed(super::super::EDITOR_WIDTH));
        assert!(collapsed(900.));
        let rows = all_rows(Available::default());
        let headings = rows
            .iter()
            .filter(|row| matches!(row, Row::Heading(_)))
            .count();
        assert_eq!(headings, MENU_COUNT);
    }
}
