//! Language server for flang.
//!
//! Every request re-runs the compiler's staged analysis (`flang::analyze`) on
//! the root file that reaches the document, with open editor buffers used in
//! place of the disk. Analysis evaluates the program the same way a build
//! does, so hovers show the types and compile-time values the compiler saw.

mod text;

mod dfir;
mod signature;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use flang::Analysis;
use flang::df::ir::{LineKind, block_count, pretty};
use flang::df::split;
use flang::ast::{ExprKind, Item};
use flang::sema::{COMPLETION_SENTINEL, Completion, CompletionKind as CK, INSTANCE_COMPLETION_SENTINEL};
use flang::source::{Diag, FileId, SourceMap, Span};
use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument, DidSaveTextDocument, Notification as _,
    PublishDiagnostics,
};
use lsp_types::request::{
    CodeActionRequest, CodeLensRequest, Completion as CompletionRequest, DocumentSymbolRequest, ExecuteCommand,
    GotoDefinition, HoverRequest, InlayHintRequest, PrepareRenameRequest, References, Rename, Request as _,
    ShowDocument, SignatureHelpRequest,
};
use lsp_types::*;
use text::{offset_to_position, path_to_uri, position_to_offset, uri_to_path};

const KEYWORDS: &[&str] = &[
    "fn", "comp", "inline", "let", "mut", "if", "else", "while", "for", "in", "break", "continue", "return", "match",
    "struct", "union", "enum", "trait", "impl", "true", "false", "Self",
];

const BUILTINS: &[(&str, &str)] = &[
    ("import", "@import(\"df\") — load a file or the DiamondFire standard library"),
    ("if", "@if cond { } else { } — compile-time conditional; only the chosen branch is checked"),
    ("for", "@for x in list { } — compile-time loop: the body once per element (or `0..n`)"),
    ("compile_error", "@compile_error(\"message\") — stop compilation with an error"),
    ("compile_log", "@compile_log(value) — print a value during compilation"),
    ("type_name", "@type_name(T) — the name of a type as a `str`"),
    ("read_file", "@read_file(\"path\") — file contents as a compile-time `str`"),
    ("env", "@env(\"NAME\") — an environment variable at compile time"),
    ("dfir", "@dfir block \"Action\" [target \"T\"] [not] [args(..)] [tags(..)] — emit one DF code block"),
    ("var", "@var(T, \"name\", \"scope\") — a DF variable place; scope is game, save, local or line"),
    ("num", "@num(x) — convert to `DfNum`"),
    ("df_raw", "@df_raw(n) — the `DfNum` whose raw 64-bit value is `n` (thousandths)"),
    ("styled", "@styled(text) — styled-text (MiniMessage) value"),
    ("loc", "@loc(x, y, z) — location value"),
    ("vec", "@vec(x, y, z) — vector value"),
    ("sound", "@sound(\"id\") — sound value"),
    ("item", "@item(\"id\") — item value"),
    ("particle", "@particle(\"id\", amount, spread_h, spread_v, \"key\", value, ...) — particle effect (std: df.particles)"),
    ("potion", "@potion(\"id\", ticks, amplifier) — potion effect (std: df.potion)"),
    ("reinterpret", "@reinterpret(T, value) — change a DF value's static type"),
    ("out", "@out(T) — output slot of a `@dfir` action"),
];

fn main() -> Result<(), Box<dyn Error + Sync + Send>> {
    let (connection, io_threads) = Connection::stdio();
    let capabilities = ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Options(TextDocumentSyncOptions {
            open_close: Some(true),
            change: Some(TextDocumentSyncKind::FULL),
            save: Some(TextDocumentSyncSaveOptions::Supported(true)),
            ..Default::default()
        })),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),
        rename_provider: Some(OneOf::Right(RenameOptions { prepare_provider: Some(true), work_done_progress_options: Default::default() })),
        document_symbol_provider: Some(OneOf::Left(true)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".into(), "@".into(), "\"".into()]),
            ..Default::default()
        }),
        signature_help_provider: Some(SignatureHelpOptions {
            trigger_characters: Some(vec!["(".into(), ",".into()]),
            retrigger_characters: None,
            work_done_progress_options: Default::default(),
        }),
        inlay_hint_provider: Some(OneOf::Left(true)),
        code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
        code_lens_provider: Some(CodeLensOptions { resolve_provider: Some(false) }),
        execute_command_provider: Some(ExecuteCommandOptions {
            commands: vec![SHOW_DF_CODE.into()],
            work_done_progress_options: Default::default(),
        }),
        ..Default::default()
    };
    let init = connection.initialize(serde_json::to_value(capabilities)?)?;
    let init: InitializeParams = serde_json::from_value(init)?;
    #[allow(deprecated)]
    let workspace = init
        .workspace_folders
        .as_ref()
        .and_then(|f| f.first())
        .and_then(|f| uri_to_path(&f.uri))
        .or_else(|| init.root_uri.as_ref().and_then(uri_to_path));
    let mut server = Server::new(connection, workspace);
    server.run()?;
    // The writer thread ends only once every sender is dropped.
    drop(server);
    io_threads.join()?;
    Ok(())
}

/// Command behind the block-count code lenses: open a line's generated code.
const SHOW_DF_CODE: &str = "flang.showDfCode";
/// Lines longer than this are flagged (matches `flang build`).
/// Quiet time after an edit before diagnostics are recomputed.
const DEBOUNCE: Duration = Duration::from_millis(250);

struct Server {
    conn: Connection,
    workspace: Option<PathBuf>,
    std_path: Option<PathBuf>,
    /// Open documents by canonical path.
    docs: HashMap<PathBuf, String>,
    /// Files we last published diagnostics for, so they can be cleared.
    published: HashSet<PathBuf>,
    /// Bumped on every document change; cached results from older
    /// generations are stale.
    generation: u64,
    analyses: RefCell<HashMap<PathBuf, (u64, Rc<Analysis>)>>,
    roots: RefCell<HashMap<PathBuf, (u64, PathBuf)>>,
    /// Edited documents whose diagnostics are waiting for the debounce.
    dirty: HashSet<PathBuf>,
    next_request: std::cell::Cell<i32>,
}

impl Server {
    fn new(conn: Connection, workspace: Option<PathBuf>) -> Server {
        Server {
            conn,
            workspace,
            std_path: write_std(),
            docs: HashMap::new(),
            published: HashSet::new(),
            generation: 0,
            analyses: RefCell::default(),
            roots: RefCell::default(),
            dirty: HashSet::new(),
            next_request: std::cell::Cell::new(0),
        }
    }

