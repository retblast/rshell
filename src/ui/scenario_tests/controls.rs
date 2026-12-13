//! Scenarios of the shared Meniscus controls.

type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

use gpui_kit::{
    Context, Div, InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Pixels,
    Point, Render, Stateful, StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext,
    Window, div, point, px, size,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use super::support::run_scenario;
use crate::theme::{ControlState, Meniscus, Preferences, Tokens, controls};

/// A control with a label and an icon, and an icon-only control beside it.
struct Probe {
    tokens: Tokens,
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_4()
            .child(
                controls::ghost("press-probe", &self.tokens, ControlState::Resting)
                    .w(px(150.))
                    .h(px(30.))
                    .justify_center()
                    .child(controls::press_content(
                        item("press-probe-label", 20.),
                        &self.tokens,
                    ))
                    .child(controls::press_content(
                        item("press-probe-icon", 10.),
                        &self.tokens,
                    )),
            )
            .child(
                controls::ghost("press-probe-icon-only", &self.tokens, ControlState::Resting)
                    .size(px(30.))
                    .justify_center()
                    .child(controls::press_content(
                        item("press-probe-icon-only-item", 10.),
                        &self.tokens,
                    )),
            )
    }
}

/// One item of a probe control, with a name a scenario can look up.
fn item(name: &'static str, width: f32) -> Stateful<Div> {
    let selector = name.to_owned();
    div()
        .id(name)
        .debug_selector(move || selector.clone())
        .w(px(width))
        .h(px(10.))
}

struct ProjectiveProbe {
    tokens: Tokens,
    activated: Rc<Cell<bool>>,
}

impl Render for ProjectiveProbe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let activated = self.activated.clone();
        div().child(controls::projective_press(
            controls::projective_ghost(
                "projective-press-probe",
                &self.tokens,
                ControlState::Resting,
            )
            .w(px(160.))
            .h(px(40.))
            .on_click(move |_, _, _| {
                activated.set(true);
            })
            .child(controls::press_content(
                item("projective-press-label", 40.),
                &self.tokens,
            )),
            &self.tokens,
        ))
    }
}

/// The position of an item of a probe control.
fn place(window: &mut VisualTestContext, name: &'static str) -> Result<Point<Pixels>> {
    let bounds = window
        .debug_bounds(name)
        .ok_or("Should place the item on the control")?;
    Ok(bounds.origin)
}

/// The middle of a probe control, where a press lands.
fn middle(window: &mut VisualTestContext, name: &'static str) -> Result<Point<Pixels>> {
    let bounds = window
        .debug_bounds(name)
        .ok_or("Should place the control on the window")?;
    Ok(bounds.center())
}

/// Draw the probe controls in a window of their own.
fn probe(cx: &mut TestAppContext) -> Result<(VisualTestContext, gpui_kit::Entity<Probe>)> {
    // The press settles at once, so a scenario does not wait on a clock.
    let mut meniscus = Meniscus::default();
    meniscus.motion.durations.micro = Duration::ZERO;
    let handle = cx.open_window(size(px(400.), px(200.)), |_, _| Probe {
        tokens: Tokens::new(meniscus, Preferences::default()),
    });
    let view = handle.root(cx).map_err(|_| "Should have a root view")?;
    let window = VisualTestContext::from_window(handle.into(), cx);
    window.run_until_parked();
    Ok((window, view))
}

/// Draw the controls again, so the scene shows the settled press.
fn settle<V: 'static>(
    cx: &mut TestAppContext,
    view: &gpui_kit::Entity<V>,
    window: &mut VisualTestContext,
) {
    cx.update(|cx| view.update(cx, |_, cx| cx.notify()));
    cx.run_until_parked();
    window.run_until_parked();
}

/// Press the mouse at a point and let the press settle.
fn press(
    cx: &mut TestAppContext,
    view: &gpui_kit::Entity<Probe>,
    window: &mut VisualTestContext,
    at: Point<Pixels>,
) {
    window.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    settle(cx, view, window);
}

