"""Linux regressions for MCP hit testing and standalone snapshot references."""

import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import time


def run_window(ready, x, y, name):
    import gi

    gi.require_version("Gtk", "3.0")
    from gi.repository import GLib, Gtk

    window = Gtk.Window(title=f"{name} window")
    window.set_default_size(200, 120)
    window.move(int(x), int(y))
    button = Gtk.Button(label=name)
    button.connect("clicked", lambda *_: ready.with_suffix(".clicked").touch())
    window.add(button)
    window.show_all()
    GLib.timeout_add(500, lambda: (ready.touch(), False)[1])
    Gtk.main()


def wait_for(path):
    deadline = time.monotonic() + 5
    while not path.exists():
        if time.monotonic() >= deadline:
            raise AssertionError(f"Timed out waiting for {path.name}")
        time.sleep(0.03)


def check_hit_testing(server, env):
    requests = []
    for request_id, (x, y) in enumerate([(100, 80), (500, 450), (900, 650)]):
        requests.append({
            "jsonrpc": "2.0",
            "id": request_id,
            "method": "tools/call",
            "params": {
                "name": "get_accessibility_tree",
                "arguments": {"x": x, "y": y, "max_depth": 0},
            },
        })
    replies = subprocess.run(
        [server], env=env, input="".join(json.dumps(r) + "\n" for r in requests),
        capture_output=True, text=True, check=True, timeout=15,
    )
    nodes = []
    for line in replies.stdout.splitlines():
        response = json.loads(line)
        nodes.append(json.loads(response["result"]["content"][0]["text"]))
    assert [(node["role"], node["name"]) for node in nodes[:2]] == [
        ("Button", "Cura Test One"), ("Button", "Cura Test Two")
    ], nodes
    assert nodes[2]["role"] == "DesktopFrame", nodes[2]
    assert all(node["children"] == [] for node in nodes), nodes


def check_snapshot_references(cli, root, env):
    def snapshot():
        return json.loads(subprocess.check_output([cli, "snapshot"], env=env, text=True, timeout=15))

    def click(snap, check):
        target = next(item for item in snap["items"] if item["name"] == "Cura Test One")
        return subprocess.run(
            [cli, "click", "--snapshot-id", snap["snapshot_id"], "--ref", target["ref"]],
            env=env, check=check, capture_output=True, text=True, timeout=15,
        )

    previous = snapshot()
    current = snapshot()
    assert Path(current["refs_path"]).parent == root / "runtime" / "cura"
    stale = click(previous, check=False)
    assert stale.returncode != 0 and "snapshot expired" in stale.stderr, stale
    assert not (root / "one.clicked").exists()
    clicked = json.loads(click(current, check=True).stdout)
    assert clicked["ok"], clicked
    wait_for(root / "one.clicked")


def check(server, cli, root):
    runtime = root / "runtime"
    runtime.mkdir(mode=0o700)
    env = {**os.environ, "CONFIG_DIR": str(root / "cura"), "XDG_CACHE_HOME": str(root / "cache"),
           "XDG_CONFIG_HOME": str(root / "config"), "XDG_RUNTIME_DIR": str(runtime)}
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("AT_SPI_BUS_ADDRESS", None)
    env.pop("A11Y_CLI_REFS", None)
    env["NO_AT_BRIDGE"] = "0"
    windows = []
    try:
        for tag, x, y, title in [("one", 40, 40, "Cura Test One"), ("two", 420, 380, "Cura Test Two")]:
            ready = root / tag
            windows.append(subprocess.Popen(
                [sys.executable, __file__, "--fixture", ready, str(x), str(y), title], env=env,
            ))
            wait_for(ready)
        check_hit_testing(server, env)
        check_snapshot_references(cli, root, env)
    finally:
        for window in windows:
            window.terminate()
            window.wait(timeout=5)


if __name__ == "__main__":
    if sys.argv[1] == "--fixture":
        run_window(Path(sys.argv[2]), *sys.argv[3:])
    else:
        with TemporaryDirectory(prefix="cura-atspi-test-") as directory:
            check(sys.argv[1], sys.argv[2], Path(directory))
        print("GTK hit testing and snapshot reference regressions passed")
