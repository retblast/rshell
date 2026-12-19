# Meniscus — a design language for the suite

Specification v1.0 · 8 December 2026 · Rust + GPUI implementation direction · ‘Meniscus’ remains a working title · grown out of rcodE and rshell

## 0. On one page

- **One rule:** the material of a surface says how often you look at it. Rarely looked at → transparent sea-glass. Worked in constantly → solid paper. The one thing a screen is for → a cool-mist droplet. Here for a moment → frost.
- **Shapes carry meaning:** circles and pills mean *do the main thing*; rounded rectangles mean *tools and wells*; paper means *work*.
- **Light and motion carry relationships:** specular rims follow the pointer, controls dip in 3D perspective when pressed, and selections flow between states instead of blinking.
- **Provenance tags:** values marked *(rcodE)* are carried over from the editor mocks; values marked *(modern)* are locked from the Meniscus control comparison prototype; rules marked *(rshell)* are rshell’s shell-surface specifications.

## 1. The attention rule

Most interfaces give every surface the same weight. Meniscus assigns material by **attention**: how long eyes rest on a thing, and how often hands touch it. Transparency is a gift to things you barely look at, because they stop competing with the work. Solidity is a gift to things you live in, because they stay crisp and legible for hours.

| Material | Attention it gets | Typical members | How it behaves |
|---|---|---|---|
| Ambient glass | glanced at, almost never touched | top bar, window margins, status strip | transparent and blurred; quiet slate ink; asks for nothing |
| Utility glass | scanned, sometimes clicked | sidebars, file trees, navigation lists | denser cool-slate glass so rows stay legible |
| Paper | read or typed into for minutes | editor page, active tab, text inputs, dialogs | opaque, warm/crisp white, neutral edge, casts a shadow |
| Droplet | the single thing to do | Apply Wallpaper, Lock, Log Out, window close | borderless mist pill or circle with coupled specular glint and 3D press depth (section 4) |
| Frost | exists for seconds | menus, popovers, OSD pills, notifications, tooltips | see-through ice-slate glass, blurred, edge-refracted, anchored or transient |

### 1.1 How to classify any element

Ask in this order and stop at the first yes:

1. Does it disappear on its own or on the next click (menu, popover, OSD, notification, tooltip)? → **frost**.
2. Do eyes rest on it for more than a few seconds, or do hands work inside it (document, text field, active tab, dialog)? → **paper**.
3. Is it the main action of this view? → **droplet**.
4. Otherwise it is chrome. If it lists things you pick from → **utility glass**; if it only reports state or frames the work → **ambient glass**.

### 1.2 Budget rules

- One paper surface dominates a window. Small paper objects (tabs, text fields, dialogs) are fine, but there is one primary page.
- At most one or two droplets per view. If everything is a droplet, nothing is.
- Paper never sits directly on paper without a shadow.
- Glass is never stacked on glass (blur on blur is muddy). The only glass over glass is transient frost, or inset control wells (`.edge`) carved into a panel.
- Keep paper under roughly 60% of the window area, so the glass still reads as the frame around it.

### 1.3 Where this exists

rcodE and rshell are the primary consumers of this language: in rcodE, the editor page, tabs, and terminal card are paper while the sidebar and status bar are glass; in rshell, the top bar, system menu, wallpaper panel, OSD pill, notifications, and dock are sea-glass and frost, while text inputs inside panels stay opaque paper.

## 2. Materials

### 2.1 Sea-Glass & Frost *(modern, rshell)*

Meniscus uses a cool **ice-slate sea-glass** palette rather than warm tinted glass. Panels and transient frost share the same optical base, differing in blur reach, elevation shadow, and lifecycle.

