use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;

use base64::Engine;
use flate2::read::GzDecoder;
use serde_json::Value;

fn build(target: &str, source: &Path, output: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", target, "--output"])
        .arg(output)
        .arg(source)
        .output()
        .expect("launch compiler")
}

fn decode(item: &Value) -> Value {
    let nbt = item["item_nbt"].as_str().expect("item NBT");
    let encoded_metadata = nbt
        .split_once("\"hypercube:codetemplatedata\":'")
        .expect("template marker")
        .1
        .split_once('\'')
        .expect("template metadata")
        .0;
    let metadata: Value = serde_json::from_str(encoded_metadata).expect("metadata JSON");
    let compressed = base64::engine::general_purpose::STANDARD
        .decode(metadata["code"].as_str().expect("template code"))
        .expect("Base64 code");
    let mut code = String::new();
    GzDecoder::new(compressed.as_slice())
        .read_to_string(&mut code)
        .expect("gzip code");
    serde_json::from_str(&code).expect("code JSON")
}

#[test]
fn pure_function_is_used_at_build_time_on_pc_and_in_df() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/three_settings.fl"
    ));

    let pc = directory.path().join("three_settings");
    let pc_build = build("pc", source, &pc);
    assert!(
        pc_build.status.success(),
        "{}",
        String::from_utf8_lossy(&pc_build.stderr)
    );
    let run = Command::new(&pc).output().expect("run PC executable");
    assert_eq!(run.status.code(), Some(42));

    let df = directory.path().join("three_settings.json");
    let df_build = build("df", source, &df);
    assert!(
        df_build.status.success(),
        "{}",
        String::from_utf8_lossy(&df_build.stderr)
    );
    let items: Value =
        serde_json::from_slice(&fs::read(&df).expect("DF item list")).expect("valid item list");
    let items = items.as_array().expect("items");
    assert_eq!(items.len(), 2);
    let event = decode(&items[0]);
    let event_blocks = event["blocks"].as_array().expect("event blocks");
    assert_eq!(event_blocks[0]["action"], "Join");
    assert_eq!(event_blocks[1]["block"], "call_func");
    assert_eq!(event_blocks[1]["data"], "flang_answer");
    let result_variable = &event_blocks[1]["args"]["items"][0]["item"];
    assert_eq!(result_variable["id"], "var");
    assert_eq!(result_variable["data"]["scope"], "line");
    assert_eq!(event_blocks[2]["block"], "if_var");
    assert_eq!(
        event_blocks[2]["args"]["items"][0]["item"]["data"]["name"],
        result_variable["data"]["name"]
    );
    assert_eq!(
        event_blocks[2]["args"]["items"][1]["item"]["data"]["name"],
        "42"
    );
    assert!(event_blocks.iter().any(|block| {
        block["block"] == "player_action"
            && block["action"] == "SendMessage"
            && block["args"]["items"][0]["item"]["data"]["name"] == "The answer is 42"
    }));

    let function = decode(&items[1]);
    let blocks = function["blocks"].as_array().expect("function blocks");
    assert_eq!(blocks[0]["data"], "flang_answer");
    let parameter = &blocks[0]["args"]["items"][0]["item"];
    assert_eq!(parameter["id"], "pn_el");
    assert_eq!(parameter["data"]["name"], "@__flang_result");
    assert_eq!(parameter["data"]["type"], "var");
    assert!(parameter["data"].get("default_value").is_none());
    assert_eq!(parameter["data"]["description"], "result");
    assert_eq!(parameter["data"]["note"], "");
    assert_eq!(blocks[1]["block"], "set_var");
    assert_eq!(blocks[1]["action"], "x");
    assert_eq!(blocks[1]["args"]["items"][1]["item"]["data"]["name"], "6");
    assert_eq!(blocks[1]["args"]["items"][2]["item"]["data"]["name"], "7");
    assert_eq!(blocks[2]["action"], "=");
    assert_eq!(
        blocks[2]["args"]["items"][0]["item"]["data"]["name"],
        "@__flang_result"
    );
    assert_eq!(blocks[3]["block"], "control");
    assert_eq!(blocks[3]["action"], "Return");

    let changed = directory.path().join("changed.fl");
    fs::write(
        &changed,
        fs::read_to_string(source)
            .unwrap()
            .replace("6 * 7", "6 * 6"),
    )
    .expect("write changed source");
    let rejected = build("pc", &changed, &directory.path().join("changed"));
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("shared answer changed"));
}

#[test]
fn df_reports_unavailable_string_return() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source = directory.path().join("unsupported.fl");
    fs::write(
        &source,
        "fn message() -> str { \"hello\" } \
         fn on_join(player: DF_PLAYER) { df_send_message(player, message()); } \
         comp build = comp fn() { register_df_handler(\"player_join\", on_join); }",
    )
    .expect("write source");
    let output = directory.path().join("unsupported.json");
    let result = build("df", &source, &output);
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains("DF call to 'message' has an unsupported result type"),
        "{error}"
    );
    assert!(!output.exists());
}
