use std::fs;
use std::io::Read;
use std::process::Command;

use base64::Engine;
use flate2::read::GzDecoder;
use serde_json::Value;

fn build(source: &std::path::Path, output: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df", "--output"])
        .arg(output)
        .arg(source)
        .output()
        .expect("launch compiler")
}

fn decode_item(item: &Value) -> Value {
    let snbt = item["item_nbt"].as_str().expect("item NBT");
    let prefix = "\"hypercube:codetemplatedata\":'";
    let metadata = snbt
        .split_once(prefix)
        .expect("DF template marker")
        .1
        .split_once('\'')
        .expect("quoted template data")
        .0;
    let metadata: Value = serde_json::from_str(metadata).expect("template metadata JSON");
    assert_eq!(metadata["version"], 1);
    let compressed = base64::engine::general_purpose::STANDARD
        .decode(metadata["code"].as_str().expect("encoded template"))
        .expect("Base64 code");
    let mut json = String::new();
    GzDecoder::new(compressed.as_slice())
        .read_to_string(&mut json)
        .expect("gzip code");
    serde_json::from_str(&json).expect("DF block JSON")
}

#[test]
fn join_template_contains_message_and_giveable_item() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let output = directory.path().join("hello.json");
    let source = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/df_hello.fl"));
    let result = build(source, &output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(&output).expect("item list"))
        .expect("valid item-list JSON");
    assert_eq!(items.as_array().unwrap().len(), 2);
    let item = &items[0];
    assert_eq!(item["event"], "player_join");
    assert!(
        item["item_nbt"]
            .as_str()
            .unwrap()
            .contains("minecraft:ender_chest")
    );
    assert!(
        item["give_command"]
            .as_str()
            .unwrap()
            .starts_with("/give @s minecraft:ender_chest[minecraft:custom_data=")
    );

    let code = decode_item(item);
    let blocks = code["blocks"].as_array().expect("code blocks");
    assert_eq!(blocks.len(), 6);
    assert_eq!(blocks[0]["block"], "event");
    assert_eq!(blocks[0]["action"], "Join");
    assert_eq!(blocks[1]["block"], "set_var");
    assert_eq!(blocks[1]["action"], "x");
    assert_eq!(blocks[1]["args"]["items"][1]["item"]["data"]["name"], "6");
    assert_eq!(blocks[1]["args"]["items"][2]["item"]["data"]["name"], "7");
    assert_eq!(blocks[2]["block"], "if_var");
    assert_eq!(blocks[2]["action"], "=");
    assert_eq!(blocks[2]["args"]["items"][0]["item"]["id"], "var");
    assert_eq!(blocks[2]["args"]["items"][1]["item"]["data"]["name"], "42");
    assert_eq!(blocks[4]["block"], "call_func");
    assert_eq!(blocks[4]["data"], "flang_greet");
    assert_eq!(blocks[5]["direct"], "close");

    let function = decode_item(&items[1]);
    let blocks = function["blocks"].as_array().expect("function blocks");
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0]["block"], "func");
    assert_eq!(blocks[0]["data"], "flang_greet");
    assert_eq!(blocks[1]["block"], "player_action");
    assert_eq!(blocks[1]["action"], "SendMessage");
    assert_eq!(blocks[1]["args"]["items"][0]["item"]["id"], "txt");
    assert_eq!(
        blocks[1]["args"]["items"][0]["item"]["data"]["name"],
        "Hello, world!"
    );
    assert_eq!(blocks[1]["args"]["items"][1]["item"]["id"], "bl_tag");
}

#[test]
fn unsupported_df_event_fails_without_writing_an_item() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source = directory.path().join("unknown.fl");
    fs::write(
        &source,
        "fn handler() {} comp build = comp fn() { register_df_handler(\"not_an_event\", handler); }",
    )
    .expect("write source");
    let output = directory.path().join("unknown.json");
    let result = build(&source, &output);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("unknown DF event"));
    assert!(!output.exists());
}