| Token | Value |
|---|---|
| Base fill | `#E7EEF2C9` composited at `56%` opacity over the blurred backdrop |
| Surface wash | Diagonal aqua-mist gradient: `linear-gradient(135deg, #E4FAF776, #C8E5E331 62%, #7AADAD32)` |
| Backdrop blur | Gaussian `σ 14` (panels & frost) or `σ 26` (ambient window glass), saturation `×1.15`–`×1.25` |
| Utility glass layer | Extra `#ECEEF2` at `27%` (solid fallback `#E6E9EE`), so lists sit on a denser, cooler surface |
| Specular rim (default) | Borderless (`1 px solid transparent`); `2 px` masked perimeter ring lit by a radial spotlight (`min(125 px, 36 vw)`), core `#FFFFFF`, falloff `#FFFFFF6B`, resting at `(15%, 0%)` |
| Edge refraction | `6 px` inner border band sampling the backdrop up to `3 px` outward along the edge normal, quadratic falloff `(1 - depth / 6)²` up to `51%` opacity |
| Card / Frost shadow | `σ 14, offset y +14, black 20%` (`0 14px 28px #0003`), plus tight contact `σ 2.5, offset y +3, black 13%` (`0 3px 5px #0002`) |
| Defined-edges variant | `1 px` rim inset, `2 px` perimeter alpha-masking on the surface wash, and `1 px` `black 12%` hairline (`#2E3436` under high contrast) |
| Dark frost (tooltips) | `#2E3436` at `90%`, rim `white 18%` plus `black 35%` |
| Text on glass / frost | `#263239` primary (top bar `#1B303D`), `#4B5052` secondary, `#6E7274` muted |

In a desktop shell or app, backdrop blur comes from the Wayland/X11 compositor behind a transparent window (such as Hyprland’s `decoration:blur` or KDE’s blur-behind) or from an in-app blur of the application’s own wallpaper layer. Only chrome and transient surfaces are glass; working content never is.

### 2.2 Control Wells *(modern)*

Grouped interactive controls inside a panel (such as Volume and Brightness sliders) sit inside recessed **control wells** rather than floating directly on the panel wash.

| Token | Value |
|---|---|
| Fill | `#E8F2F63D` |
| Radius | `12 px` |
| Shadow | `σ 2.5, offset y +2, #253B4B` at `11%` (`0 2px 5px #253b4b1c`) |
| Static bevel | `1 px` masked perimeter gradient: `linear-gradient(145deg, #FFFFFF38, #FFFFFF12 52%, #253B4B20)` |
| Pointer rim | `1 px` masked radial spotlight (`--rim-core: #FFFFFFF2`, `--rim-falloff: #FFFFFF45`), resting at `(15%, 0%)` |

### 2.3 Paper *(rcodE, modern)*

| Token | Value |
|---|---|
| Fill | `#FFFEFC` (empty/inactive areas: `#F5F3EF`; inactive tab: `#EAE8E2`; text inputs: `#F5F7FAF0`) |
| Edge | `1 px black 8%` (`1 px solid #82909C73` on text inputs; `#3B82F6` with `2 px #3B82F638` halo on focus) |
| Radius | `14 px` (pages, dialogs, popovers); `8 px` (text inputs) |
| Shadow | `σ 16, offset y 10, black 26%`, plus `σ 3, offset y 1.5, black 20%` (text inputs: `inset 0 1px 2px #1C243014`) |
| Tabs | Equal height; active tab fuses to the page via `8 px` concave curves and never grows |

Paper is never translucent. If a paper surface needs to feel lighter, make it smaller, not clearer.

### 2.4 Fallbacks

Transparency is decoration, never structure. Every material degrades to an opaque or flat-lit equivalent without shifting layout geometry.

| Situation | Glass & Frost | Control Wells | Droplet |
|---|---|---|---|
| Reduced transparency | Solid `#ECEEF2` (ambient), `#E6E9EE` (utility), `#E7EEF2` (frost); hide edge refraction; keep specular rims and shadows | Solid `#DCE6EC`, keep bevel and shadow | Unchanged (carries its own mist body) |
| Power saver or no blur available | Keep tint and surface wash, drop backdrop blur and edge refraction | Keep fill and bevel | Drop backdrop effects, keep mist body and glint |
| High contrast / Defined edges | Enable `defined-edges`: `1 px` solid perimeter mask + `1 px #2E3436` edge | `1 px #2E3436` border | Add `1 px #00000033` hairline (`2 px` accent-ink `#173E59` edge on primary actions) |

## 3. Shape language

| Shape | Meaning | Radius |
|---|---|---|
| Circle | icon-only main action | `h ÷ 2` |
| Pill (stadium) | main action with label, slider tracks, OSD pill, toggle track | `h ÷ 2` (`999 px`) |
| Card / Panel | primary floating glass surfaces (`System menu`, `Wallpaper`) | `18 px` |
| Dock | persistent dock container | `16 px` |
| Container | paper pages, notifications, anchored popovers, dialogs | `14 px` |
| Control well | grouped control containers inside panels (`.edge`) | `12 px` |
| Segmented control | mode switchers (`.mode`) | `11 px` outer track (`4 px` padding), `7 px` sliding indicator |
| Notebook tab | tabs | `10 px` top corners, `8 px` concave curves into page |
| Tool / Field / Chip | ghost tool buttons, paper text inputs, status chips | `8 px` (`9 px` secondary rect buttons; `5 px` checkboxes) |

