# Computer Use MCP Server

Cross-platform [MCP](https://modelcontextprotocol.io/) server that exposes computer-use tools — screenshots, mouse/keyboard input, and accessibility tree queries — over JSON-RPC 2.0 on stdio. Used by the AgentBoster CLI desktop app to let AI agents interact with the user's desktop.

---

## Architecture

```mermaid
flowchart TB
  subgraph server["computer-use-mcp-server (binary)"]
    JSONRPC["JSON-RPC 2.0 stdio"]
    INIT["initialize"]
    TOOLS["tools/list + tools/call"]
    JSONRPC --> INIT
    JSONRPC --> TOOLS
  end

  subgraph core["computer-use-core (library)"]
    CAP["capability detection"]
    SS["screenshot capture + scale"]
    INPUT["input controller (enigo)"]
    AX["accessibility tree"]
    SAFETY["terminal window detection"]
    LOCK["session lock"]
    COORD["coordinate mapping"]
  end

  TOOLS --> CAP
  TOOLS --> SS
  TOOLS --> INPUT
  TOOLS --> AX
  TOOLS --> SAFETY
  INIT --> LOCK
  INPUT --> COORD
```

### Crate layout

| Crate | Directory | What it does |
|-------|-----------|--------------|
| `computer-use-core` | `core/` | Platform-abstracted library: screenshot capture, input injection (enigo), accessibility tree reading, terminal window detection, coordinate mapping, session locking. No I/O — all side effects are in the server binary. |
| `computer-use-mcp-server` | `server/` | Thin MCP server binary. Reads JSON-RPC requests from stdin, dispatches to `computer-use-core`, writes responses to stdout. |
| `a11y-cli` | `crates/a11y-cli/` | Memoh's Linux AT-SPI helper source, shared by the MCP server and the standalone CLI. |

---

## Platform support

| Platform | Display | Input | Accessibility | Terminal masking |
|----------|---------|-------|---------------|-----------------|
| **macOS** | Quartz (always available) | enigo | AX API (`accessibility-sys`) — requires Accessibility permission | Per-window via `CGWindowListCopyWindowInfo` |
| **Windows** | Win32 (always available) | enigo | UIAutomation (`uiautomation` crate) | Per-window via `EnumWindows` class/title matching |
| **Linux** | X11 or Wayland (`DISPLAY` / `WAYLAND_DISPLAY`) | enigo via X11 or XWayland | AT-SPI2 via `atspi` + `zbus` crates | Conservative fallback: masks bottom 1/3 of screen |

---

## MCP tools

The server exposes the following tools (conditional on capabilities):

| Tool | Description | Always available |
|------|-------------|------------------|
| `screenshot` | Capture and scale a monitor. Returns base64 PNG + metadata. | Yes (if display exists) |
| `mouse_move` | Move cursor to (x, y) in screenshot-scaled coordinates. | If `inputAvailable` |
| `mouse_click` | Click at (x, y). Supports left/right/middle/back/forward, single/double. | If `inputAvailable` |
| `mouse_drag` | Drag from one point to another. | If `inputAvailable` |
| `key_event` | Press a key, optionally with modifiers. | If `inputAvailable` |
| `type_text` | Type a string via simulated keystrokes. | If `inputAvailable` |
| `get_accessibility_tree` | Get the accessibility element at screen coordinates. | If display + accessibility |
| `get_focused_element` | Get the currently focused accessibility element. | If display + accessibility |
| `get_accessibility_snapshot` | List visible accessible elements with bounds in native desktop pixels. | Linux with display + accessibility |
| `accessibility_action` | Click, insert text, or replace text by accessibility ref. | Linux with display + accessibility |

### Coordinate system

Input coordinates are in **screenshot-scaled space**. The server uses the latest screenshot to map each axis back to desktop coordinates. On macOS those coordinates are logical points. If no screenshot has been taken yet, the detected display scale factor is used as fallback.

---

## Terminal safety

By default (`allow_terminal_edit = false`), the server:

1. **Masks terminal windows** in screenshots so the model cannot read terminal content.
2. **Rejects input operations** when the foreground window is a terminal (macOS/Windows only; Linux lacks a reliable cross-desktop foreground-window API).

Set `allow_terminal_edit = true` in the `initialize` params to disable both protections.

---

## Session locking

CLI and desktop sessions under the same configuration root share an exclusive OS lock on `computer-use.guard` in the parent of `CONFIG_DIR`. The OS releases the lock when the holder exits. Cura also publishes a PID marker in its own configuration directory for older clients.

---

## Build

```bash
cd subpackage/computer-use-mcp

# Debug build, including the standalone Linux a11y-cli
cargo build --workspace

# Release binary
cargo build --release

# Run tests
cargo test --workspace
```

The binary is at `target/release/computer-use-mcp` (or `target/debug/computer-use-mcp`).

On Linux, run the GTK regression for point queries and stale refs after the debug build. It uses Xvfb, D-Bus, and Python with GTK 3 bindings.

```bash
xvfb-run -a -s '-screen 0 1024x768x24' dbus-run-session -- \
  python3 server/tests/linux_atspi.py target/debug/computer-use-mcp target/debug/a11y-cli
```

### Dependencies

Key dependencies (see `core/Cargo.toml` for full list):

| Crate | Purpose |
|-------|---------|
| `xcap` | Cross-platform screen capture |
| `enigo` | Cross-platform input simulation |
| `image` | PNG encoding and scaling |
| `rdev` | Global Escape key hook for abort |
| `serde` / `serde_json` | JSON serialization |
| `chrono` | Timestamps for lock files |

Platform-specific:

| Platform | Crates |
|----------|--------|
| macOS | `accessibility-sys`, `core-foundation`, `core-graphics` |
| Windows | `uiautomation`, `winapi` |
| Linux | `atspi`, `zbus`, `tokio` |

---

## Configuration

Server environment variables:

| Variable | Default | Purpose |
|----------|---------|---------|
| `CONFIG_DIR` | `~/.config/agentboster-cli` | Directory for the session lock file |
| `SESSION_ID` | `mcp-server` | Session identifier written to the lock file |

### Linux accessibility snapshots

Cura builds the bundled [Memoh helper](crates/a11y-cli/UPSTREAM.md) with the workspace and calls it in-process. The MCP server resolves AT-SPI through the active desktop session's D-Bus connection.

`get_accessibility_snapshot` takes an optional `limit` from 1 to 300 and defaults to 100. The result contains `snapshot_id`, `truncated`, and an `items` list with each element's `ref`, role, name, and bounds in native desktop coordinates.

Pass the returned `snapshot_id` and the chosen element's `ref` to `accessibility_action`, with `action` set to `click`, `type`, or `fill`. Both text actions require a `text` string. `type` inserts at the caret, and `fill` replaces the contents. An empty `fill` clears the field. Refs belong to the latest successful snapshot in the current MCP session. Actions use AT-SPI directly and report an error when the target cannot perform the requested operation.

For the screenshot-relative mouse tools, subtract the screenshot's `monitorOrigin` from the point, then divide the X coordinate by `scaleFactor` and the Y coordinate by `scaleFactorY`.

On Linux, `cargo run -p a11y-cli -- --help` shows the standalone `probe`, `snapshot`, `click`, `type`, and `fill` commands. Pass `--snapshot-id` and `--ref` from the latest standalone snapshot to each action. By default, refs are stored per desktop bus in the user runtime or cache directory. Use `AT_SPI_BUS_ADDRESS` to select a bus and `A11Y_CLI_REFS` to give separate callers on the same bus their own refs files.

---

## MCP protocol

The server implements MCP protocol version `2024-11-05` over newline-delimited JSON-RPC 2.0 on stdio. Notifications (requests without `id`) are silently ignored.

### initialize response

```json
{
  "protocolVersion": "2024-11-05",
  "capabilities": { "tools": {}, "computerUse": { ... } },
  "serverInfo": { "name": "computer-use-mcp", "version": "0.1.0" },
  "settings": { "allow_terminal_edit": false }
}
```

The `computerUse` capability block includes: `hasDisplay`, `platform`, `displayServer`, `displayResolution`, `scaleFactor`, `accessibilityGranted`, `isAdmin`, `issues`.

---

## Escape hook

`EscapeHook` (in `safety.rs`) runs a background thread listening for global Escape key presses via `rdev`. Callers can poll `is_aborted()` and `reset()` the flag. This allows users to abort long-running computer-use operations.

---

## Related documentation

- [Root README](../../README.md) — platform architecture
- [`cli/README.md`](../cli/README.md) — terminal client (uses this MCP server for desktop features)
- [`dbushelper/README.md`](../dbushelper/README.md) — agentd's AT-SPI2 client (different from this crate's Linux accessibility backend)
