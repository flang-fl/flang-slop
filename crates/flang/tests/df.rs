//! End-to-end tests for the DiamondFire MVP compiler.

use std::io::Read;
use std::path::PathBuf;

use base64::Engine;
use flang::df::ir::{Line, LineKind, pretty};
use flang::df::template::template_item;
use flate2::read::GzDecoder;
use serde_json::Value;

const BUILD: &str = "comp build = comp fn(ctx: BuildContext) {
    match ctx { .DiamondFire(plot) => plot.handle(h), _ => {} }
}";

fn compile_src(src: &str) -> Result<Vec<Line>, String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.fl");
    std::fs::write(&path, src).unwrap();
    match flang::compile_df(&path) {
        Ok(c) => Ok(c.lines),
        Err((c, d)) => Err(d.render(&c.sources)),
    }
}

/// A program with one handler `h` registered.
fn handler(body: &str) -> Result<Vec<Line>, String> {
    compile_src(&format!("comp df = @import(\"df\");\n{body}\n{BUILD}"))
}

fn ok(src: &str) -> Vec<Line> {
    handler(src).unwrap_or_else(|e| panic!("compile failed:\n{e}"))
}

fn fails(src: &str, needle: &str) {
    match handler(src) {
        Ok(lines) => panic!("expected an error containing {needle:?}, got:\n{}", lines.iter().map(pretty).collect::<String>()),
        Err(e) => assert!(e.contains(needle), "expected {needle:?} in:\n{e}"),
    }
}

fn text(lines: &[Line]) -> String {
    lines.iter().map(pretty).collect()
}

fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(name)
}

fn decode(item: &Value) -> Value {
    let nbt = item["item_nbt"].as_str().unwrap();
    let data = nbt.split_once("\"hypercube:codetemplatedata\":'").unwrap().1.split_once('\'').unwrap().0;
    let meta: Value = serde_json::from_str(&data.replace("\\'", "'").replace("\\\\", "\\")).unwrap();
    let bytes = base64::engine::general_purpose::STANDARD.decode(meta["code"].as_str().unwrap()).unwrap();
    let mut json = String::new();
    GzDecoder::new(bytes.as_slice()).read_to_string(&mut json).unwrap();
    serde_json::from_str(&json).unwrap()
}

#[test]
fn hello_example_elides_default_selection() {
    let c = flang::compile_df(&example("hello.fl")).ok().expect("hello compiles");
    assert_eq!(c.lines.len(), 1);
    let line = &c.lines[0];
    assert_eq!(line.kind, LineKind::Event);
    assert_eq!(line.header.block, "event");
    assert_eq!(line.header.action, "Join");
    let out = pretty(line);
    assert!(!out.contains("select_obj"), "selection should be elided:\n{out}");
    assert!(!out.contains("UUID"), "unused UUID temp should be removed:\n{out}");
    assert!(out.contains("<Name  @Default>"), "name read retargets to the event player:\n{out}");
}

#[test]
fn coin_rush_example_builds_templates() {
    let c = flang::compile_df(&example("coin_rush.fl")).ok().expect("coin rush compiles");
    let names: Vec<_> = c.lines.iter().map(|l| (l.kind, l.name.as_str())).collect();
    assert!(names.contains(&(LineKind::Event, "PlotStartup")));
    assert!(names.contains(&(LineKind::Event, "RightClick")));
    assert!(names.contains(&(LineKind::Function, "show")));
    for line in &c.lines {
        let item = template_item(line);
        assert!(item["give_command"].as_str().unwrap().starts_with("/give @s minecraft:ender_chest["));
        let code = decode(&item);
        let blocks = code["blocks"].as_array().unwrap();
        let depth = blocks.iter().fold(0i32, |d, b| match b["direct"].as_str() {
            Some("open") => d + 1,
            Some("close") => d - 1,
            _ => d,
        });
        assert_eq!(depth, 0, "brackets balance in {}", line.name);
        assert_eq!(code, item["code"]);
    }
    let show = c.lines.iter().find(|l| l.name == "show").unwrap();
    let code = decode(&template_item(show));
    let header = &code["blocks"][0];
    assert_eq!(header["block"], "func");
    assert_eq!(header["data"], "show");
    assert_eq!(header["args"]["items"][0]["item"]["id"], "pn_el");
    assert_eq!(header["args"]["items"][0]["item"]["data"]["type"], "txt");
}

