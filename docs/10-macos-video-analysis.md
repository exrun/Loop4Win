# Loop demo assets — interaction + visual style analysis

Scope: `MrKai77/Loop (assets/graphics)` (read-only). Cross-referenced against the macOS
source in the same repo (`MrKai77/Loop\Loop\...`, authoritative for logic + constants) and
against the Windows-native port in this repository (for gap analysis).
Extraction: ffmpeg (`imageio_ffmpeg` v9.0.2), frames @2 fps -> 5x5 contact sheets with
timestamps, plus 25 fps frame sequences (920 px wide) for motion tracking and native-resolution
crops for measurement. Temporary analysis frames/sheets were kept outside the repository.

---

## 0. CRITICAL FINDING — read this first

Only **three** of the nine assets show real Loop UI at readable quality:

| Asset | Content quality |
|---|---|
| `Radial Menu Theming.mp4` | **Sharp.** macOS settings pane "Radial Menu" + live preview of the ring |
| `Preview Theming.mov` | **Sharp.** macOS settings pane "Preview" + live preview of the preview card |
| `Stash.mp4` | **Sharp.** Real window + **the only sharp render of the radial ring** (Ø ≈ 100 pt) + edge peek/reveal |
| `Classic.png` | Sharp. macOS app icon (977x977, RGBA) |
| `Radial Menu.mp4`, `Preview.mp4`, `Cycles.mp4`, `Keyboard Shortcuts.mp4` | **Heavily blurred / frame-blended.** Visible: a dark, backdrop-blurred rounded rectangle (Loop's *preview card*) animating between window-target frames, a ~20 pt rounded-square **click indicator**, and (in Keyboard Shortcuts) a bottom-centre **key-hint HUD pill**. No ring, no icons, no sector highlight, no accent colour is recoverable. |
| `loop_demo.gif` | Same blurring; 2–4 overlapping cards over wallpaper, 2 stitched scenes |

Proof that the ring/glyphs are absent from the four full-screen demos (not just small):
* Saturation scan over the whole clip: `Radial Menu.mp4` has **0.0000 saturated pixels in every
  frame** (accent-coloured UI would be saturated); the others' saturation is explained by the
  wallpaper paintings.
* 8x8 block gradient map of `Radial Menu.mp4` @1.0 s: interior of the card = `|grad| 0.0–0.4`
  (i.e. a perfectly flat, blurred surface). Nothing is drawn inside it.
* `Radial Menu.mp4` and `Preview.mp4` share the identical "home" card
  `x 0.261–0.730, y 0.111–0.681`, and frame-to-frame double exposure everywhere -> the clips were
  re-encoded (`encoder=Lavf63.1.102` on **all** 7 videos) after blurring/frame-blending.

Consequence: the *interaction logic* below is reconstructed from (a) the measurable card motion and
(b) the macOS source; the *style* from the sharp assets + source constants. Anything I could not
see is marked **[not observable]**.

Note: the **rounded-square outline marker** (~20 pt, white hairline + soft shadow, e.g. Radial
Menu.mp4 0.0–1.0 s, 8.0–9.0 s; Keyboard Shortcuts.mp4 2.0 s, 4.0 s; Stash.mp4) and the
**pink/blue gradient backdrop** of `Stash.mp4` are almost certainly **Screen Studio recording
chrome** (its default gradient background + rounded-square click effect), not Loop UI. Do **not**
port either to Windows.

---

## 1. Asset metadata

| File | Container | Res | pt size | fps | Duration | Frames @2fps |
|---|---|---|---|---|---|---|
| Radial Menu.mp4 | mp4 h264 High yuv420p | 3680x2304 | 1840x1152 @2x | 60 | 9.47 s | 19 |
| Preview.mp4 | mp4 h264 | 3680x2304 | 1840x1152 | 60 | 16.25 s | 33 |
| Cycles.mp4 | mp4 h264 | 3680x2304 | 1840x1152 | 60 | 6.13 s | 12 |
| Keyboard Shortcuts.mp4 | mp4 h264 | 3680x2304 | 1840x1152 | 60 | 24.15 s | 48 |
| Stash.mp4 | mp4 h264 | 3024x1964 | 1512x982 @2x | 60 | 6.17 s | 12 |
| Radial Menu Theming.mp4 | mp4 h264 | 1924x1472 | 962x736 @2x (settings window only) | 60 | 26.78 s | 54 |
| Preview Theming.mov | mov h264 | 1924x1472 | 962x736 @2x | 60 | 35.93 s | 72 |
| loop_demo.gif | gif89a, gifski, loop=0 | 1267x713 | - | ~24 (40–50 ms/frame) | 10.00 s | 239 total |
| Classic.png | png rgba | 977x977 | - | - | still | - |

Timing resolution: the 60 fps files show frame blending, so treat all timings as ±1 frame / ±0.25 s.

---

## 2. Per-demo analysis

### 2.1 Radial Menu.mp4 (9.47 s) — open / move / select / release

**Interaction logic shown**
* 0.0–1.0 s: rest state. Dark translucent card at `x 0.261–0.730, y 0.111–0.681`
  (= 47% x 57% of the display, the target window's frame) + the click indicator at its centre.
* 1.44 s: card snaps to nearly full-bleed (`0.957 x 0.931`) — the maximised target frame.
* 1.5–8.0 s: card jumps between a **discrete grid of target frames**; measured bounding boxes:
  widths ∈ {0.313, 0.470, 0.635, 0.957} of display width, heights ∈ {0.292, 0.458, 0.569, 0.931},
  origins on a {0.0, 0.26, 0.34, 0.51, 0.67} grid -> 1/3, 1/2, 2/3, top/bottom half, full-screen
  targets. Each transition resolves within ≤ 0.5 s (e.g. 1.44 s full -> 1.92 s right-half ->
  2.40 s quarter).
* 8.16 s: mid-transition frame (`0.635 x 0.667`) — the card is *interpolating*, not teleporting.
* 8.6–9.1 s: returns to the home card (release / cancel).

Matches the source: the mouse position relative to the loop origin selects the action while the
trigger is held (`MouseInteractionObserver.swift:115-169`): radius threshold
`directionalActionDistance (50 pt) − radialMenuThickness` (line 14 + 138) switches to the
directional slots, `noActionDistance = 10 pt` (line 15) keeps the **centre slot**, and `angle`
picks the sector (`index = (angle + halfSpan)/span`, line 147). Left click advances cycles
(lines 85-90 + 218-245, HID-only source check). Escape / trigger release closes
(`KeybindResolver.swift:92-107`), and the action is applied on release.
The menu follows the cursor position at open time (`RadialMenuController.swift:45-67`), is a
borderless non-activating panel at `.screenSaver` level, `ignoresMouseEvents`, `hasShadow = false`
(lines 52-60) — i.e. **the OS draws no window shadow; the only shadow is the SwiftUI one**.

**Visual style [ring/glyphs not observable here]** — see 2.5 for the only sharp ring render and
§3 / §4 for the authoritative constants.

### 2.2 Preview.mp4 (16.25 s) — preview card following every target frame

**Interaction logic shown**: the same card, but the emphasis is the *card itself* moving through
the action set. Notable timestamps: 0.0–1.0 home card; 1.44 expansion; 1.92–2.40 bottom-right
quarter (`0.513–0.983, 0.514–0.972`); 2.88 full-height right half; 3.36 top-right quarter;
5.28–5.76 wide (`0.957 x 0.611`); 6.24–6.72 and 8.16–9.12 full screen;
9.60–10.08 left third (`0.000–0.322`); 11.04–11.52 top-right third; 12.48 centre third
(`0.339–0.652`); 12.96–14.88 centre full-height half; 15.36 shrinking; 15.84 home again.
So: **the preview is visible only while Loop is open** and always equals the padded target frame,
animating between them (`PreviewViewModel.swift:36-88`, `PreviewView.swift:50-60`).

**Visual style (card)**: dark translucent fill, corners clearly rounded, soft shadow bleeding onto
the wallpaper, heavy backdrop blur of the wallpaper through the card even at 15% fill — i.e. the
card is a *material*, not a flat tint. Edge is a crisp hairline; no accent border visible in this
clip (border thickness 0 or 4 pt at low contrast).

### 2.3 Cycles.mp4 (6.13 s) — left-click cycling

**Interaction logic shown**: the card steps through a repeating cycle of 1/3 x 1/2 tiles at a
regular **cadence of ≈ 0.45–0.50 s per step** (one left-click each):
0.0 centre-third (`0.339–0.652, 0.139–0.611`) -> 0.96 left third -> 1.44 centre-top third ->
1.92–2.40 right third -> 2.88 bottom-left third -> 3.36 centre-bottom -> 3.84–4.32 bottom-right
-> 4.80–5.76 back to centre. Window size constant `0.313 x 0.458` (1/3 x 1/2).
This is exactly `advanceSelectedAction()` on `.leftMouseDown`
(`MouseInteractionObserver.swift:85-90, 218-245`) with `canSelectNextCycleitem()` gating.
**Visual style**: identical card; no additional chrome (no counter/label) is rendered.

### 2.4 Keyboard Shortcuts.mp4 (24.15 s) — key-hint HUD over the same flow

**Interaction logic shown**: card motion as in 2.2 (e.g. 1.44–4.80 s thirds/quarters; 5.28 s
`0.643 x 0.667`; 7.20–8.16 s `0.852 x 0.847`; 12.0–16.32 s full-width slabs; 17.28–20.64 s
full-height columns; 21.12–21.60 wide; 22.08–24.0 home). **Additionally a persistent HUD pill**
is present in *every* frame.
* Measured position (time-averaged over the clip, so only persistent UI survives):
  `x 0.413–0.592` of width, `y 0.943–0.984` of height -> ≈ **330 x 47 pt**, horizontally centred,
  ~13 pt above the bottom edge (at 1840x1152 pt).
* Contains **5 rounded keycap chips** in a row: two modifier/key chips (wider, e.g. "⌃⌥ + key"),
  then three hint chips; end chip has the accent tint (visible as the single saturated blue/purple
  chip in the sheets at e.g. 0.5 s, 6.0 s, 12.5 s, 22.0 s).
* The HUD is **persistent for the whole 24 s** (verified by time-averaging) -> it is a
  "trigger held" affordance, shown while Loop is open, not a toast.
* Text inside is **unreadable** (blurred) **[not observable]** — chip widths suggest
  `<mod><mod> key | hint | hint | hint | ?`.

**Visual style**: dark translucent pill, modest corner radius, hairline separation between chips,
chip fill slightly lighter than pill fill, one accent-tinted chip. This is the only overlay element
in the demos that Loop does **not** implement in the macOS source I could find (no
`HUD`/`Keycap` overlay view matched in the repo) -> treat it as a **demo/marketing affordance**,
and a good optional feature for Windows.

### 2.5 Stash.mp4 (6.17 s) — stash, edge peek, reveal  (SHARP, high value)

**Interaction logic shown**
* 0.0–0.5 s: window card (with macOS window shadow) centred, `x ≈ 0.26–0.73, y ≈ 0.29–0.73`.
* 1.0 s: **radial ring shown around the cursor** (sharp!) — the only clean ring render in the set.
* 1.5–3.5 s: window stashed off-screen; at 2.5 s only a **sliver (~20 pt) remains at the right
  screen edge** -> matches `stashedWindowVisiblePadding = 20` (`Defaults+Extensions.swift:58`).
* 3.84–4.80 s: window **revealed** at right (`x 0.513–0.983, y 0.014–0.959`) — i.e. mouse approach
  at the edge reveals it (`StashManager.swift:303+`, debounce 0.05 s / throttle 0.1 s, lines 59-62,
  one revealed window per desktop, lines 311-323, animated when `animateStashedWindows` = true).
* 5.28–5.76 s: hidden again (sliver only).

**Radial ring measurements** (frame @1.0 s, 1512x982 pt @2x; least-squares circle fit + radial
luminance profile):
* Ring centre = cursor position; **outer radius ≈ 98 px = 49 pt** -> Ø ≈ 100 pt (matches
  `radialMenuSize = 100`, `RadialMenuView.swift:18`).
* **Visible translucent band ≈ 70–98 px radius, thickness ≈ 28–30 px ≈ 14–15 pt**
  (measured band; the shipped default is `radialMenuThickness = 22`, so the promo used a thinner
  setting, ~14–16 px).
* Colour: ring band RGB ≈ (118, 89, 110) over backdrop ≈ (160, 127, 151) -> **≈ 0.72x
  multiply / ~27% black, i.e. a dark translucent glass band**, neutral (no accent) because the
  selected action ("stash") shows no direction-selector sector.
* Interior of the ring is **not filled** (luminance inside 143–147 vs wallpaper 146.8).
* **Shadow**: soft halo extending ~40 px (≈ 20 pt) outside the ring; half-max at ~10 pt ->
  consistent with `.shadow(color: .black.opacity(0.2), radius: 10)` (`RadialMenuView.swift:92`)
  / `.shadow(radius: 10)` pre-Tahoe (line 111).
* Cursor: the **native macOS arrow** is drawn on top, unscaled — Loop does not replace the cursor.

### 2.6 Radial Menu Theming.mp4 (26.78 s) — the ring's shape parameters (SHARP)

**What is on screen**: macOS settings window (glass/vibrancy, amber-tinted because the accent is
sampled from the wallpaper), title "Radial Menu", rows:
`Radial menu [toggle, ON]`, `Corner radius [30 px]`, `Thickness [10 px]`, each slider with a
rounded track, accent fill, circular knob, and the value in a pill in tabular digits
(right side, right-aligned). Right 60% of the window = a **live preview**: a heavily blurred
wallpaper with the ring drawn on top.

**Timeline**
* 0.0–2.0 s: Corner radius 30 px, Thickness 10 px -> ring is a **rounded square outline**
  (squircle, clearly visible corners), stroke ≈ 10 pt, outer Ø ≈ 77–100 pt.
* 3.0–4.0 s: Corner radius dragged 30 -> 38 -> 50 px; the shape **morphs squircle → circle**
  (threshold in code: circle when `cornerRadius >= radialMenuSize/2 − 2` = 48,
  `RadialMenuView.swift:139, 161, 181`).
* 5.0–8.0 s: Thickness dragged 10 -> 21 -> 35 px -> the ring thickens until it reads as a filled
  squircle (the `shouldFillRadialMenu` look, `RadialMenuView.swift:135`).
* 8.5–12.0 s: Thickness back to 1 px (ring almost disappears) and up again.
* 13.0–20.0 s: repeat sweep (corner radius 38 -> 30 -> 31; thickness 10 -> 35 -> 1 -> 31).
* 20.0–26.5 s: settles at 30 px / 10 px, squircle restored.

**Style facts visible**: the ring body is a *neutral, dark translucent glass* (not an accent
fill) — in Tahoe the glass is tinted at only `accent.opacity(0.025)`
(`RadialMenuView.swift:56-59`); the accent gradient appears **only in the selected sector**.
Edges have a subtle inner highlight (0.5 pt, white→clear→white gradient mask, lines 63-82).
No hard drop shadow is visible in the settings preview.

### 2.7 Preview Theming.mov (35.93 s) — the preview card's parameters (SHARP)

**What is on screen**: settings window (blue-teal tint), title "Preview", rows
`Show preview when looping [toggle ON]`, `Padding [0 → 20 px]`, `Corner radius [4 px]`,
`Border thickness [4 px]`. Right side: live preview card over a blurred wallpaper.

**Timeline / measured values**
* 0.0–1.5 s: Padding **0 px** (slider at minimum), Corner radius 4 px, Border thickness 4 px.
* 2.0–4.0 s: Padding dragged 0 -> 20 px (value pill reads 20 px at 4.0 s; slider track fully
  accent-filled). The card visibly shrinks away from the target frame by the padding.
* 6.0–8.5 s: Corner radius 0 -> 11 -> 20 px — corners visibly round off.
* 10.0–12.0 s: Border thickness 1 -> 14 -> 20 px. At **t = 11.5 s**: the accent border measures
  **20 px = 10 pt** thick and its colour is **RGB(209, 131, 85) ≈ #D18355** (wallpaper-sampled
  warm orange) — measured on the mid row (two runs of exactly 20 px, one per side).
* 13–35 s: further sweeps of padding / corner radius / border thickness.

**Card material** (visible + confirmed by `PreviewView.swift:63-110`):
* Fill: dark translucent — either `system` style = **black @ 15%** (`PreviewView.swift:66-67`,
  already mirrored on Windows as `PREVIEW_SYSTEM_BACKGROUND_ALPHA = 0.15`) or `custom` =
  `NSVisualEffectView(.hudWindow, .behindWindow)` **backdrop blur** + accent gradient at
  `previewBackgroundAccentOpacity` (default 0.10) (lines 69-84).
* Border: a **1 pt `.quinary` hairline** (line 89-90) *plus* the accent-gradient stroke of
  `previewBorderThickness` (lines 92-105) — a double stroke; the accent stroke carries
  `.shadow(color: .black.opacity(0.2), radius: 10)` (line 106).
* Geometry: `.padding(previewPadding + previewBorderThickness / 2)` (line 108) — the card is the
  target frame inset by padding, the stroke is centred on that outline.
* Corner radius: `previewCornerRadius` (0…25) or, on macOS 26 with
  `previewUseWindowCornerRadius`, the target window's own radii (fallback 16 pt), inset by
  padding (lines 28-48).

### 2.8 loop_demo.gif (1267x713, 239 frames, 10.0 s, gifski, infinite loop)

**Content**: 2–4 **overlapping dark translucent cards** at 0.0 s over a painting wallpaper; the
cards resize/swap; at 4.0 s one large card dominates; 5.2 s two cards; from ~6.5 s a *second*
scene (different painting, two cards). It reads as the "many windows, one preview at a time"
storyboard used in the README (`README.md:17`), i.e. the same preview card material as 2.2 but
with several windows visible. Blurred like the other full-screen clips; no ring visible.
**Style**: dark translucent, blurred-behind cards, ~6–8 pt corner radius at this scale, no accent
border, soft shadow; cards overlap and the topmost is the active one.

### 2.9 Classic.png (977x977 RGBA) — icon

Blue squircle (superellipse) with a vertical indigo→slate gradient, a **ring** (thick light-grey
annulus, inner hole blue) centred, and a **white glow wedge at 12 o'clock that brightens the ring
segment there** — the "selected sector" motif, abstracted. Drop shadow + soft outer glow, big
corner radius (~215 px ≈ 22% of side). This is the canonical "ring + lit sector" brand mark:
the radial menu literally renders the same idea.

---

## 3. Unified art style across the demos

1. **One accent, two stops, one direction.** Every accented surface is a `LinearGradient`
   colour1 → colour2 from **topLeading to bottomTrailing** (`RadialMenuView.swift:120-130`,
   `PreviewView.swift:73-82` and `92-105`, `Preview.swift`-side border, the toggle in the settings
   panes, the slider fills, the app icon). `color2` is either the second wallpaper colour or
   `color1` blended 50% with black (`AccentColorController.swift:50-66`), so the gradient is
   "same hue, deeper". No flat accent fills anywhere.
2. **Accent comes from the wallpaper** (`accentColorMode: system | wallpaper | custom`,
   `AccentColorConfiguration.swift:61-80`). Visible in the demos: the theming panes are amber
   (`#D18355`) over a warm painting and blue-teal over a cool one — the chrome tints itself to the
   desktop. Wallpaper mode is refreshed **whenever Loop opens**
   (`LoopManager.swift:405-408`).
3. **Dark translucent glass, not opaque chrome.** Rings, cards, buttons, keycaps: black/white at
   low alpha over a **backdrop blur** (`hudWindow` material pre-Tahoe / Liquid Glass on 26,
   `RadialMenuView.swift:56-59, 99`; `PreviewView.swift:69`; `RadialMenuActionsGuide.swift:116`).
   Measured: preview `system` fill = black @15%; ring glass ≈ 27% darkening of the blurred
   backdrop; menu pill ≈ 60–70% black.
4. **Hairlines, not borders.** 1 pt `.quinary` inner stroke on the preview, 0.5 pt inner highlight
   on the ring (Tahoe), 2 pt `.quinary` ring outlines pre-Tahoe, 1 pt `.quinary` on
   `Stroke`s — plus a single **soft shadow: black @ 0.2, radius 10** everywhere
   (`RadialMenuView.swift:92`, `PreviewView.swift:106`, `RadialMenuActionsGuide.swift:77` radius 8).
5. **Roundness scale.** Ring Ø 100 pt, thickness 14–22 pt, corner radius 30–50 pt (50 = circle);
   card radius 0–25 pt (default 10, or the target window's own); guide buttons radius 12 pt
   (`RadialMenuActionsGuide.swift:37`); keycaps ≈ 6–8 pt; app icon ≈ 22% of side.
   Everything is a continuous-radius-ish concentric curve.
6. **Spacing.** Ring occupies a 180x180 pt panel (100 + 2x40 padding, `RadialMenuView.swift:36`,
   `RadialMenuController.swift:37`); guide buttons 30x30 pt on a 200 pt circle
   (`RadialMenuActionsGuide.swift:78, 105`); preview inset by padding (0–20) + border/2.
7. **Typography.** SF Pro. Values in numeric **pills** with tabular digits (`30 px`, `20 px`,
   `18 px`) right-aligned in the row; labels secondary, sentence case; the ring's centre glyph is
   an SF Symbol at **20 pt bold** in `color1` (`RadialMenuView.swift:203-205`), with
   `symbolEffect(.replace)` + `.drawOn` at 2x speed on Tahoe (lines 196-197).
8. **Motion (all presets, `AnimationConfiguration.swift`).** Five user-selectable presets —
   Fluid / Relaxed / Snappy (default) / Brisk / Instant (lines 14-18, 46):
   * preview window: `timingCurve(0.22, 1, 0.47, 1, 0.25 s)` snappy; fluid
     `(0, 0.26, 0.45, 1, 0.325)`; relaxed `(0.15, 0.8, 0.46, 1, 0.30)`; brisk
     `(0.25, 1, 0.48, 1, 0.15)`; instant = none (lines 37-50).
   * ring size on action change: `easeOut 0.2 s` (0.15 brisk / 0.1 instant, lines 54-67).
   * ring angle: `timingCurve(0.22, 1, 0.36, 1, 0.2 s)` (lines 69-75).
   * ring appearance: **0.1 s in, 0.15 s out**, `.scale(1.25) + opacity` combined transition,
     with the shadow delayed 0.05 s on open and trimmed 0.05 s on close
     (`RadialMenuView.swift:41, 87`; `RadialMenuController.swift:42, 66`;
     `RadialMenuViewModel.swift:105-123`); `scaleEffect(0.85)` when the fill mode is active
     (`RadialMenuView.swift:93`).
   * preview: 0.4 s grace period before the window is ordered out
     (`PreviewController.swift` close task) with a 120 ms hide deadline on the Windows side.
   * overall feel: **sub-300 ms, strongly front-loaded (expo-out-like) curves, no bounce**.
9. **Feedback is always two-channel**: selected sector = accent gradient **and** a 5% scale-up of
   the ring / guide button (`RadialMenuActionsGuide.swift:123` `scaleEffect(isActive ? 1.05 : 0.95)`).
10. **The pointer is never replaced**, never scaled, and never hidden — the demos all show the
    native arrow (Stash.mp4 1.0 s crop).

---

## 4. Recommendations for the Windows port (priority-ordered)

Context: `crates/loop-win` already reproduces the macOS *geometry* exactly
(`overlay.rs:47-59`: window 180, outer radius 90, thickness 22, preview padding 10, radius 10,
border 4, accent opacity 0.1) and has a software-rendered ring + card with sheen/shadow/gloss
(`render_radial.rs`, `render_preview.rs`). So the gaps are **material, gradient, motion and
theming**, not layout.

### P0 — high impact, low effort

1. **Two-stop accent gradient everywhere** (biggest single visual delta).
   `StyleSnapshot` carries one `accent: u32` (`overlay.rs:220`); macOS paints
   `color1 → color2` topLeading→bottomTrailing on the ring, the selected sector, the preview
   border and the preview tint (`RadialMenuView.swift:117-131`, `PreviewView.swift:73-82, 92-105`).
   Add `accent2` to the snapshot (loop-app `settings/theme.rs:12-24` currently derives one colour
   from the system accent) and reuse the existing `linear_shader` in `render_preview.rs`.
   ~1 day.
2. **Preview double stroke**: add the 1 pt `.quinary` hairline *inside* the accent border
   (`PreviewView.swift:89-90`). Very cheap; removes the "flat sticker" look.
3. **Ring fill semantics**: the accent should fill **only the ±22.5° sector**
   (`DirectionSelector*Segment.swift`, `SECTOR_HALF_SPAN_DEG` already in `render_radial.rs:34`),
   and the **whole ring** only when the centre slot / a "fill" action is selected, *with the
   0.85 scale-down* (`RadialMenuView.swift:93, 135`). Check `render_radial.rs` currently paints a
   neutral annulus + accent glow; converting to a gradient wedge + optional whole-ring fill is the
   single most recognisable Loop frame.
4. **Tahoe inner highlight**: 0.5 pt stroke masked by a white→clear→white gradient
   (`RadialMenuView.swift:63-82`) — approximate with two 1 px gradient strokes (bright top-left,
   dim bottom-right) inside the ring band. Cheap, sells "glass".
5. **Appearance/disappearance tween**: 0.1 s in / 0.15 s out, scale 1.25→1.0 + fade, shadow
   delayed 0.05 s (`RadialMenuViewModel.swift:105-123`). `overlay.rs` currently just shows/hides
   (`overlay.rs:456-494`, 8 ms tick at line 369 already exists) — add an alpha+scale ramp in that
   tick. ~1 day, large perceived polish.
6. **Preview frame interpolation**: tween the card frame between target frames with the snappy
   curve `timingCurve(0.22, 1, 0.47, 1, 0.25 s)` (`AnimationConfiguration.swift:44`); without it
   the card teleports while macOS glides. Also confirm the "grows from
   ScreenCenter / RadialMenu / ActionCenter" starting frame is animated, not snapped
   (`PreviewViewModel.swift:104-140`).
7. **Squircle ring**: the Corner radius slider exists in the UI (`settings/tabs/radial.rs:24`) but
   `StyleSnapshot` has no corner-radius field and `render_radial.rs` draws a circle only. Add
   `radial_corner_radius` (range 30…50, 50 ⇒ circle at `>= size/2 − 2`
   `RadialMenuView.swift:139`) and render `RoundedRect(cr) ± thickness` with the two gradient
   stops. Matches the exact morph shown in Radial Menu Theming 3.0–4.0 s.

### P1 — medium effort, high payoff

8. **Key-hint HUD pill** (Keyboard Shortcuts.mp4, every frame): 330 x 47 pt, bottom-centre,
   ~13 pt from the screen edge, dark translucent pill containing 5 rounded keycap chips, one
   accent-tinted. Not present in the macOS repo source → it is a demo/marketing affordance, but on
   Windows it is *cheap* (a second tiny layered window or a region of the existing overlay) and it
   is the thing newcomers ask for ("what key do I press?"). Only show while Loop is open.
   Chip content suggestion: `<trigger mods> <key> | cycle | move | release | esc`.
9. **Live preview panes in egui settings**: both Theming demos are essentially "drag slider, watch
   the ring/card morph". `loop-app/src/settings/tabs/radial.rs` and `preview.rs` have all the
   values; render a 1:1 preview using the same `render_radial`/`render_preview` software renderers
   into an `egui::TextureHandle` (they already output premultiplied BGRA). Highest
   "looks like the real product" per unit effort.
10. **Settings row styling parity**: label left, **value pill** right with tabular digits
    (`30 px`, `20 px`), accent-filled slider track with circular knob, rounded-section grouping
    (~12 pt radius), accent toggle switch, section header + a collapse chip in the title bar.
    `settings/theme.rs` already sets `selection.stroke` to white; extend it to fill slider tracks
    and toggles with the accent gradient.
11. **Blur substitute for the preview card.** macOS gets a real backdrop blur
    (`PreviewView.swift:69`); `render_preview.rs:33-48` logs-and-ignores `previewBackgroundEnableBlur`
    (docs/09 U-11). Options, cheapest first: (a) keep the 15% black + add a 2–3% white vertical
    gloss (already there) **and** a subtle 4–6 pt "frosted" edge vignette; (b) grab a downscaled
    desktop snapshot behind the card (BitBlt of the screen region before showing the card, box-blur
    8–12 px, cache per open, refresh on move) and composite it into the alpha buffer; (c) only if
    you accept dropping `WS_EX_LAYERED`: DWM acrylic/blur-behind on a non-layered window. (b)
    reproduces the demo look best without giving up click-through.
12. **Expose the 5 animation presets** (Fluid / Relaxed / Snappy / Brisk / Instant) with the exact
    curves of `AnimationConfiguration.swift:37-79`. ~50 lines, immediately makes the port feel
    "the same" as the macOS app, and gives users an escape hatch if a tween feels slow.

### P2 — nice to have

13. **Wallpaper accent sampling** (`AccentColorController.swift:44-74`): `loop-app` takes the
    accent from Windows' system accent only. A cheap approximation — average/saturation-weight the
    current desktop wallpaper in 2 clusters — reproduces the strongest brand cue ("chrome tints
    itself"). Refresh on loop-open like macOS (`LoopManager.swift:405-408`), throttled.
14. **Stash peek parity**: keep the 20 pt visible sliver default, 0.05 s mouse debounce / 0.1 s
    throttle, one revealed window per desktop, and animate the slide
    (`StashManager.swift:59-62, 311-323`; `Defaults+Extensions.swift:57-59`). Verify
    `daemon/stash.rs` matches; the reveal slide is the visible part in Stash.mp4 3.84–4.80 s.
15. **Centre glyph weight**: 20 pt bold, accent `color1`, drawn *behind* nothing (it sits in the
    ring hole, centred) with a short `.replace`/`.drawOn` transition. Windows draws geometric
    glyphs (no font files) — match optical size 20 pt and stroke ≈ 2 pt so the ring reads the same.
16. **Do not port**: the Screen Studio rounded-square click indicator, the pink/blue gradient
    recording backdrop, and the drop shadows on the ring's *panel window* (macOS explicitly sets
    `hasShadow = false`; `RadialMenuController.swift:56`). Also do not hide or restyle the Windows
    cursor — macOS keeps the native arrow.

### Windows-specific adaptations worth making

* Panel flags: mirror `RadialMenuController.swift:52-60` with
  `WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT`, `screenSaver`-class
  topmost, and no DWM frame; do not let DWM add a drop shadow (the only shadow should be the
  rendered 0.2/10 pt one).
* 15% black `system` preview style matches macOS exactly — keep the default as `System` so the
  out-of-box look is the same; offer `Custom` (accent tint + faux blur) as the showcase option.
* Windows users expect it to work over Task View / snap layouts: keep the preview frame *outside*
  Windows' snap assist by using the overlay, not a real window (already the case).
* Scale: all macOS values are points; `dpi.rs` exists — make sure ring thickness, corner radii and
  the 1 pt hairlines are DPI-scaled (at 150% the 0.5 pt Tahoe highlight must stay >= 1 px).

---

## 5. Where the truth lives (for follow-up work)

* Ring render + geometry: `Loop\Window Action Indicators\Radial Menu\RadialMenuView.swift`
  (size 100 @18, padding 40 @36, glass @56-59, inner border @63-82, gradient @117-131, selector
  mask @133-157, borders @159-177, mask @179-189, glyph @191-206, shadow @92/111, scale @93)
* Ring state + timing: `...\Radial Menu\RadialMenuViewModel.swift` (@105-123 appearance/shadow,
  @135-147 angle, @43-83 slot angles / fill)
* Ring window: `...\Radial Menu\RadialMenuController.swift` (@37 window size, @45-67 placement,
  @52-60 panel flags, @66/@42 close anim 0.15 / open 0.10)
* Preview card: `...\Preview Window\PreviewView.swift` (fill/materials @63-86, stroke @89-105,
  shadow @106, padding @108), `PreviewViewModel.swift` (@36-88 frame+visibility, @104-140 starting
  frame), `PreviewController.swift` (0.4 s grace on close)
* Trigger/selection: `Loop\Core\Observers\MouseInteractionObserver.swift` (50 pt / 10 pt
  thresholds, click-cycle, edge clamping) and `...\Helpers\KeybindResolver.swift` (@92-107
  esc / release-to-close)
* Motion presets: `Loop\Utilities\AnimationConfiguration.swift`
* Defaults: `Loop\Extensions\Defaults+Extensions.swift` (@30-46)
* Settings panes: `Loop\Settings Window\Theming\Radial Menu\RadialMenuConfigurationView.swift`
  (ranges 30…50 / 10…35), `...\Theming\PreviewConfiguration.swift` (ranges 0…20 / 0…25 / 0…10,
  background style + blur + accent opacity), `AccentColorConfiguration.swift`,
  `RadialMenuActionsGuide.swift` (30 pt buttons, 12 pt radius, 1.05/0.95 scale, accent 0.6 vs 0.3)
* Stash: `Loop\Stashing\StashManager.swift`
* Windows targets: `crates\loop-win\src\overlay.rs` (@47-59 constants, @218-246 StyleSnapshot,
  @369 tick, @456-494 show/hide), `render_radial.rs`, `render_preview.rs`,
  `crates\loop-app\src\settings\tabs\{radial,preview}.rs`, `...\settings\theme.rs`