**Concentric rule:** the radius of anything inside a rounded container equals the container’s radius minus the padding between them (`18 px` card − `6 px` padding = `12 px` well; `11 px` segmented track − `4 px` padding = `7 px` sliding thumb; `14 px` container − `6 px` padding = `8 px` inner card).

**Which shape?** Does it do the main thing here? Droplet pill. Does it flip a state? Pill track or sliding segmented control. Is it a tool or secondary action? Rounded rectangle (`8–9 px`). Does it group controls? `12 px` well. Does it hold work or typed text? Paper.

## 4. The droplet

### 4.1 Anatomy *(modern)*

Droplets in Meniscus are **borderless cool-mist pills** that read like tinted water resting on glass, lit by a coupled specular glint and depressed in 3D perspective when touched.

| Layer / Property | Value |
|---|---|
| Silhouette | Stadium pill (`radius: h ÷ 2`), `border: 0`, `padding: 5 px 14 px`, `min-height: 30 px` |
| Elevation shadow | Soft diffuse shadow: `σ 2.5, offset y +1, #203640` at `9%` (`0 1px 5px #20364017`) |
| Body fill | Neutral & primary actions: `#BFD9EB` mist wash; Danger: `#EBCCD1` rose-mist wash; Success: `#C8E6D2` sage-mist wash |
| Specular glint | Radial ellipse (`--button-glint`) resting at `(32%, 7%)`, fading to transparent at `60%`–`70%`; derives `65%` of its brightness from the enclosing panel’s `--rim-falloff` (`100%` on thin surfaces like the top bar) |
| Defined-edge hairline | Optional (`defined-edges`): `0 0 0 1px #0002, 0 2px 4px #0003` |
| Label & icon | `13–14 px` semibold (`font-weight: 600`) in the tone’s ink (`#173E59` neutral/accent, `#781C2D` danger, `#1B5E34` success), icon `16 px`, `8 px` gap |

### 4.2 Sizes, tones and states

| State / Token | Value |
|---|---|
| Sizes | `L 40 px` (pill min width `128 px`), `M 30–32 px`, `S 24 px` tall; circles use equal width and height |
| Tones | Neutral & primary accent: `#BFD9EB` fill / `#173E59` ink; Danger: `#EBCCD1` fill / `#781C2D` ink; Success: `#C8E6D2` fill / `#1B5E34` ink |
| Rest | Mist body + radial specular glint at `(32%, 7%)` |
| Hover | Glint tracks the pointer (`90 ms` cubic-out follow, `600 ms` cubic-out return); surrounding panel and well rims dim to `60%` opacity (`opacity: 0.6`) so focus locks onto the hovered control |
| Pressed | **3D perspective recession:** `perspective(180px) translateZ(-4px)` with pointer-aimed tilt (`rotateX` / `rotateY` up to `±7°`) over `90 ms cubic-bezier(0.33, 1, 0.68, 1)`, directional radial contact shade (`#253B4B46`) under the touch point, glint dimmed to `55%`, and a `260 ms` specular sweep away from the pressed side (peaking at `58%`). Layout bounds and hitbox never change |
| Focus | `2 px` solid accent outline (`#1769B2` / `#3584E4`) with a `3 px` offset |
| Disabled | `50%` opacity; no hover glint, rim dimming, or press tilt |
| Loading | Label replaced by a `13 px` spinner arc (`1.8 px` stroke) in the tone’s ink |

### 4.3 Similar to, but not the same as, Apple’s Liquid Glass

Ideas we share: translucent surfaces layered over content, specular light rims that react to pointer position, and continuous surface transitions. Where Meniscus deliberately differs:

1. **Material follows attention, not the platform.** Working documents and text inputs stay crisp opaque paper; only chrome and transient surfaces are sea-glass.
2. **Cool-mist droplets, not clear lenses.** Droplets use a pastel mist wash (`#BFD9EB` / `#EBCCD1`) with high-contrast dark marine/crimson ink (`7.7:1` contrast) and a coupled radial glint—avoiding illegible live backdrop warping behind button labels.
3. **3D perspective press over rubbery squash.** Pressing a droplet or panel tilts and recesses the surface `4 px` into depth (`perspective(180px) translateZ(-4px)`) while sweeping its specular highlight away from the finger, rather than stretching its layout box.
4. **Edge-only backdrop refraction.** Live backdrop sampling is confined to a `6 px` quadratic-falloff rim band around glass panels, keeping panel interiors calm and readable.
5. **Static-safe.** Every surface degrades cleanly when blur, refraction, or motion is disabled, with identical layout bounds.
6. **Paper beside glass.** Solid, shadowed paper beside sea-glass remains the signature contrast of the suite.

