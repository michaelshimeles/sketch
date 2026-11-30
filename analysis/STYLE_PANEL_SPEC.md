# Style panel: remaining work

Spec for the Style panel work left after branch `agent/inspector-layout`
(outline, per-side border, shadows, inner shadows, video export). The
behavior reference is `analysis/PAPER_STYLE_PANELS.md`. Sketch is a
clean-room reimplementation, so match behavior and never copy Paper's code.

## Problem

Designers who move between Paper and Sketch find Style properties missing:
filters, text stroke, drop shadows, guides, and the CSS that agents write
but Sketch can't hold yet. Some of what shipped also has gaps: shadows show
through translucent fills, PDF export skips shadows, and multi-selections
don't show "Mixed". Agents that write CSS lose any declaration Sketch
ignores, so a round trip through Sketch changes the design.

## Goals

1. Every Paper property section in `PAPER_STYLE_PANELS.md` has a working
   Sketch equivalent, except the ones listed under Non-goals.
2. Each new property round-trips through the file format, agent CSS (input
   and `computed` output), SVG export and PNG export, with a test for each
   path.
3. Canvas rendering of each new property matches CSS within a tolerance a
   test checks by pixel color.
4. `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and
   `cargo test` pass after all packages merge.

## Non-goals

- **Presets, Text decoration, Image export changes:** these Paper sections
  either exist in Sketch already or are a separate project.
- **Video export on Linux and Windows:** it needs a royalty-free encoder
  decision; tracked as an open question.
- **Paper's paid-plan gating:** Sketch has no plans.
- **Snapping to guides:** P2 below; guides are visual only in this round.

## Shared model (done)

Commit `1fc6b85` on `agent/inspector-layout` adds every field the packages
need, so no package edits `src/model/`:

| Field on `Style` | Type | Meaning |
|---|---|---|
| `filters` | `Vec<Filter>` | CSS `filter`, in order |
| `backdrop_filters` | `Vec<Filter>` | CSS `backdrop-filter`, in order |
| `shadow_mode` | `ShadowMode` (Box, Drop) | outer shadows follow the box or the drawn alpha |
| `text_stroke` | `Option<TextStroke>` | width, color, `above_fill`, visible |
| `stroke_side_colors` | `Option<[Color; 4]>` | per-side border colors, top/right/bottom/left |
| `guides` | `Vec<Guide>` | grid, columns or rows over a frame |
| `other_css` | `Vec<(String, String)>` | declarations no other field holds |

`Filter` is `{ kind: FilterKind, value, visible }`. `FilterKind` has Blur
(px), Brightness, Contrast, Saturate (%, 100 = unchanged), Grayscale,
Invert, Sepia (0–100 %) and HueRotate (deg). `FilterKind::default_value()`
gives Paper's defaults.

## Rules for every package

- Work only in the package's worktree and branch. Commit there; don't push.
- New Style panel UI goes in a new file under `src/ui/inspector/` (for
  example `filters.rs`). Add only a call line to `panel()` in
  `src/ui/inspector.rs`. Package 5 owns the rest of `inspector.rs`.
- Reuse the panel helpers (`section_header`, `grid_row`, `cols`,
  `num_field`, `num_input`, `color_chip`, `combo`, `add_remove`,
  `visibility`). Make them `pub(super)` if needed. Hidden rows come back
  when edited, as for shadows.
- Edits go through `apply` / `apply_unlinking`, so each drag is one undo
  step.
- Write evidence images to `.artifacts/<package>/`, not `docs/screenshots`.
  Restore screenshots with `git checkout -- docs/screenshots` before
  committing.
- Commit subjects use `feat(scope): …` or `fix(scope): …` and end with
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Work packages

### WP1. Filters (layer and backdrop)

Branch `agent/style-filters`. Owns: new `src/render/filters.rs` and the
offscreen-pass parts of `src/render/gpu.rs` / `frame.rs`, the
`filter`/`backdrop-filter` parsing in `src/mcp/css.rs`, SVG filters in
`src/io/svg.rs`, and the new `src/ui/inspector/filters.rs`.

P0:
- **Renderer:** a layer with visible filters renders into an offscreen
  texture and is composited with the filters applied. Blur is a separable
  Gaussian (sigma = value/2 at canvas zoom). Brightness, contrast,
  grayscale, hue rotate, invert, saturate and sepia use the CSS
  Filter Effects color matrices. Backdrop filters apply to what is already
  drawn under the layer's shape, clipped to it, before the layer draws.
  Layers without filters keep the single-pass path, with no slowdown.
- **Panel:** a "Filters" section with "+" (adds Blur 4px). Each row has a
  type menu grouped under Layer and Backdrop, a value field with its unit,
  visibility, and remove. Ranges match `PAPER_STYLE_PANELS.md`.
- **Agent CSS:** parse `filter` and `backdrop-filter` lists with the eight
  functions. A `drop-shadow()` in `filter` becomes a `Shadow` with
  `shadow_mode = Drop`. Emit both properties in `computed`. Remove them from
  the ignored list and the tool docs.
- **SVG export:** feGaussianBlur and feColorMatrix chains for layer filters.
  Backdrop filters are dropped, with a note in the export result if the
  writer has a place for warnings.
- **PNG export** renders filters.

Acceptance:
- [x] Blur 8px on a black square on white gives gray edge pixels at ±8px
  and an unchanged center (test).
- [x] Grayscale 100% turns a red fill gray; invert 100% turns white black
  (tests).
- [x] A backdrop blur on a translucent square over stripes blurs the
  stripes only inside the square (test).
- [x] Canvas frame time with no filters doesn't change (`tests/perf.rs`
  still passes).
- [x] CSS round trip: `filter: blur(4px) grayscale(50%)` in, the same out.

### WP2. Effects: text stroke, drop shadow, side colors, render gaps

Branch `agent/style-effects`. Owns `src/render/effects.rs`, the effect
parts of `src/render/draw.rs` / `scene.rs` / `tess.rs`, `src/io/pdf.rs`
shadows, text-stroke and side-color CSS in `css.rs`, and the new
`src/ui/inspector/effects.rs`.

P0:
- **Text stroke:** render `text_stroke` on text layers, above or below the
  fill. Panel section "Text stroke" on text layers: width, color, an order
  menu (Above fill / Below fill), visibility. CSS: `-webkit-text-stroke`
  and its longhands plus `paint-order`. Also in SVG export (`stroke`,
  `paint-order`).
- **Drop shadow mode:** with `shadow_mode = Drop`, outer shadows follow the
  drawn content (fills, strokes, text and a frame's children), have no
  spread, and render on canvas, PNG and SVG (`feDropShadow`). Panel: a
  Box/Drop menu in the Shadow header. CSS: Drop emits
  `filter: drop-shadow(...)` (coordinate the format with WP1's parser).
- **Per-side border colors:** render and export `stroke_side_colors`.
  Panel: when widths are per side, each side gets its own color chip.
  CSS: `border-*-color`.
- **Render gaps:**
  - outer shadows are cut out under the box, so translucent fills don't
    show them (CSS behavior)
  - inner shadows on concave shapes (star, concave path) stay clean
  - shapes with holes cast one shadow with the hole
  - a frame's outline draws above its children
  - shadows render on text, stickies and groups
- **PDF export** draws shadows.

Acceptance:
- [x] A 50%-opacity fill over an outer shadow shows the background, not the
  shadow, inside the box (test).
- [x] An inner shadow on a 5-point star leaves no shading outside the star
  and no gaps along concave edges (pixel test).
- [x] A text stroke of 2px red above the fill colors the glyph edges red;
  below the fill, only the outer half shows (test).
- [x] A drop shadow on a frame whose fill is empty follows its children's
  shapes (test).
- [x] Each new CSS property round-trips (unit tests).

### WP3. Guides

Branch `agent/style-guides`. Owns a new canvas overlay module (for example
`src/render/guides.rs`, or the UI overlay code that draws selection), and
the new `src/ui/inspector/guides.rs`.

P0:
- **Canvas:** draw a frame's visible guides over its content, in screen
  space and clipped to the frame. Grid draws square cells of `size`.
  Columns and rows draw `count` filled tracks laid out by `align`: Stretch
  splits the space minus margins and gaps; Start, Center and End use the
  track `size`. Never drawn in PNG, SVG or PDF export, or in video frames.
- **Panel:** a "Guides" section for frames, with "+" (adds a Grid). Each row
  has a type menu (Grid, Columns, Rows), color, visibility, remove, then
  the fields for that type: Grid size; or Count, Track size (disabled for
  Stretch), Gap, Margin, Align.
- **Shortcut:** a View menu item and shortcut toggle all guides, using
  Figma's Ctrl+G if it's free in `src/editor/shortcuts.rs`. Check
  conflicts first.

Acceptance:
- [x] 12 stretched columns, gap 16, margin 0, on a 1200px frame give
  tracks of (1200 − 11×16)/12 px (unit test on the layout function).
- [x] Guides appear in the headless canvas capture and not in PNG export
  (test).

P2: snapping to guide edges.

### WP4. Other styles

Branch `agent/style-other`. Owns the ignored-declaration path in
`src/mcp/css.rs` / `exec.rs`, `computed` emission of `other_css`, and the
new `src/ui/inspector/other_styles.rs`.

P0:
- **Agent CSS:** declarations `write_html` / `update_styles` can't map
  (except layout-only ones Sketch deliberately replaces, such as `display`,
  `position` and flex properties it already turns into auto layout) are
  stored in `other_css` instead of being dropped. They're still reported
  as "unsupported" to the agent. Setting the same property again replaces
  it; `none` or an empty value removes it.
- **Output:** `computed` CSS and `get_jsx` include `other_css` declarations.
- **Panel:** an "Other styles" section listing each `property: value` in
  monospace, with remove on hover. Shown only when the list isn't empty.
- **SVG:** declarations that are valid SVG presentation attributes pass
  through; the rest are skipped.

Acceptance:
- [x] `update_styles` with `transform: rotate(5deg)` reports it unsupported,
  keeps it in `other_css`, and `get_computed_styles` returns it (test).
- [x] Removing it in the panel takes one undo step.

### WP5. Panel polish

Branch `agent/style-polish`. Owns `src/ui/inspector.rs` except the call
lines other packages add.

P0:
- **Mixed values:** with several layers selected, any field whose values
  differ shows "Mixed" (an empty field with a "Mixed" placeholder for
  numbers, a "Mixed" swatch for colors). Editing it sets every layer.
  Sections whose lists differ show "Click to replace mixed …"; clicking it
  copies the first layer's list to all.
- **Line height:** 0 shows "Auto", and typing "auto" sets 0.
- **Reordering:** shadow and fill rows reorder by dragging a handle; the
  drop target shows a line.
- **Hex entry:** a headless test feeds egui text and Enter events into the
  fill hex field and checks the fill changes. This covers the case the
  live click-through couldn't type.
- **Light mode:** capture the panel in light and dark and fix any contrast
  problem (labels, field borders, the alignment box).

Acceptance:
- [x] Two rects with radius 4 and 8 show "Mixed"; typing 6 sets both
  (test).
- [x] A hex field test types "2B7FFF" and the fill becomes `#2b7fff`.
- [x] Light and dark captures saved in `.artifacts/style-polish/`.

