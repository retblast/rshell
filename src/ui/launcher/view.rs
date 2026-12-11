//! The launcher and its search results.

use std::time::Duration;

use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, MouseButton, Role, Subscription,
    Task, Window, div, prelude::*, px,
};

use crate::domain::WindowId;
use crate::services::launcher_search::{self, FileMatch, Plugin};
use crate::theme::{ControlState, MaterialType, controls, materials};
use crate::ui::emerge;
use crate::ui::shell::{LAUNCHER_NAMESPACE, ShellApp};

/// Application, file, calculator, and provider results in one window.
pub struct LauncherView {
    shell: Entity<ShellApp>,
    pub(in crate::ui) motion: emerge::Emerge,
    pub(in crate::ui) search: Entity<gpui_kit::component::input::InputState>,
    pub(in crate::ui) query: String,
    pub(in crate::ui) selected_id: Option<String>,
    scroll: gpui_kit::UniformListScrollHandle,
    supplemental: Vec<LauncherItem>,
    plugins: Vec<Plugin>,
    searches: Vec<Task<()>>,
    file_status: FileStatus,
    activating: bool,
    windows_only: bool,

    /// The focus handles of the listed rows.
    pub(in crate::ui) rows: RowFocus,

    /// Intercepts launcher keys before the text input consumes them.
    _key_subscription: Subscription,
}

/// A focus handle for each row of a list, so that Tab stops on a row, the
/// row draws the focus ring, and the list's selection follows the keyboard.
#[derive(Default)]
pub(in crate::ui) struct RowFocus {
    pub(in crate::ui) handles: Vec<FocusHandle>,
}

impl RowFocus {
    /// Keep one handle for each of `len` rows.
    ///
    /// A surface that holds the keyboard never ends up with focus on
    /// nothing, where no key would reach it. So a row that goes away while
    /// it has the keyboard passes it on first: to the last row that is left,
    /// which is the nearest stop, or to `first_stop` when no row is left.
    pub(in crate::ui) fn resize(
        &mut self,
        len: usize,
        first_stop: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.focused(window).is_some_and(|row| row >= len) {
            let last_row = len.checked_sub(1).and_then(|row| self.handles.get(row));
            last_row.unwrap_or(first_stop).focus(window, cx);
        }
        self.handles.truncate(len);
        while self.handles.len() < len {
            self.handles
                .push(cx.focus_handle().tab_index(0).tab_stop(true));
        }
    }

    /// The row that has the keyboard.
    pub(in crate::ui) fn focused(&self, window: &Window) -> Option<usize> {
        self.handles
            .iter()
            .position(|handle| handle.is_focused(window))
    }
}

/// One launcher row prepared for rendering.
#[derive(Clone, Debug)]
pub(in crate::ui) struct LauncherItem {
    pub(in crate::ui) id: String,
    name: String,
    icon_path: Option<std::path::PathBuf>,
    detail: Option<String>,
    action: LauncherAction,
}