## 5. Colour, type, icons and depth

### 5.1 Colour *(rcodE, modern)*

| Role | Value |
|---|---|
| Sea-glass base / aqua wash | `#E7EEF2C9` (`56%`) + `135deg (#E4FAF776, #C8E5E331 62%, #7AADAD32)` |
| Solid glass fallback (ambient / utility) | `#ECEEF2` / `#E6E9EE` |
| Control well fill | `#E8F2F63D` |
| Paper / paper field / empty / inactive tab | `#FFFEFC` / `#F5F7FAF0` / `#F5F3EF` / `#EAE8E2` |
| Ink on glass / top bar | `#263239` (secondary `#4B5052`, muted `#6E7274`) / `#1B303D` |
| Ink on paper | `#2E3436`, `#656769`, `#939799` |
| Droplet neutral & primary fill / ink | `#BFD9EB` / `#173E59` (WCAG AAA `7.7:1`) |
| Droplet danger fill / ink | `#EBCCD1` / `#781C2D` |
| Droplet success fill / ink | `#C8E6D2` / `#1B5E34` |
| Accent (interactive / slider gradient) | `#1769B2` / `#3584E4` → `#2D70C2` |
| Input edge / focus border / focus halo | `#82909C73` / `#3B82F6` / `#3B82F638` (`2 px`) |
| Selection / current line / warning | `#D4E3F6` / `#F1F6FC` / `#9A5F10` |
| Terminal | `#242424` with `#E4E4E0` text |

Rules: saturated accent blue (`#3584E4 → #2D70C2`, `#1769B2`) is reserved for *live state, active slider tracks, active workspace chips, and keyboard focus rings*—never for decoration; **tint on tint** is avoided; colour is never the only signal (selected rows also hug and go bold; errors also carry an icon).

### 5.2 Type and icons

UI text uses the platform UI sans-serif (Cantarell / system UI): `15–16 px` semibold/bold titles, `13–14 px` body and labels, `12 px` captions and status text, `11 px` micro captions, with `tabular-nums` for readouts and clocks. Code uses JetBrains Mono `12.5 px` on a `21.5 px` line. Icons are Lucide at `1.6 px` stroke with round caps and joins, drawn at native sizes (`10–16 px`). Weight marks state: semibold/bold (`600`) means active or selected.

### 5.3 Depth, back to front

1. Ground: the wallpaper or desktop.
2. Glass: the window, ambient top bar, and utility sidebar.
3. Control wells: `12 px` recessed wells inside panels.
4. Paper: pages, tabs, and paper text fields, lifted by shadow.
5. Droplets: mist pills floating on glass or paper.
6. Frost: transient layers (menus, popovers, OSD, notifications), always on top with the largest elevation shadow.

Spacing steps: `4, 6, 8, 10, 12, 14, 16, 18, 24 px`. Hit targets are at least `28 px`, ideally `30–32 px`.

## 6. Motion language

### 6.1 Principles

1. **Continuity.** Nothing blinks. A thing that appears comes from somewhere; a thing that leaves goes somewhere.
2. **Surface tension.** Things that belong together join with a neck; things that separate let go with one.
3. **Leading edge first.** A moving object stretches: its front accelerates before its back.
4. **Behind glass.** Objects that pass behind glass are blurred and dimmed by it, never clipped.
5. **Motion explains a relationship.** If you cannot say what a movement tells the user, remove it.
6. **Interruptible.** Every animation can reverse from its current state at any moment.
7. **Quiet by default.** Paper does not animate on its own; it only follows what the user does.

### 6.2 Tokens

| Token | Value |
|---|---|
| Durations | micro `90 ms` · small `160 ms` · medium `260 ms` · large `420 ms` · hero `600 ms` |
| Ease in-out | `cubic-bezier(0.65, 0, 0.35, 1)` |
| Ease out | `cubic-bezier(0.33, 1, 0.68, 1)` |
| Ease out with overshoot | `s(u) = 1 + (k+1)(u−1)³ + k(u−1)²`; `k = 1.1` gives `4.5%` overshoot, `k = 0.8` gives `2.4%` |
| Perspective depth | `perspective(180px) translateZ(-4px * strength)`, max tilt `±7°` (`90 ms` ease-out) |

