//! Completion and hover inside `@dfir <block> "<Action>" [target ".."] [tags(..)]`,
//! from the bundled DiamondFire action dump.

use flang::df::dump::dump;
use lsp_types::{CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation, MarkupContent, MarkupKind, Range, TextEdit};

use crate::text::offset_to_position;

/// Targets DiamondFire accepts on player and entity blocks.
const TARGETS: &[&str] = &[
    "Default", "Selection", "Killer", "Damager", "Shooter", "Victim", "Projectile", "AllPlayers", "AllEntities", "AllMobs",
    "LastEntity",
];

#[derive(Debug, PartialEq)]
enum Ctx {
    /// Typing the block identifier.
    Block,
    /// Inside the action string.
    Action { block: String },
    Target,
    Tag { block: String, action: String },
    TagOption { block: String, action: String, tag: String },
}

/// What is being typed at `offset`, and where the typed word starts.
fn context(text: &str, offset: usize) -> Option<(Ctx, usize)> {
    let at = text[..offset].rfind("@dfir")?;
    let seg = &text[at + 5..offset];
    let base = at + 5;
    let b = seg.as_bytes();
    let mut i = 0;
    let ws = |i: &mut usize| {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    };
    let ident = |i: &mut usize| {
        let lo = *i;
        while *i < b.len() && (b[*i].is_ascii_alphanumeric() || b[*i] == b'_') {
            *i += 1;
        }
        lo
    };
    if b.first().is_some_and(|c| !c.is_ascii_whitespace()) {
        return None;
    }
    ws(&mut i);
    let lo = ident(&mut i);
    if i == b.len() {
        return Some((Ctx::Block, base + lo));
    }
    let block = seg[lo..i].to_owned();
    ws(&mut i);
    if i == b.len() || b[i] != b'"' {
        return None;
    }
    i += 1;
    let alo = i;
    while i < b.len() && b[i] != b'"' {
        i += 1;
    }
    if i == b.len() {
        return Some((Ctx::Action { block }, base + alo));
    }
    let action = seg[alo..i].to_owned();
    i += 1;
    // The rest: words, strings, and brackets, until the expression ends.
    let mut depth = 0i32;
    let mut tags_depth: Option<i32> = None;
    let mut prev_word = String::new();
    let mut prev_string = String::new();
    let mut prev_eq = false;
    while i < b.len() {
        match b[i] {
            c if c.is_ascii_whitespace() => i += 1,
            b'"' => {
                i += 1;
                let slo = i;
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                let in_tags = tags_depth.is_some_and(|d| depth >= d);
                if i >= b.len() {
                    return if prev_word == "target" && depth == 0 {
                        Some((Ctx::Target, base + slo))
                    } else if in_tags && prev_eq {
                        Some((Ctx::TagOption { block, action, tag: prev_string }, base + slo))
                    } else if in_tags {
                        Some((Ctx::Tag { block, action }, base + slo))
                    } else {
                        None
                    };
                }
                prev_string = seg[slo..i].to_owned();
                prev_word.clear();
                prev_eq = false;
                i += 1;
            }
            b'(' => {
                depth += 1;
                if prev_word == "tags" {
                    tags_depth = Some(depth);
                }
                prev_word.clear();
                i += 1;
            }
            b')' => {
                if tags_depth == Some(depth) {
                    tags_depth = None;
                }
                depth -= 1;
                if depth < 0 {
                    return None;
                }
                i += 1;
            }
            b'=' => {
                prev_eq = true;
                i += 1;
            }
            b';' | b'{' | b'}' if depth == 0 => return None,
            c if c.is_ascii_alphanumeric() || c == b'_' => {
                let lo = ident(&mut i);
                prev_word = seg[lo..i].to_owned();
                prev_eq = false;
            }
            _ => {
                prev_eq = false;
                i += 1;
            }
        }
    }
    None
}