### WP6. Video export follow-ups

Branch `agent/video-followups`. Owns `src/io/video*.rs` and
`src/ui/video.rs`.

P0:
- **Stop:** finishing the file runs off the UI thread. The button shows
  "Saving…" until the save dialog opens.
- **Settings:** a frame rate menu (24, 30, 60) and a length cap (15 s,
  60 s, 5 min).
- **Cancelled save:** the recording is kept; the section offers "Save
  last recording…" until a new one starts.
- **Frame size:** frames use the union of the layer's draw bounds over the
  recording, padded to an even size, instead of scaling to the first
  frame. Plan it from the first frame plus headroom, or re-encode at Stop;
  document the choice.
- **Test** 2x end to end.

Acceptance:
- [x] Stop returns to the UI within one frame (the test measures the call
  time).
- [x] A cancelled save keeps the file and the button appears.
- [x] A 2x recording of a 100×80 layer produces 200×160 frames.

### WP7. Ship (integrator, after WP1–WP6 merge)

- Merge each branch into `agent/inspector-layout`, resolve conflicts, and
  run the full checks.
- Live click-through of each new section in the app (Accessibility is
  granted for T3 Code).
- After the owner approves: push, open the PR on top of
  `agent/workspace-shell-4c2e1`, run `/unslop` on the title and body, then
  run `/greploop`.