    fn run(&mut self) -> Result<(), Box<dyn Error + Sync + Send>> {
        loop {
            let msg = if self.dirty.is_empty() {
                match self.conn.receiver.recv() {
                    Ok(m) => m,
                    Err(_) => break,
                }
            } else {
                match self.conn.receiver.recv_timeout(DEBOUNCE) {
                    Ok(m) => m,
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                        self.flush();
                        continue;
                    }
                    Err(_) => break,
                }
            };
            match msg {
                Message::Request(req) => {
                    if self.conn.handle_shutdown(&req)? {
                        return Ok(());
                    }
                    self.request(req);
                }
                Message::Notification(n) => self.notification(n),
                Message::Response(_) => {}
            }
        }
        Ok(())
    }

    /// Publish diagnostics for edited documents, once per root file.
    fn flush(&mut self) {
        let dirty: Vec<PathBuf> = self.dirty.drain().collect();
        let mut done = HashSet::new();
        for path in dirty {
            if done.insert(self.root_for(&path)) {
                self.publish(&path);
            }
        }
    }

    fn changed(&mut self) {
        self.generation += 1;
    }

    fn notification(&mut self, n: Notification) {
        match n.method.as_str() {
            DidOpenTextDocument::METHOD => {
                let Ok(p) = serde_json::from_value::<DidOpenTextDocumentParams>(n.params) else { return };
                if let Some(path) = canonical(&p.text_document.uri) {
                    self.docs.insert(path.clone(), p.text_document.text);
                    self.changed();
                    self.publish(&path);
                }
            }
            DidChangeTextDocument::METHOD => {
                let Ok(p) = serde_json::from_value::<DidChangeTextDocumentParams>(n.params) else { return };
                if let (Some(path), Some(change)) = (canonical(&p.text_document.uri), p.content_changes.into_iter().last()) {
                    self.docs.insert(path.clone(), change.text);
                    self.changed();
                    self.dirty.insert(path);
                }
            }
            DidSaveTextDocument::METHOD => {
                let Ok(p) = serde_json::from_value::<DidSaveTextDocumentParams>(n.params) else { return };
                if let Some(path) = canonical(&p.text_document.uri) {
                    self.changed();
                    self.dirty.remove(&path);
                    self.publish(&path);
                }
            }
            DidCloseTextDocument::METHOD => {
                let Ok(p) = serde_json::from_value::<DidCloseTextDocumentParams>(n.params) else { return };
                if let Some(path) = canonical(&p.text_document.uri) {
                    self.docs.remove(&path);
                    self.dirty.remove(&path);
                    self.changed();
                }
            }
            _ => {}
        }
    }

    fn request(&mut self, req: Request) {
        let id = req.id.clone();
        let result = match req.method.as_str() {
            HoverRequest::METHOD => parse(req).map(|p: HoverParams| json(self.hover(p.text_document_position_params))),
            GotoDefinition::METHOD => {
                parse(req).map(|p: GotoDefinitionParams| json(self.definition(p.text_document_position_params)))
            }
            References::METHOD => parse(req).map(|p: ReferenceParams| json(self.references(p))),
            PrepareRenameRequest::METHOD => parse(req).map(|p: TextDocumentPositionParams| json(self.prepare_rename(&p))),
            Rename::METHOD => match parse(req).map(|p: RenameParams| self.rename(p)) {
                Some(Err(msg)) => {
                    self.respond_err(id, lsp_server::ErrorCode::InvalidRequest as i32, &msg);
                    return;
                }
                other => other.map(|r| json(r.ok())),
            },
            DocumentSymbolRequest::METHOD => parse(req).map(|p: DocumentSymbolParams| json(self.symbols(p))),
            CompletionRequest::METHOD => parse(req).map(|p: CompletionParams| json(self.completion(p))),
            SignatureHelpRequest::METHOD => parse(req).map(|p: SignatureHelpParams| json(self.signature_help(p))),
            InlayHintRequest::METHOD => parse(req).map(|p: InlayHintParams| json(self.inlay_hints(p))),
            CodeActionRequest::METHOD => parse(req).map(|p: CodeActionParams| json(self.code_actions(p))),
            CodeLensRequest::METHOD => parse(req).map(|p: CodeLensParams| json(self.code_lenses(p))),
            ExecuteCommand::METHOD => parse(req).map(|p: ExecuteCommandParams| json(self.execute_command(p))),
            _ => {
                self.respond_err(id, lsp_server::ErrorCode::MethodNotFound as i32, "unsupported request");
                return;
            }
        };
        match result {
            Some(v) => {
                let _ = self.conn.sender.send(Message::Response(Response::new_ok(id, v)));
            }
            None => self.respond_err(id, lsp_server::ErrorCode::InvalidParams as i32, "invalid parameters"),
        }
    }

    fn respond_err(&self, id: RequestId, code: i32, msg: &str) {
        let _ = self.conn.sender.send(Message::Response(Response::new_err(id, code, msg.into())));
    }

    // ---- analysis ----------------------------------------------------------

    /// The file whose build reaches `path`: the nearest `.fl` file with a
    /// `build` entry that loads it, or `path` itself.
    fn root_for(&self, path: &Path) -> PathBuf {
        if let Some((generation, root)) = self.roots.borrow().get(path)
            && *generation == self.generation
        {
            return root.clone();
        }
        let root = self.find_root(path);
        self.roots.borrow_mut().insert(path.to_owned(), (self.generation, root.clone()));
        root
    }

    fn find_root(&self, path: &Path) -> PathBuf {
        if has_build(&self.text_of(path)) {
            return path.to_owned();
        }
        let mut dir = path.parent();
        while let Some(d) = dir {
            let mut candidates: Vec<PathBuf> = std::fs::read_dir(d)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "fl") && p != path)
                .filter(|p| has_build(&self.text_of(p)))
                .collect();
            candidates.sort();
            for c in candidates {
                let a = self.analyze(&c, None);
                if a.compiler.sources.files.iter().any(|f| f.path.as_deref() == Some(path)) {
                    return c;
                }
            }
            if self.workspace.as_deref().is_none_or(|w| d == w || !d.starts_with(w)) {
                break;
            }
            dir = d.parent();
        }
        path.to_owned()
    }

    fn text_of(&self, path: &Path) -> String {
        self.docs.get(path).cloned().or_else(|| std::fs::read_to_string(path).ok()).unwrap_or_default()
    }

    /// Analyze `root` with open documents overlaid; without `replace` the
    /// result is cached until the next document change.
    fn analyze(&self, root: &Path, replace: Option<(&Path, String)>) -> Rc<Analysis> {
        let mut overlays = self.docs.clone();
        let Some((p, text)) = replace else {
            if let Some((generation, a)) = self.analyses.borrow().get(root)
                && *generation == self.generation
            {
                return a.clone();
            }
            let a = Rc::new(flang::analyze(root, overlays, self.std_path.clone()));
            self.analyses.borrow_mut().insert(root.to_owned(), (self.generation, a.clone()));
            return a;
        };
        overlays.insert(p.to_owned(), text);
        Rc::new(flang::analyze(root, overlays, self.std_path.clone()))
    }

    fn analyze_doc(&self, path: &Path) -> Rc<Analysis> {
        self.analyze(&self.root_for(path), None)
    }

    fn publish(&mut self, path: &Path) {
        let root = self.root_for(path);
        let analysis = self.analyze(&root, None);
        let sources = &analysis.compiler.sources;
        let mut by_file: HashMap<PathBuf, Vec<Diagnostic>> = HashMap::new();
        for d in &analysis.diags {
            for (file, diag) in to_lsp(d, sources, &root, self.std_path.as_deref()) {
                by_file.entry(file).or_default().push(diag);
            }
        }
        let mut files: HashSet<PathBuf> = by_file.keys().cloned().collect();
        files.extend(self.published.drain());
        files.extend(sources.files.iter().filter_map(|f| f.path.clone()).filter(|p| self.docs.contains_key(p)));
        for file in files {
            let diagnostics = by_file.remove(&file).unwrap_or_default();
            if !diagnostics.is_empty() {
                self.published.insert(file.clone());
            }
            let params = PublishDiagnosticsParams { uri: path_to_uri(&file), diagnostics, version: None };
            let _ = self.conn.sender.send(Message::Notification(Notification::new(PublishDiagnostics::METHOD.into(), params)));
        }
    }

    // ---- requests ----------------------------------------------------------

    fn locate(&self, pos: &TextDocumentPositionParams) -> Option<(PathBuf, Rc<Analysis>, FileId, u32)> {
        let path = canonical(&pos.text_document.uri)?;
        let analysis = self.analyze_doc(&path);
        let file = file_id(&analysis.compiler.sources, &path)?;
        let text = &analysis.compiler.sources.get(file).text;
        let offset = position_to_offset(text, pos.position) as u32;
        Some((path, analysis, file, offset))
    }

    fn hover(&self, pos: TextDocumentPositionParams) -> Option<Hover> {
        if let Some(path) = canonical(&pos.text_document.uri) {
            let text = self.text_of(&path);
            let offset = position_to_offset(&text, pos.position);
            if let Some((docs, lo, hi)) = dfir::hover(&text, offset) {
                let range = Range::new(offset_to_position(&text, lo), offset_to_position(&text, hi));
                return Some(Hover {
                    contents: HoverContents::Markup(MarkupContent { kind: MarkupKind::Markdown, value: docs }),
                    range: Some(range),
                });
            }
        }
        let (_, a, file, offset) = self.locate(&pos)?;
        let c = &a.compiler;
        let inside = |s: &Span| s.file == file && s.lo <= offset && offset <= s.hi;
        // The definition this position names, or the definition it is.
        let def = c
            .refs
            .iter()
            .find(|(u, _)| inside(u))
            .map(|(_, d)| *d)
            .or_else(|| c.refs.iter().find(|(_, d)| inside(d)).map(|(_, d)| *d));
        let span_here = c.refs.iter().find(|(u, _)| inside(u)).map(|(u, _)| *u).or(def.filter(inside));
        let mut types: Vec<&str> = Vec::new();
        let mut best: Option<Span> = None;
        for (s, t) in &c.hovers {
            if t.is_empty() {
                continue;
            }
            let hit = inside(s) || def.is_some_and(|d| c.refs.iter().any(|(u, dd)| *dd == d && u == s) && inside(&d));
            if !hit {
                continue;
            }
            match best {
                Some(b) if (s.hi - s.lo) > (b.hi - b.lo) => continue,
                Some(b) if (s.hi - s.lo) < (b.hi - b.lo) => types.clear(),
                _ => {}
            }
            best = Some(*s);
            if !types.contains(&t.as_str()) {
                types.push(t);
            }
        }
        let mut parts = Vec::new();
        if let Some(d) = def {
            let text = &c.sources.get(d.file).text;
            parts.push(format!("```flang\n{}\n```", definition_line(text, d)));
            let docs = doc_comment(text, d);
            if !docs.is_empty() {
                parts.push(docs);
            }
        }
        if !types.is_empty() {
            let list: Vec<String> = types.iter().take(4).map(|t| t.to_string()).collect();
            let more = if types.len() > 4 { format!(" (+{} more specializations)", types.len() - 4) } else { String::new() };
            parts.push(format!("{}{more}", list.join("  \n")));
        }
        if parts.is_empty() {
            return None;
        }
        let range = span_here.or(best).map(|s| span_range(&c.sources, s));
        Some(Hover { contents: HoverContents::Markup(MarkupContent { kind: MarkupKind::Markdown, value: parts.join("\n\n---\n\n") }), range })
    }

    fn definition(&self, pos: TextDocumentPositionParams) -> Option<GotoDefinitionResponse> {
        let (_, a, file, offset) = self.locate(&pos)?;
        let c = &a.compiler;
        let def = c.refs.iter().find(|(u, _)| u.file == file && u.lo <= offset && offset <= u.hi)?.1;
        Some(GotoDefinitionResponse::Scalar(location(&c.sources, def)?))
    }

    fn references(&self, p: ReferenceParams) -> Option<Vec<Location>> {
        let (_, a, file, offset) = self.locate(&p.text_document_position)?;
        let c = &a.compiler;
        let inside = |s: &Span| s.file == file && s.lo <= offset && offset <= s.hi;
        let def = c.refs.iter().find(|(u, d)| inside(u) || inside(d))?.1;
        let mut spans: Vec<Span> = c.refs.iter().filter(|(_, d)| *d == def).map(|(u, _)| *u).collect();
        if p.context.include_declaration {
            spans.push(def);
        }
        let mut seen = HashSet::new();
        spans.retain(|s| seen.insert(*s));
        Some(spans.into_iter().filter_map(|s| location(&c.sources, s)).collect())
    }

    /// The declaration at `pos` and every use of it whose text is its name:
    /// what a rename changes. `Err` explains why it can't be renamed.
    fn rename_targets(&self, pos: &TextDocumentPositionParams) -> Result<(String, Vec<Span>, Span), String> {
        let (_, a, file, offset) = self.locate(pos).ok_or("nothing to rename here")?;
        let c = &a.compiler;
        let inside = |s: &Span| s.file == file && s.lo <= offset && offset <= s.hi;
        let (used, def) = *c.refs.iter().find(|(u, d)| inside(u) || inside(d)).ok_or("nothing to rename here")?;
        let def_path = c.sources.get(def.file).path.clone();
        if def_path.is_none() || def_path.as_deref() == self.std_path.as_deref() {
            return Err("this name is declared in the standard library".into());
        }
        let text_of = |s: Span| c.sources.get(s.file).text[s.lo as usize..s.hi as usize].to_owned();
        let name = text_of(def);
        let at = if inside(&used) { used } else { def };
        let mut spans: Vec<Span> = c.refs.iter().filter(|(_, d)| *d == def).map(|(u, _)| *u).collect();
        spans.push(def);
        let mut seen = HashSet::new();
        // Only spans that are exactly the name; a use recorded over a wider
        // expression is left alone rather than rewritten wrongly.
        spans.retain(|s| seen.insert(*s) && text_of(*s) == name);
        Ok((name, spans, at))
    }

    fn prepare_rename(&self, pos: &TextDocumentPositionParams) -> Option<PrepareRenameResponse> {
        let (name, _, at) = self.rename_targets(pos).ok()?;
        let a = self.analyze_doc(&canonical(&pos.text_document.uri)?);
        Some(PrepareRenameResponse::RangeWithPlaceholder { range: span_range(&a.compiler.sources, at), placeholder: name })
    }

    fn rename(&self, p: RenameParams) -> Result<WorkspaceEdit, String> {
        let new = p.new_name.trim();
        let valid = new.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
            && new.chars().all(|c| c.is_alphanumeric() || c == '_')
            && !KEYWORDS.contains(&new);
        if !valid {
            return Err(format!("`{new}` is not a valid name"));
        }
        let (_, spans, _) = self.rename_targets(&p.text_document_position)?;
        let a = self.analyze_doc(&canonical(&p.text_document_position.text_document.uri).ok_or("unknown document")?);
        let c = &a.compiler;
        let mut changes: HashMap<Uri, Vec<TextEdit>> = HashMap::new();
        for s in spans {
            let Some(path) = c.sources.get(s.file).path.clone() else { continue };
            changes.entry(path_to_uri(&path)).or_default().push(TextEdit { range: span_range(&c.sources, s), new_text: new.to_owned() });
        }
        Ok(WorkspaceEdit { changes: Some(changes), ..Default::default() })
    }

    fn symbols(&self, p: DocumentSymbolParams) -> Option<DocumentSymbolResponse> {
        let path = canonical(&p.text_document.uri)?;
        let text = self.text_of(&path);
        let mut sources = SourceMap::default();
        let file = sources.add(path.display().to_string(), Some(path), text.clone());
        let ast = flang::parser::parse_file(file, &text).ok()?;
        let symbols = ast.items.iter().map(|i| item_symbol(i, &sources)).collect();
        Some(DocumentSymbolResponse::Nested(symbols))
    }

    fn completion(&self, p: CompletionParams) -> Option<CompletionResponse> {
        let pos = &p.text_document_position;
        let path = canonical(&pos.text_document.uri)?;
        let text = self.text_of(&path);
        let offset = position_to_offset(&text, pos.position);
        if let Some(items) = dfir::complete(&text, offset) {
            return Some(CompletionResponse::Array(items));
        }
        let start = text[..offset].rfind(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(0, |i| i + 1);
        let before = text[..start].chars().next_back();
        if before == Some('@') {
            let items = BUILTINS
                .iter()
                .map(|(name, doc)| CompletionItem {
                    label: name.to_string(),
                    kind: Some(CompletionItemKind::KEYWORD),
                    detail: Some(doc.to_string()),
                    ..Default::default()
                })
                .collect();
            return Some(CompletionResponse::Array(items));
        }
        let member = before == Some('.');
        let end = offset + text[offset..].find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(text.len() - offset);
        let root = self.root_for(&path);
        let mut items: Vec<CompletionItem> = Vec::new();
        let mut seen = HashSet::new();
        let mut push = |items: &mut Vec<CompletionItem>, mut item: CompletionItem, rank: char| {
            if seen.insert(item.label.clone()) {
                item.sort_text = Some(format!("{rank}{}", item.label));
                items.push(item);
            }
        };

        // 0. Where a struct literal's field name goes: the fields still to set.
        if !member && let Some(type_path) = struct_literal_path(&text[..start]) {
            let rank = |items: &mut Vec<CompletionItem>, list: &[flang::sema::Completion], sources: &SourceMap| {
                for (i, c) in list.iter().enumerate() {
                    let mut item = completion_item(c, sources);
                    item.sort_text = Some(format!("{i:04}"));
                    items.push(item);
                }
            };
            // `,` when fields follow the cursor (`Name {| a = 1 }`); `}` or
            // `};` when the literal is not closed yet.
            // A `comp` being written may lack the `;` after its `}`.
            let rest = &text[end..];
            let close = {
                let mut depth = 0i32;
                rest.char_indices().find_map(|(i, c)| {
                    match c {
                        '{' | '(' | '[' => depth += 1,
                        '}' | ')' | ']' if depth > 0 => depth -= 1,
                        '}' => return Some(i + 1),
                        _ => {}
                    }
                    None
                })
            };
            let closed = close.map(|i| format!("{};{}", &rest[..i], &rest[i..]));
            let mut variants: Vec<String> = Vec::new();
            for suffix in ["", ","] {
                variants.push(format!("{}{COMPLETION_SENTINEL} = 0{suffix}{rest}", &text[..start]));
                if let Some(closed) = &closed {
                    variants.push(format!("{}{COMPLETION_SENTINEL} = 0{suffix}{closed}", &text[..start]));
                }
            }
            for suffix in [" }", " };"] {
                variants.push(format!("{}{COMPLETION_SENTINEL} = 0{suffix}{rest}", &text[..start]));
            }
            for patched in variants {
                if flang::parser::parse_file(FileId(0), &patched).is_err() {
                    continue;
                }
                let a = self.analyze(&root, Some((&path, patched.clone())));
                if let Some(list) = &a.compiler.completion
                    && list.iter().all(|c| c.kind == CK::FieldInit)
                {
                    let mut items = Vec::new();
                    rank(&mut items, list, &a.compiler.sources);
                    return Some(CompletionResponse::Array(items));
                }
                // Not reached by the analysis: build the literal in a probe.
                let probe = format!("{patched}\ncomp __flang_probe__ = {type_path} {{ {COMPLETION_SENTINEL} = 0 }};\n");
                let a = self.analyze(&root, Some((&path, probe)));
                if let Some(list) = &a.compiler.completion
                    && list.iter().all(|c| c.kind == CK::FieldInit)
                {
                    let mut items = Vec::new();
                    rank(&mut items, list, &a.compiler.sources);
                    return Some(CompletionResponse::Array(items));
                }
                break;
            }
        }

        // 1. Analyze with the sentinel at the cursor: exact when the analysis reaches it.
        let mut parsable = None;
        for suffix in ["", ";", " }"] {
            let patched = format!("{}{COMPLETION_SENTINEL}{suffix}{}", &text[..start], &text[end..]);
            if flang::parser::parse_file(FileId(0), &patched).is_err() {
                continue;
            }
            let a = self.analyze(&root, Some((&path, patched.clone())));
            parsable.get_or_insert(patched);
            if let Some(list) = &a.compiler.completion {
                for c in list {
                    push(&mut items, completion_item(c, &a.compiler.sources), '0');
                }
                if !member {
                    keywords(&mut items, &mut push);
                }
                return Some(CompletionResponse::Array(items));
            }
        }

        // 2. The cursor is in code the analysis did not reach, such as a
        //    function with `comp` parameters (Question 082). Offer names
        //    declared in enclosing blocks, then resolve file-scope names, or a
        //    receiver that is a path of file-scope names (`df.`), through a
        //    probe declaration appended to the file.
        let locals = scope_names(&text[..start]);
        if !member {
            for local in &locals {
                let detail = match &local.ty {
                    Some(t) => format!("{}: {t}", local.name),
                    None => "local".into(),
                };
                let item = CompletionItem { label: local.name.clone(), kind: Some(local.kind), detail: Some(detail), ..Default::default() };
                push(&mut items, item, '0');
            }
        }
        // A receiver is resolved at file scope, except that a local with a
        // written type (`p: df.Player`) completes as a value of that type.
        let receiver = if member {
            receiver_path(&text[..start - 1]).map(|path| {
                let (head, rest) = path.split_once('.').map_or((path.as_str(), None), |(h, r)| (h, Some(r)));
                match locals.iter().find(|l| l.name == head) {
                    Some(Local { ty: Some(t), .. }) if rest.is_none() => (t.clone(), INSTANCE_COMPLETION_SENTINEL),
                    // Untyped names (including file-scope `comp`s) resolve at file scope, if at all.
                    _ => (path.clone(), COMPLETION_SENTINEL),
                }
            })
        } else {
            Some((String::new(), COMPLETION_SENTINEL))
        };
        if let (Some(patched), Some((receiver, sentinel))) = (parsable, receiver) {
            let dot = if receiver.is_empty() { "" } else { "." };
            let probe = format!("{patched}\ncomp __flang_probe__ = {receiver}{dot}{sentinel};\n");
            let probe = if receiver.is_empty() { format!("{patched}\ncomp __flang_probe__ = {sentinel};\n") } else { probe };
            let a = self.analyze(&root, Some((&path, probe)));
            for c in a.compiler.completion.iter().flatten().filter(|c| c.label != "__flang_probe__") {
                push(&mut items, completion_item(c, &a.compiler.sources), '1');
            }
        }
        if !member {
            keywords(&mut items, &mut push);
        }
        Some(CompletionResponse::Array(items))
    }
}

