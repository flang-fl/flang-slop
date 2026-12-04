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
    /// A bucket variable (Question 107). Its bucket key and namespace alias
    /// ride in the variable's name (see [`bucket_name`]), so passes that
    /// rename `%var(..)` references or check mentions cover the key too.
    Bucket,
}

const BUCKET_SEP: char = '\u{1}';

/// The name of a bucket variable: `name`, in the bucket `key` (a text
/// expression, so it may contain `%var(..)`), in namespace alias `namespace`
/// (empty for the plot's default namespace).
pub fn bucket_name(name: &str, key: &str, namespace: &str) -> String {
    format!("{name}{BUCKET_SEP}{key}{BUCKET_SEP}{namespace}")
}

/// A tag option whose value comes from a variable at runtime: `option` is
/// used when the variable doesn't name an option. The variable is a local
/// one written just before the action, so passes that only look at
/// arguments never drop or rename it.
pub fn tag_with_var(option: &str, local_var: &str) -> String {
    format!("{option}{BUCKET_SEP}{local_var}")
}

/// Splits a tag option into (option, variable driving it, if any).
pub fn split_tag(option: &str) -> (&str, Option<&str>) {
    match option.split_once(BUCKET_SEP) {
        Some((o, v)) => (o, Some(v)),
        None => (option, None),
    }
}

/// Splits a [`bucket_name`] into (name, key, namespace).
pub fn split_bucket_name(packed: &str) -> (&str, &str, &str) {
    let mut parts = packed.splitn(3, BUCKET_SEP);
    let name = parts.next().unwrap_or_default();
    (name, parts.next().unwrap_or_default(), parts.next().unwrap_or_default())
}

