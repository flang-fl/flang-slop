//! Source files, spans, and diagnostics.

use std::fmt;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct FileId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub file: FileId,
    pub lo: u32,
    pub hi: u32,
}

impl Span {
    pub fn new(file: FileId, lo: usize, hi: usize) -> Self {
        Span { file, lo: lo as u32, hi: hi as u32 }
    }
    pub fn to(self, other: Span) -> Span {
        Span { file: self.file, lo: self.lo.min(other.lo), hi: self.hi.max(other.hi) }
    }
}

pub struct SourceFile {
    pub name: String,
    pub path: Option<PathBuf>,
    pub text: String,
}

#[derive(Default)]
pub struct SourceMap {
    pub files: Vec<SourceFile>,
}

impl SourceMap {
    pub fn add(&mut self, name: String, path: Option<PathBuf>, text: String) -> FileId {
        self.files.push(SourceFile { name, path, text });
        FileId(self.files.len() as u32 - 1)
    }
    pub fn get(&self, id: FileId) -> &SourceFile {
        &self.files[id.0 as usize]
    }
    pub fn line_col(&self, span: Span) -> (usize, usize) {
        let text = &self.get(span.file).text;
        let lo = (span.lo as usize).min(text.len());
        let before = &text[..lo];
        let line = before.matches('\n').count() + 1;
        let col = before.rsplit('\n').next().map_or(0, |s| s.chars().count()) + 1;
        (line, col)
    }
}

#[derive(Clone, Debug)]
pub struct Diag {
    pub message: String,
    pub span: Option<Span>,
    pub notes: Vec<String>,
    pub warning: bool,
    /// Call sites (outermost last) when the error is inside another file's code.
    pub call_sites: Vec<Span>,
    /// Edits that would resolve the problem, for editor quick fixes.
    pub fixes: Vec<Fix>,
    /// Raised by `@compile_error`: a guard against some uses, which only
    /// means something at a call.
    pub guard: bool,
}

/// Replace `span` with `replacement` (an empty span inserts).
#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    pub title: String,
    pub span: Span,
    pub replacement: String,
}

impl Diag {
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        Diag { message: message.into(), span: Some(span), notes: Vec::new(), warning: false, call_sites: Vec::new(), fixes: Vec::new(), guard: false }
    }
    pub fn global(message: impl Into<String>) -> Self {
        Diag { message: message.into(), span: None, notes: Vec::new(), warning: false, call_sites: Vec::new(), fixes: Vec::new(), guard: false }
    }
    pub fn warning(span: Span, message: impl Into<String>) -> Self {
        Diag { message: message.into(), span: Some(span), notes: Vec::new(), warning: true, call_sites: Vec::new(), fixes: Vec::new(), guard: false }
    }
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// Render with source context. Uses `ariadne` for labelled snippets.
    pub fn fix(mut self, title: impl Into<String>, span: Span, replacement: impl Into<String>) -> Diag {
        self.fixes.push(Fix { title: title.into(), span, replacement: replacement.into() });
        self
    }

    pub fn render(&self, sources: &SourceMap) -> String {
        use ariadne::{Config, Label, Report, ReportKind, Source};
        let kind = if self.warning { ReportKind::Warning } else { ReportKind::Error };
        let Some(span) = self.span else {
            let mut out = format!("{}: {}\n", if self.warning { "warning" } else { "error" }, self.message);
            for note in &self.notes {
                out.push_str(&format!("  note: {note}\n"));
            }
            return out;
        };
        let file = sources.get(span.file);
        // ariadne counts characters, not bytes.
        let to_chars = |byte: u32| file.text[..(byte as usize).min(file.text.len())].chars().count();
        let range = to_chars(span.lo)..to_chars(span.hi).max(to_chars(span.lo) + 1);
        let name = file.name.clone();
        let mut report = Report::build(kind, (name.clone(), range.clone()))
            .with_config(Config::default().with_color(false))
            .with_message(&self.message)
            .with_label(Label::new((name.clone(), range)).with_message(&self.message));
        for note in &self.notes {
            report = report.with_note(note);
        }
        let mut buffer = Vec::new();
        let _ = report.finish().write((name, Source::from(file.text.as_str())), &mut buffer);
        String::from_utf8_lossy(&buffer).into_owned()
    }
}

impl fmt::Display for Diag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

pub type DResult<T> = Result<T, Diag>;
