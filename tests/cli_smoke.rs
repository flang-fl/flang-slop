use std::process::Command;

fn flang(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(args)
        .output()
        .expect("flang should launch")
}

#[test]
fn existing_source_can_be_checked() {
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/hello.fl");
    let output = flang(&["check", source]);

    assert_eq!(output.status.code(), Some(0));

    let dumped = flang(&["check", "--dump-ast", source]);
    assert_eq!(dumped.status.code(), Some(0));
    let ast = String::from_utf8_lossy(&dumped.stdout);
    assert!(ast.contains("compile_time_only: true"));
    assert!(ast.contains("text: \"build\""));
}

#[test]
fn syntax_error_reports_line_and_column() {
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/malformed.fl");
    let output = flang(&["check", source]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("malformed.fl:2:14:"));
}

#[test]
fn type_error_reports_line_and_column() {
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/type_error.fl");
    let output = flang(&["check", source]);
    assert_eq!(output.status.code(), Some(1));
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("type_error.fl:6:12:"), "{diagnostic}");
    assert!(
        diagnostic.contains("expected I32, found Bool"),
        "{diagnostic}"
    );
}

#[test]
fn build_plan_selects_the_requested_target() {
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/app.fl");
    let pc = flang(&["build", "--target", "pc", "--emit-plan", source]);
    assert_eq!(pc.status.code(), Some(0));
    let pc_plan = String::from_utf8_lossy(&pc.stdout);
    assert!(pc_plan.contains("pc entry: pc_main"), "{pc_plan}");
    assert!(!pc_plan.contains("df handler:"), "{pc_plan}");

    let df = flang(&["build", "--target", "df", "--emit-plan", source]);
    assert_eq!(df.status.code(), Some(0));
    let df_plan = String::from_utf8_lossy(&df.stdout);
    assert!(
        df_plan.contains("df handler: player_join -> on_player_join"),
        "{df_plan}"
    );
    assert!(!df_plan.contains("pc entry:"), "{df_plan}");
}

#[test]
fn bad_cli_inputs_fail_before_the_frontend() {
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/hello.fl");
    let missing = flang(&["check", "examples/does-not-exist.fl"]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("cannot read source file"));

    let invalid_target = flang(&["build", source, "--target", "web"]);
    assert_eq!(invalid_target.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&invalid_target.stderr).contains("possible values: pc, df"));
}
