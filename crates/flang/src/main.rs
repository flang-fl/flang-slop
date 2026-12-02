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
        /// Place the templates on your plot with the flang-link mod, replacing
        /// lines with the same event or function name.
        #[arg(long, conflicts_with = "send")]
        place: bool,
    },
    /// Send a built template item list to CodeClient.
    Send { items: PathBuf },
    /// Place a built template item list with the flang-link mod.
    Place {
        items: PathBuf,
        /// Keep existing lines with the same name and place new copies beside them.
        #[arg(long)]
        no_replace: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Check { file, target } => build(&file, target, None, false, Deliver::None, true),
        Command::Build { file, target, output, print, send, place } => {
            let deliver = if place { Deliver::Place } else if send { Deliver::Send } else { Deliver::None };
            build(&file, target, output, print, deliver, false)
        }
        Command::Send { items } => match read_items(&items) {
            Ok(list) => send(&list),
            Err(e) => fail(&e),
        },
        Command::Place { items, no_replace } => match read_items(&items) {
            Ok(list) => place(&list, &items.display().to_string(), !no_replace),
            Err(e) => fail(&e),
        },
    }
}

#[derive(Clone, Copy)]
enum Deliver {
    None,
    Send,
    Place,
}

fn read_items(path: &Path) -> Result<Vec<Json>, String> {
    match std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str::<Json>(&t).map_err(|e| e.to_string()))
    {
        Ok(Json::Array(list)) => Ok(list),
        Ok(_) => Err("expected a JSON array of template items".into()),
        Err(e) => Err(format!("cannot read `{}`: {e}", path.display())),
    }
}

/// Port the flang-link mod listens on (`mod/`).
const LINK_PORT: u16 = 31376;

/// Ask the flang-link mod to place the templates, printing its progress.
fn place(items: &[Json], source: &str, replace: bool) -> ExitCode {
    use std::io::{BufRead, BufReader, Write};
    let mut templates = Vec::new();
    for item in items {
        let (Some(label), Some(display), Some(data), Some(sign0), Some(sign1)) = (
            item["name"].as_str(),
            item["display_name"].as_str(),
            item["template_data"].as_str(),
            item["sign0"].as_str(),
            item["sign1"].as_str(),
        ) else {
            return fail("template item list is from an older flang; rebuild it");
        };
        templates.push(serde_json::json!({
            "label": label, "display_name": display, "template_data": data, "sign0": sign0, "sign1": sign1,
        }));
    }
    let request = serde_json::json!({ "type": "place", "source": source, "replace": replace, "templates": templates });
    let mut stream = match std::net::TcpStream::connect(("127.0.0.1", LINK_PORT)) {
        Ok(s) => s,
        Err(e) => {
            return fail(&format!(
                "cannot reach the flang-link mod on port {LINK_PORT} ({e}); start Minecraft with mod/build/libs/flang-link-*.jar installed"
            ));
        }
    };
    if let Err(e) = writeln!(stream, "{request}") {
        return fail(&format!("flang-link connection failed: {e}"));
    }
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        let Ok(event) = serde_json::from_str::<Json>(&line) else { continue };
        match event["event"].as_str().unwrap_or("") {
            "progress" => println!("  {}", event["message"].as_str().unwrap_or("")),
            "placed" => println!(
                "  {} {:<24} at {}, {}, {}",
                if event["replaced"].as_bool() == Some(true) { "replaced" } else { "placed  " },
                event["label"].as_str().unwrap_or(""),
                event["x"],
                event["y"],
                event["z"],
            ),
            "done" => {
                println!("done: {} placed, {} replaced", event["placed"], event["replaced"]);
                return ExitCode::SUCCESS;
            }
            "error" => return fail(event["message"].as_str().unwrap_or("flang-link reported an error")),
            _ => {}
        }
    }
    fail("flang-link closed the connection before finishing")
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("error: {msg}");
    ExitCode::FAILURE
}

fn build(file: &Path, target: Target, output: Option<PathBuf>, print: bool, deliver: Deliver, check_only: bool) -> ExitCode {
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
        let length = flang::df::split::line_len(line);
        println!("  {:<28} {:>4} blocks, {:>3} long", format!("{:?} {}", line.kind, line.name), blocks, length);
        if length > flang::df::split::MAX_LEN {
            eprintln!("warning: `{}` is {length} Minecraft blocks long and could not be split below {}", line.name, flang::df::split::MAX_LEN);
        }
        if print {
            println!("{}", pretty(line));
        }
    }
    println!("wrote {} template(s) to {}", items.len(), output.display());
    match deliver {
        Deliver::Send => return send(&items),
        Deliver::Place => return place(&items, &file.display().to_string(), true),
        Deliver::None => {}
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
