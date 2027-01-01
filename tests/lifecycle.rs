use std::process::Command;

#[test]
fn cli_against_loopback_https_and_node_ipc() {
    // Use the real Node IPC implementation as the peer for the Rust binary.
    // No npm packages, installed application or live account are involved.
    let result = Command::new("node")
        .arg("tests/fixtures/lifecycle.mjs")
        .arg(env!("CARGO_BIN_EXE_grokbot-headless-rs"))
        .env_remove("NODE_OPTIONS")
        .output()
        .expect("install Node.js to run the fake daemon");
    assert!(
        result.status.success(),
        "lifecycle fixture failed ({}): {}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
}