impl Server {
    fn signature_help(&self, p: SignatureHelpParams) -> Option<SignatureHelp> {
        let pos = &p.text_document_position_params;
        let path = canonical(&pos.text_document.uri)?;
        let text = self.text_of(&path);
        let offset = position_to_offset(&text, pos.position);
        let call = signature::call_at(&text, offset)?;
        let root = self.root_for(&path);
        // While a call is being typed the file often does not parse (no `;`
        // yet, or no `)`): try finishing the line until it does.
        let eol = offset + text[offset..].find('\n').unwrap_or(text.len() - offset);
        let (head, line_rest, tail) = (&text[..offset], &text[offset..eol], &text[eol..]);
        let mut attempts: Vec<Option<String>> = vec![None];
        attempts.push(Some(format!("{head}{line_rest};{tail}")));
        for close in [")", ");", ") }", ");}"] {
            attempts.push(Some(format!("{head}{close}{line_rest}{tail}")));
            attempts.push(Some(format!("{head}{close}{tail}")));
        }
        for attempt in attempts {
            let a = match attempt {
                None => self.analyze(&root, None),
                Some(patched) => {
                    if flang::parser::parse_file(FileId(0), &patched).is_err() {
                        continue;
                    }
                    self.analyze(&root, Some((&path, patched)))
                }
            };
            let Some(file) = file_id(&a.compiler.sources, &path) else { continue };
            let def = a.compiler.refs.iter().find(|(u, _)| u.file == file && u.lo as usize == call.callee_lo).map(|(_, d)| *d);
            if let Some(def) = def {
                let dtext = &a.compiler.sources.get(def.file).text;
                return signature::build(dtext, def.lo as usize, &doc_comment(dtext, def), call.method, call.active);
            }
        }
        None
    }

