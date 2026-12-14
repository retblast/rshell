# Session accent

rshell exports [Appearance1](org.rshell.Appearance1.xml) on the session
bus while the shell runs. The D-Bus name and interface are both
`org.rshell.Appearance1`. The object path is `/org/rshell/Appearance1`.
The method and signal match the rterm proposal without wire changes.

```sh
gdbus call --session --dest org.rshell.Appearance1 \
  --object-path /org/rshell/Appearance1 --method org.rshell.Appearance1.GetSnapshot
```

Each snapshot contains a generation, an opaque sRGB colour in
`0x00RRGGBB` and a source. Black is valid. An enabled, resolved wallpaper
accent takes priority over a manual accent. The merged theme supplies the
fallback. Each accepted slideshow image uses the same resolution path.
The service publishes the session colour before surface contrast adjustments.
It exposes no image paths or settings writes.

Subscribe to `Changed` before calling `GetSnapshot`. Both carry all three
fields. Within one owner, keep the highest generation. A change of source
alone advances the generation. Identical pairs produce no update.
If the bus is busy or disconnected, the publisher keeps only the latest
pending pair. Consumers can skip intermediate selections during a burst.
Watch the bus name for owner changes. Discard the old generation and read
again when the name returns. Each acquisition starts at 1.

## Desktop Settings portal

The same process also serves the
[Settings backend](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.impl.portal.Settings.html)
at `/org/freedesktop/portal/desktop`. It supplies only
`org.freedesktop.appearance` / `accent-color` as three sRGB doubles in
the range 0 to 1. Only a colour change needs a portal update.

Expose [rshell.portal](rshell.portal) to xdg-desktop-portal and put
`rshell` first in the Settings list in the session's portals.conf.
Keep the existing backends for other keys. For example, with GTK as the
existing Settings provider, add this entry under the existing section.

```ini
[preferred]
org.freedesktop.impl.portal.Settings=rshell;gtk;
```

The Nix package ships the descriptor in `share/xdg-desktop-portal/portals`.
On NixOS, include the package in `xdg.portal.extraPortals` and set the
same preference in the active portal configuration. Start rshell before
clients read the portal. The descriptor does not launch another shell.

GTK, Qt and Electron applications need support for the
[public accent setting](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Settings.html).
Some map the colour to a palette or ignore it. rshell does not change
toolkit files, GSettings, the colour scheme or application themes.

## Verification

Use a disposable nested compositor. The check creates its own runtime
directory and session bus inside the test session. It changes wallpapers
and restarts only that bus. It also checks startup with another owner,
manual colour selection, and the method and signal types. Pass the path
of the xdg-desktop-portal executable after the rshell binary to compare
the public Settings response with the backend.

```sh
V=.claude/skills/verify-rshell/bin/verify-rshell
"$V" launch
# Export RSV_RUN as printed by launch.
"$V" run -- "$PWD/scripts/check-appearance" "$PWD/target/debug/rshell"
"$V" cleanup
```
