use std::fs;
use std::io::Read;
use std::process::Command;

use base64::Engine;
use flate2::read::GzDecoder;
use serde_json::Value;

fn decode(item: &Value) -> Value {
    let nbt = item["item_nbt"].as_str().unwrap();
    let metadata = nbt
        .split_once("\"hypercube:codetemplatedata\":'")
        .unwrap()
        .1
        .split_once('\'')
        .unwrap()
        .0;
    let metadata: Value = serde_json::from_str(metadata).unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(metadata["code"].as_str().unwrap())
        .unwrap();
    let mut code = String::new();
    GzDecoder::new(bytes.as_slice())
        .read_to_string(&mut code)
        .unwrap();
    serde_json::from_str(&code).unwrap()
}

#[test]
fn source_dfir_emits_action_and_metadata_defaults() {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("actionbar.json");
    let result = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df", "--output"])
        .arg(&output)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/df_action_bar.fl"
        ))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
    let click = decode(&items[1]);
    let blocks = click["blocks"].as_array().unwrap();
    assert_eq!(blocks[1]["block"], "set_var");
    assert_eq!(blocks[1]["action"], "+=");
    assert_eq!(
        blocks[1]["args"]["items"][0]["item"]["data"]["name"],
        "__flang_game_clicks"
    );
    assert_eq!(blocks[1]["args"]["items"][1]["item"]["data"]["name"], "1");
    assert_eq!(blocks[2]["block"], "player_action");
    assert_eq!(blocks[2]["action"], "ActionBar");
    let args = blocks[2]["args"]["items"].as_array().unwrap();
    assert_eq!(args[0]["item"]["data"]["name"], "Plot clicks:");
    assert_eq!(args[1]["item"]["data"]["name"], "__flang_game_clicks");
    let dump: Value = serde_json::from_slice(
        &fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/actiondump.json")).unwrap(),
    )
    .unwrap();
    let action = dump["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["codeblockName"] == "PLAYER ACTION" && action["name"] == "ActionBar")
        .unwrap();
    for tag in action["tags"].as_array().unwrap() {
        let emitted = args
            .iter()
            .find(|item| item["item"]["data"]["tag"] == tag["name"])
            .expect("default tag emitted");
        assert_eq!(emitted["slot"], tag["slot"]);
        let expected = if tag["name"] == "Text Value Merging" {
            "Add spaces"
        } else {
            tag["defaultOption"].as_str().unwrap()
        };
        assert_eq!(emitted["item"]["data"]["option"], expected);
    }
}

#[test]
fn source_dfir_prefers_latest_padded_sign_name() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("modern.fl");
    let output = directory.path().join("modern.json");
    fs::write(&source, "fn on_click() { #dfir player_action \"SetAbsorption\" args(df_num(1)); }\ncomp build = comp fn() { register_df_handler(\"player_right_click\", on_click); }").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df", "--output"])
        .arg(&output)
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!String::from_utf8_lossy(&result.stderr).contains("legacy"));
    let items: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
    let code = decode(&items[0]);
    assert_eq!(code["blocks"][1]["action"], " SetAbsorption ");
}

#[test]
fn source_dfir_warns_for_legacy_only_action() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("legacy.fl");
    fs::write(&source, "fn on_click() { #dfir player_action \"ClearChat\" args(); }\ncomp build = comp fn() { register_df_handler(\"player_right_click\", on_click); }").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["check", "--target", "df"])
        .arg(source)
        .output()
        .unwrap();
    assert!(result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("warning:"));
    assert!(stderr.contains("ClearChat' is legacy"));
    assert!(stderr.contains("SendMessage"));
}

#[test]
fn source_dfir_variable_slot_needs_reference() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("bad_variable.fl");
    let output = directory.path().join("bad_variable.json");
    fs::write(&source, "fn on_click() { #dfir set_var \"+=\" args(df_num(1), df_num(1)); }\ncomp build = comp fn() { register_df_handler(\"player_right_click\", on_click); }").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df", "--output"])
        .arg(output)
        .arg(source)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("requires a variable reference"));
}

#[test]
fn source_dfir_rejects_unknown_action_and_tag() {
    let directory = tempfile::tempdir().unwrap();
    for (fragment, expected) in [
        (
            "#dfir player_action \"NoSuchAction\" args(\"x\");",
            "unknown DF action",
        ),
        (
            "#dfir player_action \"ActionBar\" args(\"x\") tags(\"NoSuchTag\" = \"yes\");",
            "unknown DF tag",
        ),
        (
            "#dfir player_action \"ActionBar\" args(true) tags(..default);",
            "DF argument 1 needs COMPONENT",
        ),
        (
            "#dfir player_action \"ActionBar\" args(\"x\");",
            "include '..default'",
        ),
        ("#dfir event \"Sneak\" args();", "supports action blocks"),
    ] {
        let source = directory.path().join("bad.fl");
        fs::write(&source, format!("fn on_click() {{ {fragment} }}\ncomp build = comp fn() {{ register_df_handler(\"player_right_click\", on_click); }}")).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_flang"))
            .args(["check", "--target", "df"])
            .arg(&source)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains(expected));
    }
}
