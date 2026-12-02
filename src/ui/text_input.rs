//! Reusable GPUI text inputs (masked DPAPI DeepSeek key input & plain context input).

use crate::state::{schedule_settings_save, AppState};
use crate::theme::ThemeColors;
use gpui::{
    div, prelude::*, px, App, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, Render, Window,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputField {
    ApiKey,
    Context,
}

pub struct TextFieldInput {
    pub field: InputField,
    pub state: Entity<AppState>,
    pub focus_handle: FocusHandle,
    pub cursor: usize,
    pub selected_all: bool,
}

impl TextFieldInput {
    pub fn new(field: InputField, state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let len = match field {
            InputField::ApiKey => state.read(cx).api_key.chars().count(),
            InputField::Context => state.read(cx).custom_context.chars().count(),
        };
        Self {
            field,
            state,
            focus_handle: cx.focus_handle(),
            cursor: len,
            selected_all: false,
        }
    }

    fn read_value<'a>(field: InputField, s: &'a AppState) -> &'a str {
        match field {
            InputField::ApiKey => &s.api_key,
            InputField::Context => &s.custom_context,
        }
    }

    fn write_value(field: InputField, s: &mut AppState) -> &mut String {
        match field {
            InputField::ApiKey => &mut s.api_key,
            InputField::Context => &mut s.custom_context,
        }
    }

    fn byte_index(s: &str, char_idx: usize) -> usize {
        s.char_indices()
            .nth(char_idx)
            .map(|(idx, _)| idx)
            .unwrap_or(s.len())
    }

    fn trigger_save(&self, cx: &mut Context<Self>) {
        let state = self.state.clone();
        cx.defer(move |cx| {
            schedule_settings_save(&state, cx);
        });
    }

    fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let filtered: String = text
            .chars()
            .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        if filtered.is_empty() {
            return;
        }
        let added_chars = filtered.chars().count();
        let field = self.field;
        self.state.update(cx, |s, cx| {
            let target = Self::write_value(field, s);
            if self.selected_all {
                target.clear();
                self.cursor = 0;
                self.selected_all = false;
            }
            let len = target.chars().count();
            self.cursor = self.cursor.min(len);
            let byte_idx = Self::byte_index(target, self.cursor);
            target.insert_str(byte_idx, &filtered);
            self.cursor += added_chars;
            cx.notify();
        });
        self.trigger_save(cx);
        cx.notify();
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let mods = &ev.keystroke.modifiers;
        let ctrl = mods.control || mods.platform;
        let key = ev.keystroke.key.as_str();
        let field = self.field;

        if ctrl {
            match key {
                "a" | "A" => {
                    self.selected_all = true;
                    cx.notify();
                    return;
                }
                "v" | "V" => {
                    if let Some(text) = cx
                        .read_from_clipboard()
                        .and_then(|item| item.text().map(|t| t.to_string()))
                    {
                        self.insert_text(&text, cx);
                    }
                    return;
                }
                "c" | "C" => {
                    let s = self.state.read(cx);
                    let can_copy = field == InputField::Context || s.show_api_key;
                    let val = Self::read_value(field, s);
                    if can_copy && !val.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(val.to_string()));
                    }
                    return;
                }
                "x" | "X" => {
                    let (can_copy, val) = {
                        let s = self.state.read(cx);
                        (
                            field == InputField::Context || s.show_api_key,
                            Self::read_value(field, s).to_string(),
                        )
                    };
                    if can_copy && !val.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(val));
                    }
                    self.state.update(cx, |s, cx| {
                        Self::write_value(field, s).clear();
                        cx.notify();
                    });
                    self.cursor = 0;
                    self.selected_all = false;
                    self.trigger_save(cx);
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }

        match key {
            "backspace" => {
                let mut changed = false;
                self.state.update(cx, |s, cx| {
                    let target = Self::write_value(field, s);
                    if self.selected_all {
                        target.clear();
                        self.cursor = 0;
                        self.selected_all = false;
                        changed = true;
                        cx.notify();
                        return;
                    }
                    let len = target.chars().count();
                    self.cursor = self.cursor.min(len);
                    if self.cursor > 0 {
                        let start = Self::byte_index(target, self.cursor - 1);
                        let end = Self::byte_index(target, self.cursor);
                        target.replace_range(start..end, "");
                        self.cursor -= 1;
                        changed = true;
                        cx.notify();
                    }
                });
                if changed {
                    self.trigger_save(cx);
                }
                cx.notify();
            }
            "delete" => {
                let mut changed = false;
                self.state.update(cx, |s, cx| {
                    let target = Self::write_value(field, s);
                    if self.selected_all {
                        target.clear();
                        self.cursor = 0;
                        self.selected_all = false;
                        changed = true;
                        cx.notify();
                        return;
                    }
                    let len = target.chars().count();
                    self.cursor = self.cursor.min(len);
                    if self.cursor < len {
                        let start = Self::byte_index(target, self.cursor);
                        let end = Self::byte_index(target, self.cursor + 1);
                        target.replace_range(start..end, "");
                        changed = true;
                        cx.notify();
                    }
                });
                if changed {
                    self.trigger_save(cx);
                }
                cx.notify();
            }
            "left" => {
                self.selected_all = false;
                if self.cursor > 0 {
                    self.cursor -= 1;
                }
                cx.notify();
            }
            "right" => {
                self.selected_all = false;
                let len = Self::read_value(field, self.state.read(cx))
                    .chars()
                    .count();
                if self.cursor < len {
                    self.cursor += 1;
                }
                cx.notify();
            }
            "home" => {
                self.selected_all = false;
                self.cursor = 0;
                cx.notify();
            }
            "end" => {
                self.selected_all = false;
                self.cursor = Self::read_value(field, self.state.read(cx))
                    .chars()
                    .count();
                cx.notify();
            }
            _ => {
                if !ctrl && !mods.alt {
                    if let Some(ch) = &ev.keystroke.key_char {
                        self.insert_text(ch, cx);
                    } else if key.chars().count() == 1 {
                        self.insert_text(key, cx);
                    }
                }
            }
        }
    }
}

