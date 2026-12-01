use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;

use base64::Engine;
use flate2::read::GzDecoder;
use serde_json::Value;

fn decode(item: &Value) -> Value {
    let metadata: Value = serde_json::from_str(
        item["item_nbt"]
            .as_str()
            .unwrap()
            .split_once("\"hypercube:codetemplatedata\":'")
            .unwrap()
            .1
            .split_once('\'')
            .unwrap()
            .0,
    )
    .unwrap();
    let compressed = base64::engine::general_purpose::STANDARD
        .decode(metadata["code"].as_str().unwrap())
        .unwrap();
    let mut code = String::new();
    GzDecoder::new(compressed.as_slice())
        .read_to_string(&mut code)
        .unwrap();
    serde_json::from_str(&code).unwrap()
}

fn named_template<'a>(items: &'a [Value], name: &str) -> &'a Value {
    items.iter().find(|item| item["name"] == name).unwrap()
}

#[test]
fn uuid_helper_passes_values_in_order_to_a_separate_function_line() {
    let output = tempfile::NamedTempFile::new().unwrap();
    let source = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/df_uuid_helper.fl"
    ));
    let build = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df", "--output"])
        .arg(output.path())
        .arg(source)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let items: Value = serde_json::from_slice(&fs::read(output.path()).unwrap()).unwrap();
    let items = items.as_array().unwrap();
    assert_eq!(items.len(), 2);
    let event = decode(&items[0]);
    let event_blocks = event["blocks"].as_array().unwrap();
    assert_eq!(event_blocks.len(), 2);
    let call = &event_blocks[1];
    assert_eq!(call["block"], "call_func");
    assert_eq!(call["data"], "flang_show_uuid");
    let call_args = call["args"]["items"].as_array().unwrap();
    assert_eq!(call_args.len(), 2);
    assert_eq!(call_args[0]["slot"], 0);
    assert_eq!(call_args[0]["item"]["id"], "txt");
    assert_eq!(call_args[0]["item"]["data"]["name"], "Your UUID:");
    assert_eq!(call_args[1]["slot"], 1);
    assert_eq!(call_args[1]["item"]["id"], "g_val");
    assert_eq!(call_args[1]["item"]["data"]["type"], "UUID");

    let function = decode(&items[1]);
    let blocks = function["blocks"].as_array().unwrap();
    let parameters = blocks[0]["args"]["items"].as_array().unwrap();
    assert_eq!(parameters.len(), 2);
    for (index, name) in ["prefix", "uuid"].iter().enumerate() {
        let parameter = &parameters[index];
        assert_eq!(parameter["slot"], index);
        assert_eq!(parameter["item"]["id"], "pn_el");
        assert_eq!(parameter["item"]["data"]["type"], "txt");
        assert_eq!(
            parameter["item"]["data"]["name"],
            format!("@__flang_arg_{name}")
        );
        assert!(parameter["item"]["data"].get("default_value").is_none());
    }
    assert_eq!(blocks[1]["block"], "player_action");
    assert_eq!(blocks[1]["action"], "SendMessage");
    for (index, name) in ["prefix", "uuid"].iter().enumerate() {
        let arg = &blocks[1]["args"]["items"][index]["item"];
        assert_eq!(arg["id"], "var");
        assert_eq!(arg["data"]["scope"], "line");
        assert_eq!(arg["data"]["name"], format!("@__flang_arg_{name}"));
    }
}

#[test]
fn result_reference_precedes_numeric_input_parameter() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("number.fl");
    fs::write(
        &source,
        "fn identity(n: i32) -> i32 { n } \
         fn on_join() { let answer = identity(42); if answer == 42 { \
         #dfir player_action \"SendMessage\" args(\"yes\") tags(..default); } } \
         comp build = comp fn() { register_df_handler(\"player:Join\", on_join); }",
    )
    .unwrap();
    let output = directory.path().join("number.json");
    let build = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df", "--output"])
        .arg(&output)
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
    let event = decode(&items[0]);
    let call_args = event["blocks"][1]["args"]["items"].as_array().unwrap();
    assert_eq!(call_args[0]["slot"], 0);
    assert_eq!(call_args[0]["item"]["id"], "var");
    assert_eq!(call_args[1]["slot"], 1);
    assert_eq!(call_args[1]["item"]["id"], "num");
    assert_eq!(call_args[1]["item"]["data"]["name"], "42");
    let function = decode(&items[1]);
    let header = function["blocks"][0]["args"]["items"].as_array().unwrap();
    assert_eq!(header[0]["item"]["data"]["type"], "var");
    assert_eq!(header[1]["item"]["data"]["type"], "num");
    assert_eq!(header[1]["item"]["data"]["name"], "@__flang_arg_n");
    assert_eq!(
        function["blocks"][1]["args"]["items"][1]["item"]["data"]["name"],
        "@__flang_arg_n"
    );
}