    fn inlay_hints(&self, p: InlayHintParams) -> Option<Vec<InlayHint>> {
        let path = canonical(&p.text_document.uri)?;
        let a = self.analyze_doc(&path);
        let c = &a.compiler;
        let file = file_id(&c.sources, &path)?;
        let text = &c.sources.get(file).text;
        let (lo, hi) = (position_to_offset(text, p.range.start) as u32, position_to_offset(text, p.range.end) as u32);
        // A `let` in a generic or inline function can have a different type
        // per specialization; only show agreed types.
        let mut by_span: HashMap<Span, Option<&str>> = HashMap::new();
        for (span, ty) in &c.let_types {
            if span.file != file || span.hi < lo || span.lo > hi {
                continue;
            }
            by_span
                .entry(*span)
                .and_modify(|t| {
                    if *t != Some(ty.as_str()) {
                        *t = None;
                    }
                })
                .or_insert(Some(ty.as_str()));
        }
        let mut hints: Vec<InlayHint> = by_span
            .into_iter()
            .filter_map(|(span, ty)| {
                Some(InlayHint {
                    position: offset_to_position(text, span.hi as usize),
                    label: InlayHintLabel::String(format!(": {}", ty?)),
                    kind: Some(InlayHintKind::TYPE),
                    text_edits: None,
                    tooltip: None,
                    padding_left: None,
                    padding_right: None,
                    data: None,
                })
            })
            .collect();
        hints.sort_by_key(|h| (h.position.line, h.position.character));
        Some(hints)
    }

