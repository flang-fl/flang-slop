use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Arg, Command};

use crate::backend;
use crate::comptime::{self, Target};
use crate::frontend;

pub fn run() -> ExitCode {
    let matches = command().get_matches();
    let (subcommand, args) = matches.subcommand().expect("a subcommand is required");
    let source = PathBuf::from(
        args.get_one::<String>("source")
            .expect("a source path is required"),
    );

    if let Err(message) = validate_source(&source) {
        eprintln!("error: {message}");
        return ExitCode::from(2);
    }

    let target = args
        .get_one::<String>("target")
        .and_then(|value| Target::parse(value));

    match subcommand {
        "check" | "build" => match frontend::check_file(&source, target) {
            Ok(typed) if subcommand == "check" => {
                emit_warnings(&source, &typed);
                if args.get_flag("dump-ast") {
                    println!("{:#?}", typed.program);
                }
                if args.get_flag("dump-types") {
                    println!("{:#?}", typed.expression_types);
                }
                ExitCode::SUCCESS
            }
            Ok(typed) => {
                emit_warnings(&source, &typed);
                let target = target.expect("build requires a target");
                match comptime::plan(
                    &typed,
                    target,
                    source.parent().unwrap_or_else(|| Path::new(".")),
                ) {
                    Ok(plan) if args.get_flag("emit-plan") => {
                        print!("{plan}");
                        ExitCode::SUCCESS
                    }
                    Ok(plan) if target == Target::Pc => {
                        let output = args
                            .get_one::<String>("output")
                            .map(PathBuf::from)
                            .unwrap_or_else(|| source.with_extension(""));
                        match backend::build_pc(&typed, &plan, &output) {
                            Ok(path) => {
                                println!("{}", path.display());
                                ExitCode::SUCCESS
                            }
                            Err(message) => {
                                eprintln!("error: {message}");
                                ExitCode::FAILURE
                            }
                        }
                    }
                    Ok(plan) => {
                        let output = args
                            .get_one::<String>("output")
                            .map(PathBuf::from)
                            .unwrap_or_else(|| source.with_extension("df-items.json"));
                        match backend::build_df(&typed, &plan, &output) {
                            Ok(path) => {
                                println!("{}", path.display());
                                ExitCode::SUCCESS
                            }
                            Err(message) => {
                                eprintln!("error: {message}");
                                ExitCode::FAILURE
                            }
                        }
                    }
                    Err(diagnostic) => {
                        eprintln!(
                            "error: {}",
                            frontend::format_diagnostic(&source, &diagnostic)
                        );
                        ExitCode::FAILURE
                    }
                }
            }
            Err(message) => {
                eprintln!("error: {message}");
                ExitCode::FAILURE
            }
        },
        _ => unreachable!("clap only accepts declared subcommands"),
    }
}

fn emit_warnings(source: &Path, typed: &frontend::TypedProgram) {
    for warning in &typed.warnings {
        eprintln!("warning: {}", frontend::format_diagnostic(source, warning));
    }
}

fn validate_source(path: &Path) -> Result<(), String> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("cannot read source file '{}': {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("source path '{}' is not a file", path.display()));
    }
    std::fs::File::open(path)
        .map_err(|error| format!("cannot read source file '{}': {error}", path.display()))?;
    Ok(())
}

fn command() -> Command {
    let source = || {
        Arg::new("source")
            .value_name("SOURCE")
            .help("Flang source file")
            .required(true)
    };

    Command::new("flang")
        .about("The flang compiler")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("check")
                .about("Check source syntax and types")
                .arg(source())
                .arg(
                    Arg::new("target")
                        .long("target")
                        .value_name("TARGET")
                        .help("Target context for compile-time conditions")
                        .value_parser(["pc", "df"]),
                )
                .arg(
                    Arg::new("dump-ast")
                        .long("dump-ast")
                        .help("Print the parsed syntax tree")
                        .action(clap::ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("dump-types")
                        .long("dump-types")
                        .help("Print inferred expression types by source span")
                        .action(clap::ArgAction::SetTrue),
                ),
        )
        .subcommand(
            Command::new("build")
                .about("Build a source file for a target")
                .arg(source())
                .arg(
                    Arg::new("target")
                        .long("target")
                        .value_name("TARGET")
                        .help("Compilation target")
                        .value_parser(["pc", "df"])
                        .required(true),
                )
                .arg(
                    Arg::new("emit-plan")
                        .long("emit-plan")
                        .help("Print the compile-time build plan")
                        .action(clap::ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("output")
                        .long("output")
                        .short('o')
                        .value_name("PATH")
                        .help("Output executable or DF item-list path"),
                ),
        )
}
