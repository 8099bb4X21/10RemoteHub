use serde_json::Value;
use std::fs;
use std::process::Command;

fn cli_bin() -> &'static str {
    env!("CARGO_BIN_EXE_10remotehub-cli")
}

#[test]
fn cli_actions_kinds_and_dry_run_mutation_workflow() {
    // 1. `actions kinds --json`
    let out = Command::new(cli_bin())
        .args(["actions", "kinds", "--json"])
        .output()
        .expect("run 10remotehub-cli");
    assert!(out.status.success());
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed["ok"], true);
    let kinds = parsed["kinds"].as_array().unwrap();
    assert!(kinds.iter().any(|k| k["kind"] == "mac_shortcut"));
    // Legacy "app" must not be exposed as a new kind.
    assert!(!kinds.iter().any(|k| k["kind"] == "app"));

    // 2. Seed a temp config dir with a v0.3.x remotes.json and test status / dry-run / real write
    let dir = std::env::temp_dir().join(format!(
        "remotehub-cli-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let sample = r#"{
        "version": 2,
        "active": "r1",
        "settings": {},
        "remotes": [{
            "id": "r1",
            "name": "测试遥控器",
            "connections": [{"transport": "USB", "vendor": 1046, "product": 1538}],
            "voice_protocol": "usb-0416-0602",
            "active_profile_id": "p1",
            "profiles": [{
                "id": "p1",
                "name": "默认",
                "vendor": 1046,
                "product": 1538,
                "version": 1,
                "buttons": [{
                    "id": "b1",
                    "name": "确定",
                    "trigger": "hid:7:40",
                    "rect": [0.2, 0.2, 0.1, 0.1]
                }],
                "app_layers": []
            }]
        }]
    }"#;
    fs::write(dir.join("remotes.json"), sample).unwrap();

    // dry-run keys set must NOT modify file on disk
    let dry = Command::new(cli_bin())
        .args([
            "--config-dir",
            dir.to_str().unwrap(),
            "--json",
            "--dry-run",
            "keys",
            "set",
            "b1",
            "--action",
            r#"{"kind":"shortcut","keys":["cmd","s"]}"#,
        ])
        .output()
        .unwrap();
    assert!(dry.status.success());
    let dry_val: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(dry_val["dry_run"], true);
    let after_dry = fs::read_to_string(dir.join("remotes.json")).unwrap();
    assert_eq!(after_dry, sample);

    // real write persists cleanly
    let write_out = Command::new(cli_bin())
        .args([
            "--config-dir",
            dir.to_str().unwrap(),
            "--json",
            "keys",
            "set",
            "b1",
            "--action",
            r#"{"kind":"shortcut","keys":["cmd","s"]}"#,
        ])
        .output()
        .unwrap();
    assert!(write_out.status.success());

    // keys list reflects new shortcut
    let list_out = Command::new(cli_bin())
        .args(["--config-dir", dir.to_str().unwrap(), "--json", "keys", "list"])
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_val: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_val["keys"][0]["tap"]["kind"], "shortcut");

    let _ = fs::remove_dir_all(&dir);
}
