//! Access to the bundled DiamondFire action dump (`actiondump.json`).
//!
//! The dump is the single source of truth for block identifiers, action sign
//! names, argument slots, tags and their defaults, game values, sounds, and
//! code-item versions.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::Value;

static DUMP: OnceLock<Dump> = OnceLock::new();

pub fn dump() -> &'static Dump {
    DUMP.get_or_init(|| {
        let raw: Value = serde_json::from_str(include_str!("../../../../actiondump.json"))
            .expect("bundled DiamondFire action dump must be valid JSON");
        Dump::new(raw)
    })
}

#[derive(Clone, Debug)]
pub struct ArgSpec {
    /// DiamondFire argument type such as `NUMBER`, `TEXT`, `VARIABLE`.
    pub ty: String,
    pub plural: bool,
    pub optional: bool,
}

#[derive(Clone, Debug)]
pub struct TagSpec {
    pub name: String,
    pub options: Vec<String>,
    pub default: String,
    pub slot: usize,
}

#[derive(Clone, Debug)]
pub struct ActionSpec {
    pub block: String,
    /// Exact sign name, including any padding spaces.
    pub name: String,
    pub legacy: bool,
    pub replacement: Option<String>,
    /// Alternative argument layouts (the dump separates them with text rows).
    pub layouts: Vec<Vec<ArgSpec>>,
    pub tags: Vec<TagSpec>,
    pub cancellable: bool,
}

#[derive(Clone, Debug)]
pub struct GameValueSpec {
    pub name: String,
    pub return_type: String,
}

pub struct Dump {
    pub raw: Value,
    pub actions: Vec<ActionSpec>,
    by_block: HashMap<String, Vec<usize>>,
    pub game_values: Vec<GameValueSpec>,
}

impl Dump {
    fn new(raw: Value) -> Self {
        let block_ids: HashMap<String, String> = raw["codeblocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| (b["name"].as_str().unwrap().to_owned(), b["identifier"].as_str().unwrap().to_owned()))
            .collect();
        let mut actions = Vec::new();
        for action in raw["actions"].as_array().unwrap() {
            let Some(block) = block_ids.get(action["codeblockName"].as_str().unwrap_or("")) else { continue };
            // The dump's argument list is a sequence of groups separated by
            // blank text rows; within a group, "OR" rows separate alternatives.
            // A layout takes one alternative from every group, in order:
            // SetItemTag is (VARIABLE, ITEM?, TEXT) then (NUMBER or TEXT).
            let mut groups: Vec<Vec<Vec<ArgSpec>>> = vec![vec![Vec::new()]];
            for arg in action["icon"]["arguments"].as_array().into_iter().flatten() {
                match arg.get("type").and_then(Value::as_str) {
                    None if arg["text"].as_str() == Some("OR") => groups.last_mut().unwrap().push(Vec::new()),
                    None => groups.push(vec![Vec::new()]),
                    Some("NONE") => {}
                    Some(ty) => groups.last_mut().unwrap().last_mut().unwrap().push(ArgSpec {
                        ty: ty.to_owned(),
                        plural: arg["plural"].as_bool().unwrap_or(false),
                        optional: arg["optional"].as_bool().unwrap_or(false),
                    }),
                }
            }
            let mut layouts: Vec<Vec<ArgSpec>> = vec![Vec::new()];
            for group in groups {
                layouts = layouts
                    .iter()
                    .flat_map(|before| group.iter().map(move |alt| before.iter().chain(alt).cloned().collect()))
                    .collect();
            }
            let tags = action["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|tag| TagSpec {
                    name: tag["name"].as_str().unwrap_or("").to_owned(),
                    options: tag["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|o| o["name"].as_str().map(str::to_owned))
                        .collect(),
                    default: tag["defaultOption"].as_str().unwrap_or("").to_owned(),
                    slot: tag["slot"].as_u64().unwrap_or(26) as usize,
                })
                .collect();
            actions.push(ActionSpec {
                block: block.clone(),
                name: action["name"].as_str().unwrap_or("").to_owned(),
                legacy: action.get("legacyReplacement").is_some_and(|v| !v.is_null()),
                replacement: action["legacyReplacement"]["action"].as_str().map(str::to_owned),
                layouts,
                tags,
                cancellable: action["icon"]["cancellable"].as_bool().unwrap_or(false),
            });
        }
        let mut by_block: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, action) in actions.iter().enumerate() {
            by_block.entry(action.block.clone()).or_default().push(i);
        }
        let game_values = raw["gameValues"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|g| GameValueSpec {
                name: g["icon"]["name"].as_str().unwrap_or("").to_owned(),
                return_type: g["icon"]["returnType"].as_str().unwrap_or("").to_owned(),
            })
            .collect();
        Dump { raw, actions, by_block, game_values }
    }

