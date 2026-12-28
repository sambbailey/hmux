//! What the bundled configs let the window reach and run.

use hmux_lib::ssh_tunnel::TUNNEL_PORTS;

/// The `ws://127.0.0.1:<port>` sources in a config's `connect-src`.
fn csp_ws_ports(conf: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(conf).unwrap();
    let csp = v["app"]["security"]["csp"].as_str().unwrap();
    let connect = csp
        .split(';')
        .map(str::trim)
        .find(|d| d.starts_with("connect-src"))
        .unwrap();
    connect
        .split_whitespace()
        .filter_map(|src| src.strip_prefix("ws://127.0.0.1:"))
        .map(String::from)
        .collect()
}

#[test]
fn the_csp_allows_websockets_to_our_own_ports_and_no_others() {
    // The local servers (prod, dev, QA, test runs), then the tunnels.
    let want: Vec<String> = (47600..=47603)
        .chain(TUNNEL_PORTS)
        .map(|p| p.to_string())
        .collect();
    for conf in [
        include_str!("../tauri.conf.json"),
        include_str!("../tauri.dev.conf.json"),
        include_str!("../tauri.qa.conf.json"),
    ] {
        assert_eq!(csp_ws_ports(conf), want);
    }
}

/// The QA driver evaluates scripts in the window, so the QA build alone
/// allows `eval`; the builds people work in never do.
#[test]
fn only_the_qa_build_allows_eval() {
    assert!(include_str!("../tauri.qa.conf.json").contains("'unsafe-eval'"));
    assert!(!include_str!("../tauri.conf.json").contains("unsafe-eval"));
    assert!(!include_str!("../tauri.dev.conf.json").contains("unsafe-eval"));
}
