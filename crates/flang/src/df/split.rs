//! Line splitting: no code line may be longer than [`MAX_LEN`] Minecraft
//! blocks. A longer line has runs of its blocks moved into new functions,
//! each replaced by a `Call Function`.
//!
//! Lengths follow Hypercube's `lengthInBlocks`: a code block is 2 blocks long
//! (the block and its connector) unless it carries pistons (conditions,
//! `repeat`, `else`), then 1; an opening bracket is 1 and a closing bracket
//! 2 (air, piston).
//!
//! A moved run shares the line's variables through variable parameters:
//! DiamondFire stores a variable passed to a function as a reference to the
//! caller's variable (Hypercube `LineVariableContainer.addFromSet`,
//! `LineReferenceVariable`), so reads and writes in the new function reach
//! the caller's variable, and a reference to a reference resolves to the
//! original. A function call runs on the same thread, so the selection and
//! the event's targets carry over too.

use std::collections::{HashMap, HashSet};

use super::ir::{Action, Item, Line, LineKind, Op, Scope, changes_in_place};

/// The longest code line, in Minecraft blocks.
pub const MAX_LEN: usize = 300;
/// A function's header block.
const HEADER: usize = 2;
/// The longest run that fits in a new function, after its header.
const PIECE: usize = MAX_LEN - HEADER;
/// A `Call Function` block.
const CALL: usize = 2;
/// Chest slots for the parameters of a moved run.
const SLOTS: usize = 27;

/// Length of a code line in Minecraft blocks, header included.
pub fn line_len(line: &Line) -> usize {
    HEADER + len(&line.ops)
}

pub fn len(ops: &[Op]) -> usize {
    ops.iter().map(op_len).sum()
}

fn op_len(op: &Op) -> usize {
    // Block with pistons (1) + opening bracket (1) + body + closing bracket (2).
    match op {
        Op::Action(_) => 2,
        Op::If { then, otherwise, .. } => 4 + len(then) + otherwise.as_ref().map_or(0, |o| 4 + len(o)),
        Op::Repeat { body, .. } => 4 + len(body),
    }
}

/// Split every line longer than [`MAX_LEN`]. New functions are appended to
/// `lines`, named after the line they came from.
pub fn split_long_lines(lines: &mut Vec<Line>) {
    let mut taken: HashSet<String> = lines.iter().map(|l| l.name.clone()).collect();
    let mut i = 0;
    while i < lines.len() {
        if line_len(&lines[i]) > MAX_LEN {
            let line = &mut lines[i];
            let mut cx = Cx {
                base: line.name.clone(),
                sources: line.sources.clone(),
                counts: count_vars(&line.ops),
                pieces: Vec::new(),
                taken: &mut taken,
            };
            for item in &line.header.args {
                for v in item_vars(item) {
                    *cx.counts.entry(v).or_default() += 1;
                }
            }
            fit(&mut line.ops, MAX_LEN - HEADER, false, &mut cx);
            let pieces = std::mem::take(&mut cx.pieces);
            lines.extend(pieces);
        }
        i += 1;
    }
}

struct Cx<'a> {
    base: String,
    sources: Vec<crate::source::Span>,
    /// Mentions of each line variable in the whole line, calls to moved runs
    /// included.
    counts: HashMap<String, usize>,
    pieces: Vec<Line>,
    taken: &'a mut HashSet<String>,
}

/// Shrink `ops` to at most `budget` blocks (as far as possible). `in_loop`:
/// `ops` is inside a `repeat` of the line.
fn fit(ops: &mut Vec<Op>, budget: usize, in_loop: bool, cx: &mut Cx) {
    // An op longer than a whole new function can only shrink from inside.
    for op in ops.iter_mut() {
        if op_len(op) > PIECE {
            shrink_op(op, PIECE, in_loop, cx);
        }
    }
    while len(ops) > budget {
        if let Some((start, end, params)) = best_run(ops, in_loop, cx) {
            move_run(ops, start, end, params, cx);
            continue;
        }
        // No run to move here: shrink the longest op from inside.
        let before = len(ops);
        let need = before - budget;
        if let Some(op) = ops.iter_mut().filter(|op| !matches!(op, Op::Action(_))).max_by_key(|op| op_len(op)) {
            let target = op_len(op).saturating_sub(need);
            shrink_op(op, target, in_loop, cx);
        }
        if len(ops) >= before {
            return;
        }
    }
}

