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
    let out = text(&ok("fn h(e: df.RightClick) {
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
        fn h(e: df.RightClick) { let p = pair(df.random(1, 3)); e.player().send(\"{p.a} {p.b}\"); }");
    let out = text(&lines);
    assert!(out.contains("func \"pair\" (param ~r0: var, param ~r1: var, param x: num)"), "{out}");
    assert!(out.contains("call_func \"pair\" ($~"), "{out}");
}

#[test]
fn handlers_for_one_event_share_a_line() {
    let lines = compile_src(
        "comp df = @import(\"df\");
        fn a(e: df.Join) { df.broadcast(\"a\"); }
        fn b(e: df.Join) { df.broadcast(\"b\"); }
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
        fn h(e: df.RightClick) { score.add(1); coins.add(e.player(), 5); }"));
    assert!(out.contains("set_var \"+=\" (unsaved:score, 1)"), "{out}");
    assert!(out.contains("set_var \"+=\" (saved:%var(~1)/coins, 5)"), "{out}");
}

#[test]
fn comp_functions_run_during_compilation() {
    let out = text(&ok("
        comp total = comp fn(n: i32) -> i32 { comp mut t = 0; for i in 0..n { t = t + i; } t }
        fn h(e: df.Join) { e.player().send(\"{total(5)}\"); }"));
    assert!(out.contains("styled\"10\""), "{out}");
}

#[test]
fn comp_if_skips_the_unselected_branch() {
    ok("comp FLAG = false;
        fn h(e: df.Join) { @if FLAG { this_name_does_not_exist(); } else { df.broadcast(\"ok\"); } }");
}

#[test]
fn runtime_loops_and_conditions() {
    let out = text(&ok("fn h(e: df.Sneak) {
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
    ok("fn h(e: df.RightClick) { e.cancel(); }");
    fails("fn h(e: df.Join) { e.cancel(); }", "the Join event cannot be cancelled");
}

#[test]
fn diagnostics() {
    fails("fn h(e: df.Jion) {}", "did you mean `Join`");
    fails("fn h(e: df.Join) { df.random(1, 2); }", "unused value of type `DfNum`");
    fails("fn h(e: df.Join) { let x: DfNum = 1; let y = 2; let z = x + y; }", "mismatched operand types");
    fails("fn h(e: df.Join) { let n: DfNum = 1; n = 2; }", "cannot assign to immutable binding");
    fails("fn h(e: df.Join) { @dfir player_action \"SendMesage\"; }", "did you mean `SendMessage`");
    fails("fn h(e: df.Join) { @dfir player_action \"Teleport\" args(1) tags(..default); }", "arguments");
    fails("fn h(e: df.Join) { @dfir player_action \"Teleport\" args(df.loc(1, 2, 3)); }", "add `tags(..default)`");
    fails("fn f(x: DfNum) -> DfNum { if x > 1 { return x; } x } fn h(e: df.Join) { _ = f(1); }", "every path");
    fails("fn h(x: DfNum) {}", "not a DiamondFire event type");
    fails("fn h(e: df.Join) { let s: str = \"x\"; let mut t = s; }", "no DiamondFire runtime representation");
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
        fn h(e: df.Join) {{ let p = e.player(); p.send(\"hi\"); }}
        fn unused(e: df.Leave) {{ e.cancel(); }}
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
        fn h(e: df.Join) {{ e.player().{} }}
        {BUILD}",
        flang::sema::COMPLETION_SENTINEL
    );
    let (a, _) = analyze_src(&src);
    let labels: Vec<_> = a.compiler.completion.expect("completion reached").into_iter().map(|c| c.label).collect();
    assert!(labels.contains(&"send".to_owned()) && labels.contains(&"uuid".to_owned()), "{labels:?}");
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
        fn h(e: df.Join) {{}}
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
        fn h(e: df.Join) {{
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
        fn h(e: df.Join) {{ e.player().health() }}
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
        fn h(e: df.Join) {{ df.spawn(tick, e.player(), 3); }}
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
        fn h(e: df.Join) {{ df.spawn(tick); }}
        {BUILD}"
    ))
    .unwrap_err();
    assert!(e.contains("`inline fn`"), "{e}");
    let e = compile_src(&format!(
        "comp df = @import(\"df\");
        fn value() -> DfNum {{ df.random(1, 2) }}
        fn h(e: df.Join) {{ df.spawn(value); }}
        {BUILD}"
    ))
    .unwrap_err();
    assert!(e.contains("cannot hand back"), "{e}");
}

#[test]
fn big_numbers_compile_to_struct_method_functions() {
    let lines = compile_src(&format!(
        "comp df = @import(\"df\");
        fn h(e: df.Join) {{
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
        fn h(e: df.Join) {{
            let x = df.random(1, 2);
            let y = x + @df_raw(-1) + @df_raw(52);
            let z = df.f64(y) * df.f64(x) + df.f64_bits(@df_raw(4607182418800017408));
            if z < df.f64(x) {{ e.player().send(\"{{z.display()}} {{(df.f32(x) / df.f32(y)).to_num()}}\"); }}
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
    fails("fn h(e: df.Join) { e.player().send(\"{@df_raw(9223372036854775808)}\"); }", "fits in 64 signed bits");
}

const V2: &str = "comp V2 = struct {
    x: DfNum,
    y: DfNum,
    impl df.Add { fn add(self: Self, o: Self) -> Self { V2 { x = self.x + o.x, y = self.y + o.y } } }
    impl df.Mul(DfNum) { inline fn mul(self: Self, k: DfNum) -> Self { V2 { x = self.x * k, y = self.y * k } } }
    impl df.PartialEq { inline fn eq(self: Self, o: Self) -> bool { self.x == o.x && self.y == o.y } }
};";

#[test]
fn user_types_get_operators_from_std_traits() {
    let lines = handler(&format!(
        "{V2}
        comp Scale = trait {{ fn scale(self: Self) -> DfNum; inline fn twice(self: Self) -> DfNum {{ scale(self) * 2 }} }};
        impl Scale for V2 {{ fn scale(self: Self) -> DfNum {{ self.x + self.y }} }}
        fn h(e: df.Join) {{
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
    let case = |body: &str| handler(&format!("{body}\nfn h(e: df.Join) {{}}")).unwrap_err();
    let use_op = |decls: &str, expr: &str| {
        handler(&format!("{decls}\nfn h(e: df.Join) {{ let a = V2 {{ x = df.random(1, 2), y = 1 }}; let r = {expr}; }}")).unwrap_err()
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
    assert!(e.contains("does not implement `df.PartialOrd`"), "{e}");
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
