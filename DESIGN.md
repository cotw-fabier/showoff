---
name: ShowOff
description: A quick, quiet macOS capture and editing tool that stays out of the way of the user's content.
colors:
  accent-fallback-light: "#007AFF"
  accent-fallback-dark: "#0A84FF"
  recording-red: "#FF3B30"
  butterfly-yellow: "#F5C542"
  window-light: "#F6F6F7"
  bar-light: "#ECECEE"
  surface-light: "#FCFCFD"
  well-light: "#E6E6E9"
  border-light: "#D6D6DB"
  text-light: "#1D1D1F"
  secondary-light: "#6B6B72"
  danger-light: "#C9281C"
  ok-light: "#1F8A4C"
  window-dark: "#1D1D1F"
  bar-dark: "#262629"
  surface-dark: "#2C2C30"
  well-dark: "#151517"
  border-dark: "#3B3B40"
  text-dark: "#F2F2F4"
  secondary-dark: "#9C9CA4"
  danger-dark: "#FF6B5E"
  ok-dark: "#4CC38A"
  clip-video: "#4A6078"
  clip-audio: "#4B6B5C"
  clip-annotation: "#7A6A45"
  clip-slide: "#5C5C66"
  angle-1: "#3F6E73"
  angle-2: "#7A6A45"
  angle-3: "#7A5560"
  angle-4: "#55607A"
  float-bg: "#171719F5"
  float-border: "#FFFFFF2E"
  float-text: "#F2F2F4"
  float-secondary: "#F2F2F4B3"
typography:
  heading:
    fontFamily: "SF Pro, -apple-system, system-ui"
    fontSize: "20px"
    fontWeight: 600
    lineHeight: 1.2
  title:
    fontFamily: "SF Pro, -apple-system, system-ui"
    fontSize: "15px"
    fontWeight: 600
    lineHeight: 1.25
  body:
    fontFamily: "SF Pro, -apple-system, system-ui"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.3
  control:
    fontFamily: "SF Pro, -apple-system, system-ui"
    fontSize: "13px"
    fontWeight: 500
    lineHeight: 1.2
  caption:
    fontFamily: "SF Pro, -apple-system, system-ui"
    fontSize: "11px"
    fontWeight: 400
    lineHeight: 1.3
  micro:
    fontFamily: "SF Pro, -apple-system, system-ui"
    fontSize: "10px"
    fontWeight: 500
    lineHeight: 1.2
  timecode:
    fontFamily: "SF Mono, ui-monospace, Menlo"
    fontSize: "13px"
    fontWeight: 500
    lineHeight: 1.2
    fontFeature: "tnum"
rounded:
  xs: "4px"
  sm: "6px"
  md: "10px"
  lg: "14px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "24px"
components:
  button-primary:
    backgroundColor: "{colors.accent-fallback-light}"
    textColor: "#FFFFFF"
    typography: "{typography.control}"
    rounded: "{rounded.sm}"
    height: "26px"
    padding: "0 10px"
  button-plain:
    textColor: "{colors.text-light}"
    typography: "{typography.control}"
    rounded: "{rounded.sm}"
    height: "26px"
    padding: "0 8px"
  field:
    backgroundColor: "{colors.surface-light}"
    textColor: "{colors.text-light}"
    typography: "{typography.body}"
    rounded: "{rounded.sm}"
    height: "26px"
    padding: "0 8px"
  tool-button:
    textColor: "{colors.float-text}"
    rounded: "{rounded.sm}"
    size: "28px"
  tool-button-selected:
    backgroundColor: "{colors.accent-fallback-dark}"
    textColor: "#FFFFFF"
    rounded: "{rounded.sm}"
    size: "28px"
  float-panel:
    backgroundColor: "{colors.float-bg}"
    textColor: "{colors.float-text}"
    rounded: "{rounded.lg}"
    padding: "6px"
  tooltip:
    backgroundColor: "{colors.float-bg}"
    textColor: "{colors.float-text}"
    typography: "{typography.caption}"
    rounded: "{rounded.xs}"
    padding: "4px 8px"
  keycap:
    textColor: "{colors.secondary-light}"
    typography: "{typography.micro}"
    rounded: "{rounded.xs}"
    padding: "1px 4px"
