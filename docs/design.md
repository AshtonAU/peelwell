# Peelwell design guide

Peelwell is a calm workbench where the label is the hero. These rules keep every screen looking like one product: neutral black or white chrome, generous rhythm, quiet supporting UI and one clear action. Every new or changed screen follows them. The tokens live in `src/ui_theme.rs` and the shared controls in `src/ui_widgets.rs`. Use them; never hard-code colours or sizes in a view.

## Look

- **Themes.**
  - Neutral black (dark) and white (light), chosen by Settings ▸ Appearance (System, Light, Dark).
  - Every colour comes from `pal()`. Greys are true greys.
  - Colour carries meaning only: green for approved or ok, amber for warnings, red for destructive actions or errors.
  - The label's own stock and ribbon colours are content, not chrome.
- **Layout.**
  - Floating rounded panels sit on the desk ground, `FLOAT_GAP` (16) from the window edges and from each other.
  - The label or primary content sits large in the middle.
  - Panels are `R_PANEL` (14), rows `R_ROW` (10), controls `R_CONTROL` (8).
- **Type.**
  - Instrument Sans for the interface.
  - Barlow Semi Condensed for page titles, headings, big numerals and the label face.
  - Monospace only for literal values: millimetres, dots, dpi, counts, keys. Never for captions, labels or step numbers.
  - Use the `ty` scale only: 12 / 13 / 14 / 15 / 18–20 / 30 / 48–52.
  - Nothing below 12 px.
- **One primary action per surface**, in the primary button style. Everything else is secondary or quiet. Destructive actions use the Danger style, and their confirmations default to Cancel.

## Spacing and structure

- **A 4/8 px grid.**
  - Gaps are 4, 8, 12, 16, 24, 32 or 48.
  - Control heights are `CONTROL_H` (32) and `FIELD_H` (36).
  - Rows in a list share one height.
- **Tight inside, generous between.** Related things sit 4–8 apart, groups within a panel 16–24, page sections 32–48. The difference between those distances is what makes the hierarchy visible.
- **Structure through space, not lines.**
  - Separate groups with spacing, soft surfaces and a quiet section label before reaching for a border or divider. Remove a divider before adding one.
  - Don't box every group in a card. Don't give every surface the same shadow.
- **Vertical lanes.** Repeated rows line up in columns. Icons, numbers, checks and trailing actions get fixed-width slots, so they align even when a slot is empty.
- **Quiet chrome.** Navigation, menus and supporting UI recede: muted icons, colour only on the current item, compact controls. Headings and the label carry the attention.
- **Copy.** Short, specific and in plain words. No filler sentences, no labels that repeat their heading, no meta strings that pile up separators.

## States and behaviour

- **List every state before building a screen,** and design each one: entry, empty, loading, error, partial success, success, disabled, dialogs, long text and many items.
- **Keyboard.** Everything is reachable by keyboard, focus rings are visible, and menus put focus on their first enabled item. Escape closes overlays and returns focus to where it came from.
- **Motion.** About 160 ms for a press and 240 ms for an entry. Motion explains a change; it's never decoration, and it never delays a usable control.
- **Fit.** The window works at its minimum size (1100 × 720) and at 1280 × 800 and 1440 × 900 without clipping or overlap.

## The loop and the bar

1. **Plan.** Write down the screen's job, its primary action, its states and where the one bold moment goes.
2. **Critique the plan** against this guide.
3. **Build** with the tokens and shared controls.
4. **Screenshot.** Capture every state headless at 1440 × 900, 1280 × 800 and 1100 × 720, in both themes.
5. **Score and fix.** Score each changed screen 1–5 on the scorecard below, then fix the weakest point. Repeat until nothing is below 4.

| Dimension | What a 5 looks like |
| --- | --- |
| Fidelity | Clearly the same product as the Design workspace |
| Typography | Roles, scale and weights are deliberate; nothing under 12 px; mono only for values |
| Rhythm | Spacing follows the grid; tight groups, generous sections; aligned lanes |
| Themes | Dark and light both intentional and legible (contrast ≥ 4.5:1) |
| Hierarchy | One primary action; quiet chrome; the label or key content leads |
| States | Every state in the inventory is designed, including empty and error |
| Function | Every inherited action still works and is reachable by keyboard |

A screenshot that has only been captured, not looked at, doesn't count as checked.
