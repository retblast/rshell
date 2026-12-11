# Desktop acceptance

Record the exact rshell revision, Hyprland version, output names, scales,
and enabled integrations before testing. Record each result as passed,
failed, or skipped. A skip needs the missing prerequisite. Keep evidence
with the result.

## Keyboard and assistive technology

Bind these commands in Hyprland if you want to use them as shortcuts.
Run them from a terminal to test the same entry points.

| Command | Surface |
|---|---|
| `rshell menu` | System menu |
| `rshell notifications` | Notification history in the system menu |
| `rshell clipboard` | Clipboard history, when enabled in Settings |
| `rshell windows` | Window switcher |
| `rshell overview` | Workspace overview |

The Accessibility button in the system menu opens Settings → Appearance.
This page has High contrast, Reduced motion, and Reduced transparency.
Use Apply to save changes.

| Check | Evidence needed |
|---|---|
| Keyboard and focus return | Open each surface from a focused app. Tab and Shift+Tab through the controls. Activate one with Enter or Space. Press Escape and verify that typing reaches the original app. |
| Screen reader | With Orca connected to the test session, check the surface title, selected row, switch state, and slider name and value. Adjust the slider through its accessible action. Trigger one notification and one OSD result. Record what is spoken and whether it is spoken once. |
| Contrast and motion | Check the labels and focus rings on dark and bright wallpapers. Use High contrast and Reduced motion. Move through all controls with the keyboard. |
| Display scale and text | Check at 1× and at the display's configured higher scale. Use long window and Wi-Fi names. Verify that each control can be reached and that scrolling reveals the whole focus ring. |

The Linux GPUI backend provides the AccessKit bridge to AT-SPI. rshell
supplies control names, state, and live status nodes. Confirm announcements
with a connected screen reader in the intended session before recording a
pass.

## Feature checks

| Item | Expected evidence |
|---|---|
| #5 Launcher | Open an app and an indexed file, copy a calculator result, and switch to the previous window and a second window of the same app. Verify file search with the index stopped and then restored in the fixture session. |
| #1 Notifications | Record the D-Bus action key returned for a fixture notification. Replace the notification and confirm that the prior card cannot submit its old action. Turn on Do Not Disturb and check that normal arrivals stay in history while critical arrivals can show. |
| #2 Sound and Wi-Fi | Switch between two outputs and two inputs. Verify microphone mute and level through an independent read. Join a saved network, test credential prompting with a trusted agent, and record how a failed connection appears. |
| #3 System power | Use a private logind fixture for automated checks. Verify unavailable and inhibited actions, both confirmation paths, and policy errors. Actual suspend, restart, and shutdown belong to a designated acceptance machine. |
| #4 Calendar and capture | Navigate across February 29 and a year boundary. Confirm the locale's first weekday. Capture a display, the selected window, and a region on mixed-scale outputs. Cancel one region selection. Confirm the clipboard image and saved file, then start and stop a recording and play the file. |
| #6 Session integration | Check the keyboard and screen-reader journeys above. Browse through the file chooser, test recovery after output hotplug, and record greeter and logout results in a designated owner session. |

Use the [nested Hyprland harness](../.claude/skills/verify-rshell/SKILL.md)
for tests that can run against fixtures. Use a separate owner-session
record for hardware, accessibility services, and session lifecycle.
The owner-session milestone remains pending until that record passes.
