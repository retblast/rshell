//! Scenarios of the bar.

type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

use gpui::{AnyWindowHandle, TestAppContext, WindowOptions, prelude::*};

use super::support::{
    BlankPane, connect_with_windows, create_shell, remove_scenario_files, run_scenario,
    scenario_path,
};

#[gpui::test]
fn test_ui_bar_gaming_notice_only_follows_a_confirmed_open_after_startup(cx: &mut TestAppContext) {
    run_scenario(cx, |cx| {
        use crate::services::hyprland::{Monitor, Snapshot, Workspace, parse_event};
        use crate::services::session::SessionUpdate;
        use crate::ui::osd::Notice;

        // -- Setup & Fixtures
        let config_path = scenario_path("gaming-chip");
        let shell = create_shell(cx, &config_path)?;
        let mut crt = Monitor {
            id: 0,
            name: "HDMI-A-1".into(),
            focused: true,
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            scale: 1.,
            active_workspace: Some(3),
            gaming_open: true,
            underlying_workspace: None,
        };
        let update = |cx: &mut TestAppContext, update| {
            cx.update(|cx| shell.update(cx, |shell, cx| shell.handle_update(update, cx)));
        };
        let monitors = |monitor: &Monitor| SessionUpdate::MonitorSnapshot {
            session: 1,
            monitors: Ok(vec![monitor.clone()]),
        };
        let notice =
            |cx: &mut TestAppContext| shell.read_with(cx, |shell, _| shell.osd.notice().cloned());
        let event = |line| -> Result<_> {
            Ok(SessionUpdate::Event {
                session: 1,
                event: parse_event(line).ok_or("Should parse special workspace event")?,
            })
        };

        // -- Exec & Check
        update(cx, SessionUpdate::Connected { session: 1 });
        update(
            cx,
            SessionUpdate::Snapshot {
                session: 1,
                snapshot: Snapshot {
                    monitors: vec![crt.clone()],
                    workspaces: vec![Workspace {
                        number: None,
                        id: 3,
                        name: "3".into(),
                    }],
                    active_workspace: Some(3),
                    ..Snapshot::default()
                },
            },
        );
        assert_eq!(notice(cx), None);

        update(cx, event("activespecialv2>>,,HDMI-A-1")?);
        crt.gaming_open = false;
        update(cx, monitors(&crt));
        assert_eq!(notice(cx), None);

        update(
            cx,
            event("activespecialv2>>special:gaming,gaming,HDMI-A-1")?,
        );
        assert_eq!(notice(cx), None);
        crt.gaming_open = true;
        update(cx, monitors(&crt));
        assert_eq!(
            notice(cx),
            Some(Notice::message("Entered Gaming workspace"))
        );

        cx.update(|cx| shell.update(cx, |shell, _| shell.osd.show("Other feedback")));
        update(
            cx,
            event("activespecialv2>>special:gaming,gaming,HDMI-A-1")?,
        );
        update(cx, monitors(&crt));
        crt.active_workspace = Some(4);
        update(cx, monitors(&crt));
        assert_eq!(notice(cx), Some(Notice::message("Other feedback")));

        remove_scenario_files(&config_path);
        Ok(())
    });
}

#[gpui::test]
fn test_ui_bar_gaming_close_returns_the_focus_to_the_output_that_held_it(cx: &mut TestAppContext) {
    run_scenario(cx, |cx| {
        use crate::services::hyprland::{Monitor, Snapshot, Workspace};
        use crate::services::session::SessionUpdate;

        // -- Setup & Fixtures
        let config_path = scenario_path("gaming-focus");
        let shell = create_shell(cx, &config_path)?;
        let queue = connect_with_windows(cx, &shell, &[]);
        let mut crt = Monitor {
            id: 0,
            name: "HDMI-A-1".into(),
            focused: true,
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            scale: 1.,
            active_workspace: Some(3),
            gaming_open: true,
            underlying_workspace: None,
        };
        let update = |cx: &mut TestAppContext, update| {
            cx.update(|cx| shell.update(cx, |shell, cx| shell.handle_update(update, cx)));
        };
        let monitors = |monitor: &Monitor| SessionUpdate::MonitorSnapshot {
            session: 1,
            monitors: Ok(vec![monitor.clone()]),
        };

        // -- Exec & Check
        update(
            cx,
            SessionUpdate::Snapshot {
                session: 1,
                snapshot: Snapshot {
                    monitors: vec![crt.clone()],
                    workspaces: vec![Workspace {
                        number: None,
                        id: 3,
                        name: "3".into(),
                    }],
                    active_workspace: Some(3),
                    ..Snapshot::default()
                },
            },
        );
        assert!(
            queue.take_monitor_focuses().is_empty(),
            "an open Gaming workspace leaves the focus alone"
        );

        crt.gaming_open = false;
        update(cx, monitors(&crt));
        assert_eq!(queue.take_monitor_focuses(), vec!["HDMI-A-1"]);

        update(cx, monitors(&crt));
        assert!(
            queue.take_monitor_focuses().is_empty(),
            "a closed Gaming workspace returns the focus once"
        );

        remove_scenario_files(&config_path);
        Ok(())
    })
}

#[gpui::test]
fn test_ui_bar_render_bar_hides_under_workspace_drag_pane_until_it_closes(cx: &mut TestAppContext) {
    run_scenario(cx, |cx| {
        // -- Setup & Fixtures
        let config_path = scenario_path("drag-bar");
        let shell = create_shell(cx, &config_path)?;
        let (bar, pane) = cx.update(|cx| -> Result<_> {
            let root = shell.clone();
            let bar = cx.open_window_sync(WindowOptions::default(), move |_, _| root)?;
            let pane =
                cx.open_window_sync(WindowOptions::default(), |_, cx| cx.new(|_| BlankPane))?;
            Ok((AnyWindowHandle::from(bar), AnyWindowHandle::from(pane)))
        })?;
        cx.update(|cx| {
            shell.update(cx, |shell, cx| {
                shell.bar_window = Some(bar);
                cx.notify();
            })
        });
        cx.run_until_parked();
        let hidden_bar = |cx: &mut TestAppContext| cx.update(|cx| shell.read(cx).drag_hidden_bar);
        assert_eq!(hidden_bar(cx), None);

        // -- Exec & Check
        // The pane opens over the bar, as `defer_window_open` reports it.
        cx.update(|cx| {
            shell.update(cx, |shell, cx| {
                shell.workspace_drag.set_window(pane);
                cx.notify();
            })
        });
        cx.run_until_parked();
        assert_eq!(hidden_bar(cx), Some(bar), "the pane covers the bar");

        cx.update(|cx| shell.update(cx, |shell, cx| shell.close_workspace_drag(cx)));
        cx.run_until_parked();
        assert_eq!(hidden_bar(cx), None, "the bar returns when the pane closes");
        remove_scenario_files(&config_path);

        Ok(())
    });
}
