use std::fs;
use std::process::Command;

fn build(source: &std::path::Path, output: &std::path::Path) {
    let result = Command::new(env!("CARGO_BIN_EXE_flang"))
        .args(["build", "--target", "pc", "--output"])
        .arg(output)
        .arg(source)
        .output()
        .expect("launch compiler");
    assert_eq!(
        result.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(output.is_file());
}

#[test]
fn native_entry_prints_through_passed_io_and_returns_status() {
    let directory = tempfile::tempdir().expect("temporary output directory");
    let output = directory.path().join("hello");
    let source = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/native_hello.fl"
    ));
    build(source, &output);

    let run = Command::new(&output)
        .output()
        .expect("launch native program");
    assert_eq!(run.status.code(), Some(42));
    assert_eq!(run.stdout, b"hello from flang\n");
}

#[test]
fn native_branches_and_exact_constant_math_agree_with_checked_source() {
    let directory = tempfile::tempdir().expect("temporary output directory");
    let source = directory.path().join("branch.fl");
    fs::write(
        &source,
        "fn choice(x: i32) -> i32 { if x > 0 { x * 2 } else { -x } } \
         fn pc_main() -> i32 { choice(2_147_483_648 - 2_147_483_627) } \
         comp build = comp fn() { register_pc_entry(pc_main); }",
    )
    .expect("write source");
    let output = directory.path().join("branch");
    build(&source, &output);

    let run = Command::new(&output)
        .output()
        .expect("launch native program");
    assert_eq!(run.status.code(), Some(42));
}

#[test]
fn native_if_can_return_from_both_branches() {
    let directory = tempfile::tempdir().expect("temporary output directory");
    let source = directory.path().join("returns.fl");
    fs::write(
        &source,
        "fn choice(x: i32) -> i32 { if x > 0 { return 42; } else { return 41; } } \
         fn pc_main() -> i32 { choice(1) } \
         comp build = comp fn() { register_pc_entry(pc_main); }",
    )
    .expect("write source");
    let output = directory.path().join("returns");
    build(&source, &output);

    let run = Command::new(&output)
        .output()
        .expect("launch native program");
    assert_eq!(run.status.code(), Some(42));
}