#[gpui_kit::test]
fn test_ui_controls_every_item_moves_with_a_pressed_face(cx: &mut TestAppContext) {
    run_scenario(cx, |cx| {
        // -- Setup & Fixtures
        let (mut window, view) = probe(cx)?;
        let resting_label = place(&mut window, "press-probe-label")?;
        let resting_icon = place(&mut window, "press-probe-icon")?;

        // -- Exec & Check
        // A press in the middle of the control moves both of its items.
        let at = middle(&mut window, "press-probe")?;
        press(cx, &view, &mut window, at);
        let pressed_label = place(&mut window, "press-probe-label")?;
        let pressed_icon = place(&mut window, "press-probe-icon")?;
        assert_ne!(pressed_label, resting_label);
        assert_ne!(pressed_icon, resting_icon);
        // The items move together, so the parts of a control stay together.
        assert_eq!(pressed_label - resting_label, pressed_icon - resting_icon);

        // A drag carries the items with the face.
        window.simulate_mouse_move(
            point(px(10.), px(5.)),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        settle(cx, &view, &mut window);
        let dragged_label = place(&mut window, "press-probe-label")?;
        let dragged_icon = place(&mut window, "press-probe-icon")?;
        assert_ne!(dragged_label, pressed_label);
        assert_eq!(dragged_label - pressed_label, dragged_icon - pressed_icon);

        // The release puts the items back where they were.
        window.simulate_mouse_up(
            point(px(10.), px(5.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        settle(cx, &view, &mut window);
        assert_eq!(place(&mut window, "press-probe-label")?, resting_label);
        assert_eq!(place(&mut window, "press-probe-icon")?, resting_icon);

        Ok(())
    })
}

#[gpui_kit::test]
fn test_ui_controls_an_icon_only_button_moves_its_icon(cx: &mut TestAppContext) {
    run_scenario(cx, |cx| {
        // -- Setup & Fixtures
        let (mut window, view) = probe(cx)?;
        let resting = place(&mut window, "press-probe-icon-only-item")?;

        // -- Exec & Check
        // An icon-only button moves its icon, like a button with a label.
        let at = middle(&mut window, "press-probe-icon-only")?;
        press(cx, &view, &mut window, at);
        let pressed = place(&mut window, "press-probe-icon-only-item")?;
        assert_ne!(pressed, resting);

        // The release puts the icon back where it was.
        window.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        settle(cx, &view, &mut window);
        assert_eq!(place(&mut window, "press-probe-icon-only-item")?, resting);

        Ok(())
    })
}

#[gpui_kit::test]
fn test_ui_controls_projective_press_preserves_bounds_and_clicks(cx: &mut TestAppContext) {
    run_scenario(cx, |cx| {
        // -- Setup & Fixtures
        let activated = Rc::new(Cell::new(false));
        let callback = activated.clone();
        let mut tokens = Tokens::new(Meniscus::default(), Preferences::default());
        tokens.motion.durations.micro = Duration::ZERO;
        let handle = cx.open_window(size(px(240.), px(120.)), |_, _| ProjectiveProbe {
            tokens,
            activated: callback,
        });
        let view = handle.root(cx).map_err(|_| "Should have a root view")?;
        let mut window = VisualTestContext::from_window(handle.into(), cx);
        window.run_until_parked();
        let resting_button = window
            .debug_bounds("projective-press-probe")
            .ok_or("Should place the projective button")?;
        let resting_label = place_projective(&mut window)?;

        // -- Exec & Check
        window.simulate_mouse_down(
            resting_button.center(),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.update(|cx| view.update(cx, |_, cx| cx.notify()));
        cx.run_until_parked();
        window.run_until_parked();
        let pressed_button = window
            .debug_bounds("projective-press-probe")
            .ok_or("Should retain the projective button")?;
        assert_eq!(pressed_button, resting_button);
        assert_eq!(place_projective(&mut window)?, resting_label);

        window.simulate_mouse_up(
            resting_button.center(),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.run_until_parked();
        window.run_until_parked();
        assert!(activated.get());

        Ok(())
    })
}

fn place_projective(window: &mut VisualTestContext) -> Result<Point<Pixels>> {
    let bounds = window
        .debug_bounds("projective-press-label")
        .ok_or("Should place the projective button label")?;
    Ok(bounds.origin)
}

struct PanelProbe {
    tokens: Tokens,
    tilted: Rc<Cell<bool>>,
}

impl Render for PanelProbe {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let card = gpui_kit::Bounds::new(Point::default(), window.viewport_size());
        let tokens = &self.tokens;
        let content = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                controls::level_well("probe-well", tokens)
                    .debug_selector(|| "probe-well".to_owned())
                    .h(px(50.)),
            )
            .child(controls::maybe_projective_press(
                controls::projective_ghost("probe-disabled", tokens, ControlState::Disabled)
                    .child("Unavailable"),
                tokens,
                false,
            ))
            .child(controls::projective_press(
                controls::projective_ghost("probe-button", tokens, ControlState::Resting)
                    .child("Action"),
                tokens,
            ));
        let (body, progress) = controls::press_panel(
            div().id("probe-panel").size_full(),
            content,
            card,
            tokens.radii.container,
            tokens,
        );
        let tilted = self.tilted.clone();
        controls::project_panel(body, progress, card, tokens, move |pose| {
            tilted.set(pose.is_some())
        })
    }
}

#[gpui_kit::test]
fn test_ui_controls_press_panel_only_responds_to_empty_space(cx: &mut TestAppContext) {
    run_scenario(cx, |cx| {
        // -- Setup & Fixtures
        let mut meniscus = Meniscus::default();
        meniscus.motion.durations.micro = Duration::ZERO;
        let tilted = Rc::new(Cell::new(false));
        let handle = cx.open_window(size(px(400.), px(240.)), |_, _| PanelProbe {
            tokens: Tokens::new(meniscus, Preferences::default()),
            tilted: tilted.clone(),
        });
        let view = handle.root(cx).map_err(|_| "Should have a panel probe")?;
        let mut window = VisualTestContext::from_window(handle.into(), cx);
        window.run_until_parked();

        // -- Exec & Check
        for id in ["probe-well", "probe-disabled", "probe-button"] {
            let at = middle(&mut window, id)?;
            window.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
            settle(cx, &view, &mut window);
            assert!(!tilted.get(), "Pressing {id} should leave the panel still");
            window.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
            settle(cx, &view, &mut window);
        }
        let empty = point(px(200.), px(210.));
        window.simulate_mouse_down(empty, MouseButton::Left, Modifiers::default());
        settle(cx, &view, &mut window);
        assert!(tilted.get(), "Empty panel space should respond to a press");
        window.simulate_mouse_up(empty, MouseButton::Left, Modifiers::default());
        settle(cx, &view, &mut window);
        assert!(!tilted.get());
        Ok(())
    })
}
