# Sketch workspace update

Sketch opens to Home, where you can find recent projects, drafts, folders, resources, and Trash. Project cards show a preview of the design. Open a project to return to the canvas, or use the Home button in the window bar to browse again.

## Start here

1. Open a project from Home or choose **New Project**.
2. Use the floating toolbar to draw. Select a layer in the left sidebar and edit its properties in **Style** on the right.
3. Use **Agent → Comments** to pin feedback to the canvas. Comment attachments are stored with the project.
4. Build and test a clickable flow with the [prototype walkthrough](prototypes.md).

The theme button on Home switches between light and dark. Sketch saves the choice for the next launch. The Linux desktop installer adds a launcher and app icon. See [Build and run](../README.md#build-and-run) for installation on macOS, Linux, and Windows.

## What's included

| Area | What you can do |
|---|---|
| Home and workspace | Browse projects, organize local files, search layers, and resize or hide the sidebars. |
| Prototype playback | Link screens on one page, morph between states within a screen, and restart the flow at its starting frame. |
| Design and feedback | Style layers with fills, borders, shadows, and filters. Use tokens for shared values and comments for feedback. |
| Fonts | Use installed font families and weights in text. A missing family falls back to Inter. Install the same fonts on each machine when matching text layout matters. |
| Agent imports | Import inline SVG with its original `viewBox` and place absolute elements pinned to the right or bottom after their container size is known. |
| Platform support | Install a Linux launcher and icon, or build with the Windows instructions. The Windows renderer uses Vulkan or DirectX 12 by default. |

Projects, folders, and resources are local to Sketch. The workspace does not provide team accounts or project sync.

## Developer notes

- [Project format](../src/project/format.rs) stores page nodes and project metadata. [Prototype data](../src/model/prototype.rs) stores frame links, named states, and layer overrides. [The player](../src/ui/prototype.rs) renders a playback copy and leaves the editable scene and undo history alone.
- [Theme options](../src/options.rs) persist under the projects root. The [theme](../src/theme.rs) supplies the light and dark UI styles. The canvas also supports a page background and a separate Light canvas setting.
- [Font discovery](../src/fonts.rs) resolves installed font faces. [MCP import](../src/mcp/exec.rs) handles SVG imports and resolves right and bottom positioning against laid-out bounds.
- On Windows, the [GPU backend selection](../src/render/gpu.rs) excludes OpenGL by default. See the [Windows ARM64 verification log](../PROGRESS.md#windows-verification-log-2026-10-17) for the original contributor's hardware results.

Run these checks from the repository root:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
git diff --check
```

The tests cover prototype state changes and navigation, project persistence, theme rendering, HTML and SVG import, and font selection. For a desktop smoke test, launch Sketch, switch themes on Home, then build and play the two-frame example in the prototype guide.
