use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use serde_json::Value as Json;

use flang::df::ir::{block_count, pretty};
use flang::df::template::template_item;

#[derive(Parser)]
#[command(name = "flang", version, about = "The flang compiler (DiamondFire MVP)")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum Target {
    Df,
    Pc,
}

#[derive(Subcommand)]
enum Command {
    /// Type-check, run the compile-time build entry, and lower without writing output.
    Check {
        file: PathBuf,
        #[arg(long, value_enum, default_value = "df")]
        target: Target,
    },
    /// Compile to DiamondFire template items.
    Build {
        file: PathBuf,
        #[arg(long, value_enum, default_value = "df")]
        target: Target,
        /// Where to write the template item list (default: FILE with `.df.json`).
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Print the generated code lines in readable form.
        #[arg(long)]
        print: bool,
        /// Send the templates to CodeClient (ws://localhost:31375) after building.
        #[arg(long)]
        send: bool,
    },
    /// Send a built template item list to CodeClient.
    Send { items: PathBuf },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Check { file, target } => build(&file, target, None, false, false, true),
        Command::Build { file, target, output, print, send } => build(&file, target, output, print, send, false),
        Command::Send { items } => match std::fs::read_to_string(&items)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Json>(&t).map_err(|e| e.to_string()))
        {
            Ok(Json::Array(list)) => send(&list),
            Ok(_) => fail("expected a JSON array of template items"),
            Err(e) => fail(&format!("cannot read `{}`: {e}", items.display())),
        },
    }
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("error: {msg}");
    ExitCode::FAILURE
}

fn build(file: &Path, target: Target, output: Option<PathBuf>, print: bool, send_items: bool, check_only: bool) -> ExitCode {
    if let Target::Pc = target {
        return fail("the PC backend is not part of this DiamondFire MVP yet; use `--target df`");
    }
    let compiler = match flang::compile_df(file) {
        Ok(c) => c,
        Err((c, diag)) => {
            for w in &c.warnings {
                eprint!("{}", w.render(&c.sources));
            }
            eprint!("{}", diag.render(&c.sources));
            return ExitCode::FAILURE;
        }
    };
    for w in &compiler.warnings {
        eprint!("{}", w.render(&compiler.sources));
    }
    if check_only {
        println!("ok: {} code line(s)", compiler.lines.len());
        return ExitCode::SUCCESS;
    }
    let items: Vec<Json> = compiler.lines.iter().map(template_item).collect();
    let output = output.unwrap_or_else(|| file.with_extension("df.json"));
    if let Err(e) = std::fs::write(&output, serde_json::to_string_pretty(&items).unwrap() + "\n") {
        return fail(&format!("cannot write `{}`: {e}", output.display()));
    }
    for line in &compiler.lines {
        let blocks = block_count(&line.ops) + 1;
        println!("  {:<28} {:>4} blocks", format!("{:?} {}", line.kind, line.name), blocks);
        if blocks > 150 {
            eprintln!("warning: `{}` is {blocks} blocks long; check that it fits your plot's code area", line.name);
        }
        if print {
            println!("{}", pretty(line));
        }
    }
    println!("wrote {} template(s) to {}", items.len(), output.display());
    if send_items {
        return send(&items);
    }
    ExitCode::SUCCESS
}

/// Give each template item through CodeClient's local WebSocket API.
fn send(items: &[Json]) -> ExitCode {
    use tungstenite::{Message, connect};
    let (mut socket, _) = match connect("ws://localhost:31375") {
        Ok(s) => s,
        Err(e) => return fail(&format!("cannot connect to CodeClient ({e}); start Minecraft with CodeClient and enable its API")),
    };
    for item in items {
        let Some(nbt) = item["item_nbt"].as_str() else {
            return fail("template item without `item_nbt`");
        };
        if let Err(e) = socket.send(Message::text(format!("give {nbt}"))) {
            return fail(&format!("CodeClient connection failed: {e}"));
        }
    }
    if let tungstenite::stream::MaybeTlsStream::Plain(stream) = socket.get_ref() {
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(800)));
    }
    let mut code = ExitCode::SUCCESS;
    while let Ok(msg) = socket.read() {
        if let Message::Text(text) = msg {
            if text.as_str() == "unauthed" || text.as_str() == "not creative mode" {
                eprintln!("CodeClient rejected the items: {text} (run /auth in game, and use dev mode)");
                code = ExitCode::FAILURE;
            } else {
                println!("CodeClient: {text}");
            }
        }
    }
    let _ = socket.close(None);
    println!("sent {} template(s) to CodeClient", items.len());
    code
}
