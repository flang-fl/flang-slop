// The fields become inputs to name resolution and type checking in milestone 2.
#![allow(dead_code)]

use std::ops::Range;

pub type Span = Range<usize>;

#[derive(Debug)]
pub struct Program {
    pub items: Vec<Item>,
}

#[derive(Debug)]
pub enum Item {
    Function {
        name: Name,
        function: Function,
        span: Span,
    },
    Binding {
        binding: Binding,
        span: Span,
    },
}

#[derive(Debug)]
pub struct Name {
    pub text: String,
    pub span: Span,
}

#[derive(Debug)]
pub struct TypeName {
    pub name: Name,
}

#[derive(Debug)]
pub struct StructField {
    pub name: Name,
    pub ty: TypeName,
    pub span: Span,
}

#[derive(Debug)]
pub struct Parameter {
    pub name: Name,
    pub ty: TypeName,
    pub compile_time: bool,
    pub span: Span,
}

#[derive(Debug)]
pub struct Function {
    pub compile_time_only: bool,
    pub parameters: Vec<Parameter>,
    pub result: Option<TypeName>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug)]
pub struct Binding {
    pub name: Name,
    pub mutable: bool,
    pub compile_time: bool,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub tail: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Debug)]
pub enum Statement {
    Binding(Binding),
    Expr(Expr),
    Return { value: Option<Expr>, span: Span },
}

#[derive(Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum ExprKind {
    StructType(Vec<StructField>),
    StructLiteral {
        ty: Name,
        fields: Vec<(Name, Expr)>,
    },
    DfIr {
        block: Name,
        action: String,
        arguments: Vec<Expr>,
        tags: Vec<(String, String)>,
        default_tags: bool,
    },
    Integer(String),
    String(String),
    Boolean(bool),
    Name(Name),
    Variant(Name),
    Function(Box<Function>),
    Block(Block),
    If {
        compile_time: bool,
        condition: Box<Expr>,
        then_block: Block,
        else_block: Option<Block>,
    },
    Call {
        callee: Box<Expr>,
        arguments: Vec<Expr>,
    },
    Member {
        object: Box<Expr>,
        member: Name,
    },
    Unary {
        operator: UnaryOp,
        value: Box<Expr>,
    },
    Binary {
        operator: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
}

#[derive(Debug, Clone, Copy)]
pub enum UnaryOp {
    Negate,
    Not,
}

#[derive(Debug, Clone, Copy)]
pub enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}