/// Shrink a conditional or loop to at most `target` blocks.
fn shrink_op(op: &mut Op, target: usize, in_loop: bool, cx: &mut Cx) {
    match op {
        Op::Action(_) => {}
        Op::Repeat { body, .. } => fit(body, target.saturating_sub(4), true, cx),
        Op::If { then, otherwise, .. } => match otherwise {
            None => fit(then, target.saturating_sub(4), in_loop, cx),
            Some(other) => {
                let room = target.saturating_sub(8);
                // Shrink the longer branch first; the other only if needed.
                let (big, small) = if len(then) >= len(other) { (then, other) } else { (other, then) };
                let small_len = len(small);
                fit(big, room.saturating_sub(small_len.min(room / 2)), in_loop, cx);
                let rest = room.saturating_sub(len(big));
                if len(small) > rest {
                    fit(small, rest, in_loop, cx);
                }
            }
        },
    }
}

/// The longest run of `ops` that can move into a new function: it fits in
/// one, needs at most 27 parameters, and saves blocks.
fn best_run(ops: &[Op], in_loop: bool, cx: &Cx) -> Option<(usize, usize, Vec<String>)> {
    let mut best: Option<(usize, usize, usize, Vec<String>)> = None;
    for start in 0..ops.len() {
        let mut total = 0;
        let mut end = start;
        while end < ops.len() && movable(&ops[end], false) && total + op_len(&ops[end]) <= PIECE {
            total += op_len(&ops[end]);
            end += 1;
        }
        // Fewer ops until the parameters fit.
        while end > start {
            let params = params_of(&ops[start..end], in_loop, cx);
            if params.len() <= SLOTS {
                let saved = len(&ops[start..end]);
                if saved > CALL + 2 && best.as_ref().is_none_or(|b| saved > b.2) {
                    best = Some((start, end, saved, params));
                }
                break;
            }
            end -= 1;
        }
    }
    best.map(|(s, e, _, p)| (s, e, p))
}

/// Whether `op` can run in another function: it neither returns from this
/// one nor leaves a loop outside it. (`End` stops the whole thread, which
/// is the same from any function.)
fn movable(op: &Op, in_repeat: bool) -> bool {
    let action = |a: &Action| {
        !(a.block == "control" && (a.action == "Return" || !in_repeat && matches!(a.action.as_str(), "StopRepeat" | "Skip")))
    };
    match op {
        Op::Action(a) => action(a),
        Op::If { cond, then, otherwise } => {
            action(cond) && then.iter().all(|o| movable(o, in_repeat)) && otherwise.as_ref().is_none_or(|o| o.iter().all(|o| movable(o, in_repeat)))
        }
        Op::Repeat { head, body } => action(head) && body.iter().all(|o| movable(o, true)),
    }
}

/// The line variables a run shares with the rest of its line: those
/// mentioned outside it, and those it may read before setting them (inside
/// a loop, a value can come from the previous pass through the run).
fn params_of(run: &[Op], in_loop: bool, cx: &Cx) -> Vec<String> {
    let inside = count_vars(run);
    let mut live_in = Vec::new();
    if in_loop {
        let mut set = HashSet::new();
        reads_first(run, &mut set, true, &mut live_in);
    }
    let mut params: Vec<String> = inside
        .iter()
        .filter(|(v, n)| cx.counts.get(*v).copied().unwrap_or(0) > **n || live_in.contains(v))
        .map(|(v, _)| v.clone())
        .collect();
    params.sort();
    params
}

/// Variables read before they are surely set, in order. `set` holds those
/// surely set so far; only unconditional sets (`top`) count.
fn reads_first(ops: &[Op], set: &mut HashSet<String>, top: bool, out: &mut Vec<String>) {
    for op in ops {
        match op {
            Op::Action(a) => reads_in(a, set, top, out),
            Op::If { cond, then, otherwise } => {
                reads_in(cond, set, top, out);
                reads_first(then, &mut set.clone(), false, out);
                if let Some(o) = otherwise {
                    reads_first(o, &mut set.clone(), false, out);
                }
            }
            Op::Repeat { head, body } => {
                reads_in(head, set, top, out);
                reads_first(body, &mut set.clone(), false, out);
            }
        }
    }
}