    fn code_actions(&self, p: CodeActionParams) -> Option<CodeActionResponse> {
        let path = canonical(&p.text_document.uri)?;
        let a = self.analyze_doc(&path);
        let c = &a.compiler;
        let file = file_id(&c.sources, &path)?;
        let text = &c.sources.get(file).text;
        let (lo, hi) = (position_to_offset(text, p.range.start) as u32, position_to_offset(text, p.range.end) as u32);
        let mut actions = Vec::new();
        for d in &a.diags {
            let Some(span) = d.span else { continue };
            if span.file != file || span.hi < lo || span.lo > hi {
                continue;
            }
            // Fixes with the same title are one action (every `field:` of a
            // struct literal, say).
            let mut grouped: Vec<(String, Vec<TextEdit>)> = Vec::new();
            for fix in d.fixes.iter().filter(|f| f.span.file == file) {
                let edit = TextEdit { range: span_range(&c.sources, fix.span), new_text: fix.replacement.clone() };
                match grouped.iter_mut().find(|g| g.0 == fix.title) {
                    Some(g) => g.1.push(edit),
                    None => grouped.push((fix.title.clone(), vec![edit])),
                }
            }
            let single = grouped.len() == 1;
            for (title, edits) in grouped {
                actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                    title,
                    kind: Some(CodeActionKind::QUICKFIX),
                    diagnostics: None,
                    edit: Some(WorkspaceEdit {
                        changes: Some(HashMap::from([(p.text_document.uri.clone(), edits)])),
                        ..Default::default()
                    }),
                    is_preferred: Some(single),
                    ..Default::default()
                }));
            }
        }
        Some(actions)
    }

    /// "event Join · 6 blocks" above each declaration that produces a code line.
    fn code_lenses(&self, p: CodeLensParams) -> Option<Vec<CodeLens>> {
        let path = canonical(&p.text_document.uri)?;
        let a = self.analyze_doc(&path);
        let c = &a.compiler;
        let file = file_id(&c.sources, &path)?;
        let mut lenses = Vec::new();
        for line in &c.lines {
            let blocks = block_count(&line.ops) + 1;
            let kind = match line.kind {
                LineKind::Event => "event",
                LineKind::Function => "function",
                LineKind::Process => "process",
            };
            // Lines past the limit are split into functions when building.
            let length = split::line_len(line);
            let split = if length > split::MAX_LEN { " (split into functions)" } else { "" };
            for src in line.sources.iter().filter(|s| s.file == file) {
                let range = span_range(&c.sources, name_span(&c.sources, *src));
                lenses.push(CodeLens {
                    range,
                    command: Some(Command {
                        title: format!("{kind} {} · {blocks} blocks, {length} long{split}", line.name),
                        command: SHOW_DF_CODE.into(),
                        arguments: Some(vec![json(p.text_document.uri.as_str()), json(&line.name), json(kind)]),
                    }),
                    data: None,
                });
            }
        }
        Some(lenses)
    }

    fn execute_command(&self, p: ExecuteCommandParams) -> Option<serde_json::Value> {
        if p.command != SHOW_DF_CODE {
            return Some(serde_json::Value::Null);
        }
        let [uri, name, kind] = p.arguments.as_slice() else { return None };
        let (uri, name, kind) = (uri.as_str()?, name.as_str()?, kind.as_str()?);
        let path = canonical(&uri.parse().ok()?)?;
        let a = self.analyze_doc(&path);
        let line = a.compiler.lines.iter().find(|l| {
            l.name == name && matches!((l.kind, kind), (LineKind::Event, "event") | (LineKind::Function, "function") | (LineKind::Process, "process"))
        })?;
        let blocks = block_count(&line.ops) + 1;
        let body = format!(
            "// DiamondFire code generated by flang for {kind} `{name}` in {} ({blocks} blocks).\n// Read-only view; it is regenerated each time you open it.\n\n{}",
            path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
            pretty(line)
        );
        let dir = cache_dir().join("view").join(format!("{:x}", fxhash(&path.to_string_lossy())));
        std::fs::create_dir_all(&dir).ok()?;
        let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' }).collect();
        let file = dir.join(format!("{kind}-{safe}.df.txt"));
        std::fs::write(&file, body).ok()?;
        let n = self.next_request.get() + 1;
        self.next_request.set(n);
        let params = ShowDocumentParams { uri: path_to_uri(&file), external: Some(false), take_focus: Some(true), selection: None };
        let req = Request::new(RequestId::from(format!("flang-{n}")), ShowDocument::METHOD.into(), params);
        let _ = self.conn.sender.send(Message::Request(req));
        Some(serde_json::Value::Null)
    }
}

