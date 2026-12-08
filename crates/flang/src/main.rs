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
        /// lines with the same event or function name. Templates unchanged
        /// since flang last placed them are skipped if their line is there.
        #[arg(long, conflicts_with = "send")]
        place: bool,
        /// With --place: place every template, changed or not.
        #[arg(long, requires = "place")]
        all: bool,
    },
    /// Send a built template item list to CodeClient.
    Send { items: PathBuf },
    /// Place a built template item list with the flang-link mod.
    Place {
        items: PathBuf,
        /// Keep existing lines with the same name and place new copies beside them.
        #[arg(long)]
        no_replace: bool,
        /// Place every template, even those unchanged since flang last placed them.
        #[arg(long)]
        all: bool,
    },
    /// Rebuild whenever a `.fl` file next to FILE changes, and place the
    /// changed templates with the flang-link mod. Stop it with Ctrl-C, or
    /// with `/flang stop` in game.
    Watch {
        file: PathBuf,
        /// Place every template once at the start, changed or not.
        #[arg(long)]
        all: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Check { file, target } => build(&file, target, None, false, Deliver::None, true),
        Command::Build { file, target, output, print, send, place, all } => {
            let deliver = if place { Deliver::Place { all } } else if send { Deliver::Send } else { Deliver::None };
            build(&file, target, output, print, deliver, false)
        }
        Command::Send { items } => match read_items(&items) {
            Ok(list) => send(&list),
            Err(e) => fail(&e),
        },
        Command::Place { items, no_replace, all } => match read_items(&items) {
            Ok(list) => place(&list, &items, &items.display().to_string(), !no_replace, all),
            Err(e) => fail(&e),
        },
        Command::Watch { file, all } => watch(&file, all),
    }
}

#[derive(Clone, Copy)]
enum Deliver {
    None,
    Send,
    Place { all: bool },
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

/// The templates flang last placed from one template item list, so only
/// changed ones are placed again, and lines whose template is gone from the
/// list are removed. Kept per list (`main.df.json`) in the user's cache
/// directory; the mod still places an "unchanged" template whose line is
/// missing from the plot. Each entry: label -> {data, sign0, sign1}.
struct PlacedCache {
    path: Option<PathBuf>,
    placed: serde_json::Map<String, Json>,
}

impl PlacedCache {
    fn load(items_path: &Path) -> PlacedCache {
        let path = dirs::cache_dir().map(|dir| {
            let full = std::fs::canonicalize(items_path).unwrap_or_else(|_| items_path.to_path_buf());
            let name: String = full.to_string_lossy().chars().map(|c| if c.is_alphanumeric() || c == '.' { c } else { '_' }).collect();
            dir.join("flang").join("placed").join(name + ".json")
        });
        let placed = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str::<Json>(&t).ok())
            .and_then(|j| j.as_object().cloned())
            .unwrap_or_default();
        PlacedCache { path, placed }
    }

    fn unchanged(&self, label: &str, data: &str) -> bool {
        self.placed.get(label).and_then(|e| e["data"].as_str()) == Some(data)
    }

    fn record(&mut self, label: &str, placed: &Placed) {
        let entry = serde_json::json!({ "data": placed.data, "sign0": placed.sign0, "sign1": placed.sign1 });
        self.placed.insert(label.to_string(), entry);
    }

    fn forget(&mut self, label: &str) {
        self.placed.remove(label);
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, serde_json::to_string(&self.placed).unwrap());
    }
}

/// What the cache remembers of a placed template.
struct Placed {
    data: String,
    sign0: String,
    sign1: String,
}

/// A placement request for the flang-link mod, and how many of its templates
/// changed or are to be removed.
struct PlaceRequest {
    json: Json,
    changed: usize,
    /// Each template by label, to record in the cache once placed.
    templates: std::collections::HashMap<String, Placed>,
}

