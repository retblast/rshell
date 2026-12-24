# Frost depth

A frost panel lifts off the wallpaper: it has a soft shadow that falls below it, a light rim inside its edge and a dark rim outside it. The system menu keeps its top edge continuous. Its trigger stays highlighted. Other anchored panels point to their control with a small nub. The shadow needs room, so each panel layer surface is larger than the card it shows. A click in that room is a click outside the card. The notification toast uses Meniscus `toast::ToastRenderer` on a surface of its own card size.

## Sub-features

- `depth-shadow` draws the two-stage shadow around the system menu and the launcher. Over a pale wallpaper the card stands out from the desktop.
- `depth-rims` draws a light line inside the card's edge and a dark line outside it.
- `depth-nub` checks the 22x9 nub on the bar launcher and the continuous edge on the system menu. A panel opened from the CLI has none.
- `depth-margin` makes each surface larger than its card by the room for the shadow, and keeps the card where it was.
- `depth-margin-click` closes a panel when the user clicks in the room for its shadow.
- `depth-dock-panel` keeps the whole shadow under a launcher opened from the dock: its surface reaches over the dock's, and a click there closes it.
- `depth-contrast` keeps the text on each card at 4.5:1 or better.
- `depth-fallbacks` keeps the shadow and rims on the solid fill of reduced transparency, and swaps the rims for the 1 px dark edge under high contrast. No recipe yet.

## How to get to it (user POV)

- Click the status cluster at the right end of the bar. The system menu emerges from it.
- Run `rshell launcher` or `rshell settings`. The panel opens without a nub, because no control opened it.
- Let any application post a notification. The toast appears under the bar's right end.
- Click just outside a panel's edge, in its shadow, to close it.

## Driving it with verify-rshell

Preconditions:

- A fresh run from the baseline, and `V doctor` prints no `FAIL`.
- `V run -- hyprctl -j layers` lists only `rshell.wallpaper` and `rshell-bar`.
- The dark and the pale 1280x720 image of [Wallpaper backdrop](./wallpaper-backdrop.md), saved under `$RSV_EVIDENCE`. The contrast figures below are for those two images.