- Remove merged worktrees, and the "Untitled" test project if the owner
  agrees.

## Follow-up fixes (round 2)

The six packages left the limits below. Each FX package starts from
`agent/inspector-layout` at the commit that adds this section, works in
`../paper-rs-worktrees/<branch name without agent/>`, and follows the rules
above. "Owns" lists the files a package may change beyond tests; touch
anything else only with a one-line call or signature change, and say so in
the final report.

### FX1. Panel fixes

Branch `agent/fix-panel`. Owns `src/ui/inspector.rs` (except the shadow
rows FX2 changes), `src/ui/inspector/{filters,guides,other_styles,reorder}.rs`
and `tests/style_panel.rs`.

- **Click an empty section to add.** In Paper, clicking the title row of a
  section with no rows adds its first row, the same as "+". Do this for
  Fill, Border, Outline, Shadow, Inner shadow, Filters and Guides. Clicking
  the title of a section that already has rows does nothing. The row shows a
  pointer cursor on hover when it would add.
- **Mixed values** for the fields that still show the first layer's value
  across a multi-selection: font size, text color, each corner radius and
  each side's border width. Use the existing `mixed`, `NumMode::mixed`,
  `ChipMixed` helpers. Entering a value sets it on every selected layer.

Acceptance:
- [x] A headless test clicks the empty Filters title and gets one Blur 4px
  filter; clicking it again with a filter present adds nothing.