    pub fn has_block(&self, block: &str) -> bool {
        self.by_block.contains_key(block)
    }

    /// Find an action by block identifier and sign name, ignoring padding.
    /// Prefers non-legacy actions, then the most padded sign (DiamondFire pads
    /// newer duplicates of a name with spaces).
    pub fn action(&self, block: &str, name: &str) -> Option<&ActionSpec> {
        let wanted = name.trim_matches(' ');
        self.by_block
            .get(block)?
            .iter()
            .map(|&i| &self.actions[i])
            .filter(|a| a.name.trim_matches(' ') == wanted)
            .max_by_key(|a| {
                let before = a.name.len() - a.name.trim_start_matches(' ').len();
                let after = a.name.len() - a.name.trim_end_matches(' ').len();
                (!a.legacy, before.min(after), before + after)
            })
    }

    pub fn game_value(&self, name: &str) -> Option<&GameValueSpec> {
        let wanted = name.trim_matches(' ');
        self.game_values.iter().find(|g| g.name.trim_matches(' ') == wanted)
    }

    pub fn version(&self, item: &str) -> u64 {
        self.raw["versions"][item].as_u64().unwrap_or(0)
    }

    /// `id` without namespace, as in `speed`.
    pub fn potion_exists(&self, id: &str) -> bool {
        self.raw["potions"].as_array().is_some_and(|p| p.iter().any(|p| p["potionId"] == id))
    }

    /// `id` without namespace, as in `dust`.
    pub fn particle_exists(&self, id: &str) -> bool {
        self.raw["particles"].as_array().is_some_and(|p| p.iter().any(|p| p["particleId"] == id))
    }

    pub fn sound_exists(&self, id: &str) -> bool {
        let path = id.strip_prefix("minecraft:").unwrap_or(id);
        self.raw["sounds"].as_array().is_some_and(|s| s.iter().any(|s| s["soundId"] == path))
    }

    /// Block identifiers that have actions, sorted.
    pub fn blocks(&self) -> Vec<&str> {
        let mut blocks: Vec<&str> = self.by_block.keys().map(String::as_str).collect();
        blocks.sort();
        blocks
    }

    /// Non-legacy actions of a block, one per sign name.
    pub fn actions_of(&self, block: &str) -> Vec<&ActionSpec> {
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<&ActionSpec> = self
            .by_block
            .get(block)
            .into_iter()
            .flatten()
            .map(|&i| &self.actions[i])
            .filter(|a| !a.legacy && seen.insert(a.name.trim()))
            .collect();
        out.sort_by(|a, b| a.name.trim().cmp(b.name.trim()));
        out
    }

    /// Markdown documentation for an action (or, for `game_value`, a game
    /// value), from the dump's item descriptions.
    pub fn describe(&self, block: &str, name: &str) -> Option<String> {
        let wanted = name.trim_matches(' ');
        let lines = |v: &Value| -> String {
            v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")
        };
        if block == "game_value" {
            let g = self.raw["gameValues"].as_array()?.iter().find(|g| g["icon"]["name"].as_str().map(|n| n.trim()) == Some(wanted))?;
            let icon = &g["icon"];
            let mut out = format!("**{}** (game value)\n\n{}", wanted, lines(&icon["description"]));
            out.push_str(&format!("\n\nReturns `{}`", icon["returnType"].as_str().unwrap_or("?")));
            let ret = lines(&icon["returnDescription"]);
            if !ret.is_empty() {
                out.push_str(&format!(": {ret}"));
            }
            return Some(out);
        }
        let spec = self.action(block, name)?;
        let block_name = self.raw["codeblocks"].as_array()?.iter().find(|b| b["identifier"] == block)?["name"].as_str()?.to_owned();
        let raw = self.raw["actions"]
            .as_array()?
            .iter()
            .find(|a| a["codeblockName"] == block_name.as_str() && a["name"] == spec.name.as_str())?;
        let icon = &raw["icon"];
        let mut out = format!("**{}** ({})\n\n{}", icon["name"].as_str().unwrap_or(wanted), block_name, lines(&icon["description"]));
        let args: Vec<String> = icon["arguments"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| match a.get("type").and_then(Value::as_str) {
                None => "- *or*".to_owned(),
                Some(ty) => {
                    let mut flags = Vec::new();
                    if a["plural"].as_bool() == Some(true) {
                        flags.push("plural");
                    }
                    if a["optional"].as_bool() == Some(true) {
                        flags.push("optional");
                    }
                    let flags = if flags.is_empty() { String::new() } else { format!(" ({})", flags.join(", ")) };
                    format!("- `{ty}`{flags}: {}", lines(&a["description"]))
                }
            })
            .collect();
        if !args.is_empty() {
            out.push_str("\n\nArguments:\n");
            out.push_str(&args.join("\n"));
        }
        if !spec.tags.is_empty() {
            out.push_str("\n\nTags:\n");
            for t in &spec.tags {
                out.push_str(&format!("- `{}`: {} (default `{}`)\n", t.name, t.options.iter().map(|o| format!("`{o}`")).collect::<Vec<_>>().join(", "), t.default));
            }
        }
        for info in icon["additionalInfo"].as_array().into_iter().flatten() {
            out.push_str(&format!("\n\n{}", lines(info)));
        }
        if let Some(r) = &spec.replacement {
            out.push_str(&format!("\n\nLegacy: DiamondFire suggests `{r}` instead."));
        }
        Some(out)
    }