- **Show the dark image.** Apply it as `wallpaper-backdrop.md` does under "Change the wallpaper", and close Settings.
- **System menu from the bar.** Run `V pointer click 1228 18`, `V wait-layer rshell-system-menu`, `V pointer move 640 600`, and `V shot menu-dark --settle rshell-system-menu`. Check that the top edge has no nub and the status cluster remains highlighted. The card is 384 px wide on this output. Its height follows the number of wells and tray rows.
- **Home layout.** With one display and an empty tray, verify that all actions fit without scrolling. Check the two-line calendar target, the bell and Settings. Compare the width of all four device buttons. Make sure the tools and awake switch sit above the footer. Open Settings and check that the same card stays in place.
- **Room for the shadow.** Compare the geometry of `rshell-system-menu` and `rshell-popup-blur` in `menu-dark.layers.json`. They must agree. Check the 44 px lower margin and the gutter between the trigger and the card.
- **Menu text reads.** Use `V contrast` on the clock and date separately with `--min 4.5`. Measure the text bounds in the captured frame.
- **A click in the shadow closes the menu.** Click 20 px below the measured bottom edge. Verify that `V wait-layer rshell-system-menu --absent --timeout 5` succeeds. Neither the blur layer nor the popup backdrop should remain.
- **Frost detail.** Use a patterned wallpaper. Compare the same crop at the default and at zero `controls.lighting.panel_detail`. Repeat with a window overlapping the menu. Check that wallpaper detail never appears through the window and that high contrast keeps its outline.
- **Reflection.** On a harmless button, a slider thumb and empty panel space, start at 25% width and 50% height. Hold and move through the centre to 75% width and 25% height. Capture the three held positions and release. The light should start to the right of contact, pass through the incident position and move left and down. Verify shallower panel movement and no second panel press beneath a button.
- **Launcher.** Run `V run -- rshell launcher`, `V wait-layer rshell-launcher`, `V pointer move 640 700`, and `V shot launcher-dark --settle rshell-launcher`. On a 1280×720 output, expect a 534×440 card near (373, 86), without a nub. Check that the launcher and blur layers match and the shadow stays on screen.
- **Launcher text reads.** Measure the keyboard hint with `V contrast` using its captured bounds and `--min 4.5`.
- **A click in the shadow closes the launcher.** Click 20 px below the measured card. Then `V wait-layer rshell-launcher --absent --timeout 5` reports 0 layer surfaces.
- **Toast.** Run `V run -- notify-send -p -a verify "Depth check" "A toast over the wallpaper"` and `V wait-layer rshell-notification-toast`, then `V shot toast-dark` within the toast's five seconds. The card is 352x132 at 916,44 and the layer carries the card's own size. `toast-dark.layers.json` lists `rshell-notification-toast` and, on the Hyprland fallback, `rshell-popup-blur`, both 352x132 at 916,44.
- **Toast text reads.** Run `V contrast toast-dark 951 83 1042 99 --ink 2E3436 --min 4.5` for the summary and `V contrast toast-dark 951 59 982 73 --ink 656769 --min 4.5` for the application name. They print `ratio 10.26:1` and `ratio 4.54:1`, and exit 0.
- **Show the pale image and repeat.** Apply the pale image and run the same steps with `bright` in each name. The shadow now shows as a soft grey band under each card, widest at the bottom, and the rims show as a light line inside a faint dark one. The layer sizes are the same. The contrast commands print `11.72:1` and `5.26:1` for the menu, `5.05:1` for the launcher's hint row, and `11.72:1` and `5.18:1` for the toast.
- **Launcher from the dock.** Over the pale image, show the dock as `features/tooltips-and-dock.md` does in its preconditions. Run `V run -- rshell settings` and `V wait-layer rshell-system-menu`, click the Shell tab with `V pointer click 1115 120`, run `V pointer scroll 1076 300 20` and `V pointer scroll 1076 300 -2`, switch on `Show Apps button` with `V pointer click 1217 175`, run `V pointer scroll 1076 300 20`, click `Apply Shell` with `V pointer click 949 373`, and close Settings with `V key Escape`. `V wait-layer rshell-dock` reports one surface, 110x60 at 585,648. Open the launcher with `V pointer click 665 678` and `V wait-layer rshell-launcher`, then run `V pointer move 200 600` and `V shot launcher-from-dock-bright --settle rshell-launcher`.
- **Its shadow is whole.** Compare the launcher and blur layers in `launcher-from-dock-bright.layers.json`. Both must leave space under the card even where the launcher overlaps the dock.
- **A click in that room closes the launcher.** Run `V pointer click 500 670`, which is in the room over the wallpaper, and `V wait-layer rshell-launcher --absent --timeout 5` reports 0 surfaces. Open the launcher again and run `V pointer click 615 670`, which is in the room over the dock's Foot tile. The launcher closes again, and `V run -- hyprctl -j clients` still lists foot on workspace 1: the tile did not act.
- **Proof.** Keep the six screenshots and their `layers.json` files, `launcher-from-dock-bright` with its `layers.json`, the `.run.txt` files of the two clicks in the launcher's room, the two wallpaper images, the `.run.txt` file of each `contrast` command, and the `.run.txt` files of the two `pointer click` commands with the `wait-layer` output that follows them.

## Gotchas

- The shadow is black, so it barely shows over the dark image. Judge the shadow in the `bright` shots and the rims in both.
- The status cluster moves with the width of the clock and the date. If `V pointer click 1228 18` misses it, read its position off a `V shot`.
- Check the presence or absence of the nub on the settled panel. A shot taken while the panel still emerges shows the neck of the animation in its place, so always pass `--settle`.
- A surface never reaches past the output. The system menu's card is 12 px from the right edge, so its surface has 12 px there instead of 32.
- Over the dark image, and under the bar's blur, the menu and the toast keep the tint that reads over any backdrop, 93%. The launcher is far from the bar, so over the pale image it is drawn at 54% and its hint row measures lower than the menu's date.
- While a panel is open, `rshell-popup-backdrop` covers the whole output over the bar and the dock, so a press on the dock closes the panel and does nothing else, inside the panel's surface or outside it. With no panel open, the same click on the Foot tile sends foot to `special:rshell-minimized`.
- The toast closes after five seconds. Take its shot right after `wait-layer`, and wait for `V wait-layer rshell-notification-toast --absent --timeout 8` before posting the next one.