- [x] Same for Shadow (one default shadow) and Fill (one fill).
- [x] Two texts at 12px and 16px show "Mixed" in font size; typing 20 sets
  both to 20 (test).
- [x] Two rects with radius 4 and 8 show "Mixed"; typing 6 sets both (test).

### FX2. Shadows

Branch `agent/fix-shadows`. Owns `src/model/paint.rs` (`Shadow`,
`ShadowMode`), the `shadow_mode` field in `src/model/node.rs`,
`src/render/effects.rs`, the shadow parts of `src/render/draw.rs` and
`src/render/scene.rs`, shadow parsing and output in `src/mcp/css.rs`,
`drop_chain` in `src/io/svg.rs`, shadows in `src/io/pdf.rs`,
`src/ui/inspector/effects.rs` and the two `shadow_mode_row` call sites in
`inspector.rs`.

- **Mode per shadow.** Move the Box/Drop choice from `Style::shadow_mode`
  onto each `Shadow` (for example `drop: bool`, ignored when `inset`).
  `shadow_mode` has never shipped on `main`, so drop the field with no file
  migration. The mode menu sits on each outer shadow row. CSS: `box-shadow`
  entries become Box shadows and `drop-shadow()` in `filter` become Drop
  shadows, so a layer can carry both; output writes each to its own
  property. Choosing Drop sets that shadow's spread to 0.
- **Chained drop shadows on the canvas.** CSS `filter: drop-shadow(a)
  drop-shadow(b)` casts shadow b from the layer plus shadow a. The canvas
  draws them independently today; make it match SVG and CSS.
- **Clip.** A drop shadow on a child of a clipping frame is clipped by that
  frame, like the layer itself.
- **PDF.** PDF has no blur. Draw each blurred shadow as an embedded RGBA
  image (rendered from the same blur the canvas uses) placed under the
  layer, instead of the current approximation. A shadow with blur 0 can stay
  vector.

Acceptance:
- [x] One rect with a Box shadow and a Drop shadow keeps both through a CSS
  round trip and draws both (tests).
- [x] Two drop shadows on the canvas give pixel values within a small
  tolerance of the same layer rendered by resvg from its SVG export (test).
- [x] A drop-shadowed child of a clipping frame leaves the pixels outside
  the frame untouched (test).
- [x] The exported PDF contains an image XObject for a blurred shadow
  (test), and a PNG of the PDF made with `sips -s format png` is saved to
  `.artifacts/fix-shadows/` and looked at.

### FX3. Filters

Branch `agent/fix-filters`. Owns `src/render/filters.rs` and the offscreen
parts of `src/render/gpu.rs` and `src/render/frame.rs`.

- **Opacity after filters.** Render the filtered layer at full opacity and
  apply its opacity when compositing, as browsers do. Brightness and contrast
  on a half-transparent layer then match CSS.