---

# Design System: ShowOff

This is the **target** system for the design pass. The Flutter windows and
the Swift overlays are both rebuilt to it; where today's code differs, the
code is wrong.

## 1. Overview

**Creative North Star: "The Stagehand"**

A stagehand wears black, moves fast and is never the thing the audience
looks at. ShowOff is the stagehand; the user's screen, slides and footage are
the show. Every surface is judged by one question: does this pull the eye
away from the user's content, or make them wait? If so, it goes.

The system is native macOS, compact and flat. It reads like a small sibling
of Final Cut and Keynote: a viewer over a timeline with an inspector at the
side, system type, system controls, the user's own accent colour. It has far
less on screen than either. It rejects, by name, what PRODUCT.md rejects: a
web app in a window, Material / Android, an OBS-style control wall, and
glossy AI-SaaS.

There are two families of surface, and only two:

- **Windows** (library, editor, video editor, narrate, show setup, export,
  settings) follow the Mac's light or dark appearance.
- **Floats** (recording HUD, show HUD, live annotation toolbar, capture
  overlay chrome, tooltips over the screen) are always dark and carry their
  own backing, because they sit over content ShowOff does not control.

Layout is a 4-point grid (4, 8, 12, 16, 24). Spacing is tight inside a
group and generous between groups: 4 or 8 inside, 16 or 24 between. Windows
are built from bars and panes divided by hairlines, never from cards.

Motion is quick and responsive. Hover and press are instant. Selection,
popovers, tooltips and panel reveals take 150 ms; a sidebar or inspector
opening takes 200 ms; both ease out, nothing springs or bounces. No motion
ever delays an action: the state changes first and the animation follows.
With Reduce Motion on, everything is instant.

One exception, the **arrival pulse**: a float that appears over the user's
screen and must be noticed (the capture bar) may arrive with one pulse. It
rises 8 pt and fades in over 200 ms, then a ring in the accent colour grows
6 pt out from its border and fades over 400 ms. Once, never looping, never
on hover, and it never delays input: the controls work from the first
frame. With Reduce Motion on the float simply appears and its border shows
the accent for 600 ms.

**Key Characteristics:**

- Native: system font, system accent, system window chrome and menus.
- Media first: the user's content has the most pixels and the most contrast.
- Compact: 26-point controls, 13-point text, hairline dividers.
- Flat: depth only on things that actually float.
- Keys shown everywhere: tooltips, menus and overlays carry the shortcut.
- One look across Flutter and Swift.

## 2. Colors

Cool, near-neutral greys with the faintest blue tint, the user's own accent
colour, and one reserved red. The palette is Restrained: colour is a signal,
never decoration.

### Primary

- **The Mac's accent** (system accent colour; fallback `accent-fallback-light`
  on light, `accent-fallback-dark` on dark and on floats): the primary
  button, the focus ring, the selected item, the selected tool, the playhead
  and selected clip outline. Read it from the system (`NSColor.controlAccentColor`)
  and pass it to Flutter; never hard-code it. Selection fills are the accent
  at 14 % on light and 22 % on dark.

### Secondary

- **Recording Red** (`recording-red`): recording and live state only. The
  record button, the HUD's recording dot and timer, the status item while
  recording. It is not the error colour.

### Tertiary

- **Butterfly Yellow** (`butterfly-yellow`): the logo's colour. It appears in
  the app icon, the about box and empty-state illustrations. It is not an
  interface colour and never marks state.

### Neutral

- **Window** (`window-light` / `window-dark`): the window background.
- **Bar** (`bar-light` / `bar-dark`): toolbars, the action bar, sidebars and
  inspectors. The second neutral layer.
- **Surface** (`surface-light` / `surface-dark`): fields, menus, popovers.
- **Well** (`well-light` / `well-dark`): behind thumbnails, the viewer and
  the timeline. In dark it is the darkest thing in the window, so media
  sits in a recess.
