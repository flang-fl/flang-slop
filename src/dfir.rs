use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::{Value, json};

// Read the copied action dump once, then keep only the fields needed by the
// provisional source form. The compiler and users now share one action source.
static ACTIONS: OnceLock<Vec<Value>> = OnceLock::new();
static DUMP: OnceLock<Value> = OnceLock::new();

fn dump() -> &'static Value {
    DUMP.get_or_init(|| {
        serde_json::from_str(include_str!("../actiondump.json"))
            .expect("bundled DiamondFire action dump must be valid JSON")
    })
}

fn actions() -> &'static [Value] {
    ACTIONS.get_or_init(|| {
        let dump = dump();
        let blocks: HashMap<&str, &str> = dump["codeblocks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|block| Some((block["name"].as_str()?, block["identifier"].as_str()?)))
            .collect();
        dump["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|action| {
                let block = blocks.get(action["codeblockName"].as_str()?)?;
                if !matches!(
                    *block,
                    "player_action"
                        | "game_action"
                        | "set_var"
                        | "select_obj"
                        | "event"
                        | "game_event"
                ) {
                    return None;
                }
                let args = action["icon"]["arguments"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let tags: Vec<Value> = action["tags"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|tag| {
                        json!({
                            "name": tag["name"],
                            "slot": tag["slot"],
                            "default": tag["defaultOption"],
                            "options": tag["options"].as_array().unwrap().iter()
                                .map(|option| &option["name"]).collect::<Vec<_>>()
                        })
                    })
                    .collect();
                Some(json!({
                    "block": block,
                    "action": action["name"],
                    "legacy": action.get("legacyReplacement").is_some(),
                    "replacement": action["legacyReplacement"]["action"],
                    "args": args,
                    "tags": tags,
                }))
            })
            .collect()
    })
}

pub fn sound_id_exists(id: &str) -> bool {
    let Some(path) = id.strip_prefix("minecraft:") else {
        return false;
    };
    dump()["sounds"]
        .as_array()
        .is_some_and(|sounds| sounds.iter().any(|sound| sound["soundId"] == path))
}

pub fn sound_versions() -> (u64, u64) {
    let versions = &dump()["versions"];
    (
        versions["snd"].as_u64().expect("sound item version"),
        versions["sound_mapping"]
            .as_u64()
            .expect("sound mapping version"),
    )
}

pub fn game_value(name: &str) -> Option<&'static Value> {
    dump()["gameValues"].as_array()?.iter().find(|value| {
        value["icon"]["name"]
            .as_str()
            .is_some_and(|label| label.trim_matches(' ') == name.trim_matches(' '))
    })
}

pub fn game_value_version() -> u64 {
    dump()["versions"]["g_val"]
        .as_u64()
        .expect("game value item version")
}

pub fn action(block: &str, name: &str) -> Option<&'static Value> {
    actions()
        .iter()
        .filter(|action| {
            action["block"] == block
                && action["action"]
                    .as_str()
                    .is_some_and(|sign| sign.trim_matches(' ') == name.trim_matches(' '))
        })
        .max_by_key(|action| {
            let sign = action["action"].as_str().unwrap();
            let before = sign.len() - sign.trim_start_matches(' ').len();
            let after = sign.len() - sign.trim_end_matches(' ').len();
            (action["legacy"] != true, before.min(after), before + after)
        })
}

pub fn event(registration: &str) -> Option<&'static Value> {
    let (block, name) = match registration {
        "player_join" => ("event", "Join"),
        "player_right_click" => ("event", "RightClick"),
        "plot_startup" => ("game_event", "PlotStartup"),
        _ => {
            let (kind, name) = registration.split_once(':')?;
            let block = match kind {
                "player" => "event",
                "game" => "game_event",
                _ => return None,
            };
            (block, name)
        }
    };
    action(block, name)
}

pub fn tag<'a>(action: &'a Value, name: &str) -> Option<&'a Value> {
    action["tags"]
        .as_array()?
        .iter()
        .find(|tag| tag["name"] == name)
}
