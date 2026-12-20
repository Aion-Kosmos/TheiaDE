# theia-ui

Drawing primitives, theme token synchronization, widget traits, and layer-shell client runtime for Theia components.

## What it is
`theia-ui` provides the shared UI toolkit for all supervised Theia child components (`theia-bar`, `theia-notify`, `theia-osd`, `theia-launch`, `theia-power`, `theia-settings`). It wraps `tiny-skia` for 2D software drawing, integrates `theia-text` for typography, provides dynamic palette theming, and encapsulates `smithay-client-toolkit` for zero-boilerplate `wlr-layer-shell` integration.

## Public Contract
- **Drawing**: `fill_rect`, `fill_rounded_rect`, `stroke_rounded_rect`, `fill_circle`, `hex_color`.
- **Theme**: `Theme` and `ThemeTokens` (`bg`, `surface`, `surface_hi`, `border`, `text`, `accent`, etc.).
- **LayerShellClient**: Initializes connection, handles auto-discovery of outputs, requests layer/anchor/exclusive zone, and renders via `present_for_each`.
- **Widget**: Trait for self-contained UI widgets (`update`, `draw`, `on_click`).

## Invariants
1. **Never depends on theia-host**: Components link `theia-ui`, `theia-text`, `theia-ipc`, and `theia-config`. Never the compositor core.
2. **Crash isolation**: Surface rendering errors inside `theia-ui` are caught cleanly without risking the compositor process.

## How to test
```bash
cargo test -p theia-ui
```