impl Scope {
    pub fn key(self) -> &'static str {
        match self {
            Scope::Line => "line",
            Scope::Local => "local",
            Scope::Game => "unsaved",
            Scope::Save => "saved",
            Scope::Bucket => "bucket",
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
    /// A particle effect: its id without namespace, the cluster, and its
    /// data fields in DiamondFire's JSON names.
    Part { id: String, amount: i64, horizontal: f64, vertical: f64, data: Vec<(String, Json)> },
    /// A potion effect: id without namespace, duration in ticks, amplifier
    /// (0 is level I).
    Pot { id: String, ticks: i64, amplifier: i64 },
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
            Item::Part { id, amount, horizontal, vertical, data } => (
                "part",
                json!({
                    "particle": format!("minecraft:{id}"),
                    "mappingVersion": d.version("particle_mapping"),
                    "cluster": { "amount": amount, "horizontal": horizontal, "vertical": vertical },
                    "data": data.iter().cloned().collect::<serde_json::Map<String, Json>>(),
                }),
            ),
            Item::Pot { id, ticks, amplifier } => (
                "pot",
                json!({
                    "pot": format!("minecraft:{id}"),
                    "dur": ticks,
                    "amp": amplifier,
                    "mappingVersion": d.version("potion_mapping"),
                }),
            ),
            Item::Item(snbt) => ("item", json!({ "item": snbt })),
            Item::Var { name, scope: Scope::Bucket } => {
                let (name, key, namespace) = split_bucket_name(name);
                let kind = if namespace.is_empty() { "DEFAULT" } else { "ALIAS" };
                ("bucket_var", json!({ "name": name, "key": key, "namespace_type": kind, "namespace_alias": namespace }))
            }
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
            Item::Part { id, amount, horizontal, vertical, data } => {
                let fields: Vec<String> = data.iter().map(|(k, v)| format!(", {k}={v}")).collect();
                format!("particle({id}, {amount}, {horizontal}/{vertical}{})", fields.concat())
            }
            Item::Pot { id, ticks, amplifier } => format!("potion({id}, {ticks}t, amp {amplifier})"),
            Item::Item(snbt) => format!("item({snbt})"),
            Item::Var { name, scope } => match scope {
                Scope::Line => format!("${name}"),
                Scope::Bucket => {
                    let (name, key, namespace) = split_bucket_name(name);
                    format!("bucket[{namespace}/{key}]:{name}")
                }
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
            let (option, var) = split_tag(option);
            let mut data = json!({ "option": option, "tag": tag, "action": self.action, "block": self.block });
            if let Some(v) = var {
                data["variable"] = Item::Var { name: v.to_owned(), scope: Scope::Local }.to_json();
            }
            items.push(json!({
                "item": { "id": "bl_tag", "data": data, "version": dump().version("bl_tag") },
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
                custom
                    .iter()
                    .map(|(n, o, _)| match split_tag(o) {
                        (o, Some(v)) => format!("{n}=local:{v} or {o}"),
                        (o, None) => format!("{n}={o}"),
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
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
    tidy_ifs(&mut line.ops);
    propagate_copies(line);
    shift_index_ranges(line);
    while let Some((t, v)) = find_common(&line.ops, &line.ops) {
        rename(&mut line.ops, &t, &v);
    }
    remove_dead_temps(line);
    // Removing temps can leave branches empty; tidy them, then drop the
    // temps only those branches' conditions read.
    tidy_ifs(&mut line.ops);
    remove_dead_temps(line);
    retarget_results(line);
    // A function ends by itself; a trailing `Return` is redundant.
    if line.kind == LineKind::Function
        && let Some(Op::Action(a)) = line.ops.last()
            && a.block == "control" && a.action == "Return" {
                line.ops.pop();
            }
}

/// Empty branches: `if c { } else { x }` becomes `if NOT c { x }`, an empty
/// `else` goes, and an `if` with nothing in it at all goes (conditions have
/// no effects), so an ignored result costs no blocks.
fn tidy_ifs(ops: &mut Vec<Op>) {
    for op in ops.iter_mut() {
        match op {
            Op::If { cond, then, otherwise } => {
                tidy_ifs(then);
                if let Some(o) = otherwise {
                    tidy_ifs(o);
                    if o.is_empty() {
                        *otherwise = None;
                    }
                }
                if then.is_empty() && cond.block.starts_with("if_")
                    && let Some(o) = otherwise.take()
                {
                    *then = o;
                    cond.negated = !cond.negated;
                }
            }
            Op::Repeat { body, .. } => tidy_ifs(body),
            Op::Action(_) => {}
        }
    }
    ops.retain(|op| !matches!(op, Op::If { cond, then, otherwise: None } if then.is_empty() && cond.block.starts_with("if_")));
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

/// Replace a temporary that is a copy of a line variable (`$t = $v`) by the
/// variable itself, when `$v` cannot change before the temporary's last use.
/// Saves the copy, which for a list or dictionary copies every element.
fn propagate_copies(line: &mut Line) {
    while let Some((t, v)) = find_copy(&line.ops, &line.ops) {
        rename(&mut line.ops, &t, &v);
    }
}

fn find_copy(ops: &[Op], root: &[Op]) -> Option<(String, Item)> {
    for (i, op) in ops.iter().enumerate() {
        match op {
            Op::Action(a) => {
                if a.block != "set_var" || a.action != "=" || a.args.len() != 2 {
                    continue;
                }
                let (Item::Var { name: t, scope: Scope::Line }, v @ Item::Var { name: src, scope }) = (&a.args[0], &a.args[1]) else {
                    continue;
                };
                if !is_temp(t) || t == src || count_writes(root, t) != 1 {
                    continue;
                }
                let rest = &ops[i + 1..];
                if count_mentions(root, t) != 1 + count_mentions(rest, t) {
                    continue;
                }
                let last = rest.iter().rposition(|o| count_mentions(std::slice::from_ref(o), t) > 0).map_or(0, |j| j + 1);
                // `%var(name)` in text has no scope, so only a line variable
                // may replace a temporary there.
                if *scope != Scope::Line && count_exact(root, t) != count_mentions(root, t) {
                    continue;
                }
                let changed = if *scope == Scope::Line {
                    rest[..last].iter().any(|o| may_write(o, src))
                } else {
                    // A stored variable's name may be computed (`%var(~1)/coins`),
                    // so any write to a stored variable, or a call, may change it;
                    // so may a change to a line variable in its name.
                    rest[..last].iter().any(|o| writes_stored_or_calls(o) || name_vars(src).iter().any(|n| may_write(o, n)))
                };
                if changed {
                    continue;
                }
                return Some((t.clone(), v.clone()));
            }
            Op::If { then, otherwise, .. } => {
                if let Some(found) = find_copy(then, root).or_else(|| otherwise.as_deref().and_then(|o| find_copy(o, root))) {
                    return Some(found);
                }
            }
            Op::Repeat { body, .. } => {
                if let Some(found) = find_copy(body, root) {
                    return Some(found);
                }
            }
        }
    }
    None
}

/// Actions whose result depends only on their arguments, so two with the
/// same arguments give the same value.
fn is_pure(a: &Action) -> bool {
    a.block == "set_var" && matches!(a.action.as_str(), "+" | "-" | "x" | "/" | "%" | "ListLength" | "GetListValue" | "GetDictValue" | "GetDictSize")
}

/// Common subexpressions: a temporary computed exactly as an earlier one in
/// the same block, with no argument changed in between, reads the earlier
/// one (`$k + 1` for both `xs[k]` and `xs[k] = v`).
fn find_common(ops: &[Op], root: &[Op]) -> Option<(String, Item)> {
    for (j, op) in ops.iter().enumerate() {
        match op {
            Op::Action(b) => {
                if !is_pure(b) {
                    continue;
                }
                let Some(Item::Var { name: t, scope: Scope::Line }) = b.args.first() else { continue };
                if !is_temp(t) || count_writes(root, t) != 1 || count_mentions(root, t) != count_mentions(&ops[j..], t) {
                    continue;
                }
                let vars: Vec<&str> = b.args[1..].iter().filter_map(|i| match i {
                    Item::Var { name, scope: Scope::Line } => Some(name.as_str()),
                    _ => None,
                }).collect();
                if b.args[1..].iter().any(|i| matches!(i, Item::Var { scope, .. } if *scope != Scope::Line) || matches!(i, Item::GVal { .. })) {
                    continue;
                }
                // Scan back while the arguments stay unchanged.
                for i in (0..j).rev() {
                    if let Op::Action(a) = &ops[i]
                        && a.block == b.block
                        && a.action == b.action
                        && a.tags == b.tags
                        && a.args[1..] == b.args[1..]
                        && let Some(e @ Item::Var { name: s, scope: Scope::Line }) = a.args.first()
                        && is_temp(s)
                        && count_writes(root, s) == 1
                    {
                        return Some((t.clone(), e.clone()));
                    }
                    if vars.iter().any(|v| may_write(&ops[i], v)) {
                        break;
                    }
                }
            }
            Op::If { then, otherwise, .. } => {
                if let Some(found) = find_common(then, root).or_else(|| otherwise.as_deref().and_then(|o| find_common(o, root))) {
                    return Some(found);
                }
            }
            Op::Repeat { body, .. } => {
                if let Some(found) = find_common(body, root) {
                    return Some(found);
                }
            }
        }
    }
    None
}

/// `repeat Range ($i, a, b)` whose body uses `$i` only as `$i + 1` (an
/// index into a list, Question 085) runs over `a + 1 ..= b + 1` instead.
/// `b` is usually `n - 1` (flang ranges exclude the end), which then goes.
fn shift_index_ranges(line: &mut Line) {
    let snapshot = line.ops.clone();
    shift_in(&mut line.ops, &snapshot);
}

fn shift_in(ops: &mut Vec<Op>, root: &[Op]) {
    let mut k = 0;
    while k < ops.len() {
        let mut drop_prev = false;
        if let Op::Repeat { head, body } = &ops[k]
            && head.block == "repeat"
            && head.action.trim() == "Range"
            && head.args.len() == 3
            && let Item::Var { name: i, scope: Scope::Line } = &head.args[0]
            && count_mentions(root, i) == 1 + count_mentions(body, i)
            && !body.iter().any(|o| may_write(o, i))
        {
            let mut adds = Vec::new();
            collect_plus_one(body, i, &mut adds);
            let only_adds = !adds.is_empty() && count_mentions(body, i) == adds.len();
            let adds_ok = adds.iter().all(|t| is_temp(t) && count_writes(root, t) == 1);
            let start = match &head.args[1] {
                Item::Num(n) => n.parse::<i64>().ok().map(|n| Item::Num((n + 1).to_string())),
                _ => None,
            };
            // The end: a constant, or `$e` from `set_var - ($e, x, 1)` just before.
            let end = match &head.args[2] {
                Item::Num(n) => n.parse::<i64>().ok().map(|n| (Item::Num((n + 1).to_string()), false)),
                Item::Var { name: e, scope: Scope::Line } if k > 0 && is_temp(e) && count_mentions(root, e) == 2 => match &ops[k - 1] {
                    Op::Action(a) if a.block == "set_var" && a.action == "-" && a.args.len() == 3
                        && matches!(&a.args[0], Item::Var { name, .. } if name == e)
                        && a.args[2] == Item::Num("1".into()) => Some((a.args[1].clone(), true)),
                    _ => None,
                },
                _ => None,
            };
            if only_adds && adds_ok
                && let (Some(start), Some((end, from_sub))) = (start, end)
            {
                let ivar = head.args[0].clone();
                let Op::Repeat { head, body } = &mut ops[k] else { unreachable!() };
                head.args[1] = start;
                head.args[2] = end;
                for t in &adds {
                    rename(body, t, &ivar);
                }
                drop_prev = from_sub;
            }
        }
        if drop_prev {
            ops.remove(k - 1);
            continue;
        }
        match &mut ops[k] {
            Op::If { then, otherwise, .. } => {
                shift_in(then, root);
                if let Some(o) = otherwise {
                    shift_in(o, root);
                }
            }
            Op::Repeat { body, .. } => shift_in(body, root),
            Op::Action(_) => {}
        }
        k += 1;
    }
}

/// The temporaries set to `$i + 1` (or `1 + $i`) in `ops`.
fn collect_plus_one(ops: &[Op], i: &str, out: &mut Vec<String>) {
    for op in ops {
        match op {
            Op::Action(a) => {
                if a.block == "set_var" && a.action == "+" && a.args.len() == 3 && a.tags.is_empty() {
                    let one = Item::Num("1".into());
                    let is_i = |x: &Item| matches!(x, Item::Var { name, scope: Scope::Line } if name == i);
                    let plus_one = (is_i(&a.args[1]) && a.args[2] == one) || (a.args[1] == one && is_i(&a.args[2]));
                    if plus_one && let Item::Var { name: t, .. } = &a.args[0] {
                        out.push(t.clone());
                    }
                }
            }
            Op::If { then, otherwise, .. } => {
                collect_plus_one(then, i, out);
                if let Some(o) = otherwise {
                    collect_plus_one(o, i, out);
                }
            }
            Op::Repeat { body, .. } => collect_plus_one(body, i, out),
        }
    }
}

/// `set_var op ($t, ...)` followed by `set_var = ($x, $t)`, where `$t` is
/// used nowhere else, becomes `set_var op ($x, ...)`.
fn retarget_results(line: &mut Line) {
    let snapshot = line.ops.clone();
    retarget_in(&mut line.ops, &snapshot);
}

fn retarget_in(ops: &mut Vec<Op>, root: &[Op]) {
    let mut k = 0;
    while k + 1 < ops.len() {
        let mut merged = false;
        if let (Op::Action(a), Op::Action(b)) = (&ops[k], &ops[k + 1])
            && b.block == "set_var"
            && b.action == "="
            && b.args.len() == 2
            && let Item::Var { name: t, scope: Scope::Line } = &b.args[1]
            && is_temp(t)
            && count_mentions(root, t) == 2
            && count_writes(root, t) == 1
        {
            let dest = b.args[0].clone();
            let t = t.clone();
            let slot = if a.block == "set_var" && !changes_in_place(a) && matches!(a.args.first(), Some(Item::Var { name, .. }) if *name == t) {
                Some(0)
            } else if a.block == "call_func" {
                a.args[..a.outputs].iter().position(|i| matches!(i, Item::Var { name, .. } if *name == t))
            } else {
                None
            };
            if let Some(slot) = slot {
                let Op::Action(a) = &mut ops[k] else { unreachable!() };
                a.args[slot] = dest;
                ops.remove(k + 1);
                merged = true;
            }
        }
        if !merged {
            match &mut ops[k] {
                Op::If { then, otherwise, .. } => {
                    retarget_in(then, root);
                    if let Some(o) = otherwise {
                        retarget_in(o, root);
                    }
                }
                Op::Repeat { body, .. } => retarget_in(body, root),
                Op::Action(_) => {}
            }
            k += 1;
        }
    }
    if let Some(last) = ops.last_mut() {
        match last {
            Op::If { then, otherwise, .. } => {
                retarget_in(then, root);
                if let Some(o) = otherwise {
                    retarget_in(o, root);
                }
            }
            Op::Repeat { body, .. } => retarget_in(body, root),
            Op::Action(_) => {}
        }
    }
}

/// Whether `op` writes a variable other than a line variable, or runs other
/// code (a function, a process, a wait).
fn writes_stored_or_calls(op: &Op) -> bool {
    let action = |a: &Action| {
        matches!(a.block.as_str(), "call_func" | "start_process" | "control")
            || (a.block == "set_var" || a.block == "repeat") && matches!(a.args.first(), Some(Item::Var { scope, .. }) if *scope != Scope::Line)
            || a.action == "PopListValue" && a.args.iter().any(|i| matches!(i, Item::Var { scope, .. } if *scope != Scope::Line))
    };
    match op {
        Op::Action(a) => action(a),
        Op::If { cond, then, otherwise } => action(cond) || then.iter().any(writes_stored_or_calls) || otherwise.as_ref().is_some_and(|o| o.iter().any(writes_stored_or_calls)),
        Op::Repeat { head, body } => action(head) || body.iter().any(writes_stored_or_calls),
    }
}

/// How many arguments are exactly line variable `var` (not text naming it).
fn count_exact(ops: &[Op], var: &str) -> usize {
    let in_action = |a: &Action| a.args.iter().filter(|i| matches!(i, Item::Var { name, scope: Scope::Line } if name == var)).count();
    ops.iter()
        .map(|op| match op {
            Op::Action(a) => in_action(a),
            Op::If { cond, then, otherwise } => in_action(cond) + count_exact(then, var) + otherwise.as_ref().map_or(0, |o| count_exact(o, var)),
            Op::Repeat { head, body } => in_action(head) + count_exact(body, var),
        })
        .sum()
}

/// The line variables interpolated into a variable name (`%var(~1)/coins`).
fn name_vars(name: &str) -> Vec<String> {
    name.split("%var(").skip(1).filter_map(|p| p.split_once(')').map(|(n, _)| n.to_owned())).collect()
}

/// Whether `op` may change line variable `var`: writing it, changing it in
/// place, or passing it to a function (whose `var` parameters may change it).
fn may_write(op: &Op, var: &str) -> bool {
    let action = |a: &Action| {
        a.writes(var)
            || (matches!(a.block.as_str(), "call_func" | "start_process") || a.action == "PopListValue")
                && a.args.iter().any(|i| i.mentions(var))
    };
    match op {
        Op::Action(a) => action(a),
        Op::If { cond, then, otherwise } => {
            action(cond) || then.iter().any(|o| may_write(o, var)) || otherwise.as_ref().is_some_and(|o| o.iter().any(|o| may_write(o, var)))
        }
        Op::Repeat { head, body } => action(head) || body.iter().any(|o| may_write(o, var)),
    }
}

/// Removes the only definition of temporary `$t` (a copy, or a computation
/// that `$v` already holds) and reads `$v` wherever `$t` was read.
fn rename(ops: &mut Vec<Op>, t: &str, v: &Item) {
    let Item::Var { name: vname, .. } = v else { unreachable!() };
    let is_copy = |op: &Op| {
        matches!(op, Op::Action(a) if a.block == "set_var"
            && matches!(a.args.first(), Some(Item::Var { name, scope: Scope::Line }) if name == t))
    };
    ops.retain(|op| !is_copy(op));
    let from = format!("%var({t})");
    let to = format!("%var({vname})");
    let fix = |a: &mut Action| {
        for item in &mut a.args {
            match item {
                Item::Var { name, scope: Scope::Line } if name == t => *item = v.clone(),
                Item::Var { name, .. } | Item::Txt(name) | Item::Comp(name) if name.contains(&from) => *name = name.replace(&from, &to),
                _ => {}
            }
        }
    };
    for op in ops.iter_mut() {
        match op {
            Op::Action(a) => fix(a),
            Op::If { cond, then, otherwise } => {
                fix(cond);
                rename(then, t, v);
                if let Some(o) = otherwise {
                    rename(o, t, v);
                }
            }
            Op::Repeat { head, body } => {
                fix(head);
                rename(body, t, v);
            }
        }
    }
}

/// `set_var` actions that change the list, dictionary or number in their
/// first slot in place: they read it as well as write it.
pub fn changes_in_place(a: &Action) -> bool {
    a.block == "set_var"
        && matches!(
            a.action.as_str(),
            "AppendValue" | "AppendList" | "SetListValue" | "InsertListValue" | "RemoveListIndex" | "RemoveListValue"
                | "SortList" | "ReverseList" | "DedupList" | "RandomizeList" | "TrimList"
                | "SetDictValue" | "RemoveDictEntry" | "ClearDict" | "AppendDict" | "SortDict" | "+=" | "-="
        )
}

/// Remove compiler temporaries that are never read: their `set_var =
/// $t, value` assignments, and any in-place changes to them (a copy of a list
/// that is only appended to).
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
            Op::Action(a) if a.block == "set_var" && (a.action == "=" || a.action == "CreateList" || is_pure(a)) => {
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
        !matches!(op, Op::Action(a) if a.block == "set_var" && (a.action == "=" || a.action == "CreateList" || is_pure(a) || changes_in_place(a))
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
