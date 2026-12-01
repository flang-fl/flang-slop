pub(crate) mod ast;
mod lexer;
mod parser;
pub(crate) mod typecheck;

use std::path::Path;

use crate::comptime::Target;

pub use typecheck::TypedProgram;

#[derive(Debug)]
pub struct Diagnostic {
    pub span: ast::Span,
    pub message: String,
}

pub fn check_file(path: &Path, target: Option<Target>) -> Result<TypedProgram, String> {
    let source = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read source file '{}': {error}", path.display()))?;
    let program = parse(&source)
        .and_then(|program| typecheck::check_for_target(program, target))
        .map_err(|error| {
            let (line, column) = line_column(&source, error.span.start);
            format!("{}:{line}:{column}: {}", path.display(), error.message)
        })?;
    Ok(program)
}

pub fn format_diagnostic(path: &Path, diagnostic: &Diagnostic) -> String {
    match std::fs::read_to_string(path) {
        Ok(source) => {
            let (line, column) = line_column(&source, diagnostic.span.start);
            format!("{}:{line}:{column}: {}", path.display(), diagnostic.message)
        }
        Err(_) => format!("{}: {}", path.display(), diagnostic.message),
    }
}

pub fn parse(source: &str) -> Result<ast::Program, Diagnostic> {
    let tokens = lexer::lex(source)?;
    parser::parse(tokens)
}

fn line_column(source: &str, byte_offset: usize) -> (usize, usize) {
    let before = &source[..byte_offset];
    let line = before.bytes().filter(|byte| *byte == b'\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line, column)
}

#[cfg(test)]
mod tests {
    use super::ast::{BinaryOp, ExprKind, Item};
    use super::parse;

    #[test]
    fn separates_binding_and_function_stages() {
        let program = parse("comp build = comp fn() {}").expect("build syntax should parse");
        let Item::Binding { binding, .. } = &program.items[0] else {
            panic!("expected a binding");
        };
        assert!(binding.compile_time);
        assert_eq!(binding.name.text, "build");
        let ExprKind::Function(function) = &binding.value.kind else {
            panic!("expected a function value");
        };
        assert!(function.compile_time_only);
    }

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        let program = parse("fn value() -> i32 { 1 + 2 * 3 }").expect("arithmetic should parse");
        let Item::Function { function, .. } = &program.items[0] else {
            panic!("expected a function");
        };
        let expression = function.body.tail.as_ref().expect("tail expression");
        let ExprKind::Binary {
            operator: BinaryOp::Add,
            right,
            ..
        } = &expression.kind
        else {
            panic!("expected addition at root");
        };
        assert!(matches!(
            &right.kind,
            ExprKind::Binary {
                operator: BinaryOp::Multiply,
                ..
            }
        ));
    }
}