fn place_request(items: &[Json], source: &str, replace: bool, cache: &PlacedCache, all: bool) -> Result<PlaceRequest, String> {
    let mut templates = Vec::new();
    let mut changed = 0;
    let mut by_label = std::collections::HashMap::new();
    for item in items {
        let (Some(label), Some(display), Some(data), Some(sign0), Some(sign1)) = (
            item["name"].as_str(),
            item["display_name"].as_str(),
            item["template_data"].as_str(),
            item["sign0"].as_str(),
            item["sign1"].as_str(),
        ) else {
            return Err("template item list is from an older flang; rebuild it".into());
        };
        let skip = !all && cache.unchanged(label, data);
        if !skip {
            changed += 1;
        }
        by_label.insert(label.to_string(), Placed { data: data.into(), sign0: sign0.into(), sign1: sign1.into() });
        templates.push(serde_json::json!({
            "label": label, "display_name": display, "template_data": data, "sign0": sign0, "sign1": sign1,
            "skip_if_present": skip,
        }));
    }
    // Lines flang placed whose template is gone: a deleted function or event.
    let mut remove = Vec::new();
    if replace {
        for (label, entry) in &cache.placed {
            if by_label.contains_key(label) {
                continue;
            }
            if let (Some(sign0), Some(sign1)) = (entry["sign0"].as_str(), entry["sign1"].as_str()) {
                remove.push(serde_json::json!({ "label": label, "sign0": sign0, "sign1": sign1 }));
            }
        }
    }
    changed += remove.len();
    let json = serde_json::json!({ "type": "place", "source": source, "replace": replace, "templates": templates, "remove": remove });
    Ok(PlaceRequest { json, changed, templates: by_label })
}

enum Step {
    Continue,
    Done,
    Failed(String),
}

/// Print one event of a placement and record what it placed.
fn place_event(event: &Json, request: &PlaceRequest, cache: &mut PlacedCache) -> Step {
    match event["event"].as_str().unwrap_or("") {
        "progress" => println!("  {}", event["message"].as_str().unwrap_or("")),
        "placed" => {
            let label = event["label"].as_str().unwrap_or("");
            println!(
                "  {} {:<24} at {}, {}, {}",
                if event["replaced"].as_bool() == Some(true) { "replaced" } else { "placed  " },
                label,
                event["x"],
                event["y"],
                event["z"],
            );
            if let Some(placed) = request.templates.get(label) {
                cache.record(label, placed);
                cache.save();
            }
        }
        "removed" => {
            let label = event["label"].as_str().unwrap_or("");
            if event["missing"].as_bool() == Some(true) {
                println!("  gone     {label:<24} (its line was already removed)");
            } else {
                println!("  removed  {:<24} at {}, {}, {}", label, event["x"], event["y"], event["z"]);
            }
            cache.forget(label);
            cache.save();
        }
        "done" => {
            println!(
                "done: {} placed, {} replaced, {} removed, {} unchanged",
                event["placed"], event["replaced"], event["removed"], event["unchanged"]
            );
            return Step::Done;
        }
        "error" => return Step::Failed(event["message"].as_str().unwrap_or("flang-link reported an error").to_string()),
        "stopped" => return Step::Failed(event["message"].as_str().unwrap_or("stopped").to_string()),
        _ => {}
    }
    Step::Continue
}

fn connect_link() -> Result<std::net::TcpStream, String> {
    std::net::TcpStream::connect(("127.0.0.1", LINK_PORT)).map_err(|e| {
        format!("cannot reach the flang-link mod on port {LINK_PORT} ({e}); start Minecraft with mod/build/libs/flang-link-*.jar installed")
    })
}

/// Ask the flang-link mod to place the templates, printing its progress.
fn place(items: &[Json], items_path: &Path, source: &str, replace: bool, all: bool) -> ExitCode {
    use std::io::{BufRead, BufReader, Write};
    let mut cache = PlacedCache::load(items_path);
    let request = match place_request(items, source, replace, &cache, all) {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    let mut stream = match connect_link() {
        Ok(s) => s,
        Err(e) => return fail(&e),
    };
    if let Err(e) = writeln!(stream, "{}", request.json) {
        return fail(&format!("flang-link connection failed: {e}"));
    }
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        let Ok(event) = serde_json::from_str::<Json>(&line) else { continue };
        match place_event(&event, &request, &mut cache) {
            Step::Continue => {}
            Step::Done => return ExitCode::SUCCESS,
            Step::Failed(e) => return fail(&e),
        }
    }
    fail("flang-link closed the connection before finishing")
}

