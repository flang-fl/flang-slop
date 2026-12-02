//! Signature help: find the call around the cursor, and render the callee's
//! parameter list from its declaration.

use lsp_types::{
    Documentation, MarkupContent, MarkupKind, ParameterInformation, ParameterLabel, SignatureHelp, SignatureInformation,
};

#[derive(Debug, PartialEq)]
pub struct Call {
    /// Byte offset of the callee's last name (`title` in `p.title(`).
    pub callee_lo: usize,
    /// Called as `value.name(...)`, so a `self` parameter is not written.
    pub method: bool,
    /// Index of the argument the cursor is in.
    pub active: usize,
}

/// The innermost unclosed call around `offset`. Strings and `//` comments
/// are skipped; brackets and braces end the search (struct literals and
/// blocks are not calls).
pub fn call_at(text: &str, offset: usize) -> Option<Call> {
    let bytes = text.as_bytes();
    // (open byte, position, commas so far)
    let mut stack: Vec<(u8, usize, usize)> = Vec::new();
    let mut i = 0;
    while i < offset.min(bytes.len()) {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < offset && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < offset && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            c @ (b'(' | b'[' | b'{') => stack.push((c, i, 0)),
            b')' | b']' | b'}' => {
                stack.pop();
            }
            b',' => {
                if let Some(top) = stack.last_mut() {
                    top.2 += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let &(open, paren, active) = stack.last()?;
    if open != b'(' {
        return None;
    }
    let before = text[..paren].trim_end();
    let name_lo = before.rfind(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(0, |i| i + 1);
    let name = &before[name_lo..];
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || is_keyword(name) {
        return None;
    }
    // A method call's receiver is a value: written in lower case, or the
    // result of a call. `Type.method(x, ...)` passes `self` explicitly.
    let receiver = before[..name_lo].strip_suffix('.');
    let method = receiver.is_some_and(|r| {
        let r = r.trim_end();
        let last = r.rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("");
        r.ends_with(')') || last.starts_with(|c: char| c.is_lowercase() || c == '_')
    });
    Some(Call { callee_lo: name_lo, method, active })
}

fn is_keyword(word: &str) -> bool {
    matches!(word, "if" | "while" | "for" | "match" | "return" | "fn" | "in")
}

/// Signature help for the declaration at `def_lo` (its name), with `docs`.
pub fn build(text: &str, def_lo: usize, docs: &str, method: bool, active: usize) -> Option<SignatureHelp> {
    let rest = &text[def_lo..];
    let name_len = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
    let name = &rest[..name_len];
    // The parameter list is the first `(` after the name, before any body.
    let open = rest.find('(')?;
    if rest[..open].contains([';', '{']) {
        return None;
    }
    let mut depth = 0;
    let mut close = None;
    for (i, c) in rest[open..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let mut params = split_params(&rest[open + 1..close]);
    if method && params.first().is_some_and(|p| p == "self" || p.starts_with("self:") || p.starts_with("self ")) {
        params.remove(0);
    }
    let after = rest[close + 1..].trim_start();
    let ret = after
        .strip_prefix("->")
        .map(|r| {
            let end = r.find(['{', ';', '\n']).unwrap_or(r.len());
            format!(" -> {}", r[..end].trim())
        })
        .unwrap_or_default();
    let label = format!("{name}({}){ret}", params.join(", "));
    let parameters = params.iter().map(|p| ParameterInformation { label: ParameterLabel::Simple(p.clone()), documentation: None }).collect();
    let documentation = (!docs.is_empty())
        .then(|| Documentation::MarkupContent(MarkupContent { kind: MarkupKind::Markdown, value: docs.to_owned() }));
    let active = (!params.is_empty()).then(|| active.min(params.len() - 1) as u32);
    Some(SignatureHelp {
        signatures: vec![SignatureInformation { label, documentation, parameters: Some(parameters), active_parameter: active }],
        active_signature: Some(0),
        active_parameter: active,
    })
}

/// Split a parameter list at top-level commas, normalizing whitespace.
fn split_params(list: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    for c in list.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out.into_iter()
        .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|p| !p.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_call_and_argument() {
        let text = "fn h() { p.title(\"a, b\", foo(1, 2), ";
        let call = call_at(text, text.len()).unwrap();
        assert_eq!(&text[call.callee_lo..call.callee_lo + 5], "title");
        assert!(call.method);
        assert_eq!(call.active, 2);

        let text = "x = df.Player.send(p, ";
        let call = call_at(text, text.len()).unwrap();
        assert!(!call.method, "a type receiver passes self explicitly");
        assert_eq!(call.active, 1);

        assert!(call_at("let a = Pair { x = 1, ", 22).is_none());
        assert!(call_at("if (", 4).is_none());
    }

    #[test]
    fn renders_parameters_without_self() {
        let text = "inline fn title(self: Player, title: DfStyled,\n    subtitle: DfStyled) -> Unit {";
        let help = build(text, 10, "Shows a title.", true, 1).unwrap();
        let sig = &help.signatures[0];
        assert_eq!(sig.label, "title(title: DfStyled, subtitle: DfStyled) -> Unit");
        assert_eq!(help.active_parameter, Some(1));
        let help = build(text, 10, "", false, 0).unwrap();
        assert!(help.signatures[0].label.starts_with("title(self: Player,"));
    }
}