/// The first line of a declaration, up to its `{` or `=`, for lenses and warnings.
fn name_span(sources: &SourceMap, s: Span) -> Span {
    let text = &sources.get(s.file).text;
    let rest = &text[s.lo as usize..s.hi.max(s.lo) as usize];
    let end = rest.find(['\n', '{']).unwrap_or(rest.len());
    let end = rest[..end].trim_end().len();
    Span { hi: s.lo + end as u32, ..s }
}

fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("flang")
}

fn keywords(items: &mut Vec<CompletionItem>, push: &mut impl FnMut(&mut Vec<CompletionItem>, CompletionItem, char)) {
    for k in KEYWORDS {
        push(items, CompletionItem { label: k.to_string(), kind: Some(CompletionItemKind::KEYWORD), ..Default::default() }, '2');
    }
}

/// A receiver written as a path of plain names (`df`, `df.Player`) ending
/// just before `text`'s end, or `None` for any other expression.
fn receiver_path(text: &str) -> Option<String> {
    let start = text.rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).map_or(0, |i| i + 1);
    let path = &text[start..];
    let ok = !path.is_empty()
        && path.split('.').all(|seg| seg.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_'));
    ok.then(|| path.to_owned())
}

struct Local {
    name: String,
    kind: CompletionItemKind,
    /// The written type, as source text.
    ty: Option<String>,
}

