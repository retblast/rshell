//! Single-line text input backed directly by GPUI focus, keyboard, and clipboard APIs.
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, Render, SharedString, Window, actions, div, prelude::*, px,
};

actions!(rshell_input, [Backspace]);

/// Events emitted by [`InputState`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputEvent {
    /// The text value changed.
    Change,
}

/// Editable single-line text state.
pub struct InputState {
    value: String,
    placeholder: SharedString,
    masked: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<InputEvent> for InputState {}

impl Focusable for InputState {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl InputState {
    /// Creates an empty single-line input state.
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            value: String::new(),
            placeholder: SharedString::default(),
            masked: false,
            focus_handle: cx.focus_handle().tab_index(0).tab_stop(true),
        }
    }

    /// Sets the initial text value.
    pub fn default_value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = value.into().to_string();
        self
    }

    /// Updates placeholder text shown when empty.
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    /// Appends text to the current value and emits [`InputEvent::Change`].
    pub fn insert(&mut self, text: impl AsRef<str>, _window: &mut Window, cx: &mut Context<Self>) {
        let text = text.as_ref();
        if !text.is_empty() {
            self.value.push_str(text);
            cx.emit(InputEvent::Change);
            cx.notify();
        }
    }

    /// Masks visible characters for secret fields.
    pub fn masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    /// Returns the current text value.
    pub fn value(&self) -> SharedString {
        SharedString::from(self.value.clone())
    }

    /// Replaces the text value and emits [`InputEvent::Change`] if it differs.
    pub fn set_value(
        &mut self,
        value: impl Into<SharedString>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = value.into().to_string();
        if self.value != next {
            self.value = next;
            cx.emit(InputEvent::Change);
            cx.notify();
        }
    }

    /// Moves keyboard focus to this input.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
    }

    fn backspace(&mut self, cx: &mut Context<Self>) {
        if self.value.pop().is_some() {
            cx.emit(InputEvent::Change);
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if modifiers.control && key.eq_ignore_ascii_case("v") {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let single: String = text
                    .chars()
                    .filter(|ch| *ch != '\n' && *ch != '\r')
                    .collect();
                if !single.is_empty() {
                    self.value.push_str(&single);
                    cx.emit(InputEvent::Change);
                    cx.notify();
                }
            }
            cx.stop_propagation();
            return;
        }
        if modifiers.control && key.eq_ignore_ascii_case("u") {
            if !self.value.is_empty() {
                self.value.clear();
                cx.emit(InputEvent::Change);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        match key {
            "backspace" => {
                self.backspace(cx);
                cx.stop_propagation();
            }
            "space" if !modifiers.control && !modifiers.alt && !modifiers.platform => {
                self.value.push(' ');
                cx.emit(InputEvent::Change);
                cx.notify();
                cx.stop_propagation();
            }
            _ => {
                if !modifiers.control
                    && !modifiers.alt
                    && !modifiers.platform
                    && let Some(ch) = event.keystroke.key_char.as_deref()
                    && !ch.is_empty()
                    && !ch.chars().any(char::is_control)
                {
                    self.value.push_str(ch);
                    cx.emit(InputEvent::Change);
                    cx.notify();
                    cx.stop_propagation();
                }
            }
        }
    }
}

impl Render for InputState {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let empty = self.value.is_empty();
        let display: SharedString = if empty {
            self.placeholder.clone()
        } else if self.masked {
            "•".repeat(self.value.chars().count()).into()
        } else {
            self.value.clone().into()
        };
        div()
            .id(("text-input", cx.entity_id()))
            .track_focus(&self.focus_handle)
            .tab_stop(true)
            .on_action(cx.listener(|this, _: &Backspace, _window, cx| {
                this.backspace(cx);
            }))
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .h_full()
            .cursor_text()
            .when(empty, |el| el.opacity(0.55))
            .child(div().overflow_hidden().whitespace_nowrap().child(display))
            .when(focused, |el| {
                el.child(
                    div()
                        .w(px(1.))
                        .h(px(16.))
                        .ml(px(1.))
                        .bg(gpui::rgb(0x183247)),
                )
            })
    }
}

/// View element wrapping an [`InputState`].
pub struct Input {
    state: Entity<InputState>,
    prefix: Option<AnyElement>,
    full_width: bool,
}

impl Input {
    /// Creates an input view bound to `state`.
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            prefix: None,
            full_width: false,
        }
    }

    /// Kept for compatibility with styled containers; outer fields own chrome.
    pub fn appearance(self, _appearance: bool) -> Self {
        self
    }

    /// Renders a leading element before the text field.
    pub fn prefix(mut self, prefix: impl IntoElement) -> Self {
        self.prefix = Some(prefix.into_any_element());
        self
    }

    /// Expands the input to fill its container width.
    pub fn w_full(mut self) -> Self {
        self.full_width = true;
        self
    }
}

impl IntoElement for Input {
    type Element = gpui::Div;

    fn into_element(self) -> Self::Element {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .when(self.full_width, |el| el.w_full())
            .when_some(self.prefix, |el, prefix| el.child(prefix))
            .child(self.state)
    }
}