#[test]
fn interpolation_uses_var_codes_and_styled_text() {
    let out = text(&ok("fn h(e: df.events.RightClick) {
        let r = df.random(1, 6);
        e.player().send(\"<gold>You rolled {r}\");
    }"));
    assert!(out.contains("styled\"<gold>You rolled %var(~"), "{out}");
}

#[test]
fn functions_return_through_variable_parameters() {
    let lines = ok("
        comp Pair = struct { a: DfNum, b: DfNum }
        fn pair(x: DfNum) -> Pair { Pair { a = x, b = x * 2 } }
        fn h(e: df.events.RightClick) { let p = pair(df.random(1, 3)); e.player().send(\"{p.a} {p.b}\"); }");
    let out = text(&lines);
    assert!(out.contains("func \"pair\" (param ~r0: var, param ~r1: var, param x: num)"), "{out}");
    assert!(out.contains("call_func \"pair\" ($~"), "{out}");
}

#[test]
fn handlers_for_one_event_share_a_line() {
    let lines = compile_src(
        "comp df = @import(\"df\");
        fn a(e: df.events.Join) { df.broadcast(\"a\"); }
        fn b(e: df.events.Join) { df.broadcast(\"b\"); }
        comp build = comp fn(ctx: BuildContext) {
            match ctx { .DiamondFire(plot) => { plot.handle(a); plot.handle(b); } _ => {} }
        }",
    )
    .unwrap();
    assert_eq!(lines.len(), 1);
    let out = pretty(&lines[0]);
    assert!(out.find("styled\"a\"").unwrap() < out.find("styled\"b\"").unwrap(), "{out}");
}

#[test]
fn storage_handles_lower_to_single_actions() {
    let out = text(&ok("
        comp score = df.Game(DfNum) { name = \"score\" };
        comp coins = df.PerPlayer(DfNum) { name = \"coins\", saved = true };
        fn h(e: df.events.RightClick) { score.add(1); coins.add(e.player(), 5); }"));
    assert!(out.contains("set_var \"+=\" (unsaved:score, 1)"), "{out}");
    assert!(out.contains("set_var \"+=\" (saved:%var(~1)/coins, 5)"), "{out}");
}

#[test]
fn comp_functions_run_during_compilation() {
    let out = text(&ok("
        comp total = comp fn(n: i32) -> i32 { comp mut t = 0; for i in 0..n { t = t + i; } t }
        fn h(e: df.events.Join) { e.player().send(\"{total(5)}\"); }"));
    assert!(out.contains("styled\"10\""), "{out}");
}

#[test]
fn comp_if_skips_the_unselected_branch() {
    ok("comp FLAG = false;
        fn h(e: df.events.Join) { @if FLAG { this_name_does_not_exist(); } else { df.broadcast(\"ok\"); } }");
}

#[test]
fn runtime_loops_and_conditions() {
    let out = text(&ok("fn h(e: df.events.Sneak) {
        let mut n: DfNum = 0;
        while n < 3 && e.player().is_grounded() { n += 1; }
        for i in 0..n { df.broadcast(\"{i}\"); }
    }"));
    assert!(out.contains("repeat \"Forever\""), "{out}");
    assert!(out.contains("control \"StopRepeat\""), "{out}");
    assert!(out.contains("repeat \" Range \""), "{out}");
}

#[test]
fn cancel_checks_the_event_at_compile_time() {
    ok("fn h(e: df.events.RightClick) { e.cancel(); }");
    fails("fn h(e: df.events.Join) { e.cancel(); }", "the Join event cannot be cancelled");
}

#[test]
fn diagnostics() {
    fails("fn h(e: df.events.Jion) {}", "did you mean `Join`");
    // Events live in `df.events` (Question 106); the old spelling says where.
    fails("fn h(e: df.Join) {}", "it is in `df.events`");
    fails("fn h(e: df.events.Join) { df.random(1, 2); }", "unused value of type `DfNum`");
    fails("fn h(e: df.events.Join) { let x: DfNum = 1; let y = 2; let z = x + y; }", "mismatched operand types");
    fails("fn h(e: df.events.Join) { let n: DfNum = 1; n = 2; }", "cannot assign to immutable binding");
    fails("fn h(e: df.events.Join) { @dfir player_action \"SendMesage\"; }", "did you mean `SendMessage`");
    fails("fn h(e: df.events.Join) { @dfir player_action \"Teleport\" args(1) tags(..default); }", "arguments");
    fails("fn h(e: df.events.Join) { @dfir player_action \"Teleport\" args(df.loc(1, 2, 3)); }", "add `tags(..default)`");
    fails("fn f(x: DfNum) -> DfNum { if x > 1 { return x; } x } fn h(e: df.events.Join) { _ = f(1); }", "every path");
    fails("fn h(x: DfNum) {}", "not a DiamondFire event type");
    fails("fn h(e: df.events.Join) { let s: str = \"x\"; let mut t = s; }", "no DiamondFire runtime representation");
}

#[test]
fn missing_build_entry_is_reported() {
    let e = compile_src("fn main() {}").unwrap_err();
    assert!(e.contains("no `comp build"), "{e}");
}

fn analyze_src(src: &str) -> (flang::Analysis, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.fl").canonicalize().unwrap_or(dir.path().join("main.fl"));
    std::fs::write(&path, "").unwrap();
    let path = path.canonicalize().unwrap();
    let overlays = std::collections::HashMap::from([(path.clone(), src.to_owned())]);
    (flang::analyze(&path, overlays, None), src.to_owned())
}

#[test]
fn analysis_reports_unreached_functions_and_resolves_names() {
    let src = format!(
        "comp df = @import(\"df\");
        fn h(e: df.events.Join) {{ let p = e.player(); p.send(\"hi\"); }}
        fn unused(e: df.events.Leave) {{ e.cancel(); }}
        {BUILD}"
    );
    let (a, src) = analyze_src(&src);
    assert!(a.diags.iter().any(|d| d.message.contains("cannot be cancelled")), "{:?}", a.diags.iter().map(|d| &d.message).collect::<Vec<_>>());
    let use_p = src.find("p.send").unwrap() as u32;
    let def = a.compiler.refs.iter().find(|(u, _)| u.lo == use_p).expect("`p` resolves").1;
    assert_eq!(&src[def.lo as usize..def.hi as usize], "p");
    assert!(a.compiler.hovers.iter().any(|(s, t)| s.lo == use_p && t.contains("Player")));
}

#[test]
fn analysis_completes_members() {
    let src = format!(
        "comp df = @import(\"df\");
        fn h(e: df.events.Join) {{ e.player().{} }}
        {BUILD}",
        flang::sema::COMPLETION_SENTINEL
    );
    let (a, _) = analyze_src(&src);
    let labels: Vec<_> = a.compiler.completion.expect("completion reached").into_iter().map(|c| c.label).collect();
    assert!(labels.contains(&"send".to_owned()) && labels.contains(&"uuid".to_owned()), "{labels:?}");
}

#[test]
fn analysis_completes_item_methods() {
    let src = format!(
        "comp df = @import(\"df\");
        fn h(e: df.events.Join) {{ let mut item = df.item(\"stone\"); item.{} }}
        {BUILD}",
        flang::sema::COMPLETION_SENTINEL
    );
    let (a, _) = analyze_src(&src);
    let labels: Vec<_> = a.compiler.completion.expect("completion reached").into_iter().map(|c| c.label).collect();
    assert!(labels.contains(&"set_name".to_owned()) && labels.contains(&"add_lore".to_owned()), "{labels:?}");
}

#[test]
fn analysis_checks_functions_build_does_not_reach() {
    let (a, _) = analyze_src("fn lonely(x: DfNum) -> DfNum { x + 1; }");
    assert!(a.diags.iter().any(|d| !d.warning), "expected an error in `lonely`");
}

#[test]
fn analysis_checks_uncalled_inline_fns_and_struct_methods() {
    let (a, _) = analyze_src(&format!(
        "comp df = @import(\"df\");
        comp Team = struct {{
            leader: df.Player,
            inline fn cheer(self: Self) {{ self.leader.heal(1, 2); }}
        }}
        inline fn shout(p: df.Player) {{ p.nonexistent(); }}
        inline fn label(comp s: str) {{ this_is_not_checked(); }}
        fn h(e: df.events.Join) {{}}
        {BUILD}"
    ));
    let messages: Vec<_> = a.diags.iter().map(|d| d.message.as_str()).collect();
    assert!(messages.iter().any(|m| m.contains("`heal` takes 1 argument")), "{messages:?}");
    assert!(messages.iter().any(|m| m.contains("no member `nonexistent`")), "{messages:?}");
    assert!(!messages.iter().any(|m| m.contains("this_is_not_checked")), "{messages:?}");
}

#[test]
fn examples_analyze_without_diagnostics() {
    for name in ["hello.fl", "coin_rush.fl"] {
        let path = example(name).canonicalize().unwrap();
        let a = flang::analyze(&path, Default::default(), None);
        let errors: Vec<_> = a.diags.iter().filter(|d| !d.warning).map(|d| d.render(&a.compiler.sources)).collect();
        assert!(errors.is_empty(), "{name}:\n{}", errors.join("\n"));
    }
}

#[test]
fn selftest_plot_compiles() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plot-tests/selftest.fl");
    let c = match flang::compile_df(&path) {
        Ok(c) => c,
        Err((c, d)) => panic!("{}", d.render(&c.sources)),
    };
    for event in ["Join", "Chat", "Sneak"] {
        assert!(c.lines.iter().any(|l| l.kind == LineKind::Event && l.name == event), "missing {event} line");
    }
    for line in &c.lines {
        assert!(flang::df::ir::block_count(&line.ops) <= 150, "{} is too long for one code line", line.name);
    }
}

#[test]
fn analysis_recovers_after_errors_and_offers_fixes() {
    let (a, src) = analyze_src(&format!(
        "comp df = @import(\"df\");
        fn h(e: df.events.Join) {{
            let p = e.player();
            let broken = p.nonexistent();
            broken.send(\"no cascade\");
            p.sned(\"typo\");
            let n = df.random(1, 6);
            let total = n + 1;
            p.health();
            totl.send(\"x\");
        }}
        {BUILD}"
    ));
    let messages: Vec<_> = a.diags.iter().filter(|d| !d.warning).map(|d| d.message.as_str()).collect();
    assert!(messages.iter().any(|m| m.contains("no member `nonexistent`")), "{messages:?}");
    assert!(messages.iter().any(|m| m.contains("did you mean `send`")), "{messages:?}");
    assert!(messages.iter().any(|m| m.contains("unused value")), "{messages:?}");
    assert!(messages.iter().any(|m| m.contains("unknown name `totl`") && m.contains("`total`")), "{messages:?}");
    // The poisoned `broken` does not produce a second error.
    assert_eq!(messages.len(), 4, "{messages:?}");

    let fix = |needle: &str| {
        a.diags.iter().find(|d| d.message.contains(needle)).and_then(|d| d.fixes.first()).cloned().expect(needle)
    };
    let send = fix("did you mean `send`");
    assert_eq!(&src[send.span.lo as usize..send.span.hi as usize], "sned");
    assert_eq!(send.replacement, "send");
    let discard = fix("unused value");
    assert_eq!(discard.span.lo, discard.span.hi);
    assert_eq!(discard.replacement, "_ = ");

    let ty = |name: &str| {
        let at = src.find(&format!("let {name} ")).unwrap() as u32 + 4;
        a.compiler.let_types.iter().find(|(s, _)| s.lo == at).map(|(_, t)| t.clone())
    };
    assert_eq!(ty("p").as_deref(), Some("Player"));
    assert_eq!(ty("n").as_deref(), Some("DfNum"));

    let join = a.compiler.lines.iter().find(|l| l.name == "Join").expect("Join line still built");
    assert_eq!(join.sources.len(), 1);
    // Lines lowered only to check unreached code are not part of the build.
    assert!(!a.compiler.lines.iter().any(|l| l.name == "h"), "{:?}", a.compiler.lines.iter().map(|l| &l.name).collect::<Vec<_>>());
    assert!(src[join.sources[0].lo as usize..].starts_with("fn h"));
}

#[test]
fn unused_value_at_the_end_of_a_unit_function() {
    let (a, src) = analyze_src(&format!(
        "comp df = @import(\"df\");
        fn h(e: df.events.Join) {{ e.player().health() }}
        {BUILD}"
    ));
    let d = a.diags.iter().find(|d| d.message.contains("unused value of type `DfNum`")).expect("unused value reported");
    let fix = &d.fixes[0];
    assert_eq!(&src[fix.span.lo as usize..fix.span.hi as usize], "e.player().health()");
    assert_eq!(fix.replacement, "_ = e.player().health();");
}

#[test]
fn spawn_starts_a_process_with_copied_arguments() {
    let src = format!(
        "comp df = @import(\"df\");
        fn tick(p: df.Player, n: DfNum) {{ while p.is_on_plot() {{ p.send(\"{{n}}\"); df.wait(20); }} }}
        fn h(e: df.events.Join) {{ df.spawn(tick, e.player(), 3); }}
        {BUILD}"
    );
    let c = compile_src(&src).unwrap();
    let join = c.iter().find(|l| l.name == "Join").unwrap();
    let text = flang::df::ir::pretty(join);
    assert!(text.contains("start_process \"tick\" ($~1, 3)") || text.contains("start_process \"tick\" ("), "{text}");
    let process = c.iter().find(|l| l.kind == flang::df::ir::LineKind::Process).expect("process line");
    let body = flang::df::ir::pretty(process);
    // Parameters arrive as references to the caller's variables, so the
    // process copies them first.
    assert!(body.contains("$~in.p.uuid") && body.contains("set_var \"=\" ($p.uuid, $~in.p.uuid)"), "{body}");
    assert!(body.contains("set_var \"=\" ($n, $~in.n)") && body.contains("control \"Wait\""), "{body}");

    let e = compile_src(&format!(
        "comp df = @import(\"df\");
        inline fn tick() {{}}
        fn h(e: df.events.Join) {{ df.spawn(tick); }}
        {BUILD}"
    ))
    .unwrap_err();
    assert!(e.contains("`inline fn`"), "{e}");
    let e = compile_src(&format!(
        "comp df = @import(\"df\");
        fn value() -> DfNum {{ df.random(1, 2) }}
        fn h(e: df.events.Join) {{ df.spawn(value); }}
        {BUILD}"
    ))
    .unwrap_err();
    assert!(e.contains("cannot hand back"), "{e}");
}

#[test]
fn big_numbers_compile_to_struct_method_functions() {
    let lines = compile_src(&format!(
        "comp df = @import(\"df\");
        fn h(e: df.events.Join) {{
            let price = df.big_sci(1.5, 30) * df.big(1.15).pow(df.random(1, 100));
            if price > 1000 {{ e.player().send(\"{{price.display()}}\"); }}
        }}
        {BUILD}"
    ))
    .unwrap();
    let names: Vec<_> = lines.iter().map(|l| l.name.as_str()).collect();
    for want in ["df.Big.mul", "df.big_cmp", "df.Big.display", "df.big_pow", "df.big_normalize", "df.log10_floor"] {
        assert!(names.contains(&want), "missing `{want}` in {names:?}");
    }
    // Methods and standard-library functions are qualified, so they cannot
    // take a user function's name.
    assert!(!names.contains(&"mul") && !names.contains(&"big_pow"), "{names:?}");
}

#[test]
fn raw_numbers_and_software_floats() {
    let lines = compile_src(&format!(
        "comp df = @import(\"df\");
        fn h(e: df.events.Join) {{
            let x = df.random(1, 2);
            let y = x + @df_raw(-1) + @df_raw(52);
            let z = df.f64_from(y) * df.f64_from(x) + df.f64_bits(@df_raw(4607182418800017408));
            if z < df.f64_from(x) {{ e.player().send(\"{{z.display()}} {{(df.f32(x) / df.f32(y)).to_num()}}\"); }}
        }}
        {BUILD}"
    ))
    .unwrap();
    let text: String = lines.iter().map(pretty).collect();
    // Raw values are written as thousandths, exactly.
    assert!(text.contains("-0.001") && text.contains("0.052") && text.contains("4607182418800017.408"), "{text}");
    let names: Vec<_> = lines.iter().map(|l| l.name.as_str()).collect();
    for want in ["df.f64_mul", "df.f64_add", "df.f64_cmp", "df.f64_display", "df.f32_div", "df.raw_clz"] {
        assert!(names.contains(&want), "missing `{want}` in {names:?}");
    }
    // 64-bit Bitwise on raw values.
    assert!(text.contains("Bit Precision") || text.contains("64-bit"), "{text}");
    fails("fn h(e: df.events.Join) { e.player().send(\"{@df_raw(9223372036854775808)}\"); }", "fits in 64 signed bits");
}

const V2: &str = "comp V2 = struct {
    x: DfNum,
    y: DfNum,
    impl df.Add { fn add(self: Self, o: Self) -> Self { V2 { x = self.x + o.x, y = self.y + o.y } } }
    impl df.Mul(DfNum) { inline fn mul(self: Self, k: DfNum) -> Self { V2 { x = self.x * k, y = self.y * k } } }
    impl df.Equality { inline fn eq(self: Self, o: Self) -> bool { self.x == o.x && self.y == o.y } }
};";

#[test]
fn user_types_get_operators_from_std_traits() {
    let lines = handler(&format!(
        "{V2}
        comp Scale = trait {{ fn scale(self: Self) -> DfNum; inline fn twice(self: Self) -> DfNum {{ scale(self) * 2 }} }};
        impl Scale for V2 {{ fn scale(self: Self) -> DfNum {{ self.x + self.y }} }}
        fn h(e: df.events.Join) {{
            let a = V2 {{ x = df.random(1, 2), y = 1 }};
            let mut b = a + a * 3;
            b += a;
            if b != a {{ e.player().send(\"{{b.x}} {{a.twice()}} {{a.(Scale).scale()}}\"); }}
        }}"
    ))
    .unwrap();
    let names: Vec<_> = lines.iter().map(|l| l.name.as_str()).collect();
    for want in ["V2.add", "V2.scale"] {
        assert!(names.contains(&want), "missing `{want}` in {names:?}");
    }
}

#[test]
fn trait_implementation_errors() {
    let case = |body: &str| handler(&format!("{body}\nfn h(e: df.events.Join) {{}}")).unwrap_err();
    let use_op = |decls: &str, expr: &str| {
        handler(&format!("{decls}\nfn h(e: df.events.Join) {{ let a = V2 {{ x = df.random(1, 2), y = 1 }}; let r = {expr}; }}")).unwrap_err()
    };
    // Question 030: every required member needs a witness.
    let e = case("comp T = trait { fn f(self: Self) -> DfNum; fn g(self: Self); };\ncomp S = struct { x: DfNum };\nimpl T for S { fn f(self: Self) -> DfNum { 1 } }");
    assert!(e.contains("is missing `g`"), "{e}");
    // The witness's signature must match the trait's.
    let e = use_op("comp V2 = struct { x: DfNum, y: DfNum, impl df.Add { fn add(self: Self, o: DfNum) -> Self { self } } };", "a + a");
    assert!(e.contains("must be `V2` to match the trait"), "{e}");
    // No implementation for these operand types.
    let e = use_op(V2, "a * a");
    assert!(e.contains("does not implement `df.Mul`"), "{e}");
    let e = use_op(V2, "a < a");
    assert!(e.contains("does not implement `df.Order`"), "{e}");
    let e = use_op(V2, "2 * a");
    assert!(e.contains("impl df.Mul(V2) for DfNum"), "{e}");
    // Question 032: an inherent member and a witness with the same name.
    let e = use_op(
        "comp V2 = struct { x: DfNum, y: DfNum, fn add(self: Self, o: Self) -> Self { self } impl df.Add { fn add(self: Self, o: Self) -> Self { self } } };",
        "a.add(a)",
    );
    assert!(e.contains("is ambiguous") && e.contains("`V2` itself"), "{e}");
    // A member the trait does not declare.
    let e = use_op("comp V2 = struct { x: DfNum, y: DfNum, impl df.Neg { fn neg(self: Self) -> Self { self } fn pos(self: Self) -> Self { self } } };", "-a");
    assert!(e.contains("has no member `pos`"), "{e}");
}

#[test]
fn std_library_analyzes_cleanly_as_an_open_file() {
    // The editor analyzes `df.fl` as an ordinary root file, not as `@import("df")`.
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("std/df.fl");
    let a = flang::analyze(&path, Default::default(), None);
    let errors: Vec<_> = a.diags.iter().map(|d| d.render(&a.compiler.sources)).collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn runtime_unions_lower_to_numbers() {
    let src = "comp Ord3 = union { Less, Equal, Greater };
        comp Opt = comp fn(T: type) -> type { union { None, Some: T } };
        comp HitInfo = struct { dmg: DfNum, crit: bool };
        comp Shot = union { Miss, Hit: HitInfo };
        comp Fighter = struct { hp: DfNum, last: Opt(Ord3) };
        comp best = df.PerPlayer(Opt(Ord3)) { name = \"best\", saved = false };
        fn cmp3(a: DfNum, b: DfNum) -> Ord3 { if a < b { .Less } else if a == b { .Equal } else { .Greater } }
        inline fn worse(o: Ord3) -> bool { match o { .Less => true, _ => false } }
        fn shoot(x: DfNum) -> Shot { if x > 1 { Shot.Hit(HitInfo { dmg = x, crit = x > 5 }) } else { .Miss } }
        fn h(e: df.events.Join) {
            let x = df.random(1, 10);
            let mut f = Fighter { hp = 20, last = .None };
            f.last = .Some(cmp3(x, 5));
            best.set(e.player(), f.last);
            if worse(cmp3(x, 3)) { e.player().send(\"worse\"); }
            let text: DfString = match best.get(e.player()) { .Some(o) => match o { .Less => \"<\", .Equal => \"=\", .Greater => \">\" }, .None => \"?\" };
            match shoot(x) { .Hit(s) => { f.hp -= s.dmg; }, .Miss => {} }
            e.player().send(\"{text} {f.hp}\");
        }";
    let lines = handler(src).unwrap();
    let text: String = lines.iter().map(pretty).collect();
    // `Opt(Ord3)` is one number: `Some(o)` is `o + 1`, and storage is one variable.
    assert!(text.contains("InRange") || text.contains("\"-\""), "{text}");
    assert!(text.contains("best"), "{text}");
    // An unsupported payload is reported at the type.
    let e = handler("comp U = union { No, At: DfLocation };
        fn f(x: DfNum) -> U { if x > 1 { .No } else { U.At(df.loc(x, 1, 1)) } }
        fn h(e: df.events.Join) { _ = f(df.random(1, 2)); }").unwrap_err();
    assert!(e.contains("not supported yet"), "{e}");
}

#[test]
fn associated_types_required_traits_and_the_orphan_rule() {
    // Question 093: `Out` is fixed by each implementation; `2 * v` returns a V2.
    let lines = handler(&format!(
        "{V2}
        impl df.Mul(V2) for DfNum {{ comp Out = V2; inline fn mul(self: DfNum, v: V2) -> V2 {{ v * self }} }}
        comp Rank = struct {{
            n: DfNum,
            impl df.Equality {{ inline fn eq(self: Self, o: Self) -> bool {{ self.n == o.n }} }}
            impl df.TotalEquality {{}}
            impl df.Order {{ inline fn compare(self: Self, o: Self) -> df.Option(df.Ordering) {{ .Some(df.ordering(self.n - o.n)) }} }}
            impl df.TotalOrder {{ inline fn total_compare(self: Self, o: Self) -> df.Ordering {{ df.ordering(self.n - o.n) }} }}
        }};
        fn h(e: df.events.Join) {{
            let a = V2 {{ x = df.random(1, 2), y = 1 }};
            let b = 2 * a;
            let r = Rank {{ n = b.x }};
            let three = Rank {{ n = 3 }};
            let four = Rank {{ n = 4 }};
            if r < three && r != four {{ e.player().send(\"{{b.y}}\"); }}
        }}"
    ))
    .unwrap();
    assert!(!lines.is_empty());
    // The witness's result must be the associated type.
    let e = handler(&format!("{V2}
        impl df.Mul(V2) for DfNum {{ comp Out = DfNum; inline fn mul(self: DfNum, v: V2) -> V2 {{ v }} }}
        fn h(e: df.events.Join) {{ let v = V2 {{ x = 1, y = 2 }}; let t = 2 * v; }}")).unwrap_err();
    assert!(e.contains("must return `DfNum` to match the trait"), "{e}");
    // Question 094: a total order requires total equality and the partial order.
    let e = handler("comp R = struct { n: DfNum, impl df.TotalOrder { inline fn total_compare(self: Self, o: Self) -> df.Ordering { df.ordering(self.n - o.n) } } };
        fn h(e: df.events.Join) { let r = R { n = 1 }; _ = r.total_compare(r); }").unwrap_err();
    assert!(e.contains("which requires `TotalEquality`"), "{e}");
    // Question 095: neither `df.Mul` nor `DfNum` is declared in this file.
    let e = handler("impl df.Mul(DfString) for DfNum { comp Out = DfString; inline fn mul(self: DfNum, s: DfString) -> DfString { s } }
        fn h(e: df.events.Join) {}").unwrap_err();
    assert!(e.contains("must be implemented in the file that declares `Mul`, `DfNum` or one of the trait's argument types"), "{e}");
}

#[test]
fn question_mark_returns_none_early() {
    let lines = handler(
        "fn half(x: DfNum) -> df.Option(DfNum) { if x % 2 == 0 { .Some(x / 2) } else { .None } }
        fn quarter(x: DfNum) -> df.Option(DfNum) { .Some(half(half(x)?)?) }
        fn h(e: df.events.Join) { match quarter(df.random(1, 8)) { .Some(v) => e.player().send(\"{v}\"), .None => {} } }",
    )
    .unwrap();
    let text: String = lines.iter().map(pretty).collect();
    assert_eq!(text.matches("control \"Return\"").count(), 2, "{text}");
    // Only on an `Option`.
    let e = handler("fn f(x: DfNum) -> df.Option(DfNum) { .Some(x?) }\nfn h(e: df.events.Join) { _ = f(1); }").unwrap_err();
    assert!(e.contains("`?` needs an `Option(...)` value, found `DfNum`"), "{e}");
    // A user union that looks like `Option` is not one (Question 097: the std's union).
    let e = handler("comp Maybe = union { None, Some: DfNum };
        fn f(x: Maybe) -> df.Option(DfNum) { .Some(x?) }\nfn h(e: df.events.Join) { _ = f(.None); }").unwrap_err();
    assert!(e.contains("`?` needs an `Option(...)` value, found `Maybe`"), "{e}");
    // Only where the function returns an `Option`.
    let e = handler("fn half(x: DfNum) -> df.Option(DfNum) { .Some(x) }
        fn f(x: DfNum) -> DfNum { half(x)? }\nfn h(e: df.events.Join) { _ = f(1); }").unwrap_err();
    assert!(e.contains("must return an `Option(...)`; it returns `DfNum`"), "{e}");
    let e = handler("fn half(x: DfNum) -> df.Option(DfNum) { .Some(x) }
        fn h(e: df.events.Join) { let v = half(df.random(1, 2))?; }").unwrap_err();
    assert!(e.contains("must return an `Option(...)`"), "{e}");
}

#[test]
fn lists_and_dictionaries() {
    let lines = handler(
        "comp Upgrade = struct { name: DfString, cost: DfNum };
        fn add_gear(mut gear: DfList(DfString), item: DfString) { gear.push(item); }
        fn h(e: df.events.Join) {
            let mut gear = df.list(DfString);
            add_gear(mut gear, \"sword\");
            gear[0] = \"axe\";
            let mut ups = df.list(Upgrade);
            ups.push(Upgrade { name = \"speed\", cost = 10 });
            let mut levels = df.dict(DfString, DfNum);
            levels[\"speed\"] += 1;
            for u in ups { e.player().send(\"{u.name} {gear[0]} {levels[u.name]}\"); }
        }",
    )
    .unwrap();
    let text: String = lines.iter().map(pretty).collect();
    // A `mut` parameter is a variable parameter; the call passes the variable.
    assert!(text.contains("param gear: var"), "{text}");
    assert!(text.contains("call_func \"add_gear\" ($gear, \"sword\")"), "{text}");
    // 0-based in flang, 1-based on DiamondFire; constant indices fold.
    assert!(text.contains("SetListValue\" ($gear, 1, \"axe\")"), "{text}");
    // A struct element is a dictionary of its fields (Question 085).
    assert!(text.contains("SetDictValue\" ($~") && text.contains("\"name\", \"speed\")"), "{text}");
    assert!(text.contains("GetDictValue"), "{text}");
    // Reading through a method does not copy the list.
    assert!(!text.contains("= ($~1, $gear)") && !text.contains("\"=\" ($~2, $gear)"), "{text}");

    let e = handler("fn h(e: df.events.Join) { let xs = df.list(DfNum); xs.push(1); }").unwrap_err();
    assert!(e.contains("takes `mut self`, so it needs a variable declared with `let mut`"), "{e}");
    let e = handler("fn f(mut xs: DfList(DfNum)) { xs.push(1); }\nfn h(e: df.events.Join) { let mut xs = df.list(DfNum); f(xs); }").unwrap_err();
    assert!(e.contains("mark the argument `mut`"), "{e}");
    let e = handler("fn f(xs: DfList(DfNum)) {}\nfn h(e: df.events.Join) { let mut xs = df.list(DfNum); f(mut xs); }").unwrap_err();
    assert!(e.contains("is not `mut`; remove `mut` here"), "{e}");
    // Question 098: exclusive access during the call.
    let e = handler(
        "fn f(mut a: DfList(DfNum), b: DfList(DfNum)) { a.push(b[0]); }\nfn h(e: df.events.Join) { let mut xs = df.list(DfNum); f(mut xs, xs); }",
    )
    .unwrap_err();
    assert!(e.contains("passed to `f` as `mut` and also used in another argument"), "{e}");
    let e = handler("fn h(e: df.events.Join) { let d = df.dict(DfNum, DfNum); }").unwrap_err();
    assert!(e.contains("dictionary keys must be `DfString`"), "{e}");
    let e = handler("fn h(e: df.events.Join) { let x: DfNum = 3; _ = x[0]; }").unwrap_err();
    assert!(e.contains("cannot be indexed"), "{e}");
}

#[test]
fn stored_values_are_places() {
    let lines = handler(
        "comp Profile = struct { gear: DfList(DfString), levels: DfDict(DfString, DfNum) };
        comp profiles = df.PerPlayer(Profile) { name = \"profile\", saved = true };
        comp coins = df.PerPlayer(DfNum) { name = \"coins\", saved = true };
        fn add_gear(mut gear: DfList(DfString), item: DfString) { gear.push(item); }
        fn h(e: df.events.Join) {
            let p = e.player();
            profiles[p].gear.push(\"sword\");
            add_gear(mut profiles[p].gear, \"shield\");
            profiles[p].levels[\"speed\"] += 1;
            coins[p] += 5;
        }",
    )
    .unwrap();
    let text: String = lines.iter().map(pretty).collect();
    // Each change is one action on the saved variable itself (Question 100).
    assert!(text.contains("AppendValue\" (saved:%var(~1)/profile.gear, \"sword\")"), "{text}");
    assert!(text.contains("call_func \"add_gear\" (saved:%var(~1)/profile.gear, \"shield\")"), "{text}");
    assert!(text.contains("SetDictValue\" (saved:%var(~1)/profile.levels, \"speed\""), "{text}");
    assert!(text.contains("\"+=\" (saved:%var(~1)/coins, 5)"), "{text}");

    let e = handler(
        "comp coins = df.PerPlayer(DfList(DfNum)) { name = \"c\", saved = true };\nfn h(e: df.events.Join) { coins.get(e.player()).push(1); }",
    )
    .unwrap_err();
    assert!(e.contains("`handle[key].method(...)`, not `handle.get(key)`"), "{e}");
    let e = handler("fn f(x: DfNum) -> mut DfNum { x }\nfn h(e: df.events.Join) { _ = f(1); }").unwrap_err();
    assert!(e.contains("only an `inline fn` called at runtime can"), "{e}");
    let e = handler("inline fn f(x: DfNum) -> mut DfNum { x + 1 }\nfn h(e: df.events.Join) { _ = f(1); }").unwrap_err();
    assert!(e.contains("must end with a place"), "{e}");
}

#[test]
fn compile_time_tables() {
    let lines = handler(
        "comp Upgrade = struct { name: DfString, price: DfNum, growth: DfNum };
        comp UPGRADES: List(Upgrade) = [
            Upgrade { name = \"Tank\", price = 50, growth = 1.15 },
            Upgrade { name = \"Fins\", price = 120, growth = 1.25 },
        ];
        fn h(e: df.events.Join) {
            let p = e.player();
            @for u in UPGRADES { p.send(\"{u.name}: {u.price}\"); }
            let slot = df.random(0, 1);
            p.send(\"{UPGRADES[slot].price}\");
        }",
    )
    .unwrap();
    let text: String = lines.iter().map(pretty).collect();
    // Question 102: one copy of the body per element, with constants.
    assert!(text.contains("\"Tank: 50\"") && text.contains("\"Fins: 120\""), "{text}");
    // Question 103: a runtime index reads a list of the field it uses, and
    // only that field.
    assert!(text.contains("CreateList\" ($~") && text.contains(", 50, 120)"), "{text}");
    assert!(!text.contains("1.15"), "{text}");

    let e = handler("comp XS = [1, 2];\nfn h(e: df.events.Join) { for x in XS {} }").unwrap_err();
    assert!(e.contains("write `@for`"), "{e}");
    let e = handler("comp XS = [1, 2];\nfn h(e: df.events.Join) { comp Y = XS[2]; }").unwrap_err();
    assert!(e.contains("outside this list of 2"), "{e}");
    let e = handler("comp XS = [1, 2];\nfn h(e: df.events.Join) { let i = df.random(0, 1); _ = XS[i]; }").unwrap_err();
    assert!(e.contains("needs DiamondFire types in its elements"), "{e}");
    let e = handler("fn h(e: df.events.Join) { let x = df.random(0, 1); comp XS = [x]; }").unwrap_err();
    assert!(e.contains("known during compilation"), "{e}");
}

#[test]
fn menus_and_items() {
    let lines = handler(
        "fn h(e: df.events.Join) {
            let p = e.player();
            p.open_menu(\"<gold>Shop\", 6);
            let n = df.random(1, 5);
            let mut forge = df.item(\"anvil\");
            forge.set_name(\"<gold>Forge\");
            forge.add_lore_line(\"<gray>level {n}\");
            forge.set_count(n);
            forge.set_glowing();
            forge.hide_details();
            p.set_menu_item(4, forge);
            p.close_menu();
        }",
    )
    .unwrap();
    let text: String = lines.iter().map(pretty).collect();
    for want in ["ShowInv", "ExpandInv", "SetInvName", "SetItemName", "AddItemLore", "SetItemAmount", "SetItemGlowing", "HiddenComponents", "\"minecraft:lore\")", "Hide all except", "\"SetMenuItem\" (5, ", "CloseInv"] {
        assert!(text.contains(want), "{want}\n{text}");
    }
    // Item tags: the dump's argument groups allow (VARIABLE, ITEM?, TEXT)
    // followed by a NUMBER or TEXT value.
    let lines = handler(
        "fn h(e: df.events.ClickMenuSlot) {
            let mut tagged = df.item(\"stone\");
            tagged.set_tag(\"do\", \"buy\");
            match e.clicked_tag(\"do\") {
                .Some(a) => { e.player().send(\"{a}\"); }
                .None => {}
            }
            match tagged.tag(\"do\") {
                .Some(a) => { e.player().send(\"{a}\"); }
                .None => {}
            }
        }",
    )
    .unwrap();
    let text: String = lines.iter().map(pretty).collect();
    for want in ["\"SetItemTag\" ($tagged, $tagged, ", "\"do\", \"buy\")", "Event Clicked Slot Item", "GetItemTag", "VarIsType"] {
        assert!(text.contains(want), "{want}\n{text}");
    }
    // Changing an item needs a `let mut` variable.
    let e = handler("fn h(e: df.events.Join) { let item = df.item(\"stone\"); item.set_name(\"x\"); }").unwrap_err();
    assert!(e.contains("takes `mut self`"), "{e}");
    let e = handler("fn h(e: df.events.Join) { e.player().open_menu(\"x\", 4); }").unwrap_err();
    assert!(e.contains("3 or 6 rows"), "{e}");
    let e = handler("fn h(e: df.events.Join) { _ = e.slot(); }").unwrap_err();
    assert!(e.contains("only the ClickMenuSlot event has a clicked slot"), "{e}");
}

#[test]
fn list_literals_build_runtime_lists_where_one_is_expected() {
    // Question 112: `[...]` where a `DfList(T)` is expected is built at
    // runtime, runtime elements included, and a plural slot takes the list.
    let lines = handler(
        "fn h(e: df.events.Join) {
            let n = df.random(1, 5);
            let mut item = df.item(\"stone\");
            item.add_lore([\"<gray>one\", \"<gray>level {n}\"]);
            item.add_lore_line(\"<gray>last\");
            let mut xs: DfList(DfNum) = [];
            xs.push(n);
            e.player().give(item);
        }",
    )
    .unwrap();
    let text: String = lines.iter().map(pretty).collect();
    for want in ["\"CreateList\" ($~", "styled\"<gray>level %var(", "\"AddItemLore\" ($item, $item, $~", "\"CreateList\" ($xs)", "\"AppendValue\" ($xs, "] {
        assert!(text.contains(want), "{want}\n{text}");
    }
}

#[test]
fn long_lines_are_split_below_300_blocks() {
    use flang::df::split::{MAX_LEN, line_len};
    let many = (0..160).map(|i| i.to_string()).collect::<Vec<_>>().join(", ");
    let lines = ok(&format!(
        "fn total(n: DfNum) -> DfNum {{
            let mut acc: DfNum = 0;
            for k in 0..n {{
                @for i in [{many}] {{ acc = (acc * 7 + k + @num(i)) % 1013; }}
                if k >= 4 {{ break; }}
            }}
            if acc > 500 {{
                return acc;
            }}
            @for i in [{many}] {{ acc = (acc * 3 + @num(i)) % 1009; }}
            return acc;
        }}
        fn h(e: df.events.Join) {{
            let p = e.player();
            @for i in [{many}] {{ p.send(\"{{i}}: {{total(@num(i))}}\"); }}
        }}"
    ));
    for line in &lines {
        assert!(line_len(line) <= MAX_LEN, "`{}` is {} long", line.name, line_len(line));
    }
    let names: Vec<&str> = lines.iter().map(|l| l.name.as_str()).collect();
    assert!(names.contains(&"total~1") && names.contains(&"Join~1"), "{names:?}");
    let t = text(&lines);
    // The moved runs share `acc` and `k` with their line by reference.
    assert!(t.contains("param acc: var") && t.contains("param k: var"), "{t}");
    // `return` and `break` stay in the line they leave.
    let total = lines.iter().find(|l| l.name == "total").unwrap();
    let own = pretty(total);
    assert!(own.contains("\"Return\"") && own.contains("\"StopRepeat\""), "{own}");
}

#[test]
fn entities_have_a_type_per_kind() {
    let t = text(&ok("comp ent = df.entities;
        fn h(e: df.events.ClickEntity) {
            let spot = e.player().location();
            let shown = ent.spawn_item_display(spot, df.item(\"player_head\"));
            shown.set_scale(0.6, 0.6, 0.6);
            shown.set_billboard(\"Center\");
            let hitbox = ent.spawn_interaction(spot, 1, 1);
            hitbox.set_tag(\"dive.item\", \"pearl\");
            let target = e.entity();
            match target.tag(\"dive.item\") {
                .Some(id) => { e.player().send(\"{id}\"); target.remove(); }
                .None => {}
            }
            match target.as_kind(ent.Interaction) {
                .Some(i) => { i.set_size(2, 2); }
                .None => {}
            }
        }"));
    for needle in [
        "game_action \"SpawnItemDisp\"",
        "<UUID @LastEntity>",
        "<UUID @Victim>",
        "select_obj \"EntityUUID\"",
        "entity_action \"DisplayScale\" (0.6, 0.6, 0.6)",
        "[Billboard Type=Center]",
        "entity_action \"SetCustomTag\" (\"dive.item\", \"pearl\")",
        "if_entity \"HasCustomTag\" @Selection (\"dive.item\")",
        "entity_action \"GetCustomTag\"",
        "entity_action \"Remove\"",
        "if_entity \"IsType\" @Selection (item({count:1,id:\"minecraft:carrot_on_a_stick\"}))",
        "entity_action \"InteractionSize\" (2, 2)",
    ] {
        assert!(t.contains(needle), "missing {needle:?} in:\n{t}");
    }
    // A method exists only on the kinds it works with.
    fails("fn h(e: df.events.Join) { let s = df.entities.spawn_item_display(e.player().location(), df.item(\"stone\")); s.set_size(1, 1); }",
        "`ItemDisplay` has no member `set_size`");
    fails("fn h(e: df.events.Join) { let s = df.entities.spawn_interaction(e.player().location(), 1, 1); s.set_scale(1, 1, 1); }",
        "`Interaction` has no member `set_scale`");
    fails("fn h(e: df.events.Join) { _ = e.entity(); }", "only the ClickEntity and LeftClickEntity events");
}

#[test]
fn block_checks() {
    let t = text(&ok("fn h(e: df.events.Jump) {
            let p = e.player();
            if df.block_is(p.eye_location(), [\"water\", \"kelp_plant\"]) { p.send(\"wet\"); }
        }"));
    assert!(t.contains("<Eye Location @Default>"), "{t}");
    assert!(t.contains("if_game \"BlockEquals\" ($~2, \"water\", \"kelp_plant\")"), "{t}");
    fails("fn h(e: df.events.Jump) { _ = df.block_is(e.player().location(), [\"a\", \"b\", \"c\", \"d\", \"e\", \"f\", \"g\", \"h\", \"i\"]); }",
        "block_is takes 1 to 8 blocks");
}

#[test]
fn stored_bools() {
    let t = text(&ok("comp Dead = df.PerPlayer(bool) { name = \"Dead\", saved = false };
        fn h(e: df.events.Jump) {
            let p = e.player();
            Dead.set(p, p.is_swimming());
            if Dead.get(p) { p.send(\"dead\"); }
        }"));
    assert!(t.contains("if_player \"IsSwimming\""), "{t}");
    assert!(t.contains("if_var \"=\" (unsaved:%var(~1)/Dead, 1)"), "{t}");
}

#[test]
fn tags_from_values() {
    let t = text(&ok("comp Pick = df.PerPlayer(df.BossBarColor) { name = \"bar\", saved = true };
        fn h(e: df.events.Jump) {
            let p = e.player();
            p.boss_bar(\"a\", 1, 10, 1, .Green);
            p.boss_bar(\"b\", 1, 10, 2, Pick.get(p));
        }"));
    assert!(t.contains("[Bar Color=Green]"), "{t}");
    // A runtime color drives the tag through a variable, purple otherwise.
    assert!(t.contains("set_var \"=\" (local:~tag.Bar Color, saved:%var(~1)/bar)"), "{t}");
    assert!(t.contains("[Bar Color=local:~tag.Bar Color or Purple]"), "{t}");
}

#[test]
fn game_modes() {
    let t = text(&ok("fn h(e: df.events.Jump) {
            let p = e.player();
            p.set_survival();
            p.set_adventure();
            p.set_creative();
            p.set_spectator();
        }"));
    for mode in ["SurvivalMode", "AdventureMode", "CreativeMode", "SpectatorMode"] {
        assert!(t.contains(&format!("player_action \"{mode}\"")), "{t}");
    }
}

#[test]
fn particles_with_field_defaults() {
    let lines = ok("comp particles = df.particles;
        comp BLOOD = particles.dust(\"#FF0000\") { amount = 20, spread_h = 1, spread_v = 2 };
        comp SPARK = particles.flame() { motion_variation = 50 };
        comp CRUMBS = particles.block(\"minecraft:oak_log\") {};
        fn h(e: df.events.Jump) {
            let p = e.player();
            BLOOD.show(p, p.location());
            SPARK.show_all(p.location());
            CRUMBS.show(p, p.location());
        }");
    let t = text(&lines);
    assert!(t.contains("player_action \"Particle\""), "{t}");
    let json = serde_json::to_string(&lines.iter().map(flang::df::ir::line_json).collect::<Vec<_>>()).unwrap();
    for needle in [
        r#""particle":"minecraft:dust""#,
        r#""cluster":{"amount":20,"horizontal":1.0,"vertical":2.0}"#,
        r#""rgb":16711680"#,
        r#""size":1"#,
        r#""motionVariation":50"#,
        r#""x":1.0"#,
        r#""material":"OAK_LOG""#,
    ] {
        assert!(json.contains(needle), "missing {needle} in {json}");
    }
}

#[test]
fn particle_errors() {
    fails("comp B = df.particles.dust(\"red\") {};
        fn h(e: df.events.Jump) { B.show_all(e.player().location()); }", "is not a color");
    fails("comp B = df.particles.flame() { color = \"#FF0000\" };
        fn h(e: df.events.Jump) { B.show_all(e.player().location()); }", "has no field `color`");
    fails("comp B = df.particles.flame() { amount = 0 };
        fn h(e: df.events.Jump) { B.show_all(e.player().location()); }", "from 1 to 1000");
}

#[test]
fn struct_field_defaults() {
    let t = text(&ok("comp Opts = struct { a: DfNum = 3, b: DfNum };
        fn h(e: df.events.Jump) {
            let o = Opts { b = 4 };
            df.debug(\"{o.a} {o.b}\");
        }"));
    assert!(t.contains('3') && t.contains('4'), "{t}");
    fails("comp Opts = struct { a: DfNum = 3, b: DfNum };
        fn h(e: df.events.Jump) { let o = Opts { a = 1 }; }", "missing field(s) b");
}

#[test]
fn split_text() {
    let t = text(&ok("fn h(e: df.events.Jump) {
            let parts = df.split(\"a,b,c\", \",\");
            let trimmed = df.split_trimmed(\"a, b\", \",\");
            df.debug(\"{parts[0]} {trimmed[1]}\");
        }"));
    assert!(t.contains("SplitString"), "{t}");
    assert!(t.contains("[Strip Spaces=Disable]"), "{t}");
}

#[test]
fn enum_dictionary_keys() {
    let t = text(&ok("comp UpgradeId = enum DfString { Helmet = \"helmet\"; Tank = \"tank\"; };
        comp Levels = df.PerPlayer(DfDict(UpgradeId, DfNum)) { name = \"levels\", saved = true };
        fn h(e: df.events.Chat) {
            let p = e.player();
            Levels[p].set(.Tank, 3);
            match UpgradeId.from(e.message()) { .Some(id) => { Levels[p][id] += 1; } .None => {} }
            let first = Levels[p].keys()[0];
            let price: DfNum = match first { .Helmet => 1, .Tank => 2 };
            p.send(\"{price}\");
        }"));
    assert!(t.contains("\"SetDictValue\" (saved:%var(~1)/levels, \"tank\", 3)"), "{t}");
    assert!(t.contains("GetDictKeys"), "{t}");
    fails("comp E = enum DfNum { A = 1; };
        fn h(e: df.events.Join) { let d = df.dict(E, DfNum); }", "dictionary keys must be `DfString` or an `enum DfString`");
}

#[test]
fn enum_tables() {
    let t = text(&ok("comp UpgradeId = enum DfString { Oxygen = \"oxygen\"; Swim = \"swim\"; };
        comp Upgrade = struct { name: DfStyled, max_level: DfNum };
        comp UPGRADES: EnumTable(UpgradeId, Upgrade) = [
            .Swim => Upgrade { name = \"<aqua>Swim\", max_level = 5 },
            .Oxygen => Upgrade { name = \"<blue>Oxygen\", max_level = 3 },
        ];
        comp PLAIN = [UpgradeId.Oxygen => 1, .Swim => 2];
        fn h(e: df.events.Chat) {
            let p = e.player();
            p.send(UPGRADES[.Swim].name);
            match UpgradeId.from(e.message()) {
                .Some(id) => { p.send(\"{UPGRADES[id].max_level} {PLAIN[.Swim]} {UPGRADES.len()}\"); }
                .None => {}
            }
            @for u in UPGRADES.values() { p.send(u.name); }
        }"));
    for needle in [
        "player_action \"SendMessage\" (styled\"<aqua>Swim\")",
        "unsaved:~const/UPGRADES/%var(~4).max_level",
        ") 2 2\")",
        "game_event \"PlotStartup\"",
        "set_var \"=\" (unsaved:~const/UPGRADES/oxygen.max_level, 3)",
        "set_var \"=\" (unsaved:~const/UPGRADES/swim.name, styled\"<aqua>Swim\")",
    ] {
        assert!(t.contains(needle), "missing {needle:?} in:\n{t}");
    }
    let base = "comp E = enum DfString { A = \"a\"; B = \"b\"; };";
    fails(&format!("{base} comp T: EnumTable(E, DfNum) = [.A => 1]; fn h(e: df.events.Join) {{ df.debug(\"{{T[.A]}}\"); }}"), "no value for .B");
    fails(&format!("{base} comp T: EnumTable(E, DfNum) = [.A => 1, .B => 2, .A => 3]; fn h(e: df.events.Join) {{ df.debug(\"{{T[.A]}}\"); }}"), "`.A` is in this table twice");
    fails("comp N = enum DfNum { A = 1; }; comp T: EnumTable(N, DfNum) = [.A => 1]; fn h(e: df.events.Join) { df.debug(\"{T[.A]}\"); }", "must be an `enum DfString`");
    fails(&format!("{base} comp T = [.A => 1, .B => 2]; fn h(e: df.events.Join) {{ df.debug(\"{{T[.A]}}\"); }}"), "EnumTable(Key, Value)");
}

#[test]
fn stored_tables_hold_nested_lists_and_run_before_startup_code() {
    let src = "comp df = @import(\"df\");
        comp Id = enum DfString { A = \"a\"; B = \"b\"; };
        comp Effect = union { Extra: DfNum, Mult: DfNum };
        comp Up = struct { effects: List(Effect) };
        comp T: EnumTable(Id, Up) = [.A => Up { effects = [Effect.Extra(25), Effect.Mult(2)] }, .B => Up { effects = [] }];
        fn h(e: df.events.Chat) {
            match Id.from(e.message()) {
                .Some(id) => {
                    for effect in T[id].effects {
                        match effect { .Extra(n) => { e.player().send(\"+{n}\"); } .Mult(m) => { e.player().send(\"x{m}\"); } }
                    }
                }
                .None => {}
            }
        }
        fn s(e: df.events.PlotStartup) { df.broadcast(\"mine\"); }
        comp build = comp fn(ctx: BuildContext) {
            match ctx { .DiamondFire(plot) => { plot.handle(h); plot.handle(s); }, _ => {} }
        }";
    let lines = compile_src(src).unwrap_or_else(|e| panic!("{e}"));
    let t = text(&lines);
    assert!(t.contains("repeat \"ForEach\" ($effect, unsaved:~const/T/%var(") && t.contains(").effects)"), "{t}");
    let startup = t.split("game_event \"PlotStartup\"").nth(1).expect("startup line");
    let stored = startup.find("unsaved:~const/T/b.effects").expect("b stored");
    let mine = startup.find("\"mine\"").expect("user code");
    assert!(stored < mine, "tables are stored before the handler runs:\n{startup}");
    assert!(startup.contains("set_var \"CreateList\""), "{startup}");
}

#[test]
fn potion_effects() {
    let lines = ok("fn h(e: df.events.Chat) {
            let p = e.player();
            let level = df.text_length(e.message());
            p.give_potion(df.potion(\"speed\", 200, 1), .Shown, .Overwrite, .Regular);
            p.give_potion(df.potion(\"jump_boost\", 100, level), .Hidden, .Keep, .Hidden);
            p.give_potion(df.potion_infinite(\"night_vision\", 0), .Hidden, .Overwrite, .Ambient);
            p.remove_potion(df.potion(\"speed\", 1, 0));
            p.clear_potions();
        }");
    let t = text(&lines);
    for needle in [
        "player_action \"GivePotion\" (potion(speed, 200t, amp 1))",
        "SetPotionAmp",
        "[Show Icon=False, Overwrite Effect=False, Effect Particles=None]",
        "Effect Particles=Ambient",
        "potion(night_vision, 1000000t, amp 0)",
        "RemovePotion",
        "ClearPotions",
    ] {
        assert!(t.contains(needle), "missing {needle:?} in:\n{t}");
    }
    let json = serde_json::to_string(&lines.iter().map(flang::df::ir::line_json).collect::<Vec<_>>()).unwrap();
    assert!(json.contains(r#""pot":"minecraft:speed","dur":200,"amp":1"#) || json.contains(r#""amp":1,"dur":200"#), "{json}");
    fails("fn h(e: df.events.Join) { e.player().give_potion(df.potion(\"zoomies\", 20, 0), .Shown, .Overwrite, .Regular); }", "unknown potion effect `zoomies`");
}

#[test]
fn struct_literal_with_colons_explains_and_fixes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lib.fl"), "comp S = struct { a: DfNum, b: DfNum };\ncomp X = S { a: 1, b: (2) };\n").unwrap();
    let main = dir.path().join("main.fl");
    std::fs::write(&main, format!("comp df = @import(\"df\");\ncomp lib = @import(\"lib.fl\");\nfn h(e: df.events.Join) {{ df.debug(\"{{lib.X.a}}\"); }}\n{BUILD}")).unwrap();
    let Err((c, d)) = flang::compile_df(&main) else { panic!("expected an error") };
    assert!(d.message.contains("sets fields with `=`, not `:`"), "{}", d.message);
    // Reported in the imported file, reached from the import.
    let span = d.span.unwrap();
    assert!(c.sources.get(span.file).name.ends_with("lib.fl"), "{}", c.sources.get(span.file).name);
    assert_eq!(d.call_sites.len(), 1);
    assert!(c.sources.get(d.call_sites[0].file).name.ends_with("main.fl"));
    // One fix per field, all at the top level of the literal.
    assert_eq!(d.fixes.len(), 2, "{:?}", d.fixes);
    assert!(d.fixes.iter().all(|f| f.replacement == " ="));
}

#[test]
fn web_requests_and_text_helpers() {
    let t = text(&ok("fn h(e: df.events.PlotStartup) {
            let r = df.web_get(\"https://example.com/latest.json\");
            if r.ok() {
                match r.json_text(\"url\") {
                    .Some(u) => {
                        let n = df.text_length(u);
                        let rep = df.repeat_text(u, 3);
                        df.debug(\"{rep} {n}\");
                    }
                    .None => {}
                }
            }
        }"));
    assert!(t.contains("set_var \"WebResponse\" ($~1, \"https://example.com/latest.json\") [Request Method=Get]"), "{t}");
    assert!(t.contains("set_var \"GetDictValue\" ($~2, $~1, \"status\")"), "{t}");
    assert!(t.contains("if_var \"DictHasKey\""), "{t}");
    assert!(t.contains("set_var \"StringLength\""), "{t}");
    assert!(t.contains("set_var \"RepeatString\""), "{t}");
}

#[test]
fn bucket_variables() {
    let lines = ok("comp Profile = struct { created: bool, max_oxygen: DfNum };
        comp ActiveSlot = df.PerPlayer(DfNum) { name = \"active_slot\", saved = true };
        comp prof = df.PlayerBucket(Profile) { namespace = \"divegame\", slot = .Some(ActiveSlot) };
        fn h(e: df.events.Join) {
            let p = e.player();
            match prof.load(p) {
                .Ok => {}
                .Err(why) => { p.send(\"{why}\"); return; }
            }
            prof[p].max_oxygen += 5;
            _ = prof.save_unload(p);
        }");
    let t = text(&lines);
    assert!(t.contains("set_var \"LoadBucket\" ($~3, \"%var(~1)-%var(~2)\", \"divegame\")"), "{t}");
    assert!(t.contains("set_var \"+=\" (bucket[divegame/%var(~1)-%var("), "{t}");
    assert!(t.contains("]:max_oxygen, 5)"), "{t}");
    // An ignored result leaves no empty `if`.
    assert!(!t.contains("{\n    }"), "{t}");
    let json = decode(&template_item(&lines[0])).to_string();
    assert!(json.contains("\"id\":\"bucket_var\"") && json.contains("\"namespace_type\":\"ALIAS\"") && json.contains("\"namespace_alias\":\"divegame\""), "{json}");
    fails("comp prof = df.PlayerBucket(DfNum) { namespace = \"x\", slot = .None };
        fn h(e: df.events.Join) { _ = prof.switch(e.player(), 1); }", "switch needs a `slot`");
}

#[test]
fn enums_store_their_values() {
    let t = text(&ok("comp UpgradeId = enum DfString { Helmet = \"helmet\"; Fins = \"fins\"; Tank = \"tank\"; };
        comp Last = df.PerPlayer(UpgradeId) { name = \"last\", saved = true };
        fn h(e: df.events.Chat) {
            let p = e.player();
            match UpgradeId.from(e.message()) {
                .Some(id) => {
                    Last.set(p, id);
                    let price: DfNum = match id { .Helmet => 100, .Fins => 250, .Tank => 1000 };
                    p.send(\"{id} {price}\");
                    if id == UpgradeId.Tank { p.send(\"tank\"); }
                }
                .None => {}
            }
            let fixed: UpgradeId = .Fins;
            p.send(\"{fixed.value()}\");
        }"));
    for needle in [
        "if_var \"=\" ($~2, \"helmet\")",
        "set_var \"=\" (saved:%var(~1)/last, $~4)",
        "if_var \"=\" ($~4, \"fins\")",
        "if_var \"=\" ($~4, \"tank\")",
        "(styled\"fins\")",
    ] {
        assert!(t.contains(needle), "missing {needle:?} in:\n{t}");
    }
    fails("comp E = enum DfString { A = \"x\"; B = \"x\"; }; fn h(e: df.events.Join) { let v: E = .A; }", "must differ");
    fails("comp E = enum DfString { A = \"a\"; B = \"b\"; }; fn h(e: df.events.Join) { let v: E = .A; match v { .A => {} } }", "missing .B");
    fails("comp E = enum DfString { A = \"a\"; }; fn h(e: df.events.Join) { let v: E = .C; }", "has no option `C`");
    // An ordinary function taking an enum, and `from` with no other use of
    // `Option` in the program.
    let t = text(&ok("comp E = enum DfString { A = \"a\"; B = \"b\"; };
        fn level(v: E) -> DfNum { match v { .A => 5, .B => 3 } }
        fn h(e: df.events.Chat) {
            match E.from(e.message()) { .Some(v) => { e.player().send(\"{level(v)}\"); } .None => {} }
        }"));
    assert!(t.contains("param v: txt") && t.contains("if_var \"=\" ($v, \"a\")"), "{t}");
    // Matching plain text against options points at the enum.
    fails("comp E = enum DfString { A = \"a\"; }; fn level(v: DfString) -> DfNum { match v { .A => 5 } }
        fn h(e: df.events.Chat) { e.player().send(\"{level(e.message())}\"); }", "give it the enum type `E`");
}

const SHAPES: &str = "comp Shape = trait { fn area(self: Self) -> DfNum; inline fn double_area(self: Self) -> DfNum { area(self) * 2 } };
comp Circle = struct {
    r: DfNum,
    impl Shape { fn area(self: Self) -> DfNum { self.r * self.r * 3 } }
};
comp Rect = struct {
    w: DfNum,
    h: DfNum,
    impl Shape { fn area(self: Self) -> DfNum { self.w * self.h } }
};";

/// Question 113: `impl Trait` parameters are specialized per argument type.
#[test]
fn impl_trait_parameters() {
    let lines = handler(&format!(
        "{SHAPES}
        fn describe(p: df.Player, s: impl Shape) {{
            p.send(\"{{s.area()}} {{s.double_area()}} {{s.(Shape).area()}}\");
        }}
        // Passed on: `describe` sees a `Circle` either way.
        fn relay(p: df.Player, s: impl Shape) {{ describe(p, s); }}
        fn h(e: df.events.Join) {{
            describe(e.player(), Circle {{ r = df.random(1, 2) }});
            describe(e.player(), Rect {{ w = 2, h = df.random(1, 3) }});
            describe(e.player(), Circle {{ r = 4 }});
            relay(e.player(), Circle {{ r = 5 }});
        }}"
    ))
    .unwrap_or_else(|e| panic!("{e}"));
    let names: Vec<_> = lines.iter().map(|l| l.name.as_str()).collect();
    // One specialization per concrete type, not per call or per path, named
    // after it (Question 125).
    assert_eq!(names.iter().filter(|n| n.starts_with("describe")).count(), 2, "{names:?}");
    for want in ["describe(Circle)", "describe(Rect)", "relay(Circle)", "Circle.area", "Rect.area"] {
        assert!(names.contains(&want), "missing `{want}` in {names:?}");
    }
}

/// Operators, required traits, nesting and `Self` results through `impl Trait`.
#[test]
fn impl_trait_operators_and_nesting() {
    let lines = handler(&format!(
        "{V2}
        comp Named = trait: df.Equality {{ fn label(self: Self) -> DfString; }};
        impl Named for V2 {{ fn label(self: Self) -> DfString {{ \"v2\" }} }}
        fn sum3(a: impl df.Add + df.Mul(DfNum)) -> DfNum {{
            let b = a + a * 2;
            show(b)
        }}
        fn show(x: impl df.Add) -> DfNum {{ let y = x + x; 1 }}
        fn same(n: impl Named) -> bool {{ n == n && n.label() == \"v2\" }}
        fn h(e: df.events.Join) {{
            let v = V2 {{ x = df.random(1, 2), y = 1 }};
            let k = sum3(v);
            if same(v) {{ e.player().send(\"{{k}}\"); }}
        }}"
    ))
    .unwrap_or_else(|e| panic!("{e}"));
    let names: Vec<_> = lines.iter().map(|l| l.name.as_str()).collect();
    for want in ["sum3(V2)", "show(V2)", "same(V2)", "V2.add"] {
        assert!(names.contains(&want), "missing `{want}` in {names:?}");
    }
}

#[test]
fn impl_trait_errors() {
    let call = |f: &str, arg: &str| format!("{SHAPES}\n{f}\nfn h(e: df.events.Join) {{ let x = {arg}; }}");
    // The argument's type must implement the bound.
    fails(&call("fn f(s: impl Shape) -> DfNum { s.area() }", "f(df.num(1))"), "`DfNum` does not implement `Shape`, which parameter `s` of `f` requires");
    // Only the trait's members are visible inside.
    fails(&call("fn f(s: impl Shape) -> DfNum { s.r }", "f(Circle { r = 1 })"), "`impl Shape` has no field `r`");
    fails(&call("comp Circle2 = struct { r: DfNum, fn grow(self: Self) -> DfNum { self.r } impl Shape { fn area(self: Self) -> DfNum { self.r } } };\nfn f(s: impl Shape) -> DfNum { s.grow() }", "f(Circle2 { r = 1 })"), "`impl Shape` has no member `grow`");
    // A hidden type is not its concrete type.
    fails(&call("fn take(c: Circle) -> DfNum { c.r }\nfn f(s: impl Shape) -> DfNum { take(s) }", "f(Circle { r = 1 })"), "expected `Circle`, found `impl Shape`");
    // Two `impl Trait` parameters are different types, even for one argument type.
    fails(&format!("{V2}\nfn f(a: impl df.Add, b: impl df.Add) -> DfNum {{ let c = a + b; 1 }}\nfn h(e: df.events.Join) {{ let v = V2 {{ x = 1, y = 2 }}; let k = f(v, v); }}"), "no `+` for `impl Add` and `impl Add`");
    // Not allowed outside parameters (yet).
    fails(&call("fn f() -> impl Shape { Circle { r = 1 } }", "f()"), "results (`-> impl Trait`) are decided but not implemented yet");
    fails(&call("fn f() -> DfNum { let s: impl Shape = Circle { r = 1 }; 1 }", "f()"), "`impl Trait` can only be a parameter's type here");
}

/// Question 125: specializations are named after their `comp` and
/// `impl Trait` arguments; other functions keep their plain names.
#[test]
fn specialization_names() {
    let lines = handler(&format!(
        "{SHAPES}
        fn shout(comp times: i32, comp word: str, p: df.Player) {{ @for i in 0..times {{ p.send(word); }} }}
        fn pair(a: impl Shape, comp k: i32, b: impl Shape) -> DfNum {{ a.area() + b.area() * df.num(k) }}
        fn plain(p: df.Player) {{ p.send(\"hi\"); }}
        fn h(e: df.events.Join) {{
            shout(2, \"hey\", e.player());
            shout(3, \"hey\", e.player());
            let x = pair(Circle {{ r = 1 }}, 4, Rect {{ w = 1, h = 2 }});
            plain(e.player());
        }}"
    ))
    .unwrap_or_else(|e| panic!("{e}"));
    let names: Vec<_> = lines.iter().map(|l| l.name.as_str()).collect();
    for want in ["shout(2, \"hey\")", "shout(3, \"hey\")", "pair(Circle, 4, Rect)", "plain"] {
        assert!(names.contains(&want), "missing `{want}` in {names:?}");
    }
}

/// Review of Question 125: `%` would be read as a DiamondFire text code
/// (`%default`, `%var(...)`) in a Call Function name, so names never hold it.
#[test]
fn specialization_names_have_no_percent() {
    let lines = handler(
        "fn shout(comp word: str, p: df.Player) { p.send(word); }
        fn h(e: df.events.Join) { shout(\"%default hi\", e.player()); }",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let names: Vec<_> = lines.iter().map(|l| l.name.as_str()).collect();
    assert!(names.iter().all(|n| !n.contains('%')), "{names:?}");
    assert!(names.contains(&"shout(\"％default hi\")"), "{names:?}");
    // The call uses the same name as the function it calls.
    let out = text(&lines);
    assert!(!out.contains("%default hi\\\")"), "{out}");
}

/// Review of Question 125: types made by a generic constructor are named as
/// flang writes them, and strings inside structs keep their quotes.
#[test]
fn specialization_names_use_flang_syntax() {
    let lines = handler(&format!(
        "{SHAPES}
        comp Cfg = struct {{ a: i32, b: str }};
        fn none(comp T: type) -> DfNum {{ 1 }}
        fn cfg(comp c: Cfg, p: df.Player) {{ p.send(c.b); }}
        fn h(e: df.events.Join) {{
            let x = none(df.Option(DfNum));
            let y = none(df.Option(df.Option(Circle)));
            let z = none(DfList(df.Option(DfString)));
            cfg(Cfg {{ a = 1, b = \"x y\" }}, e.player());
        }}"
    ))
    .unwrap_or_else(|e| panic!("{e}"));
    let names: Vec<_> = lines.iter().map(|l| l.name.as_str()).collect();
    for want in [
        "none(df.Option(DfNum))",
        "none(df.Option(df.Option(Circle)))",
        "none(DfList(df.Option(DfString)))",
        "cfg(Cfg { a = 1, b = \"x y\" })",
    ] {
        assert!(names.contains(&want), "missing `{want}` in {names:?}");
    }
    assert!(names.iter().all(|n| !n.contains("<anonymous")), "{names:?}");
}

/// `comp x: impl Trait` (Question 028) is not implemented: rejected whether
/// or not the binding is used.
#[test]
fn comp_impl_trait_binding_is_rejected() {
    fails(&format!("{SHAPES}\ncomp api: impl Shape = Circle {{ r = 1 }};\nfn h(e: df.events.Join) {{ }}"), "Question 028");
}

/// Completion through an `impl Trait` value offers the traits' members.
#[test]
fn analysis_completes_impl_trait_members() {
    let src = format!(
        "comp df = @import(\"df\");
        {SHAPES}
        fn f(s: impl Shape) -> DfNum {{ s.{} }}
        fn h(e: df.events.Join) {{ let k = f(Circle {{ r = 1 }}); }}
        {BUILD}",
        flang::sema::COMPLETION_SENTINEL
    );
    let (a, _) = analyze_src(&src);
    let labels: Vec<_> = a.compiler.completion.expect("completion reached").into_iter().map(|c| c.label).collect();
    assert!(labels.contains(&"area".to_owned()) && labels.contains(&"double_area".to_owned()), "{labels:?}");
    assert!(!labels.contains(&"r".to_owned()), "{labels:?}");
}