#[test]
fn sneak_event_is_resolved_from_action_dump() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let output = directory.path().join("sneak.json");
    let source = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/df_sneak.fl"));
    let result = build(source, &output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
    assert_eq!(items.as_array().unwrap().len(), 1);
    let code = decode_item(&items[0]);
    assert_eq!(code["blocks"][0]["block"], "event");
    assert_eq!(code["blocks"][0]["action"], "Sneak");
    assert_eq!(code["blocks"][1]["action"], "SendMessage");
}

#[test]
fn game_event_is_resolved_from_action_dump() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source = directory.path().join("game.fl");
    fs::write(&source, "fn handler() {} comp build = comp fn() { register_df_handler(\"game:PlotStartup\", handler); }").unwrap();
    let output = directory.path().join("game.json");
    let result = build(&source, &output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
    let code = decode_item(&items[0]);
    assert_eq!(code["blocks"][0]["block"], "game_event");
    assert_eq!(code["blocks"][0]["action"], "PlotStartup");
}

#[test]
fn location_value_is_serialized_for_teleport() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let output = directory.path().join("teleport.json");
    let source = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/df_teleport.fl"
    ));
    let result = build(source, &output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
    let code = decode_item(&items[0]);
    let teleport = &code["blocks"][1];
    assert_eq!(teleport["block"], "player_action");
    assert_eq!(teleport["action"], "Teleport");
    let location = &teleport["args"]["items"][0]["item"];
    assert_eq!(location["id"], "loc");
    assert_eq!(location["version"], 0);
    assert_eq!(location["data"]["isBlock"], false);
    assert_eq!(
        location["data"]["loc"],
        serde_json::json!({
            "x":10,"y":80,"z":10,"pitch":0,"yaw":0
        })
    );
    assert_eq!(
        teleport["args"]["items"][1]["item"]["data"]["tag"],
        "Keep Current Rotation"
    );
    assert_eq!(
        teleport["args"]["items"][2]["item"]["data"]["tag"],
        "Keep Velocity"
    );
}

#[test]
fn teleport_rejects_a_number_in_location_slot() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source = directory.path().join("bad_location.fl");
    fs::write(&source, "fn handler() { #dfir player_action \"Teleport\" args(42) tags(..default); } comp build = comp fn() { register_df_handler(\"player:RightClick\", handler); }").unwrap();
    let output = directory.path().join("bad_location.json");
    let result = build(&source, &output);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("needs LOCATION"));
    assert!(!output.exists());
}

#[test]
fn sound_value_uses_dump_versions_and_plays_on_right_click() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let output = directory.path().join("sound.json");
    let source = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/df_sound.fl"));
    let result = build(source, &output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
    let code = decode_item(&items[0]);
    let play = &code["blocks"][1];
    assert_eq!(play["block"], "player_action");
    assert_eq!(play["action"], "PlaySound");
    let dump: Value = serde_json::from_slice(
        &fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/actiondump.json")).unwrap(),
    )
    .unwrap();
    let sound = &play["args"]["items"][0]["item"];
    assert_eq!(sound["id"], "snd");
    assert_eq!(sound["version"], dump["versions"]["snd"]);
    assert_eq!(
        sound["data"]["mappingVersion"],
        dump["versions"]["sound_mapping"]
    );
    assert_eq!(sound["data"]["sound"], "minecraft:block.note_block.pling");
    assert_eq!(sound["data"]["pitch"], 1.0);
    assert_eq!(sound["data"]["vol"], 1.0);
    assert_eq!(
        play["args"]["items"][1]["item"]["data"]["tag"],
        "Sound Source"
    );
    assert_eq!(play["args"]["items"][1]["item"]["data"]["option"], "Master");
}

#[test]
fn unknown_sound_id_is_rejected() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source = directory.path().join("bad_sound.fl");
    fs::write(&source, "fn handler() { #dfir player_action \"PlaySound\" args(df_sound(\"minecraft:no_such_sound\")) tags(..default); } comp build = comp fn() { register_df_handler(\"player:RightClick\", handler); }").unwrap();
    let output = directory.path().join("bad_sound.json");
    let result = build(&source, &output);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("unknown Minecraft sound ID"));
    assert!(!output.exists());
}