    pub fn closest_action(&self, block: &str, name: &str) -> Option<String> {
        let names = self.by_block.get(block)?;
        names
            .iter()
            .map(|&i| self.actions[i].name.trim().to_owned())
            .min_by_key(|candidate| edit_distance(&candidate.to_lowercase(), &name.to_lowercase()))
            .filter(|candidate| edit_distance(&candidate.to_lowercase(), &name.to_lowercase()) <= 4)
    }
}

pub fn edit_distance(a: &str, b: &str) -> usize {
    strsim::osa_distance(a, b)
}

/// Does an argument of DF kind `have` fit a slot of DF type `want`?
/// `have` is the item kind a flang value lowers to (`num`, `txt`, `comp`,
/// `loc`, `vec`, `snd`, `item`, `list`, `any`), or `var` for a place.
pub fn slot_accepts(want: &str, have: &str, is_place: bool) -> bool {
    if want == "VARIABLE" {
        return is_place;
    }
    if want == "ANY_TYPE" || have == "any" {
        return true;
    }
    match want {
        "NUMBER" => have == "num",
        "TEXT" => have == "txt",
        "COMPONENT" => matches!(have, "comp" | "txt" | "num"),
        "LOCATION" => have == "loc",
        "VECTOR" => have == "vec",
        "SOUND" => have == "snd",
        "ITEM" | "SPAWN_EGG" | "BLOCK" | "PROJECTILE" | "VEHICLE" | "ENTITY_TYPE" => matches!(have, "item" | "txt"),
        "LIST" => have == "list",
        "DICT" => have == "dict",
        "POTION" => have == "pot",
        "PARTICLE" => have == "part",
        _ => false,
    }
}

/// Check argument kinds against the action's layouts. Returns `Err` with a
/// readable expectation on failure.
pub fn check_args(spec: &ActionSpec, args: &[(String, bool)]) -> Result<(), String> {
    for layout in &spec.layouts {
        if layout_matches(layout, args) {
            return Ok(());
        }
    }
    let describe = |layout: &Vec<ArgSpec>| {
        if layout.is_empty() {
            return "no arguments".to_owned();
        }
        layout
            .iter()
            .map(|a| {
                let mut s = a.ty.clone();
                if a.plural {
                    s.push_str("...");
                }
                if a.optional {
                    s.push('?');
                }
                s
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    Err(format!(
        "expected ({}), got ({})",
        spec.layouts.iter().map(describe).collect::<Vec<_>>().join(") or ("),
        args.iter().map(|(k, p)| if *p { "var".to_owned() } else { k.clone() }).collect::<Vec<_>>().join(", ")
    ))
}

fn layout_matches(layout: &[ArgSpec], args: &[(String, bool)]) -> bool {
    fn go(layout: &[ArgSpec], args: &[(String, bool)]) -> bool {
        let Some((spec, rest)) = layout.split_first() else {
            return args.is_empty();
        };
        let fits = |a: &(String, bool)| slot_accepts(&spec.ty, &a.0, a.1);
        // Skip an optional slot.
        if spec.optional && go(rest, args) {
            return true;
        }
        let mut taken = 0;
        while taken < args.len() && fits(&args[taken]) {
            taken += 1;
            if go(rest, &args[taken..]) {
                return true;
            }
            if !spec.plural {
                break;
            }
        }
        false
    }
    go(layout, args)
}
