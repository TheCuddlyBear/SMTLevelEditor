use crate::theme;
use gpui::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Text,
    UnsignedInt,
    SignedInt,
}

#[derive(Debug, Clone)]
pub enum TextInputEvent {
    Changed(String),
    Submit(String),
}

pub struct TextInput {
    focus_handle: FocusHandle,
    value: String,
    placeholder: String,
    cursor: usize,
    selected_all: bool,
    mode: InputMode,
    disabled: bool,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    pub fn new(
        cx: &mut Context<Self>,
        placeholder: impl Into<String>,
        initial: impl Into<String>,
        mode: InputMode,
    ) -> Self {
        let value = initial.into();
        let cursor = value.len();
        Self {
            focus_handle: cx.focus_handle(),
            value,
            placeholder: placeholder.into(),
            cursor,
            selected_all: false,
            mode,
            disabled: false,
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn set_value(&mut self, value: impl Into<String>, cx: &mut Context<Self>) {
        let next = value.into();
        if self.value != next {
            self.value = next;
            self.cursor = self.value.len();
            self.selected_all = false;
            cx.notify();
        }
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    fn prev_char_boundary(&self, idx: usize) -> usize {
        if idx == 0 {
            return 0;
        }
        let mut p = idx.min(self.value.len()) - 1;
        while p > 0 && !self.value.is_char_boundary(p) {
            p -= 1;
        }
        p
    }

    fn next_char_boundary(&self, idx: usize) -> usize {
        let len = self.value.len();
        if idx >= len {
            return len;
        }
        let mut p = idx + 1;
        while p < len && !self.value.is_char_boundary(p) {
            p += 1;
        }
        p
    }

    fn insert_filtered(&mut self, raw: &str) -> bool {
        let mut changed = false;
        if self.selected_all && !raw.is_empty() {
            self.value.clear();
            self.cursor = 0;
            self.selected_all = false;
            changed = true;
        }

        for ch in raw.chars() {
            let allowed = match self.mode {
                InputMode::Text => !ch.is_control(),
                InputMode::UnsignedInt => ch.is_ascii_digit(),
                InputMode::SignedInt => {
                    ch.is_ascii_digit()
                        || (ch == '-' && self.cursor == 0 && !self.value.starts_with('-'))
                }
            };
            if allowed {
                self.value.insert(self.cursor, ch);
                self.cursor += ch.len_utf8();
                changed = true;
            }
        }
        changed
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        window.focus(&self.focus_handle, cx);
        if event.click_count >= 2 && !self.value.is_empty() {
            self.selected_all = true;
            self.cursor = self.value.len();
        } else {
            self.selected_all = false;
            self.cursor = self.value.len();
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let mods = &event.keystroke.modifiers;
        let ctrl = mods.control || mods.platform;
        let key = event.keystroke.key.as_str();

        if ctrl {
            match key {
                "a" => {
                    self.selected_all = !self.value.is_empty();
                    self.cursor = self.value.len();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "c" => {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.value.clone()));
                    cx.stop_propagation();
                    return;
                }
                "x" => {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.value.clone()));
                    if self.selected_all && !self.value.is_empty() {
                        self.value.clear();
                        self.cursor = 0;
                        self.selected_all = false;
                        cx.emit(TextInputEvent::Changed(self.value.clone()));
                        cx.notify();
                    }
                    cx.stop_propagation();
                    return;
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text())
                        && self.insert_filtered(&text)
                    {
                        cx.emit(TextInputEvent::Changed(self.value.clone()));
                        cx.notify();
                    }
                    cx.stop_propagation();
                    return;
                }
                _ => {
                    // Let global shortcuts like Ctrl+S pass through.
                    return;
                }
            }
        }

        let mut changed = false;
        let mut handled = true;

        match key {
            "backspace" => {
                if self.selected_all {
                    if !self.value.is_empty() {
                        self.value.clear();
                        self.cursor = 0;
                        self.selected_all = false;
                        changed = true;
                    }
                } else if self.cursor > 0 {
                    let prev = self.prev_char_boundary(self.cursor);
                    self.value.drain(prev..self.cursor);
                    self.cursor = prev;
                    changed = true;
                }
            }
            "delete" => {
                if self.selected_all {
                    if !self.value.is_empty() {
                        self.value.clear();
                        self.cursor = 0;
                        self.selected_all = false;
                        changed = true;
                    }
                } else if self.cursor < self.value.len() {
                    let next = self.next_char_boundary(self.cursor);
                    self.value.drain(self.cursor..next);
                    changed = true;
                }
            }
            "left" => {
                self.selected_all = false;
                self.cursor = self.prev_char_boundary(self.cursor);
            }
            "right" => {
                self.selected_all = false;
                self.cursor = self.next_char_boundary(self.cursor);
            }
            "home" => {
                self.selected_all = false;
                self.cursor = 0;
            }
            "end" => {
                self.selected_all = false;
                self.cursor = self.value.len();
            }
            "enter" => {
                self.selected_all = false;
                cx.emit(TextInputEvent::Submit(self.value.clone()));
            }
            "escape" => {
                self.selected_all = false;
                window.blur(cx);
            }
            _ => {
                if !mods.alt
                    && let Some(ch_str) = &event.keystroke.key_char
                {
                    changed = self.insert_filtered(ch_str);
                } else if key == "space" && !mods.alt {
                    changed = self.insert_filtered(" ");
                } else {
                    handled = false;
                }
            }
        }

        if changed {
            cx.emit(TextInputEvent::Changed(self.value.clone()));
        }
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let border_col = if focused {
            theme::c(theme::BORDER_FOCUS)
        } else {
            theme::c(theme::BORDER)
        };

        let is_empty = self.value.is_empty();
        let cursor = self.cursor.min(self.value.len());
        let before = self.value[..cursor].to_string();
        let after = self.value[cursor..].to_string();

        let content = if is_empty {
            div()
                .flex()
                .flex_row()
                .items_center()
                .child(if focused {
                    div()
                        .w(px(1.5))
                        .h(px(14.0))
                        .bg(theme::c(theme::ACCENT_PRIMARY))
                        .into_any_element()
                } else {
                    div().into_any_element()
                })
                .child(
                    div()
                        .text_color(theme::c(theme::TEXT_MUTED))
                        .child(self.placeholder.clone()),
                )
        } else if focused && self.selected_all {
            div()
                .flex()
                .flex_row()
                .items_center()
                .bg(theme::ca(0x4f8cff44))
                .rounded(px(2.0))
                .px(px(2.0))
                .text_color(theme::c(theme::TEXT_PRIMARY))
                .child(self.value.clone())
        } else if focused {
            div()
                .flex()
                .flex_row()
                .items_center()
                .text_color(theme::c(theme::TEXT_PRIMARY))
                .child(before)
                .child(
                    div()
                        .w(px(1.5))
                        .h(px(14.0))
                        .bg(theme::c(theme::ACCENT_PRIMARY)),
                )
                .child(after)
        } else {
            div()
                .text_color(theme::c(theme::TEXT_PRIMARY))
                .child(self.value.clone())
        };

        div()
            .id(("text-input", cx.entity_id()))
            .track_focus(&self.focus_handle)
            .w_full()
            .h(px(28.0))
            .px(px(8.0))
            .rounded(px(5.0))
            .bg(theme::c(theme::BG_INPUT))
            .border_1()
            .border_color(border_col)
            .flex()
            .items_center()
            .text_xs()
            .overflow_hidden()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(content)
    }
}