#[derive(Clone, Debug)]
enum LauncherAction {
    App(String),
    Window(WindowId),
    Copy(String),
    File(String),
    Plugin(Plugin, String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileStatus {
    Idle,
    Searching,
    Finished,
    Unavailable,
}

/// Keyboard actions owned by the launcher window.
#[derive(Clone, Debug, Eq, PartialEq)]
enum LauncherKey {
    Down,
    Up,
    Enter,
    Escape,

    /// Tab, or Shift+Tab when `back`.
    Tab {
        back: bool,
    },

    /// A character to type. Space is not one: it activates a row.
    Text(String),

    /// Backspace, which edits the query.
    Backspace,
}

impl LauncherKey {
    fn from_keystroke(keystroke: &gpui_kit::Keystroke) -> Option<Self> {
        match keystroke.key.to_ascii_lowercase().as_str() {
            "down" | "arrowdown" => Some(Self::Down),
            "up" | "arrowup" => Some(Self::Up),
            "enter" | "return" => Some(Self::Enter),
            "escape" | "esc" => Some(Self::Escape),
            "tab" => Some(Self::Tab {
                back: keystroke.modifiers.shift,
            }),
            "space" => None,
            "backspace" => Some(Self::Backspace),
            _ => {
                let modifiers = keystroke.modifiers;
                let plain = !(modifiers.control || modifiers.alt || modifiers.platform);
                keystroke
                    .key_char
                    .clone()
                    .filter(|text| plain && !text.chars().any(char::is_control))
                    .map(Self::Text)
            }
        }
    }
}

/// Move a launcher selection with wrapping at both ends.
pub(in crate::ui) fn next_selection_index(current: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    (current as isize + delta).rem_euclid(len as isize) as usize
}

impl LauncherView {
    pub(in crate::ui) fn new(
        shell: Entity<ShellApp>,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
        motion: emerge::Emerge,
        windows_only: bool,
    ) -> Self {
        let search = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx));
        search.update(cx, |state, cx| {
            let placeholder = if windows_only {
                "Search open windows"
            } else {
                "Search apps and files or calculate"
            };
            state.set_placeholder(placeholder, window, cx);
            state.focus(window, cx);
        });
        cx.subscribe(
            &search,
            |view, state, _event: &gpui_kit::component::input::InputEvent, cx| {
                let query = state.read(cx).value().to_string();
                view.set_query(query, cx);
            },
        )
        .detach();
        cx.observe(&shell, |_, _, cx| cx.notify()).detach();

        let key_subscription = {
            let weak_view = cx.weak_entity();
            cx.intercept_keystrokes(move |event, window, cx| {
                let Some(key) = LauncherKey::from_keystroke(&event.keystroke) else {
                    return;
                };
                let handled = weak_view
                    .update(cx, |view, cx| view.handle_key(key, window, cx))
                    .unwrap_or(false);
                if handled {
                    cx.stop_propagation();
                }
            })
        };

        Self {
            shell,
            motion,
            search,
            query: String::new(),
            selected_id: None,
            windows_only,
            scroll: gpui_kit::UniformListScrollHandle::new(),
            rows: RowFocus::default(),
            supplemental: Vec::new(),
            plugins: Plugin::configured(),
            searches: Vec::new(),
            file_status: FileStatus::Idle,
            activating: false,
            _key_subscription: key_subscription,
        }
    }