#[test]
fn dynamic_df_number_is_multiplied_in_the_callee() {
    let output = tempfile::NamedTempFile::new().unwrap();
    let source = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/df_double_health.fl"
    ));
    let build = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df", "--output"])
        .arg(output.path())
        .arg(source)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(output.path()).unwrap()).unwrap();
    let items = items.as_array().unwrap();
    assert_eq!(items.len(), 2);
    let event = decode(&items[0]);
    let event_blocks = event["blocks"].as_array().unwrap();
    assert_eq!(event_blocks[0]["action"], "RightClick");
    assert_eq!(event_blocks[1]["block"], "call_func");
    assert_eq!(event_blocks[1]["args"]["items"][0]["item"]["id"], "g_val");
    assert_eq!(
        event_blocks[1]["args"]["items"][0]["item"]["data"]["type"],
        "Current Health"
    );

    let function = decode(&items[1]);
    let blocks = function["blocks"].as_array().unwrap();
    assert_eq!(blocks[0]["args"]["items"][0]["item"]["data"]["type"], "num");
    assert_eq!(blocks[1]["block"], "set_var");
    assert_eq!(blocks[1]["action"], "x");
    assert_eq!(
        blocks[1]["args"]["items"][1]["item"]["data"]["name"],
        "@__flang_arg_health"
    );
    assert_eq!(blocks[1]["args"]["items"][2]["item"]["data"]["name"], "2");
    let result_name = blocks[1]["args"]["items"][0]["item"]["data"]["name"]
        .as_str()
        .unwrap();
    assert_eq!(blocks[2]["block"], "player_action");
    assert_eq!(blocks[2]["action"], "SendMessage");
    assert_eq!(
        blocks[2]["args"]["items"][1]["item"]["data"]["name"],
        result_name
    );
}

#[test]
fn df_number_arithmetic_requires_matching_types() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("mixed.fl");
    fs::write(
        &source,
        "fn on_join() { let sum = df_num(1) + 2; } \
         comp build = comp fn() { register_df_handler(\"player:Join\", on_join); }",
    )
    .unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["check", "--target", "df"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(!build.status.success());
    let error = String::from_utf8_lossy(&build.stderr);
    assert!(error.contains("expected DfNum, found I32"), "{error}");
}

#[test]
fn df_number_operators_emit_runtime_actions_and_condition() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("operators.fl");
    fs::write(
        &source,
        "fn calculate(n: DfNum) { \
            let added = n + df_num(2); \
            let subtracted = n - df_num(2); \
            let divided = n / df_num(2); \
            let negated = -n; \
            if added > divided { \
                #dfir player_action \"SendMessage\" args(subtracted, negated) tags(..default); \
            } \
         } \
         fn on_join() { calculate(#dfir game_value \"Current Health\" args()); } \
         comp build = comp fn() { register_df_handler(\"player:Join\", on_join); }",
    )
    .unwrap();
    let output = directory.path().join("operators.json");
    let build = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df", "--output"])
        .arg(&output)
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
    let function = decode(&items[1]);
    let blocks = function["blocks"].as_array().unwrap();
    let actions: Vec<_> = blocks
        .iter()
        .filter(|block| block["block"] == "set_var")
        .map(|block| block["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, ["+", "-", "/", "-"]);
    assert_eq!(blocks[4]["args"]["items"][1]["item"]["data"]["name"], "0");
    assert_eq!(blocks[5]["block"], "if_var");
    assert_eq!(blocks[5]["action"], ">");
}

#[test]
fn df_number_division_rejects_a_known_zero_divisor() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("zero.fl");
    fs::write(
        &source,
        "fn on_join() { let result = df_num(8) / df_num(1 - 1); \
         #dfir player_action \"SendMessage\" args(result) tags(..default); } \
         comp build = comp fn() { register_df_handler(\"player:Join\", on_join); }",
    )
    .unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(!build.status.success());
    assert!(String::from_utf8_lossy(&build.stderr).contains("DF division by zero"));
}

