#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

#[test]
fn each_build_reads_current_inputs_and_launches_the_helper() {
    let directory = tempfile::tempdir().expect("temporary build directory");
    let source = directory.path().join("app.fl");
    fs::write(
        &source,
        r#"
fn pc_main() -> i32 { 0 }
comp build = comp fn() {
    let gate = host_read_file("gate.txt");
    let mode = host_env("FLANG_HOST_TEST");
    if gate == "open" {
        if mode == "allow" {
            let status = host_run("./helper.sh");
            if status == 0 {
                host_write_file("receipt.txt", "ran");
                register_pc_entry(pc_main);
            } else { fail_build("helper failed"); };
        } else { fail_build("environment denied"); };
    } else { fail_build("file denied"); };
}
"#,
    )
    .expect("write source");
    fs::write(directory.path().join("gate.txt"), "open").expect("write gate");
    let helper = directory.path().join("helper.sh");
    fs::write(&helper, "#!/bin/sh\nprintf x >> run.log\nexit 0\n").expect("write helper");
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700))
        .expect("make helper executable");

    let run = |mode: &str| {
        Command::new(env!("CARGO_BIN_EXE_flang"))
            .args(["build", "--target", "pc", "--emit-plan"])
            .arg(&source)
            .env("FLANG_HOST_TEST", mode)
            .output()
            .expect("launch compiler")
    };

    for _ in 0..2 {
        let output = run("allow");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("pc entry: pc_main"));
    }
    assert_eq!(
        fs::read_to_string(directory.path().join("run.log")).unwrap(),
        "xx"
    );
    assert_eq!(
        fs::read_to_string(directory.path().join("receipt.txt")).unwrap(),
        "ran"
    );

    fs::write(directory.path().join("gate.txt"), "closed").expect("change gate");
    let closed = run("allow");
    assert_eq!(closed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&closed.stderr).contains("file denied"));
    assert_eq!(
        fs::read_to_string(directory.path().join("run.log")).unwrap(),
        "xx"
    );

    fs::write(directory.path().join("gate.txt"), "open").expect("reopen gate");
    let denied = run("deny");
    assert_eq!(denied.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&denied.stderr).contains("environment denied"));
}