/// Names declared before the cursor in blocks still open at the cursor,
/// innermost first, found from tokens alone.
fn scope_names(before: &str) -> Vec<Local> {
    use flang::lexer::Tok;
    let Ok(lexed) = flang::lexer::lex(FileId(0), before, 0) else { return Vec::new() };
    let spans: Vec<Span> = lexed.iter().map(|(_, s)| *s).collect();
    let toks: Vec<Tok> = lexed.into_iter().map(|(t, _)| t).collect();
    // Source text of the type after the `:` at `colon`, up to a top-level `,`, `)`, `=` or `;`.
    let type_after = |colon: usize| -> Option<String> {
        let mut depth = 0i32;
        let mut j = colon + 1;
        while let Some(t) = toks.get(j) {
            match t {
                Tok::LParen | Tok::LBracket => depth += 1,
                Tok::RParen | Tok::RBracket if depth > 0 => depth -= 1,
                Tok::Comma | Tok::RParen | Tok::Eq | Tok::Semi | Tok::LBrace if depth == 0 => break,
                _ => {}
            }
            j += 1;
        }
        (j > colon + 1).then(|| before[spans[colon + 1].lo as usize..spans[j - 1].hi as usize].to_owned())
    };
    let local = |name: String, kind: CompletionItemKind, ty: Option<String>| Local { name, kind, ty };
    let ident = |i: usize| match toks.get(i) {
        Some(Tok::Ident(n)) => Some(n.clone()),
        _ => None,
    };
    let mut scopes: Vec<Vec<Local>> = vec![Vec::new()];
    let mut pending: Vec<Local> = Vec::new();
    // Paren depth inside a `fn (...)` parameter list, if in one.
    let mut params: Option<usize> = None;
    let mut i = 0;
    while i < toks.len() {
        let skip_mut = |j: usize| if matches!(toks.get(j), Some(Tok::Mut)) { j + 1 } else { j };
        match &toks[i] {
            Tok::Fn => {
                if let Some(n) = ident(i + 1) {
                    scopes.last_mut().unwrap().push(local(n, CompletionItemKind::FUNCTION, None));
                }
                params = Some(0);
            }
            Tok::LParen => {
                if let Some(d) = params.as_mut() {
                    *d += 1;
                }
            }
            Tok::RParen => {
                if let Some(d) = params {
                    params = if d <= 1 { None } else { Some(d - 1) };
                }
            }
            Tok::Ident(n) if params == Some(1) && matches!(toks.get(i + 1), Some(Tok::Colon)) => {
                pending.push(local(n.clone(), CompletionItemKind::VARIABLE, type_after(i + 1)));
            }
            Tok::Let | Tok::Comp => {
                let j = skip_mut(i + 1);
                if let Some(n) = ident(j)
                    && matches!(toks.get(j + 1), Some(Tok::Eq | Tok::Colon | Tok::Semi) | None)
                {
                    let kind = match toks.get(j + 2) {
                        Some(Tok::Struct | Tok::Union) => CompletionItemKind::STRUCT,
                        Some(Tok::Trait) => CompletionItemKind::INTERFACE,
                        Some(Tok::Fn | Tok::Comp | Tok::Inline) => CompletionItemKind::FUNCTION,
                        _ => CompletionItemKind::VARIABLE,
                    };
                    let ty = if matches!(toks.get(j + 1), Some(Tok::Colon)) { type_after(j + 1) } else { None };
                    if params == Some(1) {
                        // `comp name: T` in a parameter list.
                        pending.push(local(n, CompletionItemKind::VARIABLE, ty));
                    } else {
                        scopes.last_mut().unwrap().push(local(n, kind, ty));
                    }
                    i = j;
                }
            }
            Tok::For => {
                if let Some(n) = ident(i + 1) {
                    pending.push(local(n, CompletionItemKind::VARIABLE, None));
                }
            }
            // `.Variant(binding) =>` in a match arm.
            Tok::Dot if matches!(
                (toks.get(i + 1), toks.get(i + 2), toks.get(i + 4), toks.get(i + 5)),
                (Some(Tok::Ident(_)), Some(Tok::LParen), Some(Tok::RParen), Some(Tok::FatArrow))
            ) =>
            {
                if let Some(n) = ident(i + 3) {
                    pending.push(local(n, CompletionItemKind::VARIABLE, None));
                }
            }
            Tok::LBrace => {
                scopes.push(std::mem::take(&mut pending));
                params = None;
            }
            Tok::RBrace => {
                if scopes.len() > 1 {
                    scopes.pop();
                }
                pending.clear();
            }
            _ => {}
        }
        i += 1;
    }
    // Bindings waiting for a block (a match arm without braces) are in scope too.
    scopes.push(pending);
    scopes.into_iter().rev().flat_map(|s| s.into_iter().rev()).collect()
}

// ---- helpers ---------------------------------------------------------------

fn parse<T: serde::de::DeserializeOwned>(req: Request) -> Option<T> {
    serde_json::from_value(req.params).ok()
}

fn json<T: serde::Serialize>(v: T) -> serde_json::Value {
    serde_json::to_value(v).unwrap_or(serde_json::Value::Null)
}

fn canonical(uri: &Uri) -> Option<PathBuf> {
    let p = uri_to_path(uri)?;
    Some(p.canonicalize().unwrap_or(p))
}

fn has_build(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.trim_start();
        l.starts_with("comp build") || l.starts_with("fn build") || l.starts_with("comp fn build")
    })
}

/// Write the bundled standard library to the cache so "go to definition" can open it.
fn write_std() -> Option<PathBuf> {
    let dir = cache_dir().join(format!("std-{:x}", fxhash(flang::sema::DF_STDLIB)));
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("df.fl");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(flang::sema::DF_STDLIB) {
        std::fs::write(&path, flang::sema::DF_STDLIB).ok()?;
    }
    path.canonicalize().ok()
}

