# theia

Multi-call binary for the Theia window manager and desktop ecosystem.

## What it is
`theia` is the single executable installed to `/usr/local/bin/theia` that handles:
1. **Compositor**: Running `theia` or `theia run <app>` or `theia start` launches the master compositor.
2. **Supervised Components**: Running `theia shell <name>` (e.g. `theia shell bar`) launches an isolated child shell component.
3. **IPC Control**: Running `theia ctl <command>` communicates directly with the compositor's IPC socket to query state, switch workspaces, or trigger reloads.

## Subcommands
- `theia run <cmd>`: Run an application inside Theia.
- `theia start`: Start an empty compositor session.
- `theia shell bar`: Run the desktop status bar as a supervised child process.
- `theia ctl ping`: Check IPC responsiveness.
- `theia ctl reload`: Hot-reload configuration.
- `theia ctl workspace <n>`: Switch active workspace.

## How to test
```bash
cargo build -p theia
cargo test --workspace
```
