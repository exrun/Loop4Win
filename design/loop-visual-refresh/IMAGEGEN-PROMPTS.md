# 界面方向稿生成提示词

生成工具：内置 `image_gen` 工具。输入图均为用户提供的现有 Loop 界面参考。

## 设置页

```text
Use case: ui-mockup
Asset type: polished desktop settings window concept for Loop4Win, a keyboard-and-pointer window tiling utility
Primary request: redesign the existing Radial Menu settings page into a modern, calm, flat dark desktop interface while retaining the product's current information architecture and familiar Windows window chrome
Input images: Image 1 is the current radial-menu settings page; Image 2 is the current preview settings page; Image 3 is the current About page. Use them as functional layout references, not as a style to copy
Scene/backdrop: a clean application screenshot, no device mockup
Subject: Windows settings app titled "Loop4Win Settings"; a left navigation sidebar with exact items "Radial Menu", "Preview", "Behavior", "Keybinds", "Gestures", "Advanced", "Excluded Apps", "About"; the main page heading "Radial Menu"; a large simple eight-segment radial menu preview with one selected sector; cards below for menu options and action slots; switches and sliders; a compact footer saying "Settings save automatically"
Style/medium: high fidelity flat UI mockup, refined desktop-product design, clear hierarchy, generous spacing, subtle 1px borders, rounded cards, clean readable typography, native Windows title bar
Composition/framing: 16:10 screenshot at 1440x900, left sidebar about 230 px, broad content canvas, consistent alignment and readable control sizes; show the complete page in one view
Lighting/mood: quiet, focused, confident
Color palette: graphite background, slightly lighter slate cards, soft white primary text, cool gray secondary text, violet-lilac as one restrained accent, a tiny mint status dot; provide strong contrast
Materials/textures: flat solid surfaces, no texture
Text (verbatim): "Loop4Win Settings", "Radial Menu", "Preview", "Behavior", "Keybinds", "Gestures", "Advanced", "Excluded Apps", "About", "Menu", "Show preview while cycling", "Menu radius", "Ring thickness", "Actions", "Settings save automatically"
Constraints: keep all visible text short, spelled exactly as supplied, do not invent additional copy; use eight clear directional glyphs in the menu preview; keep the screen credible as a real settings app
Avoid: glassmorphism, large gradients, glow, heavy shadows, neon overload, decorative illustrations, macOS traffic-light controls, phone/tablet frame, watermark, extra panels or tabs
```

## 活跃径向菜单

```text
Use case: ui-mockup
Asset type: active window-placement overlay concept for Loop4Win
Primary request: visualize the instant a user holds the trigger key and points in a direction to arrange a window; create a crisp flat interface study that feels native to a Windows desktop utility
Input images: Image 1 shows the current radial-menu page and ring geometry; Image 2 shows the current window-preview frame style
Scene/backdrop: a muted, simple desktop with two understated application window silhouettes; one active target window is being resized into the left half of the screen
Subject: a translucent, compact eight-direction radial menu centered near the active window, one violet selected sector, simple geometric window-placement glyphs, a small central window icon, and a clean rectangular preview outline showing the target frame
Style/medium: flat 2D UI visualization, precise geometry, unobtrusive operating-system overlay
Composition/framing: 16:10 desktop screenshot with enough surrounding desktop visible to understand placement; radial menu is compact and centered on the interaction point; preview boundary is clearly distinguishable from the menu
Lighting/mood: calm, direct, utilitarian
Color palette: neutral charcoal desktop and slate windows; system-accent violet-lilac highlight; white and cool-gray glyphs
Materials/textures: solid colors and thin borders only
Text (verbatim): no text
Constraints: radial menu has eight evenly spaced directions and no words; selection is obvious through one filled sector and one matching preview boundary; window arrangement remains the main story
Avoid: heavy shadows, blur, glassmorphism, large gradients, neon glow, complex wallpaper, decorative effects, 3D, macOS controls, text, watermark
```

