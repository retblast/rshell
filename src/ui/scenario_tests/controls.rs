//! Scenarios of the shared Meniscus controls.

type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

use gpui::{
    Context, InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Pixels, Point,
    Render, Styled, TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use super::support::run_scenario;
use crate::theme::{ControlState, Meniscus, Preferences, Tokens, controls, level, row::Row};

struct ProjectiveProbe {
    tokens: Tokens,
    activated: Rc<Cell<bool>>,
}

impl Render for ProjectiveProbe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let activated = self.activated.clone();
        div().child(
            Row::new("projective-press-probe", "Action")
                .leading(item("projective-press-label", 40.))
                .state(ControlState::Resting)
                .on_click(move |_, _, _| {
                    activated.set(true);
                })
                .build(&self.tokens),
        )
    }
}

/// One item of a probe control, with a name a scenario can look up.
fn item(name: &'static str, width: f32) -> gpui::Stateful<gpui::Div> {
    let selector = name.to_owned();
    div()
        .id(name)
        .debug_selector(move || selector.clone())
        .w(px(width))
        .h(px(10.))
}

/// The middle of a probe control, where a press lands.
fn middle(window: &mut VisualTestContext, name: &'static str) -> Result<Point<Pixels>> {
    let bounds = window
        .debug_bounds(name)
        .ok_or("Should place the control on the window")?;
    Ok(bounds.center())
}

/// Draw the controls again, so the scene shows the settled press.
fn settle<V: 'static>(
    cx: &mut TestAppContext,
    view: &gpui::Entity<V>,
    window: &mut VisualTestContext,
) {
    cx.update(|cx| view.update(cx, |_, cx| cx.notify()));
    cx.run_until_parked();
    window.run_until_parked();
}

#[gpui::test]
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
        let card = gpui::Bounds::new(Point::default(), window.viewport_size());
        let tokens = &self.tokens;
        let content = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                level::Well::new("probe-well")
                    .build(tokens)
                    .debug_selector(|| "probe-well".to_owned())
                    .h(px(50.)),
            )
            .child(
                Row::new("probe-disabled", "Unavailable")
                    .state(ControlState::Disabled)
                    .build(tokens),
            )
            .child(
                Row::new("probe-button", "Action")
                    .state(ControlState::Resting)
                    .on_click(|_, _, _| {})
                    .build(tokens),
            );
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

#[gpui::test]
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
        let deadline = std::time::Instant::now() + Duration::from_millis(500);
        loop {
            settle(cx, &view, &mut window);
            if !tilted.get() || std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::park_timeout(Duration::from_millis(20));
        }
        assert!(!tilted.get());
        Ok(())
    })
}