    /// Filter the list by `query`, and select its first row. The field also
    /// reports focus moving to a row and back, which leaves the query as it
    /// was and so must not move the selection.
    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        if query == self.query {
            return;
        }
        self.query = query;
        self.selected_id = None;
        self.scroll.scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
        self.start_searches(cx);
        cx.notify();
    }

    /// Type `text` into the query from a row, and give the query the
    /// keyboard, so that typing filters wherever the keyboard is.
    fn type_into_query(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.update(cx, |state, cx| {
            state.focus(window, cx);
            state.insert(text, window, cx);
            state.value().to_string()
        });
        self.set_query(query, cx);
    }

    /// Press Backspace in the query from a row, and give the query the
    /// keyboard, as typing from a row does. The query answers with a change
    /// event, which filters the list.
    fn backspace_in_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |state, cx| state.focus(window, cx));
        let query = self.search.read(cx).focus_handle(cx);
        query.dispatch_action(&gpui_kit::component::input::Backspace, window, cx);
    }

    fn start_searches(&mut self, cx: &mut Context<Self>) {
        self.searches.clear();
        self.supplemental.clear();
        self.file_status = FileStatus::Idle;

        let query = self.query.trim();
        if self.windows_only || query.starts_with("windows:") {
            return;
        }
        let files_only = query.starts_with("files:");
        let terms = query.strip_prefix("files:").unwrap_or(query).trim();
        if terms.chars().count() < 2
            || terms.len() > 512
            || launcher_search::calculate(query).is_some()
            || query.starts_with('=')
        {
            return;
        }
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
            self.file_status = FileStatus::Unavailable;
            return;
        }
        let terms = terms.to_owned();
        self.file_status = FileStatus::Searching;
        let executor = cx.background_executor().clone();
        let file_terms = terms.clone();
        self.searches.push(cx.spawn(async move |view, cx| {
            executor.timer(Duration::from_millis(180)).await;
            let timeout = executor.timer(Duration::from_secs(2));
            let result = executor
                .spawn(futures_lite::future::race(
                    async move { launcher_search::search_files(&file_terms).await },
                    async move {
                        timeout.await;
                        Err(crate::Error::custom("LocalSearch timed out"))
                    },
                ))
                .await;
            let _ = view.update(cx, |view, cx| match result {
                Ok(files) => {
                    view.file_status = FileStatus::Finished;
                    view.add_results(files.into_iter().map(LauncherItem::from_file), cx);
                }
                Err(error) => {
                    view.file_status = FileStatus::Unavailable;
                    log::debug!("LocalSearch unavailable: {error}");
                    cx.notify();
                }
            });
        }));
        if files_only {
            return;
        }

        for plugin in self.plugins.clone() {
            let terms = terms.clone();
            let executor = cx.background_executor().clone();
            self.searches.push(cx.spawn(async move |view, cx| {
                executor.timer(Duration::from_millis(180)).await;
                let timeout = executor.timer(Duration::from_secs(2));
                let result = executor
                    .spawn(futures_lite::future::race(
                        async move {
                            plugin
                                .search(&terms.split_whitespace().collect::<Vec<_>>())
                                .await
                        },
                        async move {
                            timeout.await;
                            Err(crate::Error::custom("Search provider timed out"))
                        },
                    ))
                    .await;
                let _ = view.update(cx, |view, cx| match result {
                    Ok(hits) => view.add_results(
                        hits.into_iter().map(|hit| LauncherItem {
                            id: format!(
                                "plugin:{}:{}:{}",
                                hit.plugin.label(),
                                hit.plugin.object_path(),
                                hit.id
                            ),
                            name: hit.name,
                            icon_path: None,
                            detail: Some(hit.plugin.label().to_owned()),
                            action: LauncherAction::Plugin(hit.plugin, hit.id),
                        }),
                        cx,
                    ),
                    Err(error) => log::debug!("Launcher search provider unavailable: {error}"),
                });
            }));
        }
    }

    fn add_results(
        &mut self,
        items: impl IntoIterator<Item = LauncherItem>,
        cx: &mut Context<Self>,
    ) {
        for item in items {
            if !self
                .supplemental
                .iter()
                .any(|existing| existing.id == item.id)
            {
                self.supplemental.push(item);
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn matching_items(&self, cx: &gpui_kit::App) -> Vec<LauncherItem> {
        let query = self.query.trim();
        if self.windows_only || query.starts_with("windows:") {
            return self.matching_windows(query.strip_prefix("windows:").unwrap_or(query), cx);
        }
        if let Some(value) = launcher_search::calculate(&self.query) {
            return vec![LauncherItem {
                id: "calculator".to_owned(),
                name: value.clone(),
                icon_path: None,
                detail: Some("Calculator · Copy result".to_owned()),
                action: LauncherAction::Copy(value),
            }];
        }
        if self.query.trim_start().starts_with('=') {
            return Vec::new();
        }
        let apps = if self.query.trim_start().starts_with("files:") {
            Vec::new()
        } else {
            self.shell
                .read(cx)
                .app_catalog()
                .search(&self.query)
                .into_iter()
                .map(|entry| LauncherItem {
                    id: entry.id.clone(),
                    name: entry.name.clone(),
                    icon_path: entry.icon_path.clone(),
                    detail: None,
                    action: LauncherAction::App(entry.id.clone()),
                })
                .collect()
        };
        apps.into_iter()
            .chain(self.supplemental.iter().cloned())
            .collect()
    }

    fn matching_windows(&self, query: &str, cx: &App) -> Vec<LauncherItem> {
        let shell = self.shell.read(cx);
        let state = shell.state();
        let focused = state.focused_window();
        let terms = query.to_lowercase();
        state
            .windows_by_recent_focus()
            .filter(|window| Some(window.id()) != focused)
            .chain(focused.and_then(|id| state.window(id)))
            .filter_map(|window| {
                let app = window.app_id().unwrap_or("Window");
                let title = window.title();
                let workspace = window
                    .workspace()
                    .and_then(|id| state.workspace(id))
                    .map(|workspace| format!("Workspace {}", workspace.number()));
                let detail = workspace.map_or_else(|| app.to_owned(), |ws| format!("{app} · {ws}"));
                let searchable = format!("{title} {detail}").to_lowercase();
                terms
                    .split_whitespace()
                    .all(|term| searchable.contains(term))
                    .then(|| LauncherItem {
                        id: format!("window:{}", window.id().as_str()),
                        name: if title.is_empty() { app } else { title }.to_owned(),
                        icon_path: None,
                        detail: Some(detail),
                        action: LauncherAction::Window(window.id().clone()),
                    })
            })
            .collect()
    }

    fn selected_position(&self, items: &[LauncherItem]) -> usize {
        self.selected_id
            .as_ref()
            .and_then(|id| items.iter().position(|item| &item.id == id))
            .unwrap_or(0)
    }

    /// Select the row `delta` rows on. The keyboard goes with the selection
    /// when a row has it, and stays in the query otherwise.
    fn move_selection(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.matching_items(cx);
        let selection = next_selection_index(self.selected_position(&items), items.len(), delta);
        let keyboard_on_row = self.rows.focused(window).is_some();
        self.select_row(selection, &items, keyboard_on_row, window, cx);
    }

    /// Move the keyboard to the next stop, or the one before when `back`.
    /// The stops are the query and then every row in order, drawn or not:
    /// the list draws only the rows in view, so the window's own tab order
    /// would end at the last of those.
    fn move_focus(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.matching_items(cx);
        // Stop 0 is the query, and stop n is row n - 1.
        let current = self.rows.focused(window).map_or(0, |row| row + 1);
        let delta = if back { -1 } else { 1 };
        match next_selection_index(current, items.len() + 1, delta).checked_sub(1) {
            Some(row) => self.select_row(row, &items, true, window, cx),
            None => self.search.update(cx, |state, cx| state.focus(window, cx)),
        }
    }

    /// Select `row`, scroll it into view, and give it the keyboard when
    /// `focus`.
    fn select_row(
        &mut self,
        row: usize,
        items: &[LauncherItem],
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = items.get(row) else {
            return;
        };
        self.selected_id = Some(item.id.clone());
        self.scroll
            .scroll_to_item(row, gpui_kit::ScrollStrategy::Nearest);
        let query = self.search.read(cx).focus_handle(cx);
        self.rows.resize(items.len(), &query, window, cx);
        if focus && let Some(handle) = self.rows.handles.get(row) {
            handle.focus(window, cx);
        }
    }

    fn launch_selected(&mut self, cx: &mut Context<Self>) {
        let items = self.matching_items(cx);
        if let Some(item) = items.get(self.selected_position(&items)) {
            self.activate(item.action.clone(), item.name.clone(), cx);
        }
    }

    fn activate(&mut self, action: LauncherAction, name: String, cx: &mut Context<Self>) {
        match action {
            LauncherAction::App(id) => {
                self.shell
                    .update(cx, |shell, _| shell.launch_desktop_entry(id, true));
            }
            LauncherAction::Window(id) => {
                let shell = self.shell.clone();
                cx.defer(move |cx| {
                    shell.update(cx, |shell, cx| {
                        shell.close_launcher(cx);
                        shell.request_window_after_layer(id, LAUNCHER_NAMESPACE);
                        cx.notify();
                    });
                });
            }
            LauncherAction::Copy(value) => {
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(value));
                self.shell.update(cx, |shell, cx| {
                    shell.osd.show("Result copied");
                    cx.notify();
                });
                self.request_close(cx);
            }
            action if !self.activating => {
                self.activating = true;
                let query = self.query.clone();
                let executor = cx.background_executor().clone();
                cx.spawn(async move |view, cx| {
                    let timeout = executor.timer(Duration::from_secs(4));
                    let result = executor
                        .spawn(futures_lite::future::race(
                            async move {
                                match action {
                                    LauncherAction::File(uri) => {
                                        launcher_search::open_file(&uri).await
                                    }
                                    LauncherAction::Plugin(plugin, id) => {
                                        plugin
                                            .activate(
                                                &id,
                                                &query.split_whitespace().collect::<Vec<_>>(),
                                            )
                                            .await
                                    }
                                    _ => Ok(()),
                                }
                            },
                            async move {
                                timeout.await;
                                Err(crate::Error::custom("Search result activation timed out"))
                            },
                        ))
                        .await;
                    let _ = view.update(cx, |view, cx| {
                        view.activating = false;
                        match result {
                            Ok(()) => view.request_close(cx),
                            Err(error) => view.shell.update(cx, |shell, cx| {
                                shell.osd.fail(
                                    crate::ui::osd::Mishap::OpenSearchResult { name },
                                    error,
                                    &mut shell.failure_history,
                                );
                                cx.notify();
                            }),
                        }
                    });
                })
                .detach();
            }
            _ => {}
        }
    }

    fn request_close(&self, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            shell.update(cx, |shell, cx| shell.retract_launcher(false, cx));
        });
    }

    /// Act on a launcher key, and say whether the launcher took it. It
    /// takes one only while the query or a row has the keyboard.
    fn handle_key(
        &mut self,
        key: LauncherKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let on_row = self.rows.focused(window).is_some();
        if !on_row && !self.search.read(cx).focus_handle(cx).is_focused(window) {
            return false;
        }
        match key {
            LauncherKey::Down => self.move_selection(1, window, cx),
            LauncherKey::Up => self.move_selection(-1, window, cx),
            // Enter on a row is that row's own activation, as Space is.
            LauncherKey::Enter if on_row => return false,
            LauncherKey::Enter => self.launch_selected(cx),
            LauncherKey::Escape => self.request_close(cx),
            LauncherKey::Tab { back } => self.move_focus(back, window, cx),
            // The query takes its own typing.
            LauncherKey::Text(_) if !on_row => return false,
            LauncherKey::Text(text) => self.type_into_query(text, window, cx),
            // The query takes its own Backspace too.
            LauncherKey::Backspace if !on_row => return false,
            LauncherKey::Backspace => self.backspace_in_query(window, cx),
        }
        cx.notify();
        true
    }
}