enum WatchMsg {
    Changed,
    Link(Json),
    Closed,
}

/// Rebuild on every change to a `.fl` file in FILE's folder and place the
/// changed templates over one connection to the flang-link mod, which shows
/// the status in game.
fn watch(file: &Path, all: bool) -> ExitCode {
    use std::io::{BufRead, BufReader, Write};
    use std::sync::mpsc;
    let output = file.with_extension("df.json");
    let source = file.display().to_string();
    let mut stream = match connect_link() {
        Ok(s) => s,
        Err(e) => return fail(&e),
    };
    if let Err(e) = writeln!(stream, "{}", serde_json::json!({ "type": "watch", "source": source })) {
        return fail(&format!("flang-link connection failed: {e}"));
    }
    let (tx, rx) = mpsc::channel();
    let reader = match stream.try_clone() {
        Ok(s) => s,
        Err(e) => return fail(&format!("flang-link connection failed: {e}")),
    };
    let link_tx = tx.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines() {
            let Ok(line) = line else { break };
            if let Ok(event) = serde_json::from_str::<Json>(&line) {
                let _ = link_tx.send(WatchMsg::Link(event));
            }
        }
        let _ = link_tx.send(WatchMsg::Closed);
    });

    println!("waiting for approval in game (/flang accept)");
    loop {
        match rx.recv() {
            Ok(WatchMsg::Link(e)) if e["event"] == "watching" => break,
            Ok(WatchMsg::Link(e)) if e["event"] == "stopped" => {
                return fail(&format!("flang watch was not started: {}", e["message"].as_str().unwrap_or("")));
            }
            Ok(WatchMsg::Link(e)) if e["event"] == "progress" => println!("  {}", e["message"].as_str().unwrap_or("")),
            Ok(WatchMsg::Closed) | Err(_) => return fail("flang-link closed the connection"),
            _ => {}
        }
    }

    let folder = match file.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let change_tx = tx.clone();
    let debouncer = notify_debouncer_mini::new_debouncer(std::time::Duration::from_millis(200), move |batch: notify_debouncer_mini::DebounceEventResult| {
        let relevant = match batch {
            Ok(notify_debouncer_mini::DebouncedEventBatch::Events(events)) => {
                events.iter().any(|e| e.path.extension().is_some_and(|x| x == "fl"))
            }
            Ok(_) => true,
            Err(_) => false,
        };
        if relevant {
            let _ = change_tx.send(WatchMsg::Changed);
        }
    });
    let mut debouncer = match debouncer {
        Ok(d) => d,
        Err(e) => return fail(&format!("cannot watch for file changes: {e}")),
    };
    if let Err(e) = debouncer.watcher().watch(&folder, notify_debouncer_mini::notify::RecursiveMode::Recursive) {
        return fail(&format!("cannot watch `{}`: {e}", folder.display()));
    }
    println!("watching {} for changes; stop with Ctrl-C or /flang stop in game", folder.display());

    let status = |stream: &mut std::net::TcpStream, text: &str, error: bool| {
        let _ = writeln!(stream, "{}", serde_json::json!({ "type": "status", "text": text, "error": error }));
    };
    let mut cache = PlacedCache::load(&output);
    let mut first = true;
    loop {
        println!("\nbuilding {source}");
        match compile_items(file, &output, false) {
            None => status(&mut stream, "build failed: see the terminal", true),
            Some(items) => match place_request(&items, &source, true, &cache, all && first) {
                Err(e) => {
                    eprintln!("error: {e}");
                    status(&mut stream, "could not place: see the terminal", true);
                }
                // After the first round (which checks every line is on the plot),
                // nothing to do unless something changed.
                Ok(request) if request.changed == 0 && !first => {
                    println!("no template changed");
                    status(&mut stream, "up to date", false);
                }
                Ok(request) => {
                    status(&mut stream, &format!("placing {} change(s)", request.changed), false);
                    if let Err(e) = writeln!(stream, "{}", request.json) {
                        return fail(&format!("flang-link connection failed: {e}"));
                    }
                    loop {
                        match rx.recv() {
                            // Picked up after this placement.
                            Ok(WatchMsg::Changed) => {}
                            Ok(WatchMsg::Link(e)) if e["event"] == "stopped" => {
                                println!("flang watch stopped in game");
                                return ExitCode::SUCCESS;
                            }
                            Ok(WatchMsg::Link(e)) => match place_event(&e, &request, &mut cache) {
                                Step::Continue => {}
                                Step::Done => {
                                    let text = format!(
                                        "up to date: placed {}, replaced {}, removed {}",
                                        e["placed"].as_u64().unwrap_or(0),
                                        e["replaced"].as_u64().unwrap_or(0),
                                        e["removed"].as_u64().unwrap_or(0)
                                    );
                                    status(&mut stream, &text, false);
                                    break;
                                }
                                Step::Failed(msg) => {
                                    eprintln!("error: {msg}");
                                    status(&mut stream, "placing failed: see the terminal", true);
                                    break;
                                }
                            },
                            Ok(WatchMsg::Closed) | Err(_) => return fail("flang-link closed the connection"),
                        }
                    }
                }
            },
        }
        first = false;
        // Wait for the next change.
        loop {
            match rx.recv() {
                Ok(WatchMsg::Changed) => break,
                Ok(WatchMsg::Link(e)) if e["event"] == "stopped" => {
                    println!("flang watch stopped in game");
                    return ExitCode::SUCCESS;
                }
                Ok(WatchMsg::Link(_)) => {}
                Ok(WatchMsg::Closed) | Err(_) => return fail("flang-link closed the connection"),
            }
        }
        // Several saves at once are one rebuild.
        while let Ok(WatchMsg::Changed) = rx.recv_timeout(std::time::Duration::from_millis(100)) {}
    }
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("error: {msg}");
    ExitCode::FAILURE
}