- **Border** (`border-light` / `border-dark`): 1-point hairlines.
- **Text** and **Secondary** (`text-*`, `secondary-*`): primary text; labels,
  icons at rest and hints.
- **Danger** and **OK** (`danger-*`, `ok-*`): errors and destructive actions;
  a granted permission or a finished export. Always with an icon or words.
- **Float** (`float-bg`, `float-border`, `float-text`, `float-secondary`):
  the one dark backing for everything that floats over the screen, with a
  1-point light border so it holds its edge over dark content.

### Named Rules

**The Borrowed Accent Rule.** ShowOff has no accent of its own. It wears the
user's. Indigo, purple and any other house colour are forbidden in the
interface.

**The Red Means Live Rule.** Red on screen means something is being recorded
or shown to an audience, and nothing else. Errors use Danger with an icon.

**The Yellow Stays Outside Rule.** Butterfly Yellow belongs to the logo and
the edges. If it appears on a button, a selection or a badge, it is a bug.

**The No Bare Pixels Rule.** Text and icons over the user's screen always sit
on the float backing. Never draw a label straight onto captured content.

## 3. Typography

**Display Font:** none. One family does everything.
**Body Font:** SF Pro, the system font (`.AppleSystemUIFont` in Flutter,
`.system` in SwiftUI)
**Label/Mono Font:** SF Mono (`ui-monospace`), for timecode and durations only

**Character:** The Mac's own voice, small and even. Hierarchy comes from
weight and from secondary colour, not from size jumps.

### Hierarchy

- **Heading** (600, 20 pt, 1.2): one per window at most: an empty state's
  line, a settings pane's name, the export sheet's title.
- **Title** (600, 15 pt, 1.25): section names in settings and inspectors,
  item names in a detail view.
- **Body** (400, 13 pt, 1.3): everything by default. Prose is capped at 65 to
  75 characters per line.
- **Control** (500, 13 pt): button and segmented-control labels.
- **Caption** (400, 11 pt, 1.3): secondary lines, hints, tooltips, metadata
  under thumbnails, inspector field labels.
- **Micro** (500, 10 pt): keycaps, timeline ruler ticks, badges. Nothing
  smaller exists.
- **Timecode** (SF Mono 500, 13 pt, tabular figures; 17 pt semibold on the
  recording HUD): running time, durations, timeline positions. Digits never
  shift width as they change.

### Named Rules