impl gpui_kit::Render for LauncherView {
    fn render(
        &mut self,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let tokens = self
            .shell
            .read(cx)
            .surface_tokens(LAUNCHER_NAMESPACE, None, window);
        self.motion.finish_popup(&self.shell, window, &tokens, cx);
        let (_, ink, secondary) = materials::frost_palette(&tokens);
        let items = self.matching_items(cx);
        let total = items.len();
        let search_focus = self.search.read(cx).focus_handle(cx);
        self.rows.resize(total, &search_focus, window, cx);
        let search_focused = search_focus.is_focused(window);
        // The row that has the keyboard is the selected one, also after it
        // took the keyboard from a row that went away.
        if let Some(item) = self.rows.focused(window).and_then(|row| items.get(row)) {
            self.selected_id = Some(item.id.clone());
        }
        let row_focus = self.rows.handles.clone();
        // The list clips its rows, so it keeps a focus ring's room around
        // them.
        let room = controls::focus_room(controls::FocusShape::Rectangle, &tokens);

        let row_tokens = tokens.clone();
        let selection = self.selected_position(&items);
        let shell = self.shell.clone();
        let launcher = cx.weak_entity();
        let pins = self.shell.read(cx).shell_config.shell.dock_pins.clone();
        let list = gpui_kit::uniform_list("launcher-list", total, move |range, _, _| {
            range
                .map(|index| {
                    let item = &items[index];
                    let tokens = &row_tokens;
                    let selected = index == selection;
                    let state = if selected {
                        ControlState::Selected
                    } else {
                        ControlState::Resting
                    };
                    let (background, border, selected_ink) =
                        materials::resolve_style(state, MaterialType::Utility, tokens);
                    let resting = gpui_kit::rgba(0);
                    let (hover_background, _, _) = materials::resolve_style(
                        ControlState::Hovered,
                        MaterialType::Utility,
                        tokens,
                    );
                    let (pressed_background, _, _) = materials::resolve_style(
                        ControlState::Pressed,
                        MaterialType::Utility,
                        tokens,
                    );
                    let activate = launcher.clone();
                    let action = item.action.clone();
                    let name = item.name.clone();
                    let pin_id = match &action {
                        LauncherAction::App(id) => Some(id.clone()),
                        _ => None,
                    };
                    let pin_shell = shell.clone();
                    let pinned = pin_id.as_ref().is_some_and(|id| pins.contains(id));
                    let on_launch =
                        move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                            let _ = activate.update(cx, |view, cx| {
                                view.activate(action.clone(), name.clone(), cx)
                            });
                        };

                    // The row's stand-in for an icon: the first letter of
                    // its name on a paper tile.
                    let initial = item
                        .name
                        .chars()
                        .next()
                        .map(|character| character.to_ascii_uppercase())
                        .unwrap_or('?');
                    let tile_fill = materials::resolve_style(
                        ControlState::Resting,
                        MaterialType::Paper,
                        tokens,
                    )
                    .0;
                    let letter_tile = move || {
                        div()
                            .size(px(28.0))
                            .rounded(px(6.0))
                            .bg(tile_fill)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(secondary)
                            .text_size(px(12.0))
                            .child(initial.to_string())
                            .debug_selector(|| "launcher-letter-tile".to_owned())
                            .into_any_element()
                    };
                    // An entry without an icon gets the tile, and so does one
                    // whose icon file cannot be read or decoded.
                    let icon = match item.icon_path.clone() {
                        Some(path) => gpui_kit::img(gpui_kit::ImageSource::from(path))
                            .size(px(28.0))
                            .object_fit(gpui_kit::ObjectFit::Contain)
                            .with_fallback(letter_tile)
                            .into_any_element(),
                        None => letter_tile(),
                    };

                    let radius = tokens.radii.concentric(tokens.inset_radius(), room);
                    let search_focus = search_focus.clone();
                    let row = div()
                        .id(format!("launch-{}", item.id))
                        .debug_selector(move || format!("launcher-row-{index}"))
                        .track_focus(&row_focus[index])
                        .role(Role::ListBoxOption)
                        .aria_label(item.detail.as_ref().map_or_else(
                            || item.name.clone(),
                            |detail| format!("{}, {detail}", item.name),
                        ))
                        .aria_selected(selected)
                        .w_full()
                        .px_2()
                        .min_h(px(36.))
                        .flex_shrink_0()
                        .rounded(px(radius))
                        .flex()
                        .items_center()
                        .gap_2()
                        .border_1()
                        .border_color(if selected || tokens.preferences().high_contrast {
                            border.unwrap_or(resting)
                        } else {
                            gpui_kit::rgba(0)
                        })
                        .text_color(if selected { selected_ink } else { ink })
                        .text_size(px(14.0))
                        .when(selected, |row| row.font_weight(gpui_kit::FontWeight::BOLD))
                        .on_click(on_launch)
                        .when_some(pin_id, |row, pin_id| {
                            row.on_mouse_down(MouseButton::Right, move |_, window, cx| {
                                // Pinning leaves the keyboard in the query.
                                window.prevent_default();
                                search_focus.focus(window, cx);
                                pin_shell
                                    .update(cx, |shell, cx| shell.toggle_dock_pin(&pin_id, cx));
                            })
                        });
                    let faces = if selected {
                        [background; 3]
                    } else {
                        [resting, hover_background, pressed_background]
                    };
                    let row = controls::control_face(row, radius, tokens, faces)
                        .child(controls::press_content(icon, tokens))
                        .child(controls::press_content(
                            div()
                                .min_w(px(0.))
                                .flex_1()
                                .truncate()
                                .child(item.name.clone()),
                            tokens,
                        ))
                        .when_some(item.detail.clone(), |row, detail| {
                            row.child(controls::press_content(
                                div()
                                    .max_w(px(190.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(secondary)
                                    .child(detail),
                                tokens,
                            ))
                        })
                        .when(pinned, |row| {
                            row.child(controls::press_content(
                                div()
                                    .text_size(px(11.))
                                    .text_color(secondary)
                                    .child("Pinned"),
                                tokens,
                            ))
                        });
                    controls::focus_ring(row, radius, tokens)
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .p(px(room));

        let empty_hint = if self.windows_only || self.query.trim_start().starts_with("windows:") {
            "No matching windows"
        } else if self.query.trim_start().starts_with('=') {
            "Enter an arithmetic expression"
        } else if self.query.trim_start().starts_with("files:") {
            match self.file_status {
                FileStatus::Unavailable => "File search is unavailable",
                FileStatus::Idle => "Type at least two characters",
                FileStatus::Searching => "",
                FileStatus::Finished => "No matching files",
            }
        } else {
            "No matching results"
        };
        let field_id = gpui_kit::ElementId::View(self.search.entity_id());
        let content = div()
            .size_full()
            .font(materials::ui_font(cx))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                controls::field(field_id, search_focused, &tokens)
                    .min_h(px(34.))
                    .shadow_sm()
                    .child(
                        gpui_kit::component::input::Input::new(&self.search)
                            .appearance(false)
                            .prefix(
                                gpui_kit::svg()
                                    .path("icons/search.svg")
                                    .size(px(14.))
                                    .text_color(secondary),
                            )
                            .w_full(),
                    ),
            )
            .when(total == 0, |panel| {
                panel.child(
                    div()
                        .flex_1()
                        .text_color(secondary)
                        .text_size(px(12.))
                        .child(empty_hint),
                )
            })
            .when(total != 0, |panel| {
                let (fill, rim, _) =
                    materials::resolve_style(ControlState::Resting, MaterialType::Utility, &tokens);
                panel.child(
                    div()
                        .id("launcher-results")
                        .role(Role::ListBox)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h(px(0.))
                        .rounded(px(tokens.inset_radius()))
                        .border_1()
                        .border_color(rim.unwrap_or_else(|| materials::bar_edge(&tokens)))
                        .bg(fill)
                        .child(list),
                )
            })
            .child(div().text_color(secondary).text_size(px(11.0)).child(
                if self.file_status == FileStatus::Unavailable {
                    "File search unavailable"
                } else {
                    "Enter select · Escape close"
                },
            ));
        let backdrop = self
            .shell
            .read(cx)
            .refraction_backdrop(LAUNCHER_NAMESPACE, &tokens);
        self.motion.panel(window, &tokens, content, backdrop, cx)
    }
}

impl LauncherItem {
    fn from_file(file: FileMatch) -> Self {
        Self {
            id: file.uri.clone(),
            name: file.name,
            icon_path: None,
            detail: Some(file.location),
            action: LauncherAction::File(file.uri),
        }
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;

    #[test]
    fn test_ui_launcher_next_selection_index_wraps_at_both_ends() -> Result<()> {
        // -- Exec & Check
        assert_eq!(next_selection_index(0, 3, 1), 1);
        assert_eq!(next_selection_index(2, 3, 1), 0);
        assert_eq!(next_selection_index(0, 3, -1), 2);
        assert_eq!(next_selection_index(0, 0, 1), 0);

        Ok(())
    }

    #[test]
    fn test_ui_launcher_launcher_key_from_keystroke_reads_keys_and_the_tab_direction() -> Result<()>
    {
        // -- Setup & Fixtures
        let key = |text: &'static str| -> Result<Option<LauncherKey>> {
            let keystroke = gpui_kit::Keystroke::parse(text)?;
            Ok(LauncherKey::from_keystroke(&keystroke))
        };

        // -- Exec & Check
        assert_eq!(key("down")?, Some(LauncherKey::Down));
        assert_eq!(key("up")?, Some(LauncherKey::Up));
        assert_eq!(key("enter")?, Some(LauncherKey::Enter));
        assert_eq!(key("escape")?, Some(LauncherKey::Escape));
        assert_eq!(key("tab")?, Some(LauncherKey::Tab { back: false }));
        assert_eq!(key("shift-tab")?, Some(LauncherKey::Tab { back: true }));
        // A key types only when it carries a character, and Space never
        // does: it activates a row.
        assert_eq!(key("a")?, None);
        let typed = |key: &str, text: &str| gpui_kit::Keystroke {
            key: key.to_owned(),
            key_char: Some(text.to_owned()),
            ..Default::default()
        };
        assert_eq!(
            LauncherKey::from_keystroke(&typed("a", "a")),
            Some(LauncherKey::Text("a".to_owned()))
        );
        assert_eq!(LauncherKey::from_keystroke(&typed("space", " ")), None);
        assert_eq!(key("backspace")?, Some(LauncherKey::Backspace));

        Ok(())
    }
}

// endregion: --- Tests
