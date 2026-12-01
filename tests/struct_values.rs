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
        .unwrap()
}

fn decode(item: &Value) -> Value {
    let nbt = item["item_nbt"].as_str().unwrap();
    let metadata: Value = serde_json::from_str(
        nbt.split_once("\"hypercube:codetemplatedata\":'")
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
fn named_fields_work_at_compile_time_and_in_native_calls() {
    let directory = tempfile::tempdir().unwrap();
    let source = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/native_struct.fl"
    ));
    let executable = directory.path().join("native_struct");
    let result = build("pc", source, &executable);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
}

#[test]
fn df_struct_fields_cross_a_function_call_in_declaration_order() {
    let directory = tempfile::tempdir().unwrap();
    let source = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/df_struct.fl"
    ));
    let output = directory.path().join("struct.json");
    let result = build("df", source, &output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
    let items = items.as_array().unwrap();
    assert_eq!(items.len(), 2);
    let event = decode(
        items
            .iter()
            .find(|item| item["name"] == "player:RightClick")
            .unwrap(),
    );
    let call = &event["blocks"][1];
    assert_eq!(call["data"], "flang_show");
    let args = call["args"]["items"].as_array().unwrap();
    assert_eq!(args.len(), 2);
    assert_eq!(args[0]["slot"], 0);
    assert_eq!(args[0]["item"]["id"], "g_val");
    assert_eq!(args[0]["item"]["data"]["type"], "UUID");
    assert_eq!(args[1]["slot"], 1);
    assert_eq!(args[1]["item"]["data"]["type"], "Current Health");
    let function = decode(
        items
            .iter()
            .find(|item| item["name"] == "function:show")
            .unwrap(),
    );
    let header = function["blocks"][0]["args"]["items"].as_array().unwrap();
    assert_eq!(header[0]["item"]["data"]["type"], "txt");
    assert_eq!(header[0]["item"]["data"]["name"], "@__flang_field_0");
    assert_eq!(header[1]["item"]["data"]["type"], "num");
    assert_eq!(header[1]["item"]["data"]["name"], "@__flang_field_1");
    let message = &function["blocks"][1];
    assert_eq!(message["action"], "SendMessage");
    assert_eq!(
        message["args"]["items"][1]["item"]["data"]["name"],
        "@__flang_field_0"
    );
    assert_eq!(
        message["args"]["items"][3]["item"]["data"]["name"],
        "@__flang_field_1"
    );
}

#[test]
fn empty_and_nested_structs_have_value_semantics_on_pc() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("nested.fl");
    fs::write(
        &source,
        "
        comp Empty = struct {}
        comp Inner = struct { value: i32 }
        comp Outer = struct { inner: Inner, empty: Empty }
        fn read(value: Outer) -> i32 { value.inner.value }
        fn main() -> i32 { read(Outer { empty = Empty {}, inner = Inner { value = 42 } }) }
        comp build = comp fn() { register_pc_entry(main); }
    ",
    )
    .unwrap();
    let executable = directory.path().join("nested");
    let result = build("pc", &source, &executable);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
}

