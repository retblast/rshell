# Appearance tokens

rshell draws every colour, radius, spacing, shadow, and motion value from one token set: the values of the [Meniscus design language](design/meniscus/meniscus-design-language.md). Two files change how it looks, and both live in `$XDG_CONFIG_HOME/rshell/` (usually `~/.config/rshell/`):

- `tokens.toml` overrides any token. rshell reads it at startup.
- The `appearance` section of `shell.json` holds runtime appearance settings, which Settings > Appearance also edits.

## `tokens.toml`

Every key is optional. A key you set replaces that one built-in value, and every other token keeps its Meniscus value. rshell checks the whole file before it uses it:

- An unknown key, a value of the wrong kind, or a value out of range is an error that names its key, such as ``token `glass.opacity`: an opacity is a percentage from 0 to 100, got 140``.
- A token set that breaks the design language's rules is an error too. Examples: an ink below 4.5:1 on its surface, radii or durations out of order, or a light rim darker than its dark line.

When the file has an error, rshell uses the built-in tokens, logs a warning, and records the error as "Load tokens.toml" under the Diagnostics panel's recent failed actions. A missing file is not an error.

### Values

| Kind | Form | Example |
|---|---|---|
| Colour | `"#RRGGBB"`, or `"#RRGGBBAA"` where a translucent colour fits (rims, edges, shadows) | `"#FAFAF9"`, `"#0000001F"` |
| Opacity | whole percent, 0 to 100 | `52` |
| Length | px, 0 or more | `14`, `1.5` |
| Fraction | 0 to 1 | `0.27` |
| Duration | whole milliseconds, 1 to 10000 | `260` |
| Curve | `[x1, y1, x2, y2]` of a CSS `cubic-bezier`, with both x values from 0 to 1 | `[0.33, 1.0, 0.68, 1.0]` |
| Spring | `{ omega = ..., damping = ... }`, with omega 0 or more and damping above 0 | `{ omega = 13.0, damping = 5.5 }` |
| Switch | `true` or `false` | `false` |

### Keys

