use super::Diagnostic;
use super::ast::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Identifier(String),
    Integer(String),
    String(String),
    Fn,
    Struct,
    Comp,
    Let,
    Mut,
    If,
    Else,
    Return,
    True,
    False,
    LeftParen,
    RightParen,
    LeftBrace,
    RightBrace,
    Comma,
    Colon,
    Semicolon,
    Dot,
    DotDot,
    Hash,
    Arrow,
    Plus,
    Minus,
    Star,
    Slash,
    Bang,
    Equal,
    EqualEqual,
    BangEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    End,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: Kind,
    pub span: Span,
}

pub fn lex(source: &str) -> Result<Vec<Token>, Diagnostic> {
    let mut lexer = Lexer {
        source,
        position: 0,
    };
    let mut tokens = Vec::new();
    while let Some(character) = lexer.peek() {
        if character.is_whitespace() {
            lexer.advance();
            continue;
        }
        if lexer.starts_with("//") {
            while !matches!(lexer.peek(), None | Some('\n')) {
                lexer.advance();
            }
            continue;
        }
        let start = lexer.position;
        let kind = if character.is_ascii_alphabetic() || character == '_' {
            lexer.advance();
            while matches!(lexer.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_') {
                lexer.advance();
            }
            let word = &source[start..lexer.position];
            match word {
                "fn" => Kind::Fn,
                "struct" => Kind::Struct,
                "comp" => Kind::Comp,
                "let" => Kind::Let,
                "mut" => Kind::Mut,
                "if" => Kind::If,
                "else" => Kind::Else,
                "return" => Kind::Return,
                "true" => Kind::True,
                "false" => Kind::False,
                _ => Kind::Identifier(word.to_owned()),
            }
        } else if character.is_ascii_digit() {
            lexer.advance();
            while matches!(lexer.peek(), Some(c) if c.is_ascii_digit() || c == '_') {
                lexer.advance();
            }
            Kind::Integer(source[start..lexer.position].to_owned())
        } else if character == '"' {
            lexer.string(start)?
        } else {
            lexer.advance();
            match character {
                '(' => Kind::LeftParen,
                ')' => Kind::RightParen,
                '{' => Kind::LeftBrace,
                '}' => Kind::RightBrace,
                ',' => Kind::Comma,
                ':' => Kind::Colon,
                ';' => Kind::Semicolon,
                '.' if lexer.take('.') => Kind::DotDot,
                '.' => Kind::Dot,
                '#' => Kind::Hash,
                '+' => Kind::Plus,
                '*' => Kind::Star,
                '/' => Kind::Slash,
                '-' if lexer.take('>') => Kind::Arrow,
                '-' => Kind::Minus,
                '!' if lexer.take('=') => Kind::BangEqual,
                '!' => Kind::Bang,
                '=' if lexer.take('=') => Kind::EqualEqual,
                '=' => Kind::Equal,
                '<' if lexer.take('=') => Kind::LessEqual,
                '<' => Kind::Less,
                '>' if lexer.take('=') => Kind::GreaterEqual,
                '>' => Kind::Greater,
                _ => {
                    return Err(Diagnostic {
                        span: start..lexer.position,
                        message: format!("unexpected character '{character}'"),
                    });
                }
            }
        };
        tokens.push(Token {
            kind,
            span: start..lexer.position,
        });
    }
    tokens.push(Token {
        kind: Kind::End,
        span: source.len()..source.len(),
    });
    Ok(tokens)
}

struct Lexer<'a> {
    source: &'a str,
    position: usize,
}

impl Lexer<'_> {
    fn peek(&self) -> Option<char> {
        self.source[self.position..].chars().next()
    }

    fn advance(&mut self) -> Option<char> {
        let character = self.peek()?;
        self.position += character.len_utf8();
        Some(character)
    }

    fn starts_with(&self, text: &str) -> bool {
        self.source[self.position..].starts_with(text)
    }

    fn take(&mut self, character: char) -> bool {
        if self.peek() == Some(character) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn string(&mut self, start: usize) -> Result<Kind, Diagnostic> {
        self.advance();
        let mut value = String::new();
        loop {
            match self.advance() {
                Some('"') => return Ok(Kind::String(value)),
                Some('\\') => match self.advance() {
                    Some('n') => value.push('\n'),
                    Some('r') => value.push('\r'),
                    Some('t') => value.push('\t'),
                    Some('"') => value.push('"'),
                    Some('\\') => value.push('\\'),
                    Some(other) => {
                        return Err(Diagnostic {
                            span: self.position - other.len_utf8() - 1..self.position,
                            message: format!("unknown string escape '\\{other}'"),
                        });
                    }
                    None => return Err(self.unterminated_string(start)),
                },
                Some('\n') | None => return Err(self.unterminated_string(start)),
                Some(character) => value.push(character),
            }
        }
    }

    fn unterminated_string(&self, start: usize) -> Diagnostic {
        Diagnostic {
            span: start..self.position,
            message: "unterminated string literal".to_owned(),
        }
    }
}