pub fn complete(text: &str, offset: usize) -> Option<Vec<CompletionItem>> {
    let (ctx, lo) = context(text, offset)?;
    let d = dump();
    let range = Range::new(offset_to_position(text, lo), offset_to_position(text, offset));
    let item = |label: &str, kind: CompletionItemKind, detail: Option<String>, docs: Option<String>| CompletionItem {
        label: label.to_owned(),
        kind: Some(kind),
        detail,
        documentation: docs.map(|value| Documentation::MarkupContent(MarkupContent { kind: MarkupKind::Markdown, value })),
        filter_text: Some(label.to_owned()),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit { range, new_text: label.to_owned() })),
        ..Default::default()
    };
    let items = match ctx {
        Ctx::Block => {
            let mut blocks = d.blocks();
            blocks.push("game_value");
            blocks.into_iter().map(|b| item(b, CompletionItemKind::MODULE, None, None)).collect()
        }
        Ctx::Action { block } if block == "game_value" => d
            .game_values
            .iter()
            .map(|g| {
                let name = g.name.trim();
                item(name, CompletionItemKind::CONSTANT, Some(g.return_type.clone()), d.describe("game_value", name))
            })
            .collect(),
        Ctx::Action { block } => d
            .actions_of(&block)
            .into_iter()
            .map(|a| {
                let name = a.name.trim();
                item(name, CompletionItemKind::FUNCTION, None, d.describe(&block, name))
            })
            .collect(),
        Ctx::Target => TARGETS.iter().map(|t| item(t, CompletionItemKind::ENUM_MEMBER, None, None)).collect(),
        Ctx::Tag { block, action } => d
            .action(&block, &action)?
            .tags
            .iter()
            .map(|t| {
                let options = t.options.iter().map(|o| format!("`{o}`")).collect::<Vec<_>>().join(", ");
                item(&t.name, CompletionItemKind::PROPERTY, Some(format!("default: {}", t.default)), Some(options))
            })
            .collect(),
        Ctx::TagOption { block, action, tag } => {
            let spec = d.action(&block, &action)?.tags.iter().find(|t| t.name == tag)?;
            spec.options
                .iter()
                .map(|o| {
                    let detail = (o == &spec.default).then(|| "default".to_owned());
                    item(o, CompletionItemKind::ENUM_MEMBER, detail, None)
                })
                .collect()
        }
    };
    Some(items)
}

/// Documentation for the action string of a `@dfir` expression under the
/// cursor, with the string's byte range.
pub fn hover(text: &str, offset: usize) -> Option<(String, usize, usize)> {
    let line_lo = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    let line_hi = text[offset..].find('\n').map_or(text.len(), |i| offset + i);
    let line = &text[line_lo..line_hi];
    // Find the string literal containing the cursor.
    let mut open: Option<usize> = None;
    let mut string = None;
    let mut chars = line.char_indices();
    while let Some((i, c)) = chars.next() {
        match (c, open) {
            ('\\', Some(_)) => {
                chars.next();
            }
            ('"', None) => open = Some(i),
            ('"', Some(o)) => {
                if line_lo + o < offset && offset <= line_lo + i {
                    string = Some((o, i));
                    break;
                }
                open = None;
            }
            _ => {}
        }
    }
    let (o, c) = string?;
    let before = line[..o].trim_end();
    let block_lo = before.rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_')).map_or(0, |i| i + 1);
    let block = &before[block_lo..];
    if !before[..block_lo].trim_end().ends_with("@dfir") || block.is_empty() {
        return None;
    }
    let docs = dump().describe(block, &line[o + 1..c])?;
    Some((docs, line_lo + o, line_lo + c + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(text: &str) -> Vec<String> {
        complete(text, text.len()).unwrap_or_default().into_iter().map(|i| i.label).collect()
    }

    #[test]
    fn contexts() {
        assert!(labels("x = @dfir pla").contains(&"player_action".to_owned()));
        assert!(labels("x = @dfir player_action \"Send").contains(&"SendMessage".to_owned()));
        assert!(labels("@dfir game_value \"Current").iter().any(|l| l == "Current Health"));
        assert!(labels("@dfir player_action \"SendMessage\" target \"").contains(&"Selection".to_owned()));
        let tags = labels("@dfir player_action \"SendMessage\" args(m) tags(\"");
        assert!(!tags.is_empty(), "SendMessage has tags");
        let tag = &tags[0];
        let options = labels(&format!("@dfir player_action \"SendMessage\" tags(\"{tag}\" = \""));
        assert!(!options.is_empty());
        // An argument string is not a dfir context.
        assert!(complete("@dfir player_action \"SendMessage\" args(\"hel", 40).is_none());
        assert!(complete("let s = \"text", 13).is_none());
    }

    #[test]
    fn hover_on_action() {
        let text = "let h = @dfir game_value \"Current Health\" target \"Default\";";
        let at = text.find("Current").unwrap() + 2;
        let (docs, lo, hi) = hover(text, at).unwrap();
        assert!(docs.contains("health"), "{docs}");
        assert_eq!(&text[lo..hi], "\"Current Health\"");
        let text = "@dfir player_action \"SendMessage\" args(m)";
        assert!(hover(text, 23).unwrap().0.contains("Arguments"));
        assert!(hover("p.send(\"SendMessage\")", 10).is_none());
    }
}