#[test]
fn uuid_game_value_flows_into_runtime_message() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let output = directory.path().join("uuid.json");
    let source = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/df_uuid.fl"));
    let result = build(source, &output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
    let code = decode_item(&items[0]);
    assert_eq!(code["blocks"][0]["action"], "Join");
    assert_eq!(code["blocks"].as_array().unwrap().len(), 2);
    let message = &code["blocks"][1];
    assert_eq!(message["action"], "SendMessage");
    assert_eq!(
        message["args"]["items"][0]["item"]["data"]["name"],
        "Your UUID:"
    );
    let uuid = &message["args"]["items"][1]["item"];
    assert_eq!(uuid["id"], "g_val");
    assert_eq!(uuid["data"]["type"], "UUID");
    assert_eq!(uuid["data"]["target"], "Default");
    let dump: Value = serde_json::from_slice(
        &fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/actiondump.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(uuid["version"], dump["versions"]["g_val"]);
}

#[test]
fn unknown_game_value_is_rejected() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source = directory.path().join("bad_game_value.fl");
    fs::write(&source, "fn handler() { let value = #dfir game_value \"NotAValue\" args(); } comp build = comp fn() { register_df_handler(\"player:Join\", handler); }").unwrap();
    let output = directory.path().join("bad_game_value.json");
    let result = build(&source, &output);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("unknown DF game value"));
    assert!(!output.exists());
}

#[test]
fn duplicate_event_alias_is_rejected() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source = directory.path().join("duplicate.fl");
    fs::write(&source, "fn handler() {} comp build = comp fn() { register_df_handler(\"player_join\", handler); register_df_handler(\"player:Join\", handler); }").unwrap();
    let output = directory.path().join("duplicate.json");
    let result = build(&source, &output);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("already registered"));
    assert!(!output.exists());
}

#[test]
fn game_event_does_not_accept_player_placeholder() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source = directory.path().join("game_player.fl");
    fs::write(&source, "fn handler(player: DF_PLAYER) {} comp build = comp fn() { register_df_handler(\"game:PlotStartup\", handler); }").unwrap();
    let output = directory.path().join("game_player.json");
    let result = build(&source, &output);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("unsupported parameters"));
    assert!(!output.exists());
}

#[test]
fn overflowing_arithmetic_is_rejected() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source = directory.path().join("overflow.fl");
    fs::write(
        &source,
        "fn handler(player: DF_PLAYER) { let x = 2_000_000_000; \
            if x + x > 0 { df_send_message(player, \"bad\"); }; } \
         comp build = comp fn() { register_df_handler(\"player_join\", handler); }",
    )
    .expect("write source");
    let output = directory.path().join("overflow.json");
    let result = build(&source, &output);
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("does not fit i32"),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!output.exists());
}

#[test]
fn ordinary_if_keeps_both_runtime_branches() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source = directory.path().join("branches.fl");
    fs::write(
        &source,
        "fn handler(player: DF_PLAYER) { \
            if false { df_send_message(player, \"then\"); } \
            else { df_send_message(player, \"else\"); }; \
         } \
         comp build = comp fn() { register_df_handler(\"player_join\", handler); }",
    )
    .expect("write source");
    let output = directory.path().join("branches.json");
    let result = build(&source, &output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(&output).expect("item list"))
        .expect("valid item-list JSON");
    let code = decode_item(&items[0]);
    let blocks = code["blocks"].as_array().expect("code blocks");
    assert_eq!(blocks[1]["block"], "if_var");
    assert_eq!(
        blocks[3]["args"]["items"][0]["item"]["data"]["name"],
        "then"
    );
    assert_eq!(blocks[5]["block"], "else");
    assert_eq!(
        blocks[7]["args"]["items"][0]["item"]["data"]["name"],
        "else"
    );
}
