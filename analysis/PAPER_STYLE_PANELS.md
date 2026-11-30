# Paper's style panels: observed behavior

Behavior notes for building equivalents in Sketch. They describe what Paper's
properties panel offers and how it reacts. They contain no Paper code, and
nothing here should be copied as code.

Source: the editor bundle Paper's desktop app had cached locally
(`app.paper.design/assets/main-*.js`, read 2026-11-30). REA parsed the bundle
statically (Evidence `ev_0f46e38b…` for the fills chunk), and the labels and
option lists come from searching the decoded text. Nothing was executed, so
runtime behavior beyond what the UI code declares is unverified.

## Panel order

The panel is 280pt wide. For an HTML layer, sections appear only when they
apply to the selection, in this order:

1. Layout
2. Corner radius
3. Blending (opacity and blend mode)
4. Presets
5. Fill
6. Text
7. Text decoration
8. Outline
9. Text stroke
10. Border
11. Shadow
12. Inner shadow
13. Filters
14. Other styles
15. Guides
16. Video (export)
17. Image export

An SVG selection shows SVG fill and SVG stroke instead. With nothing
selected, the panel shows the document panel and an MCP setup panel.

## Shared conventions

- An empty section shows only its header, dimmed. Clicking anywhere on it
  adds the property, and so does the header's "+".
- When the selected layers differ, the section shows "Click to replace mixed
  <thing>" in place of its rows. Clicking it replaces every layer's value with
  one shared value.
- Each row has a visibility (eye) toggle. Editing any value in a hidden row
  makes it visible again.
- Number fields have a scrub area. Dragging steps by the user's nudge amounts,
  and the field also accepts typed values.

## Outline

The CSS `outline`: it draws outside the box and takes no layout space.

- Header menu for the style: Solid, Dashed, Dotted.
- Row: Outline width (min 0), Outline offset (can be negative), color, and
  visibility.
- There is one outline per layer.

## Border

The CSS `border`. It is part of the box, so it affects layout.

- Header menu for the style (Solid, Dashed, Dotted) applies to every side.
- A layer has one border for all sides, or separate borders for Top,
  Bottom, Left and Right. Each row has a side picker (All, Top, Bottom, Left,
  Right) with a small glyph per side, plus Border width (min 0), color and
  visibility.

## Shadow and Inner shadow

Two sections share one component.

- **Shadow** (outer) can render as "Box shadow" (CSS `box-shadow`, the box's
  shape) or "Drop shadow" (CSS `filter: drop-shadow`, the shape of the
  content's alpha). A menu in the header switches between them. Drop shadow
  has no spread.
- **Inner shadow** is `box-shadow: inset`.
- Both are lists. Each entry has Horizontal offset (X), Vertical offset (Y),
  Blur (0 to 250), Spread (-250 to 250), color and visibility. Entries can be
  reordered by drag.
- The default color is black (`#000000` plus alpha).

## Filters

The heading reads "Filters". Each filter applies to one of two targets:
**Layer** (CSS `filter`) or **Backdrop** (CSS `backdrop-filter`, which acts
on what is behind the layer).

| Filter | Range | Units | Default |
|---|---|---|---|
| Blur | min 0 | px, em | 4px |
| Brightness | min 0 | % | 150% |
| Contrast | min 0 | % | 150% |
| Grayscale | 0 to 100 | % | 100% |
| Hue rotate | any, wraps at 360 | deg | 90deg |
| Invert | 0 to 100 | % | 100% |
| Saturation | min 0 | % | 150% |
| Sepia | 0 to 100 | % | 100% |

A new filter defaults to Blur. A row has a type menu (grouped under Layer and
Backdrop), a value field with its unit, and visibility.

## Other styles

This section lists CSS declarations on the layer that no other section
edits. They come from pasted or agent-written HTML, and the section shows
them as raw text.

## Text stroke

The CSS `-webkit-text-stroke`, for text layers. The row has width, color,
visibility, and an order menu: **Below fill** or **Above fill** (CSS
`paint-order`).

## Guides

Layout guides drawn over a frame, in the default color `rgb(0 56 128 / 10%)`.

- Types: Grid (square cells, "Grid size", min 1), Columns, and Rows.
- Columns and rows take "Number of tracks" (min 1), "Track size", a gap,
  alignment (Stretch, Start, Center, End), and "Margin from the edge".

## Video

This is video export (recording the selection), not a video fill. It needs
a paid plan: on the free plan the section says "Export to video is available
with Paper Pro" and shows an Upgrade button. With the plan, it shows Record.

## Not observed

- Default values for a new outline, border or shadow. The add handlers live
  outside the code that was read.
- How the canvas renders blur and backdrop filters.
