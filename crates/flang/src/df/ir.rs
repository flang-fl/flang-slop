//! Low-level DiamondFire IR (Question 069): code blocks, items, tags, and
//! structured control flow, plus peephole optimization and serialization.

use std::fmt::Write as _;

use serde_json::{Value as Json, json};

use super::dump::dump;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    Line,
    Local,
    Game,
    Save,
}

impl Scope {
    pub fn key(self) -> &'static str {
        match self {
            Scope::Line => "line",
            Scope::Local => "local",
            Scope::Game => "unsaved",
            Scope::Save => "saved",
        }
    }
}

/// A code item placed in a block's chest.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Num(String),
    Txt(String),
    Comp(String),
    Loc { x: f64, y: f64, z: f64, pitch: f64, yaw: f64 },
    Vec { x: f64, y: f64, z: f64 },
    Snd { id: String, pitch: f64, vol: f64 },
    Item(String),
    Var { name: String, scope: Scope },
    GVal { name: String, target: String },
    Param { name: String, ty: &'static str, optional: bool },
}

impl Item {
    pub fn line(name: impl Into<String>) -> Item {
        Item::Var { name: name.into(), scope: Scope::Line }
    }
    pub fn is_var(&self) -> bool {
        matches!(self, Item::Var { .. })
    }

    pub fn to_json(&self) -> Json {
        let d = dump();
        let (id, data) = match self {
            Item::Num(n) => ("num", json!({ "name": n })),
            Item::Txt(t) => ("txt", json!({ "name": t })),
            Item::Comp(t) => ("comp", json!({ "name": t })),
            Item::Loc { x, y, z, pitch, yaw } => (
                "loc",
                json!({ "isBlock": false, "loc": { "x": x, "y": y, "z": z, "pitch": pitch, "yaw": yaw } }),
            ),
            Item::Vec { x, y, z } => ("vec", json!({ "x": x, "y": y, "z": z })),
            Item::Snd { id, pitch, vol } => (
                "snd",
                json!({ "sound": id, "pitch": pitch, "vol": vol, "mappingVersion": d.version("sound_mapping") }),
            ),
            Item::Item(snbt) => ("item", json!({ "item": snbt })),
            Item::Var { name, scope } => ("var", json!({ "name": name, "scope": scope.key() })),
            Item::GVal { name, target } => ("g_val", json!({ "type": name, "target": target })),
            Item::Param { name, ty, optional } => (
                "pn_el",
                json!({
                    "name": name, "type": ty, "plural": false, "optional": optional,
                    "description": "", "note": ""
                }),
            ),
        };
        json!({ "id": id, "data": data, "version": d.version(id) })
    }

    pub fn display(&self) -> String {
        match self {
            Item::Num(n) => n.clone(),
            Item::Txt(t) => format!("{t:?}"),
            Item::Comp(t) => format!("styled{t:?}"),
            Item::Loc { x, y, z, pitch, yaw } => format!("loc({x}, {y}, {z}, {pitch}, {yaw})"),
            Item::Vec { x, y, z } => format!("vec({x}, {y}, {z})"),
            Item::Snd { id, pitch, vol } => format!("sound({id}, {pitch}, {vol})"),
            Item::Item(snbt) => format!("item({snbt})"),
            Item::Var { name, scope } => match scope {
                Scope::Line => format!("${name}"),
                other => format!("{}:{name}", other.key()),
            },
            Item::GVal { name, target } => format!("<{name} @{target}>"),
            Item::Param { name, ty, .. } => format!("param {name}: {ty}"),
        }
    }