fn fxhash(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

fn file_id(sources: &SourceMap, path: &Path) -> Option<FileId> {
    sources.files.iter().position(|f| f.path.as_deref() == Some(path)).map(|i| FileId(i as u32))
}

fn span_range(sources: &SourceMap, s: Span) -> Range {
    let text = &sources.get(s.file).text;
    Range::new(offset_to_position(text, s.lo as usize), offset_to_position(text, s.hi as usize))
}

fn location(sources: &SourceMap, s: Span) -> Option<Location> {
    let path = sources.get(s.file).path.clone()?;
    Some(Location::new(path_to_uri(&path), span_range(sources, s)))
}

/// Convert a compiler diagnostic into editor diagnostics: one at its own span
/// and one at each call site in another file, so errors raised inside the
/// standard library also show where user code triggered them.
fn to_lsp(d: &Diag, sources: &SourceMap, root: &Path, std_path: Option<&Path>) -> Vec<(PathBuf, Diagnostic)> {
    let severity = Some(if d.warning { DiagnosticSeverity::WARNING } else { DiagnosticSeverity::ERROR });
    let mut message = d.message.clone();
    for n in &d.notes {
        message.push_str("\nnote: ");
        message.push_str(n);
    }
    let make = |range: Range, message: String, related: Option<Vec<DiagnosticRelatedInformation>>| Diagnostic {
        range,
        severity,
        source: Some("flang".into()),
        message,
        related_information: related,
        ..Default::default()
    };
    let Some(span) = d.span else {
        return vec![(root.to_owned(), make(Range::default(), message, None))];
    };
    let mut out = Vec::new();
    let mut files = HashSet::new();
    if let Some(path) = sources.get(span.file).path.clone() {
        files.insert(path.clone());
        out.push((path, make(span_range(sources, span), message.clone(), None)));
    }
    let origin = location(sources, span);
    for call in &d.call_sites {
        let Some(path) = sources.get(call.file).path.clone() else { continue };
        if Some(path.as_path()) == std_path || !files.insert(path.clone()) {
            continue;
        }
        let related = origin.clone().map(|loc| vec![DiagnosticRelatedInformation { location: loc, message: d.message.clone() }]);
        out.push((path, make(span_range(sources, *call), message.clone(), related)));
    }
    out
}

/// The source line containing a definition, trimmed, with a trailing `{` removed.
fn definition_line(text: &str, d: Span) -> String {
    let lo = text[..d.lo as usize].rfind('\n').map_or(0, |i| i + 1);
    let hi = text[d.lo as usize..].find('\n').map_or(text.len(), |i| d.lo as usize + i);
    let line = text[lo..hi].trim();
    line.strip_suffix('{').unwrap_or(line).trim_end().to_owned()
}

/// `//` comment lines directly above the line containing `d`.
fn doc_comment(text: &str, d: Span) -> String {
    let line_start = text[..d.lo as usize].rfind('\n').map_or(0, |i| i + 1);
    let mut lines = Vec::new();
    for line in text[..line_start].lines().rev() {
        let t = line.trim();
        match t.strip_prefix("//") {
            Some(c) => lines.push(c.strip_prefix(' ').unwrap_or(c).to_owned()),
            None => break,
        }
    }
    lines.reverse();
    lines.join("\n")
}

fn completion_item(c: &Completion, sources: &SourceMap) -> CompletionItem {
    let kind = match c.kind {
        CK::Field | CK::FieldInit => CompletionItemKind::FIELD,
        CK::Method => CompletionItemKind::METHOD,
        CK::Function => CompletionItemKind::FUNCTION,
        CK::Type => CompletionItemKind::STRUCT,
        CK::Value => CompletionItemKind::VARIABLE,
        CK::Variant => CompletionItemKind::ENUM_MEMBER,
        CK::Module => CompletionItemKind::MODULE,
    };
    let documentation = c.def.map(|d| doc_comment(&sources.get(d.file).text, d)).filter(|s| !s.is_empty()).map(|s| {
        Documentation::MarkupContent(MarkupContent { kind: MarkupKind::Markdown, value: s })
    });
    let insert_text = (c.kind == CK::FieldInit).then(|| format!("{} = ", c.label));
    CompletionItem { label: c.label.clone(), kind: Some(kind), detail: Some(c.detail.clone()), documentation, insert_text, ..Default::default() }
}

/// The type path written before the `{` that opens the struct literal around
/// `before`'s end (`df.Saved(DfNum)`, `particles.dust("#F00")`), if the cursor
/// is where a field name goes: right after that `{` or after a `,`.
fn struct_literal_path(before: &str) -> Option<String> {
    let trimmed = before.trim_end();
    if !(trimmed.ends_with('{') || trimmed.ends_with(',')) {
        return None;
    }
    // The innermost unclosed `{`.
    let mut depth = 0i32;
    let mut open = None;
    for (i, c) in trimmed.char_indices().rev() {
        match c {
            '}' | ')' | ']' => depth += 1,
            '(' | '[' if depth > 0 => depth -= 1,
            '(' | '[' => return None,
            '{' if depth > 0 => depth -= 1,
            '{' => {
                open = Some(i);
                break;
            }
            _ => {}
        }
    }
    let head = trimmed[..open?].trim_end();
    // Back over identifiers, dots, and balanced call arguments.
    let bytes = head.as_bytes();
    let mut i = head.len();
    let mut parens = 0;
    while i > 0 {
        let c = bytes[i - 1] as char;
        if parens > 0 {
            if c == ')' { parens += 1 } else if c == '(' { parens -= 1 }
        } else if c == ')' {
            parens = 1;
        } else if !(c.is_alphanumeric() || c == '_' || c == '.') {
            break;
        }
        i -= 1;
    }
    let path = head[i..].trim();
    // `fn f() {`, `if ready {`, `-> T {`, `match v {`: a block, not a literal.
    let before_path = head[..i].trim_end();
    let prev_word = before_path.rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("");
    if before_path.ends_with("->") || ["fn", "if", "while", "match", "in", "else", "struct", "union", "enum", "impl", "trait", "for"].contains(&prev_word) {
        return None;
    }
    (!path.is_empty() && path.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')).then(|| path.to_owned())
}

#[allow(deprecated)]
fn item_symbol(item: &Item, sources: &SourceMap) -> DocumentSymbol {
    let Item::Comp { name, value, span, .. } = item;
    let (kind, children) = match &value.kind {
        ExprKind::Fn(_) => (SymbolKind::FUNCTION, None),
        ExprKind::StructType(s) => {
            let mut children: Vec<DocumentSymbol> = s
                .fields
                .iter()
                .map(|(f, _)| DocumentSymbol {
                    name: f.name.clone(),
                    detail: None,
                    kind: SymbolKind::FIELD,
                    tags: None,
                    deprecated: None,
                    range: span_range(sources, f.span),
                    selection_range: span_range(sources, f.span),
                    children: None,
                })
                .collect();
            children.extend(s.decls.iter().map(|i| item_symbol(i, sources)));
            (SymbolKind::STRUCT, Some(children))
        }
        ExprKind::UnionType(_) => (SymbolKind::ENUM, None),
        _ => (SymbolKind::CONSTANT, None),
    };
    let full = Span { file: span.file, lo: span.lo.min(name.span.lo), hi: span.hi.max(name.span.hi) };
    DocumentSymbol {
        name: name.name.clone(),
        detail: None,
        kind,
        tags: None,
        deprecated: None,
        range: span_range(sources, full),
        selection_range: span_range(sources, name.span),
        children,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(before: &str) -> Vec<String> {
        scope_names(before).into_iter().map(|l| l.name).collect()
    }

    #[test]
    fn scope_names_follow_open_blocks() {
        let src = "comp df = @import(\"df\");
            fn a(x: DfNum) { let inner = 1; }
            fn b(comp n: i32, p: df.Player) {
                for i in 0..n {
                    let g = \"hi\";
                    ";
        let got = names(src);
        assert_eq!(got[..5], ["g", "i", "p", "n", "b"]);
        assert!(got.contains(&"df".to_owned()) && got.contains(&"a".to_owned()));
        assert!(!got.contains(&"inner".to_owned()) && !got.contains(&"x".to_owned()));
        let p = scope_names(src).into_iter().find(|l| l.name == "p").unwrap();
        assert_eq!(p.ty.as_deref(), Some("df.Player"));
    }

    #[test]
    fn receiver_paths() {
        assert_eq!(receiver_path("  df.Player").as_deref(), Some("df.Player"));
        assert_eq!(receiver_path("f(x)"), None);
        assert_eq!(receiver_path("x = p").as_deref(), Some("p"));
    }
}