**The Six Sizes Rule.** 10, 11, 13, 15, 20 and the HUD's 17. Any other font
size (today's 9.5, 10.5, 11.5, 12, 12.5) is drift and is rounded to the
nearest of these.

**The No Shouting Rule.** No uppercase tracked labels. Section names are
Title weight in sentence case.

## 4. Elevation

Flat. Inside a window, depth is tonal: Well sits below Window, Bar and
Surface sit above it, and hairlines divide panes. Nothing inside a window
casts a shadow, and nothing is a card.

Shadows belong only to things that float in their own window, and there the
system draws them.

### Shadow Vocabulary

- **Float** (the system window shadow of a borderless panel, plus the 1-point
  `float-border`): recording HUD, show HUD, live toolbar, capture chrome.
- **Popover** (`0 8px 24px rgba(0,0,0,0.22)`, 1-point Border): menus,
  popovers and pickers inside a window, where the system does not draw one.
- **Tooltip** (`0 2px 8px rgba(0,0,0,0.25)`): tooltips.

### Named Rules

**The Only Floats Float Rule.** If it is not in its own layer above the
window, it has no shadow. A shadow on a panel, a list row or a thumbnail is
prohibited.

**The Honest Material Rule.** Blur and vibrancy are allowed only where macOS
itself uses them (a sidebar, a menu). Floats use the solid `float-bg`, so
they stay legible over any screen and cost nothing to draw. With Reduce
Transparency on, everything is solid.

## 5. Components

Controls are small, precise and plain. They look like AppKit controls
because that is what the user's hands already know.

### Buttons

- **Shape:** softly squared (6 pt radius), 26 pt tall.
- **Primary:** accent fill, white label, 10 pt side padding. One per view at
  most, and only where there is a real default action (Export, Record, Save).
- **Plain:** no fill and no border at rest, Text-colour label, 8 pt side
  padding. This is the default button.
- **Destructive:** plain, with a Danger label. Never a red fill.
- **Hover / Press:** hover is a 6 % Text-colour tint, press is 12 %, both
  instant. No ripples, no scale.
- **Focus:** a 2-point accent ring outside the control, keyboard focus only.
- **Disabled:** label at 50 % of Secondary; no hover.
- **Icon button:** 26 by 26 in a window, 28 by 28 on a float, 16-point icon,
  always with a tooltip that carries its shortcut.

### Segmented controls and tabs

- **Style:** a Well-coloured track (6 pt radius) with a Surface-coloured
  thumb and a hairline. The selected segment's label is Text; the rest are
  Secondary. Used for modes (Screenshot / Recording, Trim / Annotate).

### Panes and bars

- **Bars** (toolbars, action bars): Bar colour, 38 to 44 pt tall, a hairline
  on the inner edge, 8 pt between controls and 16 pt between groups.
- **Sidebars and inspectors:** Bar colour, 220 to 280 pt wide, divided from
  the content by a hairline. Sections are a Title line followed by rows;
  labels are Caption in Secondary, to the left of or above their field.
- **No cards.** Content is grouped by space and hairlines. A bordered,
  rounded box around a group of settings is forbidden.

### Inputs / Fields

- **Style:** Surface fill, 1-point Border, 6 pt radius, 26 pt tall, 8 pt side
  padding, Body text.
- **Focus:** the border becomes a 2-point accent ring.
- **Error:** a Danger border, with the message in Caption below. Never colour
  alone.
- **Sliders, checkboxes, switches, pop-up buttons:** system proportions, the
  accent for the on state.

### Lists and thumbnails

- **Rows:** 28 pt tall, no dividers between rows. Hover is the 6 % tint;
  selected is the selection fill with a 6 pt radius.
- **Thumbnails:** 4 pt radius, sitting on Well, with name in Body and
  metadata in Caption below. Selected is a 2-point accent outline with a
  2-point gap.

### Canvas selection (editors)

- **Frame:** the selection frame and its handles belong to the Select tool.
  A drawing tool never shows them, while drawing or after. The frame is a
  1.2-point accent outline over a 3-point light halo, with 8-point white
  handles outlined in the accent. Several selected objects share one frame
  around all of them.
- **Marquee:** a 1-point accent outline filled with the accent at 10 %.
  No animation.

### Timeline

- **Track area:** Well. The ruler is Micro in Secondary with tabular digits.
- **Clips:** 4 pt radius, a muted fill per kind (`clip-video`, `clip-audio`,
  `clip-annotation`, `clip-slide`) that is distinguishable without colour by
  its content (filmstrip, waveform, glyph). Labels on a clip are
  `float-text`. Selected is a 2-point accent outline.
- **Camera angles:** `angle-1` to `angle-4`, repeating, always with the
  angle's number. No indigo, purple or red.
- **Markers and automatic keys:** markers are Secondary with a shape (a
  small flag or diamond), never red; an automatic key is an accent outline
  with no fill.
- **Playhead:** a 1-point accent line with a small accent handle on the
  ruler. It tracks the pointer with no easing.

### Floats (signature)

The recording HUD, show HUD, live annotation toolbar and capture chrome are
one component drawn four ways.

- **Panel:** `float-bg`, 14 pt radius, 1-point `float-border`, 6 pt padding,
  system shadow. Always dark.
- **Tool button:** 28 by 28, 6 pt radius, 16-point icon in `float-text`.
  Hover is a 12 % white tint. Selected is an accent fill with a white icon.
  Every control that is on or chosen uses this one selected look, options
  as well as choices. A selected control under hover or press moves its
  fill one step away from its ink, so contrast only rises. A disabled
  control is 35 % opaque and never shows as selected.
- **Separators:** a 1-point, 16 pt tall `float-border` line with 6 pt either
  side.
- **Recording state:** a Recording Red dot beside a Timecode timer. The dot
  does not pulse faster than once every two seconds, and holds still with
  Reduce Motion.
- **Position:** floats remember where the user put them and never cover the
  centre of the screen by default.

### Tooltips and keycaps

- **Tooltip:** `float-bg`, `float-text`, Caption, 4 pt radius, 4 by 8 pt
  padding. It appears after 400 ms, then instantly while moving between
  neighbours. The format is the name, then the shortcut: "Pen  ⇧P". The same
  component in windows and on floats.
- **Keycap:** Micro in Secondary inside a 1-point Border box with a 4 pt
  radius. Used in menus, tooltips, empty states and settings wherever a
  shortcut is named.

### Dialogs and sheets

- **Style:** macOS sheets and alerts, attached to their window. Inline
  first: a confirmation that can be an undo is an undo. No Material dialogs,
  bottom sheets or snackbars; transient messages go in the window's bar.

### Empty states

- **Style:** centred in the pane: the hand-and-butterfly illustration at
  small size (the one place Butterfly Yellow appears in a window), one
  Heading line, one Body line, and the action with its keycap. This is where
  the voice is allowed to be a little cheeky.

### Icons

- **Set:** Lucide (ISC licence), one font file bundled once
  (`showoff_flutter/assets/icons/lucide.ttf`) and used by both Flutter and
  Swift, so an icon is the same glyph everywhere.
- **Style:** outline, 16 points in controls, monochrome in Secondary at
  rest and Text when hovered or active (`float-text` on floats). No filled,
  two-tone, Material or SF Symbols icons in the interface. Menus in the
  menu bar keep whatever macOS draws.

### Logo

- **Mark:** an open hand, palm up, presenting a butterfly. An original
  drawing in simple geometric shapes, not traced from any existing image.
  The butterfly is Butterfly Yellow; the hand is a neutral.
- **App icon:** the mark on a dark rounded square in the macOS icon grid.
- **Status item:** the butterfly alone as a template image, so it follows
  the menu bar's colour; it turns Recording Red while recording.

## 6. Do's and Don'ts

### Do:

- **Do** take the accent from the system and pass it to Flutter. Test with
  blue, graphite and yellow accents; graphite and yellow are where contrast
  breaks.
- **Do** build every float from the one float panel: `float-bg`, 14 pt
  radius, 1-point `float-border`.
- **Do** put the shortcut in every tooltip and menu item, as a keycap.
- **Do** use the six sizes only: 10, 11, 13, 15, 20 and the HUD's 17.
- **Do** use the four radii only: 4 (thumbnails, clips, tooltips), 6
  (controls), 10 (popovers and menus), 14 (floats).
- **Do** keep hover and press instant, and every transition at 150 or
  200 ms, ease out.
- **Do** honour Reduce Motion, Reduce Transparency and Increase Contrast.
- **Do** give media the Well: the darkest, quietest surface in the window.
- **Do** check every screen in both appearances; windows follow the system.

### Don't:

- **Don't** look like a web app in a window: no web-style buttons, oversized
  padding, custom scrollbars or non-native menus and dialogs.
- **Don't** let Material / Android leak through: no ripples, no floating
  action buttons, no Material dialogs, sheets or snackbars, no Material
  icons.
- **Don't** build an OBS-style control wall. Never show every option at
  once; no dense grey panels on first open.
- **Don't** drift into glossy AI-SaaS: no purple or indigo, no gradients, no
  glass cards, no glow.
- **Don't** use red for anything but recording and live state.
- **Don't** use Butterfly Yellow as an interface colour.
- **Don't** put a shadow or a card border on anything inside a window.
- **Don't** hard-code a colour, size or radius in a view. Flutter reads
  `ShowOffColors` and the theme; Swift reads the matching token file. A
  literal `Color(white: 0.1, opacity: 0.96)` in a view is a bug.
- **Don't** use `#000` or `#FFF` for a surface; the neutrals carry the tint.
- **Don't** animate anything that delays an action or tracks the pointer.
- **Don't** make the user's content compete: no coloured chrome next to the
  viewer, no decoration in the editor.