#[test]
fn struct_field_errors_are_reported_before_codegen() {
    let directory = tempfile::tempdir().unwrap();
    for (source, expected) in [
        (
            "comp Pair = struct { left: i32, right: i32 } fn main() -> i32 { Pair { left = 1 }.left } comp build = comp fn() { register_pc_entry(main); }",
            "missing field 'right'",
        ),
        (
            "comp Pair = struct { left: i32 } fn main() -> i32 { Pair { right = 1 }.left } comp build = comp fn() { register_pc_entry(main); }",
            "unknown field 'right'",
        ),
        (
            "comp Loop = struct { next: Loop } fn main() -> i32 { 0 } comp build = comp fn() { register_pc_entry(main); }",
            "recursive value struct",
        ),
    ] {
        let file = directory.path().join("invalid.fl");
        fs::write(&file, source).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_flang"))
            .args(["check", "--target", "pc"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[test]
fn df_struct_result_fields_use_ordered_output_references() {
    let directory = tempfile::tempdir().unwrap();
    let source = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/df_struct_returns.fl"
    ));
    let output = directory.path().join("returns.json");
    let result = build("df", source, &output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
    let items = items.as_array().unwrap();
    assert_eq!(items.len(), 3);
    let event = decode(named_template(items, "player:RightClick"));
    let blocks = event["blocks"].as_array().unwrap();
    let producer_call = &blocks[1];
    assert_eq!(producer_call["data"], "flang_current_snapshot");
    let outputs = producer_call["args"]["items"].as_array().unwrap();
    assert_eq!(outputs.len(), 2);
    for (slot, item) in outputs.iter().enumerate() {
        assert_eq!(item["slot"], slot);
        assert_eq!(item["item"]["id"], "var");
        assert_eq!(item["item"]["data"]["scope"], "line");
    }
    let consumer_call = &blocks[2];
    assert_eq!(consumer_call["data"], "flang_show");
    for (slot, item) in consumer_call["args"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        assert_eq!(item["slot"], slot);
        assert_eq!(
            item["item"]["data"]["name"],
            outputs[slot]["item"]["data"]["name"]
        );
    }

    let producer = decode(named_template(items, "function:current_snapshot"));
    let function = producer["blocks"].as_array().unwrap();
    let header = function[0]["args"]["items"].as_array().unwrap();
    assert_eq!(header.len(), 2);
    for (slot, item) in header.iter().enumerate() {
        assert_eq!(item["slot"], slot);
        assert_eq!(item["item"]["id"], "pn_el");
        assert_eq!(item["item"]["data"]["type"], "var");
        assert_eq!(
            item["item"]["data"]["name"],
            format!("@__flang_result_{slot}")
        );
        assert!(item["item"]["data"].get("default_value").is_none());
    }
    assert_eq!(function[1]["action"], "=");
    assert_eq!(
        function[1]["args"]["items"][0]["item"]["data"]["name"],
        "@__flang_result_0"
    );
    assert_eq!(
        function[1]["args"]["items"][1]["item"]["data"]["type"],
        "UUID"
    );
    assert_eq!(function[2]["action"], "=");
    assert_eq!(
        function[2]["args"]["items"][0]["item"]["data"]["name"],
        "@__flang_result_1"
    );
    assert_eq!(
        function[2]["args"]["items"][1]["item"]["data"]["type"],
        "Current Health"
    );
    assert_eq!(function[3]["action"], "Return");
}

#[test]
fn df_nested_and_empty_struct_results_use_only_leaf_slots() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("nested_returns.fl");
    fs::write(&source, "
        comp Empty = struct {}
        comp Inner = struct { value: DfNum }
        comp Outer = struct { empty: Empty, inner: Inner }
        fn empty() -> Empty { Empty {} }
        fn outer() -> Outer { Outer { inner = Inner { value = df_num(42) }, empty = empty() } }
        fn on_join() { let result = outer(); #dfir player_action \"SendMessage\" args(result.inner.value) tags(..default); }
        comp build = comp fn() { register_df_handler(\"player:Join\", on_join); }
    ").unwrap();
    let output = directory.path().join("nested_returns.json");
    let result = build("df", &source, &output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
    let items = items.as_array().unwrap();
    assert_eq!(items.len(), 3);
    let event = decode(named_template(items, "player:Join"));
    assert_eq!(
        event["blocks"][1]["args"]["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let outer = decode(named_template(items, "function:outer"));
    let outer_blocks = outer["blocks"].as_array().unwrap();
    assert_eq!(
        outer_blocks[0]["args"]["items"].as_array().unwrap().len(),
        1
    );
    assert_eq!(outer_blocks[1]["data"], "flang_empty");
    assert_eq!(
        outer_blocks[1]["args"]["items"].as_array().unwrap().len(),
        0
    );
    let empty = decode(named_template(items, "function:empty"));
    assert_eq!(
        empty["blocks"][0]["args"]["items"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(empty["blocks"][1]["action"], "Return");
}

#[test]
fn df_struct_outputs_precede_struct_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("copy.fl");
    fs::write(
        &source,
        "
        comp Pair = struct { first: DfNum, second: DfNum }
        fn copy(pair: Pair) -> Pair { pair }
        fn on_join() { let result = copy(Pair { second = df_num(2), first = df_num(1) });
            #dfir player_action \"SendMessage\" args(result.first, result.second) tags(..default); }
        comp build = comp fn() { register_df_handler(\"player:Join\", on_join); }
    ",
    )
    .unwrap();
    let output = directory.path().join("copy.json");
    let result = build("df", &source, &output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let items: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
    let items = items.as_array().unwrap();
    let event = decode(named_template(items, "player:Join"));
    let args = event["blocks"][1]["args"]["items"].as_array().unwrap();
    assert_eq!(args.len(), 4);
    for (slot, item) in args.iter().enumerate() {
        assert_eq!(item["slot"], slot);
    }
    assert_eq!(args[0]["item"]["id"], "var");
    assert_eq!(args[1]["item"]["id"], "var");
    assert_eq!(args[2]["item"]["data"]["name"], "1");
    assert_eq!(args[3]["item"]["data"]["name"], "2");
    let function = decode(named_template(items, "function:copy"));
    let header = function["blocks"][0]["args"]["items"].as_array().unwrap();
    assert_eq!(header.len(), 4);
    assert_eq!(header[0]["item"]["data"]["type"], "var");
    assert_eq!(header[1]["item"]["data"]["type"], "var");
    assert_eq!(header[2]["item"]["data"]["type"], "num");
    assert_eq!(header[3]["item"]["data"]["type"], "num");
    assert_eq!(
        function["blocks"][1]["args"]["items"][1]["item"]["data"]["name"],
        "@__flang_field_2"
    );
    assert_eq!(
        function["blocks"][2]["args"]["items"][1]["item"]["data"]["name"],
        "@__flang_field_3"
    );
}
