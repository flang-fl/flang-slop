//! Template items: gzip + Base64 code payloads wrapped in an ender-chest item.
//! The wrapper matches the format the earlier prototype verified in game.

use std::io::Write;

use base64::Engine;
use flate2::{Compression, GzBuilder};
use serde_json::{Value as Json, json};

use super::ir::{Line, LineKind, line_json};

pub fn encode_code(code: &Json) -> String {
    let bytes = serde_json::to_vec(code).expect("serializable code");
    let mut encoder = GzBuilder::new().mtime(0).write(Vec::new(), Compression::best());
    encoder.write_all(&bytes).expect("in-memory gzip");
    base64::engine::general_purpose::STANDARD.encode(encoder.finish().expect("in-memory gzip"))
}

fn snbt_string(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

pub fn template_item(line: &Line) -> Json {
    let label = match line.kind {
        LineKind::Event => format!("event {}", line.name),
        LineKind::Function => format!("fn {}", line.name),
        LineKind::Process => format!("process {}", line.name),
    };
    let code = line_json(line);
    let template_data = json!({
        "author": "flang",
        "name": format!("flang: {label}"),
        "version": 1,
        "code": encode_code(&code),
    });
    let template_text = serde_json::to_string(&template_data).unwrap();
    let name_text = serde_json::to_string(&json!({ "text": format!("flang: {label}"), "italic": false })).unwrap();
    let custom_data = format!(
        "{{PublicBukkitValues:{{\"hypercube:codetemplatedata\":{}}}}}",
        snbt_string(&template_text)
    );
    let item_nbt = format!(
        "{{components:{{\"minecraft:custom_data\":{custom_data},\"minecraft:custom_name\":{}}},count:1,id:\"minecraft:ender_chest\"}}",
        snbt_string(&name_text)
    );
    let give_command = format!(
        "/give @s minecraft:ender_chest[minecraft:custom_data={custom_data},minecraft:custom_name={}]",
        snbt_string(&name_text)
    );
    // The line starter's sign, which `flang-link` uses to find an existing
    // copy of this line to replace.
    let sign0 = match line.header.block.as_str() {
        "event" => "PLAYER EVENT",
        "game_event" => "GAME EVENT",
        "entity_event" => "ENTITY EVENT",
        "func" => "FUNCTION",
        "process" => "PROCESS",
        other => other,
    };
    let sign1 = line.header.data.clone().unwrap_or_else(|| line.header.action.clone());
    json!({
        "name": label,
        "display_name": format!("flang: {label}"),
        "template_data": template_text,
        "sign0": sign0,
        "sign1": sign1,
        "kind": match line.kind { LineKind::Event => "event", LineKind::Function => "function", LineKind::Process => "process" },
        "item_nbt": item_nbt,
        "give_command": give_command,
        "code": code,
    })
}
