# Full visual and behaviour audit

The checklist covers the sub-features in every [feature recipe](features/README.md) and the visual states in `bin/visual-audit`. Keep separate ledgers for the baseline and candidate. Never count an unavailable fixture as a successful populated case. Use a new directory for each audit. Run from the repository root.

## Capture the reference and identify the build

Use Python 3.11+, Firefox with Marionette, ImageMagick 7, sha256sum and the [usual nested dependencies](SKILL.md#launch). Firefox uses a private headless profile. The helper captures the wallpaper, every named page in the desktop preview, the desktop, launcher, toast and both level overlays. It records the source digest, browser version, dimensions and PNG digests.

```bash
B=.claude/skills/verify-rshell/bin
V=$B/verify-rshell
A=$(mktemp -d)
"$B/visual-audit" init "$A/review.tsv"
"$B/desktop-reference" "$A/html"
"$V" launch --wallpaper "$A/html/wall.png"
```

For an installed baseline append `--binary /absolute/path/to/rshell` to launch. Use a trusted executable. Check the printed binary path against the intended build. The package behind a wrapper can differ from the checkout. Capture doctor, the executable hash, and both revisions where known. For a theme variant append `--tokens /path/to/test.toml`. Never import the owner's configuration, data, or bus.

## Pair each surface

Set RSV_RUN from launch. The example targets the clock at 1280 × 720. Inspect the bar first at other sizes.

```bash
E=${RSHELL_VERIFY_ROOT:-${XDG_STATE_HOME:-$HOME/.local/state}/rshell-verify}/$RSV_RUN/evidence
"$V" doctor
"$V" pointer click 1245 16
"$V" wait-layer rshell-system-menu
"$V" shot menu --settle rshell-system-menu
"$B/visual-audit" pair "$A/html" System "$E/menu.png" "$A/menu.png"
```

The left image is HTML. The right image is native. Pairing checks the preview revision, fixture hashes, native metadata, output count, scale and image dimensions. It cannot tell if you opened the correct page. Inspect each pair at 100%. Record the visible title, layout, clipped controls, measured bounds, radii, baseline, font weight, ink, shadow, refraction and observed differences. Compare equal slider levels. Keep unscaled images. Use `--width` and `--height` on desktop-reference to match another 1× viewport. Record fractional scale and multiple monitors separately with native screenshots and monitor JSON.

## Drive the matrix

1. Run each feature recipe in its specified initial state. Include app and file search, calculator, notifications with replacement actions, wallpaper, tray, dock, OSD, workspace drag and display loss. For clipboard and launch results use synthetic data. For radio, sound and power use private mock services. Never change real devices, pair hardware, suspend the machine or invoke a real lock screen. A missing mock leaves a gap.
2. Exercise both pointer and keyboard. On controls capture rest, hover, off-centre press, drag where supported, release, focus, selection and disabled states. On panels press blank space and a child separately. Check blur alignment, highlight direction, corners, cancellation, focus return, and that a slider moves only itself. Compare before and after scrolling. Include long localized labels and emoji.
3. Repeat on a complex, pale and dark wallpaper, over a window and without blur. Test default, warm, custom and wallpaper accents and reset. Check invalid input and persistence. Run high contrast, reduced motion and reduced transparency. Measure actual inks using `V contrast` and the current token resolution. Require 4.5:1 for text and 3:1 for meaningful marks. Historical example ratios do not replace measurements.
4. Check a small viewport, a wide display, fractional scaling, two outputs and hotplug. Keep focus on one output while updating the other. Verify both input and blur regions.
5. Record timed frames for opening, closing, sliding and held motion. Compare identical pointer paths and report frame intervals, refresh rate and missed frames. Still shots and the nested compositor alone cannot establish physical display pacing. Keep hardware-only checks unverified until independently measured.
6. Save doctor output after the run. Use `"$V" cleanup` only for your own run. Keep logs and evidence. Repeat with a fresh run after any stateful fixture or build change.

## Compare movement and layout

Use the right side of `docs/design/meniscus/modern-controls-preview.html` for interaction and `desktop-preview.html` for layout. Turn on the gradient and track shadow. Keep the pointer path relative to the face in both captures. For a slider, measure from the moving thumb.

- Follow the held path in [Frost depth](features/frost-depth.md). Reverse midway through a tilt. Check that the new tilt starts at the visible position and that text and icons stay attached. Check that a thumb tracks the actual level immediately. Record the held frames as well as the settled result.
- Enter the far end of the track without crossing its thumb. Check that only this thumb lights. Move over the thumb and press. Compare the shadow before contact, while held and after release. Leave the slider and check the fade. Repeat with a disabled slider and in high contrast. Check the other sliders in the same panel throughout.
- Compare the empty track and well centre with the same background and level. Look for a dark rectangle beneath a translucent face. Check all four corners at fractional scale.
- At 1280 × 720, check the single-output menu without scrolling. Record each shortcut width and the footer bounds. Add a second output and a populated tray. Scroll and verify that the header and footer stay put. Test independent level changes.
- Launch by keyboard, bar and dock separately. Only the keyboard route uses the upper-centre position. Repeat on a small output and check the last result remains reachable.
- Compare the same wallpaper crop with panel detail enabled and disabled. Move an overlapping window into and out of the sample. Verify that the wallpaper does not show over the window. Repeat in high contrast.

## Close the audit

Fill the TSV columns with the exact case ID, status, evidence file path relative to the ledger or absolute, and a specific observation. Use pass, fail, missing or blocked. Explain missing fixtures and failures. A screenshot alone never proves a transition. Attach a trace or a report linking the sequence. Use `"$B/visual-audit" check "$A/review.tsv"` after every batch. It rejects missing, duplicate and unknown cases, empty evidence and any non-pass. It also rejects the ledger itself as evidence and lone still images for marked motion cases. It checks records, not the correctness of human judgements. Add a sub-feature to its recipe when adding new functionality. Never drop a case to make a run green.