fn reads_in(a: &Action, set: &mut HashSet<String>, top: bool, out: &mut Vec<String>) {
    let written = written_var(a);
    for (slot, item) in a.args.iter().enumerate() {
        let is_write_slot = slot == 0 && written.is_some() || a.block == "call_func" && slot < a.outputs;
        for v in item_vars(item) {
            let plain_write = is_write_slot && matches!(item, Item::Var { name, scope: Scope::Line } if *name == v);
            if !plain_write && !set.contains(&v) && !out.contains(&v) {
                out.push(v);
            }
        }
    }
    if top {
        if let Some(w) = written {
            set.insert(w);
        }
        if a.block == "call_func" {
            for item in &a.args[..a.outputs] {
                if let Item::Var { name, scope: Scope::Line } = item {
                    set.insert(name.clone());
                }
            }
        }
    }
}

/// The line variable an action sets without reading it first.
fn written_var(a: &Action) -> Option<String> {
    let first = match a.args.first() {
        Some(Item::Var { name, scope: Scope::Line }) => name,
        _ => return None,
    };
    let sets = (a.block == "set_var" && !changes_in_place(a) && a.action != "PopListValue") || a.block == "repeat";
    (sets && !a.args[1..].iter().any(|i| item_vars(i).contains(first))).then(|| first.clone())
}

/// Move `ops[start..end]` into a new function called in their place.
fn move_run(ops: &mut Vec<Op>, start: usize, end: usize, params: Vec<String>, cx: &mut Cx) {
    let mut k = cx.pieces.len() + 1;
    let name = loop {
        let n = format!("{}~{k}", cx.base);
        if !cx.taken.contains(&n) {
            break n;
        }
        k += 1;
    };
    cx.taken.insert(name.clone());
    let run: Vec<Op> = ops.splice(start..end, std::iter::once(Op::Action(Action::new("call_func", "")))).collect();
    // The run's mentions leave the line; the call's arguments join it.
    for (v, n) in count_vars(&run) {
        let c = cx.counts.entry(v).or_default();
        *c -= n.min(*c);
    }
    for v in &params {
        *cx.counts.entry(v.clone()).or_default() += 1;
    }
    let args: Vec<Item> = params.iter().map(|v| Item::line(v.clone())).collect();
    ops[start] = Op::Action(Action { data: Some(name.clone()), ..Action::new("call_func", "").with_args(args) });
    let header_args = params.iter().map(|v| Item::Param { name: v.clone(), ty: "var", optional: false }).collect();
    cx.pieces.push(Line {
        name: name.clone(),
        kind: LineKind::Function,
        header: Action { data: Some(name), ..Action::new("func", "").with_args(header_args) },
        ops: run,
        default_is_player: false,
        sources: cx.sources.clone(),
    });
}

/// Mentions of each line variable, `%var(name)` in names and text included.
fn count_vars(ops: &[Op]) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    let mut action = |a: &Action| {
        for item in &a.args {
            for v in item_vars(item) {
                *out.entry(v).or_default() += 1;
            }
        }
    };
    fn walk(ops: &[Op], f: &mut dyn FnMut(&Action)) {
        for op in ops {
            match op {
                Op::Action(a) => f(a),
                Op::If { cond, then, otherwise } => {
                    f(cond);
                    walk(then, f);
                    if let Some(o) = otherwise {
                        walk(o, f);
                    }
                }
                Op::Repeat { head, body } => {
                    f(head);
                    walk(body, f);
                }
            }
        }
    }
    walk(ops, &mut action);
    out
}

/// The line variables an item names: itself, and any `%var(name)` inside.
fn item_vars(item: &Item) -> Vec<String> {
    let mut out = Vec::new();
    let text = match item {
        Item::Var { name, scope } => {
            if *scope == Scope::Line && !name.contains("%var(") {
                out.push(name.clone());
            }
            name
        }
        Item::Txt(t) | Item::Comp(t) => t,
        Item::Param { name, .. } => {
            out.push(name.clone());
            return out;
        }
        _ => return out,
    };
    for part in text.split("%var(").skip(1) {
        if let Some((n, _)) = part.split_once(')') {
            out.push(n.to_owned());
        }
    }
    out
}