### 6.3 The six studies

| Study | What happens |
|---|---|
| 1. Press *(modern)* | Control face recesses in 3D perspective (`perspective(180px) translateZ(-4px)`) with pointer-aimed tilt (up to `±7°`) over `90 ms` ease-out, darkens toward the contact point (`#253B4B46`), dims its specular glint to `55%`, and sweeps the highlight away from the touch point over `260 ms` ease-out (peaking at `58%`). Draggable panels use `30%` strength (`translateZ(-1.2px)`). |
| 2. Merge and split | Two circles (`48 px`) move from `180 px` apart to `40 px` apart over `1.0 s` (`cubic in-out`), hold `1.2 s`, then separate over `1.0 s`. While moving they pass through a blur (`σ 6.5`) and alpha threshold (`×24, −10`) to form a liquid neck, crossfading to crisp droplets over `0.15 s` at rest. |
| 3. Emerge | A popover starts as a `24 px` circle at the top centre of its button, grows to full size in `0.7 s` (`ease out, k 1.1`) while rising `20 px` clear of the button with a connecting neck, then crossfades (`0.15 s`) to crisp frost as content fades in over `0.35 s`. |
| 4. Stretch | A toggle knob stretches between independent leading (`cubic in-out` of `u × 1.18`) and trailing (`cubic in-out` of `(u − 0.18) ÷ 0.82`) edges over `0.5 s`, while the accent track fills to the leading edge plus `4 px`. |
| 5. Flow | A selection pill (`radius 8`, `white 82%`, accent border `38%`) moves over `0.7 s`: leading edge arrives early (`cubic out` of `u × 1.25`), trailing edge follows late (`cubic in-out` of `(u − 0.2) ÷ 0.8`), and the right edge re-hugs the new row’s text. |
| 6. Pending | The droplet contracts from `150` to `48 px` wide in `0.5 s` (`cubic in-out`) while a `13 px` spinner turns `360°` per `0.8 s`. On completion it expands over `0.5 s` (`ease out, k 0.8`) into success mist (`#C8E6D2` / `#1B5E34`) with a check and ‘Done’. |

### 6.4 Choreography rules

- Stagger siblings by `30–50 ms` and let the leader go first.
- Objects passing behind a glass element are blurred (`~σ 3`) and the glass shows a frosted backing (`white 50%`) while they do.
- On paper, animate only transform and opacity. Geometry (`width`, `height`, `radius`) animates only on droplets, selections, and blobs.
- **Pointer light.** Every glossy, frosted, blurred, or translucent Meniscus surface tracks the pointer (`90 ms` cubic-out follow, `600 ms` cubic-out return to rest). Concentrate the highlight on the hovered control and dim surrounding panel/well rims to `60%`. Passive output surfaces (`data-output-light`, such as the OSD pill and notifications) track pointer entry without taking input, keeping their rim glow off when unhovered. Under reduced motion, keep resting light fixed.
- **Button and panel lighting.** Couple each button’s specular glint to `65%` of its enclosing panel’s `--rim-falloff`. On a thin surface such as the top bar, give buttons `100%` of that light so they read together with the nearby rim.
- **Press depth.** Recede pressed controls `4 px` in 3D perspective (`90 ms` ease-out) and sweep the highlight away from the pressed side over `260 ms` ease-out. Draggable panels depress at `30%` strength (`1.2 px` depth) with tightened shadow (`0 0.7px 3px #12292c24, 0 9.7px 23px #0a26293d`) and a subtle top inset shadow (`inset 0 1px 3px #17313b0b`). A control press does not dip the panel, and the top bar’s background stays fixed.
- **Frost lighting.** Optional Cursor halo (`cursor-halo`) adds a faint `85 px` radial light (`#ffffff24`) where the pointer rests (`90 ms` ease-out entry, `600 ms` ease-out decay). It is off by default and suppressed under reduced motion, reduced transparency, and high contrast.
- **Motion budget.** At most three blobs in a merge at once; run blur-and-threshold only while moving, at half resolution; if frame time exceeds `8 ms`, fall back to a plain morph without a neck.

### 6.5 Reduced motion

Disable pointer light tracking, cursor halo, 3D perspective tilt, and light sweeps. Replace every study with a `120 ms` crossfade (or instant state swap for press fills). The pending state shows a static arc and label instead of spinning.