fn build(file: &Path, target: Target, output: Option<PathBuf>, print: bool, deliver: Deliver, check_only: bool) -> ExitCode {
    if let Target::Pc = target {
        return fail("the PC backend is not part of this DiamondFire MVP yet; use `--target df`");
    }
    if check_only {
        let Some(compiler) = compile(file) else { return ExitCode::FAILURE };
        println!("ok: {} code line(s)", compiler.lines.len());
        return ExitCode::SUCCESS;
    }
    let output = output.unwrap_or_else(|| file.with_extension("df.json"));
    let Some(items) = compile_items(file, &output, print) else { return ExitCode::FAILURE };
    match deliver {
        Deliver::Send => send(&items),
        Deliver::Place { all } => place(&items, &output, &file.display().to_string(), true, all),
        Deliver::None => ExitCode::SUCCESS,
    }
}

/// Compile FILE, printing its warnings and errors.
fn compile(file: &Path) -> Option<flang::Compiler> {
    match flang::compile_df(file) {
        Ok(c) => {
            for w in &c.warnings {
                eprint!("{}", w.render(&c.sources));
            }
            Some(c)
        }
        Err((c, diag)) => {
            for w in &c.warnings {
                eprint!("{}", w.render(&c.sources));
            }
            eprint!("{}", diag.render(&c.sources));
            None
        }
    }
}

/// Compile FILE and write its template items to OUTPUT, listing each line.
fn compile_items(file: &Path, output: &Path, print: bool) -> Option<Vec<Json>> {
    let compiler = compile(file)?;
    let items: Vec<Json> = compiler.lines.iter().map(template_item).collect();
    if let Err(e) = std::fs::write(output, serde_json::to_string_pretty(&items).unwrap() + "\n") {
        eprintln!("error: cannot write `{}`: {e}", output.display());
        return None;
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
    Some(items)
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
