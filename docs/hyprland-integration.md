# Hyprland integration

Use Hyprland 0.57.2 as the baseline for the current patch series. rshell can run on stock Hyprland. Some features also need a Lua binding, a protocol advertised by the compositor, or a local compositor patch.

## Capability checklist

| Feature | Requirement | Behavior without it |
|---|---|---|
| Workspace list and renumbering | Hyprland IPC snapshots and events. The stock 0.57.2 event socket sends `changeworkspaceid`. | rshell needs a fresh snapshot to recover from an unseen change. |
| Super + left mouse window drop | A Hyprland Lua mouse binding that starts the native drag and publishes `rshell:workspace-drag:begin:<address>` and `rshell:workspace-drag:end:<x>,<y>`. | The window still moves normally in Hyprland. The rshell drop pane needs the binding's events. |
| Exact window previews | The stock Hyprland toplevel mapping protocol and per-window image-copy capture. The mapping must identify the requested window address. | rshell shows a fallback instead of capturing an ambiguous window. |
| Frosted popup blur | `ext_background_effect_manager_v1`. | The popup uses its own tint without compositor blur. |
| Clipboard history | A supported Wayland data-control protocol and clipboard history enabled in rshell. | Clipboard history is unavailable. |
| SDR white level in HDR | A `rshell_sdr_white(output, nits)` hook in Hyprland’s Lua configuration. | rshell uses the usual brightness path for the output. |
| Software brightness | Hyprland color matrix control v2 and support on the target output. | The display needs a native backlight or an available hardware control path. |
| Patched workspace swipe | The local strip repair and matching Lua policy. | Hyprland's stock gestures and rshell's ordinary workspace controls remain available. |
| Native window-drag spring | `patches/hyprland-0.57.2-native-drag-preview.patch` and rshell 0.3.0 or later. | rshell uses the existing size and position IPC fallback. |

## SDR white level in HDR

Under HDR, **SDR white level** controls how bright the desktop and other SDR content look. The System menu shows the reported value in nits. The slider spans 40 to 240 nits. The compositor applies the setting to its SDR-to-HDR conversion. The slider can raise the default 80-nit white level. It leaves the monitor's HDR peak setting and hardware backlight alone.

Add a global `rshell_sdr_white` function to opt in. rshell calls it with a connector name to ask whether the hook handles that output. If it does, return `true`. With a second argument, set the SDR white level and return `true`. The hook must use the **same output selector** as the existing monitor rule. Hyprland updates that rule in place. Creating a rule with a different selector can change which scale, position, or color settings the monitor uses.

This example assumes the existing monitor rule uses `output = "desc:CRT HDMI"`. It follows the monitor if it moves to another connector. This hook declines to act if two monitors share that description.

```lua
function rshell_sdr_white(output, nits)
    local monitor = hl.get_monitor(output)
    if not monitor or monitor.description ~= "CRT HDMI" then
        return false
    end

    local matches = 0
    for _, candidate in ipairs(hl.get_monitors()) do
        if candidate.description == monitor.description then
            matches = matches + 1
        end
    end
    if matches ~= 1 then
        return false
    end

    if nits ~= nil then
        hl.monitor({ output = "desc:CRT HDMI", sdr_max_luminance = nits })
    end
    return true
end
```

Open the System menu to read the current value. rshell confirms each change through Hyprland’s monitor report. The live rule lasts until Hyprland reloads its configuration or exits. Set `sdr_max_luminance` on the existing rule to choose the starting value after a reload.

On other outputs, rshell uses the DRM backlight, optional DDC/CI, or color matrix dimming. A failed DDC brightness probe falls back to color matrix dimming for that connection. Reconnect the display or restart rshell to retry DDC. The Nix wrapper already includes `ddcutil`. For other builds, put `ddcutil` on the shell’s path and set `RSHELL_DDC_BRIGHTNESS=1` to opt in.

## Existing local patches

The Hyprland package in the desktop configuration currently applies these patches in order. The standalone `hyprland-strip-repair` repository contains the series and its verification results.

1. `0001-strip-repair-render-selection-layout-preparation-and.patch` provides the workspace strip render and layout transaction used by the custom `hl.ws` swipe.
2. `0002-lua-publish-workspace-id-changes.patch` exposes `workspace.id_changed` to Lua for that policy. Stock Hyprland already sends the socket event that rshell consumes.

Keep those patches separate from a window-drag spring. A workspace swipe can move several workspace scenes. The spring applies to one dragged window.

## Native window-drag spring

The fallback samples a spring in rshell and sends size and position updates to Hyprland. The application's minimum size and the original grab point can limit that bounce.

The patch scales the original window around Hyprland's native drag hotspot. It renders that window once, above the workspace pane, and preserves the client's configured size. Hyprland advances the spring on its animation ticks and keeps velocity when the target changes. Release resets the visual transform before Hyprland ends the drag.

Apply the patch after the two local strip patches. The stock mouse binding still needs the rshell drag events from the capability checklist.

rshell probes `rshell-drag-preview-version` at drag start. A reply of `1` enables `rshell-drag-preview ADDRESS SCALE ELASTICITY IMMEDIATE`. The command only accepts the active move target. rshell sends a scale of 0.3 on entry and 1 on exit. Elasticity ranges from 0 to 1. The immediate flag is 1 when reduced motion is enabled. rshell handles destination selection and dispatches the workspace move after mouse release.

GNOME Shell's [WindowPreviewLayout](https://gnome.pages.gitlab.gnome.org/gnome-shell/shell/method.WindowPreviewLayout.add_window.html) draws the live window texture through Mutter. [KWin's window thumbnails](https://github.com/KDE/kwin/blob/master/src/scripting/windowthumbnailitem.cpp) use compositor window textures. Hyprland's [HyprExpo plugin](https://github.com/sandwichfarm/hyprexpo) supports moving windows by dragging overview previews. These examples keep access to the live window on the compositor side. rshell controls the preview parameters through IPC.

## Acceptance checks

The patch builds with the two local strip patches. In nested Hyprland 0.57.2, a held Super + left mouse drag kept the client at 800 × 500 while the rendered window shrank to 216 pixels wide and settled at 240 pixels. Release moved the same window from workspace 2 to workspace 1. The same input sequence also passed on stock Hyprland with the IPC fallback. Physical display frame pacing still needs a live check.

- Apply the patch to the pinned source and to the local strip series with no fuzz. Build and run the native compositor tests.
- In a nested compositor, hold Super + left mouse on a real window. Move into the pane, leave it, enter again, and drop on another workspace. Check the window address, grab point, final size, and workspace on each transition.
- Check that the window overshoots and settles without sending a sequence of client resize requests. Include an app with a large minimum size and an asymmetric grab.
- Verify output scaling and frame pacing on a high-refresh display. Cover reduced motion, cancellation, closed windows, unplugged displays, and stock Hyprland fallback.
