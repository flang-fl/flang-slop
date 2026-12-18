//! Syntax tree. Every construct keeps its source span.

use std::rc::Rc;

use num_bigint::BigInt;

use crate::source::Span;

#[derive(Clone, Debug)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct File {
    pub items: Vec<Item>,
    /// `impl Trait for Type { ... }` blocks (Question 089).
    pub impls: Vec<Rc<ImplDecl>>,
}

/// `impl Trait { ... }` inside a type's definition, or
/// `impl Trait for Type { ... }` at file level (Question 089).
#[derive(Debug)]
pub struct ImplDecl {
    pub trait_expr: Expr,
    pub self_ty: Option<Expr>,
    pub items: Vec<Item>,
    pub span: Span,
}

/// `trait(Param: type = Default) { fn member(...) -> T; ... }`
#[derive(Debug)]
pub struct TraitDecl {
    pub params: Vec<(Ident, Option<Expr>)>,
    /// Required traits: `trait: A + B { ... }` (Question 094).
    pub supers: Vec<Expr>,
    /// Associated types: `comp Out: type = Self;` (Question 093).
    pub assoc: Vec<(Ident, Option<Expr>)>,
    pub members: Vec<TraitMember>,
    pub span: Span,
}

#[derive(Debug)]
pub struct TraitMember {
    pub name: Ident,
    pub decl: Rc<FnDecl>,
    /// Written with a body: the default used when an `impl` gives no witness.
    pub has_default: bool,
}

#[derive(Clone, Debug)]
pub enum Item {
    /// `comp name: T = value;` (also produced by `fn name(...) {}` sugar).
    Comp { name: Ident, ty: Option<Expr>, value: Expr, span: Span },
}

impl Item {
    pub fn name(&self) -> &Ident {
        match self {
            Item::Comp { name, .. } => name,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: Ident,
    pub ty: Expr,
    pub comp: bool,
    /// `mut name: T`: the caller's variable, for the call (Question 098).
    pub mutable: bool,
}

#[derive(Debug)]
pub struct FnDecl {
    pub name: Option<String>,
    pub params: Vec<Param>,
    pub ret: Option<Expr>,
    pub body: Block,
    /// `comp fn`: only callable during compilation.
    pub comp_only: bool,
    /// `inline fn`: always expanded at the call site.
    pub inline: bool,
    /// `-> mut T`: returns a place, not a value (Question 100).
    pub ret_mut: bool,
    pub span: Span,
}

#[derive(Debug)]
pub struct StructDecl {
    pub fields: Vec<(Ident, Expr)>,
    /// `field: T = value`: the value used when a literal leaves the field out
    /// (Question 109). Parallel to `fields`.
    pub defaults: Vec<Option<Expr>>,
    pub decls: Vec<Item>,
    pub impls: Vec<Rc<ImplDecl>>,
    pub span: Span,
}

/// `enum T { Name = value; ... }` (Questions 045, 108).
#[derive(Debug)]
pub struct EnumDecl {
    pub base: Expr,
    pub options: Vec<(Ident, Expr)>,
    pub span: Span,
}

#[derive(Debug)]
pub struct UnionDecl {
    pub variants: Vec<(Ident, Option<Expr>)>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub tail: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Let { name: Ident, mutable: bool, comp: bool, ty: Option<Expr>, value: Expr, span: Span },
    /// An expression statement; non-unit values are rejected (Question 009).
    Expr(Expr),
    /// `_ = expr;`
    Discard(Expr),
    Assign { target: Expr, op: Option<BinOp>, value: Expr, span: Span },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "&&",
            BinOp::Or => "||",
        }
    }
    pub fn is_comparison(self) -> bool {
        matches!(self, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Clone, Debug)]
pub enum StrPart {
    Lit(String),
    Expr(Expr),
}

#[derive(Clone, Debug)]
pub enum Pattern {
    /// `.Name` or `.Name(binding)`
    Variant { name: Ident, binding: Option<Ident> },
    Wildcard(Span),
    Literal(Expr),
}

#[derive(Clone, Debug)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub body: Expr,
}

#[derive(Clone, Debug)]
pub struct DfirExpr {
    /// Code block identifier, such as `player_action` or `game_value`.
    pub block: Ident,
    pub action: String,
    /// Span of the action string literal, quotes included.
    pub action_span: Span,
    pub target: Option<String>,
    pub negated: bool,
    pub args: Vec<Expr>,
    pub tags: Vec<(String, TagValue, Span)>,
    pub default_tags: bool,
}

/// A `@dfir` tag's value: a fixed option, or an expression whose value
/// (known at compile time, or DiamondFire text at runtime) names the option.
#[derive(Clone, Debug)]
pub enum TagValue {
    Option(String),
    Expr(Expr),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Int(BigInt),
    Float(f64),
    Str(Vec<StrPart>),
    Bool(bool),
    Ident(String),
    SelfType,
    Field(Box<Expr>, Ident),
    /// `value?`: the `Some` payload, or return `.None` (Question 097).
    Try(Box<Expr>),
    /// `value.(Trait).member` (Question 033).
    QualField(Box<Expr>, Box<Expr>, Ident),
    Call(Box<Expr>, Vec<Expr>),
    /// `mut place` as a call argument, for a `mut` parameter (Question 098).
    MutArg(Box<Expr>),
    /// `xs[i]`, `d[k]` (Question 099).
    Index(Box<Expr>, Box<Expr>),
    StructLit(Box<Expr>, Vec<(Ident, Expr)>),
    /// `.Name` / `.Name(payload)`, typed by context.
    Variant(Ident, Option<Box<Expr>>),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    If { cond: Box<Expr>, then: Block, otherwise: Option<Box<Expr>>, comp: bool },
    While { cond: Box<Expr>, body: Block },
    /// `for`, or `@for` (`comp`: unrolled at compile time, Question 102).
    For { var: Ident, iter: ForIter, body: Block, comp: bool },
    /// `[a, b, c]`: a compile-time `List(T)` (Question 101).
    ListLit(Vec<Expr>),
    /// `[.A => a, .B => b]`: a compile-time enum table (Question 110).
    TableLit(Vec<(Expr, Expr)>),
    Match { scrutinee: Box<Expr>, arms: Vec<MatchArm> },
    Block(Block),
    Break(Option<Box<Expr>>),
    Continue,
    Return(Option<Box<Expr>>),
    Fn(Rc<FnDecl>),
    StructType(Rc<StructDecl>),
    UnionType(Rc<UnionDecl>),
    EnumType(Rc<EnumDecl>),
    TraitType(Rc<TraitDecl>),
    /// `impl A + B`: as a parameter type, an unnamed type parameter bounded by
    /// the traits (Question 113).
    ImplTrait(Vec<Expr>),
    Builtin(Ident, Vec<Expr>),
    Dfir(Box<DfirExpr>),
}

#[derive(Clone, Debug)]
pub enum ForIter {
    Range(Box<Expr>, Box<Expr>),
    Expr(Box<Expr>),
}
