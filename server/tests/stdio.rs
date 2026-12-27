use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn server(config_root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_computer-use-mcp"));
    command
        .env("CONFIG_DIR", config_root.join("agentboster-cli"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    command
}

fn exchange(command: &mut Command, requests: &[Value]) -> Vec<Value> {
    let mut child = command.spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for request in requests {
            writeln!(stdin, "{request}").unwrap();
        }
    }
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success(), "{:?}", result.status);
    String::from_utf8(result.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn mcp_ping_returns_empty_result() {
    let root = tempfile::tempdir().unwrap();
    let responses = exchange(
        &mut server(root.path())
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY"),
        &[
            json!({"jsonrpc": "2.0", "method": "initialize", "id": 1, "params": {
                "protocolVersion": "2024-11-05"
            }}),
            json!({"jsonrpc": "2.0", "method": "ping", "id": 2}),
        ],
    );
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(
        responses[1],
        json!({"jsonrpc": "2.0", "id": 2, "result": {}})
    );
}

#[cfg(target_os = "linux")]
#[test]
fn wayland_without_xwayland_omits_raw_input_but_keeps_accessibility() {
    let root = tempfile::tempdir().unwrap();
    let outputs = exchange(
        server(root.path())
            .env_remove("DISPLAY")
            .env("WAYLAND_DISPLAY", "cura-test-no-compositor")
            .env("XDG_RUNTIME_DIR", root.path()),
        &[
            json!({"jsonrpc": "2.0", "method": "initialize", "id": 1}),
            json!({"jsonrpc": "2.0", "method": "tools/list", "id": 2}),
            json!({"jsonrpc": "2.0", "method": "tools/call", "id": 3, "params": {
                "name": "mouse_move",
                "arguments": {"x": 10, "y": 20}
            }}),
        ],
    );
    let capabilities = &outputs[0]["result"]["capabilities"]["computerUse"];
    assert_eq!(capabilities["displayServer"], "wayland");
    assert_eq!(capabilities["inputAvailable"], false);
    let names: Vec<_> = outputs[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(!names.contains(&"mouse_move"));
    assert!(!names.contains(&"key_event"));
    assert!(names.contains(&"get_accessibility_snapshot"));
    assert_eq!(outputs[2]["error"]["code"], -32000);
    assert!(
        outputs[2]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unavailable")
    );
}