## 7. Component catalogue

| Component | Material | Shape | Motion & Lighting |
|---|---|---|---|
| Window | ambient glass | `r 14` | none |
| Card / Panel | sea-glass frost | `r 18` | pointer rim + `6 px` edge refraction; `30%` press depth when draggable |
| Sidebar | utility glass | rows hug when selected | slides in with page shift; selection flows |
| Top bar & chips | ambient glass | chips `r 8` | pointer rim (`100%` button light share); active workspace `#EDF6FCAA` / `#124F87` |
| Page, editor | paper | `r 14` | scroll only |
| Tab | paper | notebook tab | active tab fuses to page; reordering flows |
| Primary / Neutral action | droplet (cool mist `#BFD9EB`) | pill (`h ÷ 2`) | coupled specular glint, 3D perspective press (`-4 px`), `260 ms` light sweep |
| Danger action | droplet (rose mist `#EBCCD1`) | pill (`h ÷ 2`) | same droplet optics with `#781C2D` ink |
| Ghost tool button | transparent until hover (`#FFFFFF4D`) | `r 8`, min `30–34 px` | `90 ms` background fade + subtle radial glint |
| Segmented control | `#233B4C15` track + `#F0F6F8D9` thumb | `r 11` track (`4 px` pad), `r 7` thumb | indicator slides over `260 ms cubic-bezier(0.65, 0, 0.35, 1)` |
| Control well | recessed glass (`.edge`) | `r 12` | static `145°` bevel + pointer-reactive rim |
| Slider / Level track | glossy gradient bar + mist thumb | `6 px` pill track, `18 px` circle thumb | `#3584E4 → #2D70C2` fill + top white sheen (`#FFFFFF73`) + `0 1px 2px #2036403A` shadow; thumb glint steers toward pointer within `18 px` and recesses on press |
| Toggle | pill track with droplet knob | pill | stretch (study 4) |
| Checkbox, radio | `r 5` square; circle with droplet dot | — | dot grows from centre |
| Text input | opaque paper (`#F5F7FAF0`) | `r 8`, `1 px #82909C73` | `#3B82F6` border + `2 px #3B82F638` halo on focus (`150 ms`) |
| List and tree rows | utility glass | selection hugs; folder hover full width | selection flows (study 5) |
| Menu, popover | frost | `r 14`, `22×9` nub when anchored | emerges from control (study 3) |
| Tooltip | dark frost | `r 8` | `90 ms` fade with `4 px` rise |
| OSD | frost pill | pill (`40 px` tall, max `480 px`) | slides `8 px` under bar in `160 ms`; passive output light; non-focusable |
| Notification | frost card | `r 14` | passive output light; draggable |
| Dock | sea-glass frost | `r 16`, `7 px` padding, `6 px` gap | pointer rim + `6 px` edge refraction; `40×40 px` tool buttons |
| Dialog | paper over dimmed glass | `r 14`; answer is a droplet | grows from trigger when present |

### 7.1 Shell surfaces *(rshell)*