#[test]
fn df_native_number_and_text_returns_cross_function_lines() {
    let output = tempfile::NamedTempFile::new().unwrap();
    let source = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/df_native_returns.fl"
    ));
    let build = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df", "--output"])
        .arg(output.path())
        .arg(source)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(output.path()).unwrap()).unwrap();
    let items = items.as_array().unwrap();
    assert_eq!(items.len(), 3);
    let event = decode(named_template(items, "player:RightClick"));
    let blocks = event["blocks"].as_array().unwrap();
    let number_call = &blocks[1];
    assert_eq!(number_call["data"], "flang_double_health");
    let output_var = &number_call["args"]["items"][0]["item"];
    assert_eq!(output_var["id"], "var");
    assert_eq!(number_call["args"]["items"][0]["slot"], 0);
    assert_eq!(number_call["args"]["items"][1]["slot"], 1);
    assert_eq!(number_call["args"]["items"][1]["item"]["id"], "g_val");
    assert_eq!(
        number_call["args"]["items"][1]["item"]["data"]["type"],
        "Current Health"
    );
    let text_call = &blocks[2];
    assert_eq!(text_call["data"], "flang_current_uuid");
    let text_output = &text_call["args"]["items"][0]["item"];
    assert_eq!(text_output["id"], "var");
    assert_eq!(blocks[3]["action"], "SendMessage");
    assert_eq!(
        blocks[3]["args"]["items"][1]["item"]["data"]["name"],
        text_output["data"]["name"]
    );
    assert_eq!(
        blocks[3]["args"]["items"][3]["item"]["data"]["name"],
        output_var["data"]["name"]
    );

    let number = decode(named_template(items, "function:double_health"));
    let number_blocks = number["blocks"].as_array().unwrap();
    assert_eq!(
        number_blocks[0]["args"]["items"][0]["item"]["data"]["type"],
        "var"
    );
    assert_eq!(
        number_blocks[0]["args"]["items"][1]["item"]["data"]["type"],
        "num"
    );
    assert_eq!(number_blocks[1]["action"], "x");
    assert_eq!(number_blocks[2]["action"], "=");
    assert_eq!(
        number_blocks[2]["args"]["items"][0]["item"]["data"]["name"],
        "@__flang_result"
    );
    assert_eq!(number_blocks[3]["action"], "Return");

    let text = decode(named_template(items, "function:current_uuid"));
    let text_blocks = text["blocks"].as_array().unwrap();
    assert_eq!(
        text_blocks[0]["args"]["items"][0]["item"]["data"]["type"],
        "var"
    );
    assert!(
        text_blocks[0]["args"]["items"][0]["item"]["data"]
            .get("default_value")
            .is_none()
    );
    assert_eq!(text_blocks[1]["action"], "=");
    assert_eq!(text_blocks[1]["args"]["items"][1]["item"]["id"], "g_val");
    assert_eq!(
        text_blocks[1]["args"]["items"][1]["item"]["data"]["type"],
        "UUID"
    );
    assert_eq!(text_blocks[2]["action"], "Return");
}

#[test]
fn df_location_and_sound_returns_feed_actions() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("other_returns.fl");
    fs::write(
        &source,
        "fn destination() -> DfLocation { df_location(10, 80, 10) } \
         fn chime() -> DfSound { df_sound(\"minecraft:block.note_block.pling\") } \
         fn on_click() { \
             #dfir player_action \"Teleport\" args(destination()) tags(..default); \
             #dfir player_action \"PlaySound\" args(chime()) tags(..default); \
         } \
         comp build = comp fn() { register_df_handler(\"player:RightClick\", on_click); }",
    )
    .unwrap();
    let output = directory.path().join("other_returns.json");
    let build = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "df", "--output"])
        .arg(&output)
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
    let items = items.as_array().unwrap();
    let event = decode(named_template(items, "player:RightClick"));
    let blocks = event["blocks"].as_array().unwrap();
    assert_eq!(blocks[1]["data"], "flang_destination");
    assert_eq!(blocks[2]["action"], "Teleport");
    assert_eq!(blocks[3]["data"], "flang_chime");
    assert_eq!(blocks[4]["action"], "PlaySound");
    for function_name in ["function:destination", "function:chime"] {
        let function = decode(named_template(items, function_name));
        assert_eq!(
            function["blocks"][0]["args"]["items"][0]["item"]["data"]["type"],
            "var"
        );
        assert_eq!(function["blocks"][1]["action"], "=");
        assert_eq!(function["blocks"][2]["action"], "Return");
    }
}