- **Bounds.** Size each offscreen pass to the layer's screen bounds grown by
  the filter reach (`filters::reach`), clamped to the viewport, instead of
  the full window. Backdrop filters read only the area under the layer.

Acceptance:
- [x] A 50% opacity white square with brightness(50%) over black gives the
  CSS value (about 64 of 255), not the pre-change one (test).
- [x] A blurred 20×20 layer in a 1600×1000 viewport allocates or uses a
  pass no larger than its bounds plus reach (test on the computed rect).
- [x] All existing `tests/style_filters.rs` tests and `tests/perf.rs` pass.

### FX4. Guides

Branch `agent/fix-guides`. Owns `src/render/guides.rs`,
`src/editor/snap.rs`, `tests/guides.rs`, and the snap call sites in
`src/editor/`.

- **Rotation.** Guides of a rotated frame rotate with it.
- **Snapping.** While moving or resizing a layer inside a frame with
  visible guides, its edges and center snap to the guide lines (column and
  row edges; grid lines). Use the existing snap threshold and show the usual
  snap line. Hidden guides and guides of other frames don't snap.

Acceptance:
- [x] A 45° rotated frame's first column edge is drawn along the rotated
  axis (test on the generated geometry).
- [x] Dragging a rect to 2px from a column edge lands it on the edge
  (test); with the guide hidden it doesn't.

### FX5. Video

Branch `agent/fix-video`. Owns `src/io/video.rs`, `src/ui/video.rs` and the
video parts of `src/app.rs`.

- **Disk use.** Long recordings must not keep one PNG per frame. Either
  encode while recording at a fixed canvas (for example the layer bounds at
  start grown to the largest bounds seen so far, re-encoding only if they
  grow), or spool frames in a compact form (raw frames compressed with a
  fast codec, or a lossless intermediate video). Pick the approach that
  keeps the union-of-bounds result; write the choice in the module doc.
- **Limit.** Show the temporary disk use next to the timer while
  recording, and stop recording with a message if free disk drops below
  1 GB.
- **Save flow test.** Cover Stop → "Saving…" → done and Stop → cancel →
  keep in tests that drive the save state machine without the dialog.

Acceptance:
- [x] Recording 600 frames of a 400×300 layer uses at most a quarter of
  the temporary disk the PNG spool used (test measures both).
- [x] The union-of-bounds tests still pass.
- [x] Save-state tests cover saving, done, cancel and keep.

### FX6. Integrate (lead)

Merge FX1–FX5 into `agent/inspector-layout`, run the full checks, open the
FX2 PDF and the FX5 recording, then report. Push and PR still wait for the
owner.

## Open questions

- **Video on Linux and Windows (owner):** pick a royalty-free route (AV1
  via rav1e in WebM, or animated WebP/GIF) or leave it macOS-only.
  Non-blocking.
- **Guides shortcut (engineering, WP3):** use Ctrl+G only if it's free.
  Non-blocking.
- **Backdrop filters in SVG (engineering, WP1):** SVG has no backdrop
  equivalent; confirm dropping them is acceptable. Non-blocking.

## Tracker

| Package | Branch | Status |
|---|---|---|
| Shared model | `agent/inspector-layout` (`1fc6b85`) | done |
| WP1 Filters | `agent/style-filters` | done (f1bcdb7) |
| WP2 Effects | `agent/style-effects` | done (8551017) |
| WP3 Guides | `agent/style-guides` | done (65101c1) |
| WP4 Other styles | `agent/style-other` | done (d5be203) |
| WP5 Panel polish | `agent/style-polish` | done (a7e785c) |
| WP6 Video follow-ups | `agent/video-followups` | done (6f99c8d) |
| WP7 Ship | `agent/inspector-layout` | all six merged and checked; push and PR wait for approval |
| FX1 Panel | `agent/fix-panel` | done (7db4d2a) |
| FX2 Shadows | `agent/fix-shadows` | done (b618407) |
| FX3 Filters | `agent/fix-filters` | done (264d763) |
| FX4 Guides | `agent/fix-guides` | done (722772a) |
| FX5 Video | `agent/fix-video` | done (630eafe) |
| FX6 Integrate | `agent/inspector-layout` | merged; 323 tests pass; push and PR wait for approval |