- **Action buttons.** Use a softly tinted mist face (`#BFD9EB` / `#EBCCD1`) and one moving specular highlight. Give Lock, Log Out, and Apply Wallpaper the same finish, with the danger tone for Log Out. Use one diffuse shadow under the droplet (`σ 2.5, y 1, #20364009`). During a press, recess `4 px` in 3D perspective and darken toward the contact point. Under reduced motion, crossfade the pressed fill in `120 ms`.
- **Dock.** The persistent dock is `16 px`-radius sea-glass frost (`7 px` padding, `6 px` gap). It uses heightened transient frost only when auto-hidden and revealed from the screen edge.
- **On-screen display.** The OSD is a single-line frost pill (`40 px` tall, `radius: h ÷ 2`, hugging its content up to `480 px`) hanging `8 px` under the bar, centred on the bar’s output. Errors use the danger tone (`#EBCCD1` / `#781C2D`) with an icon, never colour alone. It slides out from behind the bar in `160 ms` (`120 ms` crossfade under reduced motion) and takes no keyboard focus or pointer input.
- **Notifications.** Notifications are `14 px`-radius frost cards rather than pills, because they carry multi-line content and dismiss controls.
- **Level controls.** System menu sliders and the OSD level meter share a `6 px` pill track with a `0 1px 2px #2036403A` contact shadow, top-half white sheen (`#FFFFFF73`), and `#3584E4 → #2D70C2` gradient fill over `#0000001A` (high contrast uses a flat fill). Slider thumbs (`18 px` circle) steer their specular glint when the pointer is within `18 px` and recess/shade toward the pressed side. Level groups sit inside `12 px` control wells (`.edge`).
- **Segmented controls.** A single `#F0F6F8D9` indicator (`r 7`) slides across columns over `260 ms cubic-bezier(0.65, 0, 0.35, 1)` (crossfading in `120 ms` under reduced motion).
- **Panels with fields.** Long-lived panels holding inputs (such as Wallpaper or Settings) remain sea-glass frost (`r 18`), use ghost tool buttons (`r 8`, transparent until hover) so glass is never stacked on glass, and render text inputs as opaque `8 px`-radius paper fields (`#F5F7FAF0`).
- **Menu pages.** Sub-pages inside the system menu (such as Settings or Clipboard history) emerge inside the menu’s single frost surface rather than spawning a second overlapping glass window.
- **Greeter.** A paper card (`r 14`) over glass or wallpaper, because users type credentials into it.
- **Workspace drag pane.** While a window is dragged, the strip of workspace miniatures under the bar uses `20%` see-through frost so the dragged window remains visible beneath it, turning solid when transparency is off.
- **Blur.** Blur radius and saturation belong to the compositor (Hyprland’s `decoration:blur`); rshell toggles blur on/off without overriding compositor radii.
- **Edge refraction.** A `6 px` inner band samples the wallpaper up to `3 px` outward along the edge normal with quadratic falloff (`max 51%` opacity), following rounded corners and falling back automatically where a window covers the sample source or under reduced transparency, high contrast, and power saver.
- **Keyboard.** The top bar stays out of Tab order; panels open via compositor shortcuts (`rshell launcher`, `rshell settings`) or direct click.
- **Contrast & measured backdrop.** Where rshell draws the wallpaper and can prove no window overlaps a panel’s blur reach (`3·(size+1)·(2^passes − 1) + 2·2^passes px`, `31 px` at Hyprland defaults), tint opacity adapts to the actual min/max RGB pixels beneath it; otherwise it assumes full black-to-white range so `#263239` / `#2E3436` ink holds `4.5:1` contrast.
- **Corners.** Inner elements follow the concentric rule (`outer_radius − padding`) with a `6 px` minimum (`16 px` panel padding yields `6 px` or `12 px` wells).

## 8. Accessibility and fallbacks

- **Contrast:** text on glass and droplets must hold `4.5:1` against the worst backdrop (`#173E59` on `#BFD9EB` achieves `7.7:1`).
- **Focus:** `2 px` solid accent outline (`#1769B2` / `#3584E4`) with a `3 px` offset on buttons/controls; `#3B82F6` border + `2 px #3B82F638` halo on paper inputs.
- **Targets:** minimum `28 px`, `30–32 px` preferred.
- **Modes:** reduced transparency, reduced motion, high contrast (`defined-edges`), and power saver map directly to section 2.4 and section 6.5.
- **Colour is never the only signal:** selection also hugs and uses semibold (`600`) weight; errors also carry an icon.
- **Keyboard & assistive technology:** every interactive control is Tab-reachable, activates on Enter/Space, dismisses transient frost on Escape, and exposes role, name, and state.

## 9. Building Meniscus in Rust + GPUI

### 9.1 Ownership and dependency rules

Define immutable typed theme tokens (`colors`, `geometry`, `materials`, `typography`, `motion`) independently of GPUI in `meniscus-gpui`. GPUI view entities own interactive state, pointer coordinates, press/animation tasks, and focus handles; domain structs and `resolve_theme(ThemePreferences)` remain pure Rust. Keep `meniscus-gpui`’s public API small and validate it in both the standalone launcher and `rshell`.

### 9.2 Surfaces, compositor and rendering

