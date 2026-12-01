use std::fs;
use std::io::Read;
use std::process::Command;

use base64::Engine;
use flate2::read::GzDecoder;
use serde_json::Value;

fn decode(item: &Value) -> Value {
    let nbt = item["item_nbt"].as_str().expect("item NBT");
    let metadata = nbt
        .split_once("\"hypercube:codetemplatedata\":'")
        .expect("template marker")
        .1
        .split_once('\'')
        .expect("template data")
        .0;
    let metadata: Value = serde_json::from_str(metadata).expect("metadata");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(metadata["code"].as_str().expect("code"))
        .expect("Base64");
    let mut code = String::new();
    GzDecoder::new(bytes.as_slice())
        .read_to_string(&mut code)
        .expect("gzip");
    serde_json::from_str(&code).expect("code JSON")
}

#[test]
fn click_counter_uses_game_variable_across_two_events() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let output = directory.path().join("counter.json");
    let result = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df", "--output"])
        .arg(&output)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/df_click_counter.fl"
        ))
        .output()
        .expect("build counter");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(&output).expect("item list")).unwrap();
    let items = items.as_array().unwrap();
    assert_eq!(items.len(), 2);

    let startup = decode(&items[0]);
    let startup = startup["blocks"].as_array().unwrap();
    assert_eq!(startup[0]["block"], "game_event");
    assert_eq!(startup[0]["action"], "PlotStartup");
    assert_eq!(startup[1]["action"], "=");
    let counter = &startup[1]["args"]["items"][0]["item"];
    assert_eq!(counter["data"]["name"], "__flang_game_clicks");
    assert_eq!(counter["data"]["scope"], "unsaved");
    assert_eq!(startup[1]["args"]["items"][1]["item"]["data"]["name"], "0");

    let click = decode(&items[1]);
    let click = click["blocks"].as_array().unwrap();
    assert_eq!(click[0]["block"], "event");
    assert_eq!(click[0]["action"], "RightClick");
    assert_eq!(click[1]["action"], "+=");
    assert_eq!(click[1]["args"]["items"][0]["item"], *counter);
    assert_eq!(click[1]["args"]["items"][1]["item"]["data"]["name"], "1");
    assert_eq!(click[2]["action"], "SendMessage");
    assert_eq!(
        click[2]["args"]["items"][0]["item"]["data"]["name"],
        "Plot clicks:"
    );
    assert_eq!(click[3]["action"], "SendMessage");
    assert_eq!(click[3]["args"]["items"][0]["item"], *counter);
}
