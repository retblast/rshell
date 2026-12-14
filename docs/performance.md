# Shell performance checks

Use a fresh [verify-rshell](../.claude/skills/verify-rshell/SKILL.md) run.
The sampler reads the process that belongs to the nested session. It refuses
to run outside the fixture. Use the same output size, scale, build profile,
graphics driver and test data for both revisions. Run the samples without
a build competing for CPU time. Repeat a sample that crosses a minute change.

## Measure a surface

The commands below assume the default 1280 by 720 fixture. Export the run
identifier printed by launch. The drag starts on the empty area below
Accessibility. Inspect the shots before using coordinates on another layout.

```sh
V=.claude/skills/verify-rshell/bin/verify-rshell
"$V" launch --binary "$PWD/target/debug/rshell"
# Export RSV_RUN from launch here.
"$V" doctor
sample() { "$V" run -- "$PWD/scripts/profile-rshell" "$@"; }
"$V" pointer move 620 420
sample bar
"$V" pointer click 1180 18
"$V" wait-layer rshell-system-menu
"$V" pointer move 620 420
sleep 2
"$V" shot menu
sample menu
"$V" pointer hold 1190 428 7000 &
holder=$!
sleep 1
"$V" shot pressed
sample held
wait "$holder"
sample moving --drag --seconds 5
"$V" pointer move 620 420
sleep 2
sample released
"$V" cleanup
```

For another surface, open it with the corresponding
[feature recipe](../.claude/skills/verify-rshell/features/README.md).
Check the layer and capture a shot. Run the sampler with a descriptive label.
The dock needs a floating workspace and a running or pinned app.
The nested session has no live system bus, audio service or real notifications.
Use fixture data. Never point this test at the owner session.

## Read the results

- `cpu_pct` counts all rshell threads. One fully occupied core is 100%.
- `ui_pct` counts the main thread alone. It is part of the total.
- `render_pct` measures render engine time from Linux DRM fdinfo. It counts
  each client once. Unsupported drivers or changes to the client set give
  `n/a`. This excludes the compositor and other GPU engines.
- `command_switches_per_s` counts voluntary context switches on the command
  worker. The idle listener checks shutdown about ten times per second.
  An arriving command wakes it immediately.
- `--drag` sends pointer motion at a target of 120 samples per second.
  CPU time includes pointer setup and release. The input rate is independent
  of the compositor refresh rate. A saturated CPU can hide missed frames.

To inspect submission cadence, run an isolated shell with
`WAYLAND_DEBUG=client` and find the menu's surface ID in
`get_layer_surface`. Count buffer attachments for that ID during motion,
then again after it settles. A buffer submission does not establish physical
presentation time. Disable tracing for CPU comparisons.

## Compare continuous panel tilt

Build both revisions with the same release profile. Use a separate nested
session for each binary. Open the system menu in both and let it settle.
Alternate the order of the two runs for each pair. Compare at least four
pairs with the same output, pointer path and duration. Record process CPU,
UI thread CPU and GPU render time. Repeat with Wayland tracing enabled to
compare median and 95th percentile buffer intervals. Exclude the first and
last half second of motion and keep the input rate separate from the output
refresh rate. Check both the tilted and released panel in each session.

A frame with one projection around all its primitives can use the original
sorted scene. The renderer clears the offscreen target on its first draw
and records the transform in the same command encoder. Mixed or nested
groups still split into ordered passes. The renderer submits each sibling
before another draw can overwrite its shared buffers. The panel lighting
and content stay live on each frame.

Run the ignored GPU tests with a headless WGPU adapter to check clipping,
target reuse, paint order and fractional scale.

```sh
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u DISPLAY \
    -u HYPRLAND_INSTANCE_SIGNATURE -u DBUS_SESSION_BUS_ADDRESS \
    cargo test --locked --test tests_projective_renderer -- --ignored --test-threads=1
```