impl Focusable for TextFieldInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextFieldInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (value, show_key, theme) = {
            let s = self.state.read(cx);
            (
                Self::read_value(self.field, s).to_string(),
                s.show_api_key,
                s.theme,
            )
        };
        let c = ThemeColors::for_mode(theme);
        let focused = self.focus_handle.is_focused(window);
        let is_masked = self.field == InputField::ApiKey && !show_key;

        let display = if value.is_empty() {
            None
        } else if !is_masked {
            Some(value.clone())
        } else {
            Some("•".repeat(value.chars().count()))
        };

        let border = if focused {
            c.border_accent
        } else {
            c.border_glass
        };

        let len = value.chars().count();
        let cursor_pos = self.cursor.min(len);
        let field = self.field;
        let id = match field {
            InputField::ApiKey => "api-key-box",
            InputField::Context => "context-box",
        };
        let placeholder = match field {
            InputField::ApiKey => "sk-••••••••••••••••••••••••••••",
            InputField::Context => "Optional: role, resume highlights, stack (e.g. Backend Rust/Go, 3 yrs)",
        };

        div()
            .id(id)
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.focus_handle.focus(window);
                    this.selected_all = false;
                    this.cursor = Self::read_value(field, this.state.read(cx))
                        .chars()
                        .count();
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .w_full()
            .h(px(38.0))
            .px(px(12.0))
            .rounded(px(10.0))
            .bg(c.bg_inset)
            .border_1()
            .border_color(border)
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .text_size(px(12.5))
                    .child(match display {
                        None => div()
                            .text_color(c.text_subtle)
                            .child(placeholder)
                            .into_any_element(),
                        Some(text) => {
                            let chars: Vec<char> = text.chars().collect();
                            let before: String =
                                chars[..cursor_pos.min(chars.len())].iter().collect();
                            let after: String =
                                chars[cursor_pos.min(chars.len())..].iter().collect();
                            let mut row = div().flex().items_center().text_color(c.text_primary);
                            if self.selected_all && focused {
                                row = row.bg(c.accent_soft).px(px(2.0)).rounded(px(3.0));
                            }
                            row = row.child(before);
                            if focused && !self.selected_all {
                                row = row.child(div().w(px(1.5)).h(px(15.0)).bg(c.accent));
                            }
                            row = row.child(after);
                            row.into_any_element()
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .when(!value.is_empty(), |el| {
                        el.child(
                            div()
                                .id(if field == InputField::ApiKey {
                                    "clear-key"
                                } else {
                                    "clear-ctx"
                                })
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(6.0))
                                .bg(c.bg_pill)
                                .hover(|s| s.bg(c.bg_glass_hover))
                                .cursor_pointer()
                                .text_size(px(10.5))
                                .text_color(c.text_muted)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _window, cx| {
                                        cx.stop_propagation();
                                        this.cursor = 0;
                                        this.selected_all = false;
                                        this.state.update(cx, |s, cx| {
                                            Self::write_value(field, s).clear();
                                            s.save_settings_now();
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }),
                                )
                                .child("Clear"),
                        )
                    })
                    .when(field == InputField::ApiKey, |el| {
                        el.child(
                            div()
                                .id("toggle-key-visibility")
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(6.0))
                                .bg(c.bg_pill)
                                .hover(|s| s.bg(c.bg_glass_hover))
                                .cursor_pointer()
                                .text_size(px(10.5))
                                .text_color(c.accent)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _window, cx| {
                                        cx.stop_propagation();
                                        this.state.update(cx, |s, cx| {
                                            s.show_api_key = !s.show_api_key;
                                            cx.notify();
                                        });
                                    }),
                                )
                                .child(if show_key { "Hide" } else { "Show" }),
                        )
                    }),
            )
    }
}