    /// Does this item mention line variable `name` (directly or via `%var`)?
    pub fn mentions(&self, name: &str) -> bool {
        match self {
            Item::Var { name: n, .. } => n == name || n.contains(&format!("%var({name})")),
            Item::Txt(t) | Item::Comp(t) => t.contains(&format!("%var({name})")),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub block: String,
    pub action: String,
    pub target: Option<String>,
    pub negated: bool,
    pub args: Vec<Item>,
    /// (tag name, option, slot)
    pub tags: Vec<(String, String, usize)>,
    /// `data` field for function, call, and process blocks.
    pub data: Option<String>,
    /// For `call_func`: the leading arguments are result variables the
    /// callee writes through `var` parameters.
    pub outputs: usize,
}

impl Action {
    pub fn new(block: &str, action: &str) -> Self {
        Action {
            block: block.into(),
            action: action.into(),
            target: None,
            negated: false,
            args: Vec::new(),
            tags: Vec::new(),
            data: None,
            outputs: 0,
        }
    }
    pub fn with_args(mut self, args: Vec<Item>) -> Self {
        self.args = args;
        self
    }
    /// Fill every tag with its dump default unless already present.
    pub fn default_tags(mut self) -> Self {
        if let Some(spec) = dump().action(&self.block, &self.action) {
            for tag in &spec.tags {
                if !self.tags.iter().any(|(n, _, _)| *n == tag.name) {
                    self.tags.push((tag.name.clone(), tag.default.clone(), tag.slot));
                }
            }
        }
        self
    }

    fn to_json(&self) -> Json {
        let mut items: Vec<Json> =
            self.args.iter().enumerate().map(|(slot, item)| json!({ "item": item.to_json(), "slot": slot })).collect();
        for (tag, option, slot) in &self.tags {
            items.push(json!({
                "item": {
                    "id": "bl_tag",
                    "data": { "option": option, "tag": tag, "action": self.action, "block": self.block },
                    "version": dump().version("bl_tag")
                },
                "slot": slot
            }));
        }
        let mut block = json!({ "id": "block", "block": self.block, "args": { "items": items } });
        if let Some(data) = &self.data {
            block["data"] = json!(data);
        } else {
            block["action"] = json!(self.action);
        }
        if let Some(target) = &self.target {
            block["target"] = json!(target);
        }
        if self.negated {
            block["attribute"] = json!("NOT");
        }
        block
    }

    fn display(&self) -> String {
        let mut s = String::new();
        if let Some(data) = &self.data {
            let _ = write!(s, "{} {data:?}", self.block);
        } else {
            let _ = write!(s, "{} {:?}", self.block, self.action);
        }
        if let Some(t) = &self.target {
            let _ = write!(s, " @{t}");
        }
        if self.negated {
            s.push_str(" NOT");
        }
        if !self.args.is_empty() {
            let _ = write!(s, " ({})", self.args.iter().map(Item::display).collect::<Vec<_>>().join(", "));
        }
        let custom: Vec<_> = self
            .tags
            .iter()
            .filter(|(name, option, _)| {
                dump()
                    .action(&self.block, &self.action)
                    .and_then(|a| a.tags.iter().find(|t| &t.name == name))
                    .is_none_or(|t| &t.default != option)
            })
            .collect();
        if !custom.is_empty() {
            let _ = write!(
                s,
                " [{}]",
                custom.iter().map(|(n, o, _)| format!("{n}={o}")).collect::<Vec<_>>().join(", ")
            );
        }
        s
    }

    fn writes(&self, var: &str) -> bool {
        self.block == "set_var" && matches!(self.args.first(), Some(Item::Var { name, scope: Scope::Line }) if name == var)
            || self.block == "repeat" && matches!(self.args.first(), Some(Item::Var { name, .. }) if name == var)
            || self.block == "call_func"
                && self.args[..self.outputs].iter().any(|a| matches!(a, Item::Var { name, .. } if name == var))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Action(Action),
    If { cond: Action, then: Vec<Op>, otherwise: Option<Vec<Op>> },
    Repeat { head: Action, body: Vec<Op> },
}

/// One DiamondFire code line: an event, function, or process template.
#[derive(Clone, Debug)]
pub struct Line {
    pub name: String,
    pub kind: LineKind,
    pub header: Action,
    pub ops: Vec<Op>,
    /// The event's default target is a player, so selecting the default
    /// player's UUID can be elided.
    pub default_is_player: bool,
    /// Names of the source declarations this line was generated from.
    pub sources: Vec<crate::source::Span>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Event,
    Function,
    Process,
}

// ---- serialization ----------------------------------------------------

pub fn line_json(line: &Line) -> Json {
    let mut blocks = vec![line.header.to_json()];
    push_ops(&line.ops, &mut blocks);
    json!({ "blocks": blocks })
}

fn push_ops(ops: &[Op], out: &mut Vec<Json>) {
    for op in ops {
        match op {
            Op::Action(action) => out.push(action.to_json()),
            Op::If { cond, then, otherwise } => {
                out.push(cond.to_json());
                out.push(json!({ "id": "bracket", "direct": "open", "type": "norm" }));
                push_ops(then, out);
                out.push(json!({ "id": "bracket", "direct": "close", "type": "norm" }));
                if let Some(otherwise) = otherwise {
                    out.push(json!({ "id": "block", "block": "else" }));
                    out.push(json!({ "id": "bracket", "direct": "open", "type": "norm" }));
                    push_ops(otherwise, out);
                    out.push(json!({ "id": "bracket", "direct": "close", "type": "norm" }));
                }
            }
            Op::Repeat { head, body } => {
                out.push(head.to_json());
                out.push(json!({ "id": "bracket", "direct": "open", "type": "repeat" }));
                push_ops(body, out);
                out.push(json!({ "id": "bracket", "direct": "close", "type": "repeat" }));
            }
        }
    }
}

/// Number of code blocks a line occupies (brackets excluded).
pub fn block_count(ops: &[Op]) -> usize {
    ops.iter()
        .map(|op| match op {
            Op::Action(_) => 1,
            Op::If { then, otherwise, .. } => {
                1 + block_count(then) + otherwise.as_ref().map_or(0, |o| 1 + block_count(o))
            }
            Op::Repeat { body, .. } => 1 + block_count(body),
        })
        .sum()
}

pub fn pretty(line: &Line) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}", line.header.display());
    pretty_ops(&line.ops, 1, &mut out);
    out
}

fn pretty_ops(ops: &[Op], depth: usize, out: &mut String) {
    let pad = "    ".repeat(depth);
    for op in ops {
        match op {
            Op::Action(a) => {
                let _ = writeln!(out, "{pad}{}", a.display());
            }
            Op::If { cond, then, otherwise } => {
                let _ = writeln!(out, "{pad}{} {{", cond.display());
                pretty_ops(then, depth + 1, out);
                if let Some(o) = otherwise {
                    let _ = writeln!(out, "{pad}}} else {{");
                    pretty_ops(o, depth + 1, out);
                }
                let _ = writeln!(out, "{pad}}}");
            }
            Op::Repeat { head, body } => {
                let _ = writeln!(out, "{pad}{} {{", head.display());
                pretty_ops(body, depth + 1, out);
                let _ = writeln!(out, "{pad}}}");
            }
        }
    }
}

// ---- optimization -------------------------------------------------------

pub fn optimize(line: &mut Line) {
    if line.default_is_player {
        elide_default_selection(line);
    }
    merge_reselects(&mut line.ops);
    remove_dead_temps(line);
    // A function ends by itself; a trailing `Return` is redundant.
    if line.kind == LineKind::Function
        && let Some(Op::Action(a)) = line.ops.last()
            && a.block == "control" && a.action == "Return" {
                line.ops.pop();
            }
}

fn is_select(op: &Op, action: &str) -> bool {
    matches!(op, Op::Action(a) if a.block == "select_obj" && a.action.trim() == action)
}

fn contains_select(ops: &[Op]) -> bool {
    ops.iter().any(|op| match op {
        Op::Action(a) => a.block == "select_obj",
        Op::If { cond, then, otherwise } => {
            cond.block == "select_obj" || contains_select(then) || otherwise.as_ref().is_some_and(|o| contains_select(o))
        }
        Op::Repeat { body, .. } => contains_select(body),
    })
}

fn any_writes(ops: &[Op], var: &str) -> bool {
    ops.iter().any(|op| match op {
        Op::Action(a) => a.writes(var),
        Op::If { then, otherwise, .. } => any_writes(then, var) || otherwise.as_ref().is_some_and(|o| any_writes(o, var)),
        Op::Repeat { head, body } => head.writes(var) || any_writes(body, var),
    })
}

/// `select PlayerName(A) ... Reset; select PlayerName(A)` keeps the selection:
/// drop the `Reset` and the re-selection.
fn merge_reselects(ops: &mut Vec<Op>) {
    for op in ops.iter_mut() {
        match op {
            Op::If { then, otherwise, .. } => {
                merge_reselects(then);
                if let Some(o) = otherwise {
                    merge_reselects(o);
                }
            }
            Op::Repeat { body, .. } => merge_reselects(body),
            Op::Action(_) => {}
        }
    }
    let mut i = 0;
    while i + 1 < ops.len() {
        let reselects = matches!(&ops[i + 1], Op::Action(a) if a.block == "select_obj" && a.action.trim() != "Reset");
        if is_select(&ops[i], "Reset") && reselects {
            let Op::Action(next) = &ops[i + 1] else { unreachable!() };
            // Find the region's opening selection.
            let opener = (0..i).rev().find(|&k| matches!(&ops[k], Op::Action(a) if a.block == "select_obj"));
            if let Some(k) = opener
                && let Op::Action(open) = &ops[k] {
                    let same = open.action == next.action && open.args == next.args;
                    let stable = next.args.iter().all(|a| match a {
                        Item::Var { name, scope: Scope::Line } => !any_writes(&ops[k + 1..i], name),
                        Item::Var { .. } | Item::GVal { .. } => false,
                        _ => true,
                    });
                    let nested = ops[k + 1..i].iter().any(|op| !matches!(op, Op::Action(_)) && contains_select(std::slice::from_ref(op)));
                    if same && stable && !nested {
                        ops.drain(i..i + 2);
                        continue;
                    }
                }
        }
        i += 1;
    }
}

/// In a player event, a variable assigned once from the default target's UUID
/// names the event player, which actions already target when no selection is
/// active. Remove `select PlayerName(that var) ... Reset` pairs and retarget
/// the region's `Selection` game values to `Default`.
fn elide_default_selection(line: &mut Line) {
    let mut defaults = Vec::new();
    for op in &line.ops {
        if let Op::Action(a) = op
            && a.block == "set_var" && a.action == "="
                && let [Item::Var { name, scope: Scope::Line }, Item::GVal { name: g, target }] = a.args.as_slice()
                    && g == "UUID" && target == "Default" {
                        defaults.push(name.clone());
                    }
    }
    defaults.retain(|name| count_writes(&line.ops, name) == 1);
    if !defaults.is_empty() {
        elide_in(&mut line.ops, &defaults);
    }
}

fn count_writes(ops: &[Op], var: &str) -> usize {
    ops.iter()
        .map(|op| match op {
            Op::Action(a) => usize::from(a.writes(var)),
            Op::If { then, otherwise, .. } => count_writes(then, var) + otherwise.as_ref().map_or(0, |o| count_writes(o, var)),
            Op::Repeat { head, body } => usize::from(head.writes(var)) + count_writes(body, var),
        })
        .sum()
}

fn elide_in(ops: &mut Vec<Op>, defaults: &[String]) {
    for op in ops.iter_mut() {
        match op {
            Op::If { then, otherwise, .. } => {
                elide_in(then, defaults);
                if let Some(o) = otherwise {
                    elide_in(o, defaults);
                }
            }
            Op::Repeat { body, .. } => elide_in(body, defaults),
            Op::Action(_) => {}
        }
    }
    let mut i = 0;
    while i < ops.len() {
        let opens_default = matches!(&ops[i], Op::Action(a)
            if a.block == "select_obj" && a.action.trim() == "PlayerName"
            && matches!(a.args.as_slice(), [Item::Var { name, scope: Scope::Line }] if defaults.contains(name)));
        if opens_default
            && let Some(len) = (i + 1..ops.len()).find(|&j| is_select(&ops[j], "Reset")).map(|j| j - i) {
                let inner = &ops[i + 1..i + len];
                if !contains_select(inner) {
                    for op in &mut ops[i + 1..i + len] {
                        retarget(op);
                    }
                    ops.remove(i + len);
                    ops.remove(i);
                    continue;
                }
            }
        i += 1;
    }
}

fn retarget(op: &mut Op) {
    let fix_action = |a: &mut Action| {
        if a.target.as_deref() == Some("Selection") {
            a.target = None;
        }
        for item in &mut a.args {
            if let Item::GVal { target, .. } = item
                && target == "Selection" {
                    *target = "Default".into();
                }
        }
    };
    match op {
        Op::Action(a) => fix_action(a),
        Op::If { cond, then, otherwise } => {
            fix_action(cond);
            then.iter_mut().for_each(retarget);
            if let Some(o) = otherwise {
                o.iter_mut().for_each(retarget);
            }
        }
        Op::Repeat { head, body } => {
            fix_action(head);
            body.iter_mut().for_each(retarget);
        }
    }
}

/// Remove `set_var = $t, value` assignments to compiler temporaries that are
/// never read.
fn remove_dead_temps(line: &mut Line) {
    loop {
        let mut assigned = Vec::new();
        collect_simple_assigns(&line.ops, &mut assigned);
        let dead: Vec<String> = assigned
            .into_iter()
            .filter(|name| is_temp(name) && count_mentions(&line.ops, name) == count_writes(&line.ops, name))
            .collect();
        if dead.is_empty() {
            break;
        }
        remove_assigns(&mut line.ops, &dead);
    }
}

/// Compiler temporaries are `~<n>`; result slots (`~r<n>`) are not temporaries.
fn is_temp(name: &str) -> bool {
    name.strip_prefix('~').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn collect_simple_assigns(ops: &[Op], out: &mut Vec<String>) {
    for op in ops {
        match op {
            Op::Action(a) if a.block == "set_var" && a.action == "=" => {
                if let Some(Item::Var { name, scope: Scope::Line }) = a.args.first() {
                    out.push(name.clone());
                }
            }
            Op::If { then, otherwise, .. } => {
                collect_simple_assigns(then, out);
                if let Some(o) = otherwise {
                    collect_simple_assigns(o, out);
                }
            }
            Op::Repeat { body, .. } => collect_simple_assigns(body, out),
            _ => {}
        }
    }
}

fn count_mentions(ops: &[Op], var: &str) -> usize {
    let in_action = |a: &Action| a.args.iter().filter(|i| i.mentions(var)).count();
    ops.iter()
        .map(|op| match op {
            Op::Action(a) => in_action(a),
            Op::If { cond, then, otherwise } => {
                in_action(cond) + count_mentions(then, var) + otherwise.as_ref().map_or(0, |o| count_mentions(o, var))
            }
            Op::Repeat { head, body } => in_action(head) + count_mentions(body, var),
        })
        .sum()
}

fn remove_assigns(ops: &mut Vec<Op>, dead: &[String]) {
    ops.retain(|op| {
        !matches!(op, Op::Action(a) if a.block == "set_var" && a.action == "="
            && matches!(a.args.first(), Some(Item::Var { name, scope: Scope::Line }) if dead.contains(name)))
    });
    for op in ops.iter_mut() {
        match op {
            Op::If { then, otherwise, .. } => {
                remove_assigns(then, dead);
                if let Some(o) = otherwise {
                    remove_assigns(o, dead);
                }
            }
            Op::Repeat { body, .. } => remove_assigns(body, dead),
            Op::Action(_) => {}
        }
    }
}