| Meniscus element | GPUI implementation and verification |
|---|---|
| Sea-glass / utility glass | Draw translucent base tint, aqua wash, specular rim, and content in GPUI. Background blur and wallpaper edge refraction rely on compositor / wallpaper-layer integration. |
| Control well (`.edge`) | Opaque-feeling recessed container (`r 12`, `#E8F2F63D`) with static diagonal bevel and pointer-tracked rim. |
| Paper & paper fields | Opaque GPUI surface (`#FFFEFC` or `#F5F7FAF0`) with exact neutral edge, radius (`14 px` / `8 px`), and two-stage shadow tokens. |
| Droplet | Borderless mist pill (`#BFD9EB` / `#EBCCD1`) with coupled specular highlight, 3D perspective press (`translateZ(-4px)` + tilt), and `260 ms` light sweep. |
| Frost | Short-lived GPUI overlay/entity with focus scope, anchor geometry, and solid fallback. Dismisses on Escape and restores prior focus. |
| Selection / row | Stable result IDs, sliding or hugging selection backdrop, semibold label, keyboard dispatch, and scroll-to-selection. |
| Motion & pointer light | Driven by entity-held pointer coordinates and interruptible `90 ms` / `260 ms` / `600 ms` tasks, collapsing cleanly under `reduced_motion`. |

### 9.3 Interaction contract

Use GPUI focus handles and key contexts. Preserve standard text input, IME composition, selection, and clipboard behavior inside paper fields. Dismissed overlays must stop receiving input and restore compositor/window focus cleanly.

### 9.4 Token source and portability

Maintain typed Rust token tables as the canonical compile-time source, with optional runtime overrides via a validated `tokens.toml` manifest in `rshell`. No Qt, QML, or JavaScript runtime is required.

### 9.5 Release gates and performance

Verify light/dark backdrops, `4/3` and `5/3` fractional scales, blur disabled, high contrast (`defined-edges`), reduced transparency, reduced motion, and user fonts. Acceptance requires keyboard navigation tests, assistive metadata, focus cleanup, and measured cold-start and input latency on hardware.

## 10. Do and don’t

**Do**
- Decide the material from the attention rule before choosing colours.
- Keep droplets borderless cool-mist pills (`#BFD9EB` / `#EBCCD1`) and let one primary action lead each view.
- Use opaque paper (`#FFFEFC` / `#F5F7FAF0`) for anything people read or type into for minutes.
- Couple button specular highlights to their enclosing panel rim, and dim surrounding rims on button hover.
- Keep layout geometry identical across all accessibility and power-saver fallbacks.

**Don’t**
- Don’t make working surfaces or text inputs translucent.
- Don’t use saturated `#3584E4` fills for droplets—reserve saturated blue for active slider tracks, workspace indicators, and focus rings.
- Don’t stack glass on glass without an inset well or transient frost boundary, or paper on paper without a shadow.
- Don’t animate paper for decoration, and don’t rely on compositor blur being available.

## 11. Open questions and next steps

1. **Name.** ‘Meniscus’ remains a working title.
2. **Dark theme.** Define dark-mode sea-glass and paper tokens while verifying contrast targets.
3. **App accent hues.** Standardize per-app accent tokens while keeping semantic danger, success, and warning fixed.
4. **Reference implementation.** Complete `meniscus-gpui` theme resolution (`ThemePreferences` → `ResolvedTheme`), core surfaces (`PaperSurface`, `GlassSurface`, `ControlWell`), and interactive controls (`DropletButton`, `PaperField`, `Slider`, `SegmentedControl`, `SelectableRow`).

## Appendix A: Reference Specimens

| File | Contents | Role |
|---|---|---|
| `modern-controls-preview.html` | Side-by-side comparison of legacy (`Previous Meniscus`) vs. canonical (`Meniscus`) surfaces, lighting, 3D press physics, sliders, segmented controls, and edge refraction | Canonical visual and interaction reference |
| `meniscus_1_foundations.svg` | Attention rule, shape taxonomy, base color/spacing scales | Historical foundation reference |
| `meniscus_2_components.svg` | Component anatomy and layout proportions | Historical component reference |
| `meniscus_3_motion.svg` | Merge, emerge, stretch, flow, and pending timing curves | Motion curve reference |

## Appendix B: Migration Status

| Status | Meaning |
|---|---|
| Preserved | Attention/material taxonomy, paper/utility-glass hierarchy, concentric geometry, and merge/emerge/stretch/flow motion studies. |
| Superseded | Legacy warm `#FAFAF9` glass tints, static `1 px` black/white glass borders, 8-layer caustic/glint/refraction-ring droplets, squash-and-stretch button press, and Qt Quick prototypes. |
| Canonical (v1.0) | Ice-slate sea-glass (`#E7EEF2C9` + `135°` aqua wash), pointer-reactive specular rims, `6 px` edge refraction, `12 px` control wells, borderless `#BFD9EB` / `#EBCCD1` mist droplets with 3D perspective press, glossy `#3584E4 → #2D70C2` gradient tracks, and pure-Rust GPUI tokens. |