| Table | Keys |
|---|---|
| `[colors]` | `paper`, `paper_tab`, `paper_empty`, `ink`, `ink_2`, `ink_3`, `ink_glass`, `ink_glass_2`, `ink_inverse`, `accent`, `accent_ink`, `selection`, `current_line`, `danger`, `danger_wash`, `success`, `warning`, `terminal`, `terminal_text` |
| `[glass]` | `tint`, `accent_mix`, `opacity`, `utility_tint`, `utility_opacity`, `hairline`, `rim = { light, dark }`, `edge = { light, dark }` |
| `[paper]` | `edge`, `shadow`, `field_fill`, `field_edge`, `field_inset` (one shadow layer) |
| `[frost]` | `tint`, `menu_opacity`, `popover_opacity`, `see_through_opacity`, `rim = { light, dark }`, `shadow`, `nub = { width, height }` |
| `[dark_frost]` | `tint`, `opacity`, `rim = { light, dark }`: the tooltip's material. Its opacity rises until `colors.ink_inverse` reads over the lightest backdrop |
| `[osd]` | `height`, `gap`, `padding`, `icon_gap`, `max_width`: the OSD pill under the bar. Its radius is half its height, and `max_width` is at least `height` |
| `[tooltip]` | `height`, `gap`, `padding`, `max_width`: the tooltip next to its control. Its radius is `radii.chip`, or half of `height` where that is less, and `max_width` is at least `height` |
| `[droplet]` | `body`, `underlay`, `gradient = { top, bottom }`, `hover_gradient = { top, bottom }`, `tinted_gradient = { top, bottom }`, `tinted_hover_gradient = { top, bottom }` (the body of a droplet that carries the accent or danger ink), `wash`, `tone_wash`, `hover_wash_scale`, `sheen = { inset, opacity, hover }`, `glint = { x, y, opacity, rotation, hover_scale }`, `caustic = { offset, width, opacity }`, `rim_light = { width, top, bottom, hairline }`, `refraction = { inset, opacity }`, `shadow`, `pressed = { width, height, wash_scale, glint_x, glint_y, shadow }`, `disabled`, `focus = { ring = { width, gap, opacity }, halo = { width, gap, opacity } }` (the two rings of keyboard focus), `sizes = { large, medium, small, pill_min_width }`, `label = { size, icon, gap, spinner, spinner_stroke }` |
| `[fallback]` | `glass`, `utility`, `frost`, `edge`: the solid fills for reduced transparency and high contrast |
| `[radii]` | `chip`, `button`, `field`, `group`, `container`, `minimum` |
| `[spacing]` | `scale` (eight growing steps), `panel_padding` |
| `[controls]` | `target` (the least height of a target, 28 or more), `selection = { tint, opacity, border }` (the hug of a selected row or tab, and the accent's opacity in its border), `focus = { width, gap, opacity }` (the keyboard focus ring of a rounded rectangle), `input_focus = { width, opacity }` (the ring at the edge of a focused text input, which also takes an accent border), `toggle = { width, height, inset, off }` (the pill track, the knob's gap to its edge, and the track's colour while off), `segmented = { padding, track, chosen, ink }` (group inset, group tint, sliding highlight, and chosen label), `slider = { track, thumb, off, fill_shade, fill_sheen, shadow, stretch, pressed_thumb_shadow, well_shadow, well_top, well_inset, header_inset, label_size }` (track height, thumb diameter, empty-track colour, accent gradient opacities, track shadow, legacy stretch, pressed thumb shadow, raised well shadow, top and side insets, header inset and label size), `lighting = { press_shade, press_offset, press_sink, press_light_travel, button_glow_white, panel_press_shade, panel_press_offset, panel_wash, panel_detail, cursor_halo, cursor_halo_radius, level_well, rim_light_reach, panel_rim, nested_rim, button_share, bar_button_share }` (pressed shading, rim brightness, and the share of rim light carried by a button) |
| `[motion]` | `micro`, `small`, `medium`, `large`, `hero`, `reduced`, `ease_in_out`, `ease_out`, `overshoot`, `overshoot_soft`, `press_spring`, `press_light_peak` (accepted for compatibility with the former timed sweep), `tooltip_delay`, `tooltip = { fade, rise }` (`rise` is at most `tooltip.gap`), `popover = { open, close, seed, trigger_spring, page_blob_opacity, page_fade_end }`, `drag = { slide, settle, spring }`, `dock = { reveal_delay, hide_delay, enter_timeout }`, `marquee = { pause, speed }` |
| `[contrast]` | `darkest`, `lightest`: the range of colours assumed behind a translucent surface where rshell cannot know them. `measure_wallpaper`: a switch, on unless set to `false`, that checks a surface with only the wallpaper behind it against the wallpaper's colours instead |

A `shadow` is `{ key = { sigma, y, color }, contact = { sigma, y, color } }`, and the pressed droplet, slider track, pressed thumb, and level well each use one `{ sigma, y, color }` layer.

Under `[controls.lighting]`, `refraction_width` is the inside edge band, `refraction_shift` is the maximum outward sample displacement, and `refraction_opacity` is the maximum strength of the sample. The defaults are 6 px, 3 px, and 51%.

Use the shared `theme::controls` builders for action buttons, ghost tools, sliders, and segmented controls. Use `control_face` for an interactive list row or a bar control that defines its own layout, `field` for paper inputs, and `level_well` around labeled level controls. The level track is shared by sliders and meter-only OSDs. They supply press depth, pointer lighting, selection motion, and keyboard focus. The controls still accept older `droplet.pressed` geometry keys and `controls.slider.stretch` in manifests. The shadow and `controls.lighting.press_shade` set the pressed look. The control face recedes with `press_offset`. The panel face uses the shallower `panel_press_offset`. The control's contents move with its face and dip into the contact shadow by `press_sink`, so every item of a pressed control moves by the same amount.
The frost wash uses the active accent. The `panel_detail` percentage blends visible wallpaper into the frost before tinting. It defaults to 24 and cannot exceed the refraction opacity. Set it to zero for compositor blur alone inside the rim. The shell skips the blend when another surface overlaps the sample, or when refraction is disabled. This leaves the compositor’s global blur settings unchanged.

A button reflects a broad, soft light clipped to its face. Hovering anywhere on an enabled slider lights its thumb. The compact highlight follows the pointer relative to the thumb. The resting thumb uses `droplet.shadow.contact`. On press, `controls.slider.pressed_thumb_shadow` brings the shadow closer and sharpens it. Both shadows use Gaussian sigma in pixels. The highlight moves away from the pressed side and follows the tilt until release. Cursor halo is off by default. Turn it on in Settings, then select Apply Appearance. It is stored as `appearance.cursor_halo` in `shell.json`. The halo radius and opacity are independent of the compositor's blur.

rshell draws `frost.shadow` and `frost.rim` around every frost panel and the notification card: the dark rim line just outside the card's outline and the light one just inside it. The system menu keeps its trigger alignment without a pointer. Other panels opened from the bar or dock carry the `frost.nub`, which points at that control and may not be taller than it is wide. Each of these layer surfaces is larger than its card by the room the shadow needs, which is two σ of the key layer on every side, moved down by its `y`. With the built-in σ 16 and y 12 that is 32 px at the sides, 20 px above, and 44 px below. The room takes no pointer input and is not blurred.

`glass.accent_mix` sets the percentage of the active accent in light glass, utility glass and light frost. It defaults to 8. Set it to 0 to use the base tints unchanged. This mix affects colour before the contrast check. It does not set opacity.

The selection hug is drawn on frost, so its `opacity` is a minimum like a material's: it rises until the accent ink reads on it at 4.5:1. A toggle's track must fit in a target and hold its knob, a slider's track fits under its droplet thumb and the thumb fits in a target, and a selection, its border, and the focus ring must each show. The top bar's button share is at least the regular panel share. Meniscus controls use the micro motion duration for press depth and the medium duration for segmented selection. Under reduced motion, each crossfades using `motion.reduced`.

Keyboard focus has three shapes. A rounded rectangle draws the `controls.focus` ring, a droplet draws the two rings of `droplet.focus`, and a text input draws an accent border and the `controls.input_focus` ring at its edge. Each ring must show, so its width and opacity are above 0, and a ring that stands off its control has a gap above 0. A droplet's `halo` is the softer ring outside its `ring`: its gap is at least the ring's gap plus the ring's width, and its opacity is no higher than the ring's.

Some tokens describe things rshell does not draw yet. These are the droplet's caustic, its white underlay, its refraction edge, its glint's tilt and hover scale, the wash scale and glint slide of its pressed state, its disabled look, its sizes and label, and the paper shadows, dark frost, and palette colours such as `selection` and `terminal`. rshell checks them now, and they take effect when those surfaces are drawn.

### Example

```toml
# A warmer accent and rounder panels.
[colors]
accent = "#2A7AE2"
accent_ink = "#1A5FB4"

[radii]
container = 16

# Nothing darker than this ever sits behind the shell, so translucent
# surfaces need less tint for their text to read.
[contrast]
darkest = "#303030"
# The default. false checks every surface against darkest and lightest.
measure_wallpaper = true

[motion]
medium = 240
popover = { open = 400 }
```

## How contrast raises the tint

Each translucent surface starts at its opacity floor and rises one percent at a time until the darkest ink, `colors.ink` (`#2E3436`), reaches 4.5:1 on it over the darkest and the lightest colour that can be behind it. Controls are checked resting, hovered, focused, and pressed. With the built-in tokens and the assumed backdrop of black to white, glass rises from 52% to 62% and frost from 54% to 63%. Over wallpaper that rshell has measured, the tint can stop lower, as the next section describes.

Text keeps its designed ink where that ink reads at 4.5:1 on the surface: `#4B5052` and `#6E7274` on glass, `#656769` for secondary text on frost. Where it does not, primary text takes `colors.ink`, and secondary text takes its surface's primary ink. So over a dark or unknown backdrop every line of text on the bar and on a panel is `#2E3436`, and over a white one each keeps its own ink. Two things do not fall back. A failure written in the danger ink, such as the OSD pill's, gets frost raised until the red reads on it. A small accent mark on a control, such as the dock's running dot, keeps the accent where it stands out at 3:1 and takes `colors.ink` where it does not.

With reduced transparency or high contrast on, each surface is its solid fallback instead. The darkest ink reads on both solid fills. On solid glass `#ECEEF2`, `#6E7274` reads at only 4.18:1, so secondary text there takes `#4B5052`.

A tooltip is dark frost, `#2E3436` at 90%, with white text, `colors.ink_inverse`. Light text is hardest to read over a light backdrop, and the same rule covers it: at 90% it reads at 9.3:1 over white and 13.6:1 over black, so the built-in tint never rises. With reduced transparency or high contrast on, the tint itself is the solid fill.

The pane of workspace miniatures shown while you drag a window keeps thinner frost, `frost.see_through_opacity` (20%), so the window you drag shows through it. Its labels and window titles sit on frost raised like any other, and the pane turns solid with frost.

## Which backdrop a surface is checked against

rshell draws the wallpaper itself. Where it can prove that only the wallpaper is behind a surface, it checks the surface against the wallpaper's colours there, and the tint rises only as far as they need. Everywhere else, and for every surface when `measure_wallpaper` is `false`, it assumes `darkest` to `lightest`.

The proof holds while no window on a visible workspace and no drawn layer surface below the surface touches its rectangle, grown by the reach of the compositor's blur. The blur mixes in pixels from that far away, so a window beside the bar counts too.

- The reach is `3·(size+1)·(2^passes − 1) + 2·2^passes` px, from Hyprland's `decoration:blur:size` and `decoration:blur:passes`. That is 31 px at Hyprland's defaults (size 8, one pass) and 0 with blur off.
- With `decoration:blur:xray` on, the blur mixes in only the wallpaper, so only what lies under the surface's own rectangle counts. Turn it on to keep the bar translucent while tiled windows sit right below it.
- The wallpaper's colours are the least and the greatest red, green, and blue of every pixel in the grown rectangle, widened by the blur's `contrast`, `brightness`, `vibrancy`, and `noise`. Nothing is averaged, so one dark pixel counts in full.

rshell also assumes `darkest` to `lightest` when it cannot know what is behind a surface: the compositor has not reported the surface yet, rshell's wallpaper surface does not cover the output or another program's wallpaper is mapped there, `decoration:blur:variant` is not 0 or a blur option cannot be read, the wallpaper image does not cover the area (the letterbox of Fit, a small Center image, no wallpaper), or a wallpaper pixel there is not opaque.

rshell reads where the compositor has settled its windows after every compositor event. A window that moves sends no event, so rshell also reads every 250 ms, but only while the wallpaper behind some mapped surface asks for other tints than the assumed backdrop. It fades between the two backdrops over `motion.medium`, or over `motion.reduced` under reduced motion. The tint can lag while the compositor animates a window across a surface, or for up to 250 ms plus the fade after a window moves.

The tint only has to carry the darkest ink, so it stays near its floor over most wallpapers. With Hyprland's default blur, the bar and a panel come to:

| Wallpaper behind the surface | Glass | Frost | Text |
|---|---|---|---|
| Unknown, black to white | 62% | 63% | all `#2E3436` |
| Dark, `#060A18` to `#181D2C` | 61% | 61% | all `#2E3436` |
| Mid tone, teal `#1F6F8B` | 52%, its floor | 54%, its floor | all `#2E3436` |
| Pale, `#F2F1EB` to `#FFFFFA` | 52%, its floor | 54%, its floor | glass text `#4B5052`, frost secondary `#656769` |
| White | 52%, its floor | 54%, its floor | every designed ink |

The bar is within the blur's reach of every panel that opens under it: the system menu, Settings, toasts, the OSD pill, and bar tooltips. With a live blur those panels therefore keep the assumed backdrop. They are measured with `decoration:blur:xray` on or with blur off.

## `shell.json` appearance settings

Under Settings > Appearance, select a named swatch or enter a custom colour and choose Apply Appearance. Theme or an empty field removes the manual choice. The wallpaper switch uses the image colour when available and keeps the manual choice as a fallback. Choosing a swatch turns off the switch. See [Meniscus §5.1](design/meniscus/meniscus-design-language.md#51-colour-rcode) for the palette. Use `tokens.toml` for individual theme roles.

| Key | Value | Default |
|---|---|---|
| `accent` | opaque hex colour such as `"#009192"` | omitted (theme) |
| `wallpaper_accent` | boolean | `false` |
| `glass_opacity` | `"auto"` or a whole percent from 0 to 100 | `"auto"` |
| `frost_opacity` | `"auto"` or a whole percent from 0 to 100 | `"auto"` |
| `min_corner_radius` | `"auto"` or whole px from 0 to 14 | `"auto"` |

`"auto"` follows the token: `glass.opacity`, `frost.popover_opacity`, or `radii.minimum`. The opacity settings are minimums. Contrast raises them as far as the text needs and never lowers them, so a low setting can have no visible effect. Settings > Appearance shows the result under each one: the opacity the bar is drawn at on its output, and the opacity the Settings panel itself is drawn at. `min_corner_radius` is the smallest radius a corner inside a panel takes. Panels keep 16 px of padding, so their contents take this minimum.

```json
{
  "appearance": {
    "glass_opacity": "auto",
    "frost_opacity": 96,
    "min_corner_radius": 4
  }
}
```
