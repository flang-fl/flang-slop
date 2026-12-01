use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;

use num_bigint::BigInt;

use super::Target;
use crate::dfir;
use crate::frontend::Diagnostic;
use crate::frontend::TypedProgram;
use crate::frontend::ast::{
    BinaryOp, Binding, Block, Expr, ExprKind, Function, Item, Statement, UnaryOp,
};

#[derive(Debug, PartialEq, Eq)]
pub struct BuildPlan {
    pub target: Target,
    pub pc_entry: Option<String>,
    pub df_handlers: Vec<DfHandler>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DfHandler {
    pub event: String,
    pub function: String,
}

impl fmt::Display for BuildPlan {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(formatter, "target: {}", self.target)?;
        if let Some(entry) = &self.pc_entry {
            writeln!(formatter, "pc entry: {entry}")?;
        }
        for handler in &self.df_handlers {
            writeln!(
                formatter,
                "df handler: {} -> {}",
                handler.event, handler.function
            )?;
        }
        Ok(())
    }
}

#[derive(Clone)]
enum EvalValue<'a> {
    Integer(BigInt),
    Boolean(bool),
    String(String),
    Struct(HashMap<String, EvalValue<'a>>),
    Type,
    Unit,
    Function {
        name: Option<String>,
        function: &'a Function,
    },
    Builtin(Builtin),
}

#[derive(Clone, Copy)]
enum Builtin {
    BuildTarget,
    RegisterPcEntry,
    RegisterDfHandler,
    HostReadFile,
    HostWriteFile,
    HostEnv,
    HostRun,
    FailBuild,
    PcPrint,
    DfSendMessage,
    DfNumFromI32,
    DfLocationFromI32,
    DfSoundFromStr,
    DfGameSetNum,
    DfGameIncrementNum,
    DfGameGetNum,
    DfSendNum,
}

enum Flow<'a> {
    Value(EvalValue<'a>),
    Return(EvalValue<'a>),
}

struct Evaluator<'a> {
    globals: HashMap<String, EvalValue<'a>>,
    global_bindings: HashMap<String, &'a Binding>,
    evaluating: HashSet<String>,
    scopes: Vec<HashMap<String, EvalValue<'a>>>,
    plan: BuildPlan,
    call_depth: usize,
    source_dir: PathBuf,
}

pub fn plan(
    program: &TypedProgram,
    target: Target,
    source_dir: &Path,
) -> Result<BuildPlan, Diagnostic> {
    let build = program
        .program
        .items
        .iter()
        .find_map(|item| match item {
            Item::Binding { binding, .. } if binding.name.text == "build" => Some(binding),
            _ => None,
        })
        .ok_or_else(|| error(&(0..0), "missing compile-time 'build' entry"))?;
    let ExprKind::Function(function) = &build.value.kind else {
        return Err(error(&build.value.span, "'build' must be a function"));
    };
    if !build.compile_time || !function.compile_time_only || !function.parameters.is_empty() {
        return Err(error(
            &build.span,
            "'build' must have the form 'comp build = comp fn() { ... }'",
        ));
    }

    let mut evaluator = Evaluator::new(program, target, source_dir);
    evaluator.call_function(function, Vec::new(), &build.span)?;
    match target {
        Target::Pc if evaluator.plan.pc_entry.is_none() => {
            return Err(error(&build.span, "build did not register a PC entry"));
        }
        Target::Df if evaluator.plan.df_handlers.is_empty() => {
            return Err(error(&build.span, "build did not register a DF handler"));
        }
        _ => {}
    }
    Ok(evaluator.plan)
}

impl<'a> Evaluator<'a> {
    fn new(program: &'a TypedProgram, target: Target, source_dir: &Path) -> Self {
        let mut globals = HashMap::new();
        globals.insert(
            "build_target".to_owned(),
            EvalValue::Builtin(Builtin::BuildTarget),
        );
        globals.insert(
            "register_pc_entry".to_owned(),
            EvalValue::Builtin(Builtin::RegisterPcEntry),
        );
        globals.insert(
            "register_df_handler".to_owned(),
            EvalValue::Builtin(Builtin::RegisterDfHandler),
        );
        globals.insert(
            "host_read_file".to_owned(),
            EvalValue::Builtin(Builtin::HostReadFile),
        );
        globals.insert(
            "host_write_file".to_owned(),
            EvalValue::Builtin(Builtin::HostWriteFile),
        );
        globals.insert("host_env".to_owned(), EvalValue::Builtin(Builtin::HostEnv));
        globals.insert("host_run".to_owned(), EvalValue::Builtin(Builtin::HostRun));
        globals.insert(
            "fail_build".to_owned(),
            EvalValue::Builtin(Builtin::FailBuild),
        );
        globals.insert("pc_print".to_owned(), EvalValue::Builtin(Builtin::PcPrint));
        globals.insert(
            "df_send_message".to_owned(),
            EvalValue::Builtin(Builtin::DfSendMessage),
        );
        for (name, builtin) in [
            ("df_num", Builtin::DfNumFromI32),
            ("df_location", Builtin::DfLocationFromI32),
            ("df_sound", Builtin::DfSoundFromStr),
            ("df_game_set_num", Builtin::DfGameSetNum),
            ("df_game_increment_num", Builtin::DfGameIncrementNum),
            ("df_game_get_num", Builtin::DfGameGetNum),
            ("df_send_num", Builtin::DfSendNum),
        ] {
            globals.insert(name.to_owned(), EvalValue::Builtin(builtin));
        }
        let mut global_bindings = HashMap::new();
        for item in &program.program.items {
            match item {
                Item::Function { name, function, .. } => {
                    globals.insert(
                        name.text.clone(),
                        EvalValue::Function {
                            name: Some(name.text.clone()),
                            function,
                        },
                    );
                }
                Item::Binding { binding, .. } => {
                    if let ExprKind::Function(function) = &binding.value.kind {
                        globals.insert(
                            binding.name.text.clone(),
                            EvalValue::Function {
                                name: Some(binding.name.text.clone()),
                                function,
                            },
                        );
                    } else {
                        global_bindings.insert(binding.name.text.clone(), binding);
                    }
                }
            }
        }
        Self {
            globals,
            global_bindings,
            evaluating: HashSet::new(),
            scopes: Vec::new(),
            plan: BuildPlan {
                target,
                pc_entry: None,
                df_handlers: Vec::new(),
            },
            call_depth: 0,
            source_dir: source_dir
                .canonicalize()
                .unwrap_or_else(|_| source_dir.to_path_buf()),
        }
    }

    fn lookup(&mut self, name: &str, span: &Range<usize>) -> Result<EvalValue<'a>, Diagnostic> {
        for scope in self.scopes.iter().rev() {
            if let Some(value) = scope.get(name) {
                return Ok(value.clone());
            }
        }
        if let Some(value) = self.globals.get(name) {
            return Ok(value.clone());
        }
        let binding = self
            .global_bindings
            .get(name)
            .copied()
            .ok_or_else(|| error(span, format!("unknown compile-time name '{name}'")))?;
        if !self.evaluating.insert(name.to_owned()) {
            return Err(error(span, format!("cyclic compile-time binding '{name}'")));
        }
        let value = match self.expr(&binding.value)? {
            Flow::Value(value) => value,
            Flow::Return(_) => {
                return Err(error(&binding.value.span, "return outside a function"));
            }
        };
        self.evaluating.remove(name);
        self.globals.insert(name.to_owned(), value.clone());
        Ok(value)
    }

    fn call_function(
        &mut self,
        function: &'a Function,
        arguments: Vec<EvalValue<'a>>,
        span: &Range<usize>,
    ) -> Result<EvalValue<'a>, Diagnostic> {
        if self.call_depth >= 128 {
            return Err(error(span, "compile-time call depth exceeded 128"));
        }
        self.call_depth += 1;
        let saved_scopes = std::mem::take(&mut self.scopes);
        let mut parameters = HashMap::new();
        for (parameter, value) in function.parameters.iter().zip(arguments) {
            parameters.insert(parameter.name.text.clone(), value);
        }
        self.scopes.push(parameters);
        let result = self.block(&function.body);
        self.scopes = saved_scopes;
        self.call_depth -= 1;
        let value = match result? {
            Flow::Value(value) | Flow::Return(value) => value,
        };
        if let EvalValue::Integer(number) = &value {
            if number < &BigInt::from(i32::MIN) || number > &BigInt::from(i32::MAX) {
                return Err(error(span, "compile-time result does not fit i32"));
            }
        }
        Ok(value)
    }

    fn block(&mut self, block: &'a Block) -> Result<Flow<'a>, Diagnostic> {
        self.scopes.push(HashMap::new());
        let result = self.block_contents(block);
        self.scopes.pop();
        result
    }

    fn block_contents(&mut self, block: &'a Block) -> Result<Flow<'a>, Diagnostic> {
        for statement in &block.statements {
            match statement {
                Statement::Binding(binding) => {
                    let value = match self.expr(&binding.value)? {
                        Flow::Value(value) => value,
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                    };
                    self.scopes
                        .last_mut()
                        .expect("a block scope exists")
                        .insert(binding.name.text.clone(), value);
                }
                Statement::Expr(expr) => {
                    if let Flow::Return(value) = self.expr(expr)? {
                        return Ok(Flow::Return(value));
                    }
                }
                Statement::Return { value, .. } => {
                    let value = if let Some(expr) = value {
                        match self.expr(expr)? {
                            Flow::Value(value) => value,
                            Flow::Return(value) => return Ok(Flow::Return(value)),
                        }
                    } else {
                        EvalValue::Unit
                    };
                    return Ok(Flow::Return(value));
                }
            }
        }
        if let Some(expr) = &block.tail {
            self.expr(expr)
        } else {
            Ok(Flow::Value(EvalValue::Unit))
        }
    }

    fn expr(&mut self, expr: &'a Expr) -> Result<Flow<'a>, Diagnostic> {
        let value = match &expr.kind {
            ExprKind::StructType(_) => EvalValue::Type,
            ExprKind::StructLiteral { fields, .. } => {
                let mut values = HashMap::new();
                for (name, field) in fields {
                    let value = match self.expr(field)? {
                        Flow::Value(value) => value,
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                    };
                    values.insert(name.text.clone(), value);
                }
                EvalValue::Struct(values)
            }
            ExprKind::DfIr { .. } => {
                return Err(error(&expr.span, "#dfir cannot run at compile time"));
            }
            ExprKind::Integer(text) => EvalValue::Integer(
                text.replace('_', "")
                    .parse::<BigInt>()
                    .map_err(|_| error(&expr.span, "invalid integer literal"))?,
            ),
            ExprKind::Boolean(value) => EvalValue::Boolean(*value),
            ExprKind::String(text) => EvalValue::String(text.clone()),
            ExprKind::Name(name) => self.lookup(&name.text, &name.span)?,
            ExprKind::Function(function) => EvalValue::Function {
                name: None,
                function,
            },
            ExprKind::Block(block) => return self.block(block),
            ExprKind::If {
                condition,
                then_block,
                else_block,
                ..
            } => {
                let condition = match self.expr(condition)? {
                    Flow::Value(EvalValue::Boolean(value)) => value,
                    Flow::Value(_) => return Err(error(&expr.span, "expected boolean condition")),
                    Flow::Return(value) => return Ok(Flow::Return(value)),
                };
                return match (condition, else_block) {
                    (true, _) => self.block(then_block),
                    (false, Some(block)) => self.block(block),
                    (false, None) => Ok(Flow::Value(EvalValue::Unit)),
                };
            }
            ExprKind::Call { callee, arguments } => {
                let callee = match self.expr(callee)? {
                    Flow::Value(value) => value,
                    Flow::Return(value) => return Ok(Flow::Return(value)),
                };
                let mut values = Vec::new();
                for argument in arguments {
                    match self.expr(argument)? {
                        Flow::Value(value) => values.push(value),
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                    }
                }
                match callee {
                    EvalValue::Function { function, .. } => {
                        self.call_function(function, values, &expr.span)?
                    }
                    EvalValue::Builtin(builtin) => {
                        self.call_builtin(builtin, values, &expr.span)?
                    }
                    _ => return Err(error(&expr.span, "value is not callable")),
                }
            }
            ExprKind::Unary { operator, value } => {
                let value = match self.expr(value)? {
                    Flow::Value(value) => value,
                    Flow::Return(value) => return Ok(Flow::Return(value)),
                };
                match (operator, value) {
                    (UnaryOp::Negate, EvalValue::Integer(number)) => EvalValue::Integer(-number),
                    (UnaryOp::Not, EvalValue::Boolean(value)) => EvalValue::Boolean(!value),
                    _ => return Err(error(&expr.span, "invalid unary operation")),
                }
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let left = match self.expr(left)? {
                    Flow::Value(value) => value,
                    Flow::Return(value) => return Ok(Flow::Return(value)),
                };
                let right = match self.expr(right)? {
                    Flow::Value(value) => value,
                    Flow::Return(value) => return Ok(Flow::Return(value)),
                };
                binary(*operator, left, right, &expr.span)?
            }
            ExprKind::Member { object, member } => {
                let object = match self.expr(object)? {
                    Flow::Value(value) => value,
                    Flow::Return(value) => return Ok(Flow::Return(value)),
                };
                let EvalValue::Struct(fields) = object else {
                    return Err(error(&expr.span, "field access needs a struct value"));
                };
                fields.get(&member.text).cloned().ok_or_else(|| {
                    error(&member.span, format!("unknown field '{}'", member.text))
                })?
            }
            ExprKind::Variant(_) => {
                return Err(error(&expr.span, "unsupported compile-time expression"));
            }
        };
        Ok(Flow::Value(value))
    }

    fn call_builtin(
        &mut self,
        builtin: Builtin,
        arguments: Vec<EvalValue<'a>>,
        span: &Range<usize>,
    ) -> Result<EvalValue<'a>, Diagnostic> {
        match builtin {
            Builtin::BuildTarget => Ok(EvalValue::String(self.plan.target.to_string())),
            Builtin::RegisterPcEntry => {
                if self.plan.target != Target::Pc {
                    return Err(error(span, "cannot register a PC entry for the DF target"));
                }
                let [
                    EvalValue::Function {
                        name: Some(name), ..
                    },
                ] = arguments.as_slice()
                else {
                    return Err(error(span, "PC entry must be a named function"));
                };
                if self.plan.pc_entry.replace(name.clone()).is_some() {
                    return Err(error(span, "PC entry is already registered"));
                }
                Ok(EvalValue::Unit)
            }
            Builtin::RegisterDfHandler => {
                if self.plan.target != Target::Df {
                    return Err(error(
                        span,
                        "cannot register a DF handler for the PC target",
                    ));
                }
                let [
                    EvalValue::String(event),
                    EvalValue::Function {
                        name: Some(name), ..
                    },
                ] = arguments.as_slice()
                else {
                    return Err(error(span, "DF handler needs an event and named function"));
                };
                let spec = dfir::event(event).ok_or_else(|| {
                    error(span, format!("unknown DF event '{event}'; use player:SignName or game:SignName from the action dump"))
                })?;
                if self.plan.df_handlers.iter().any(|handler| {
                    dfir::event(&handler.event).is_some_and(|existing| {
                        existing["block"] == spec["block"] && existing["action"] == spec["action"]
                    })
                }) {
                    return Err(error(
                        span,
                        format!("DF event '{event}' is already registered"),
                    ));
                }
                self.plan.df_handlers.push(DfHandler {
                    event: event.clone(),
                    function: name.clone(),
                });
                Ok(EvalValue::Unit)
            }
            Builtin::HostReadFile => {
                let [EvalValue::String(path)] = arguments.as_slice() else {
                    return Err(error(span, "host_read_file needs a path string"));
                };
                let path = self.host_path(path);
                let contents = std::fs::read_to_string(&path).map_err(|cause| {
                    error(span, format!("cannot read '{}': {cause}", path.display()))
                })?;
                Ok(EvalValue::String(contents))
            }
            Builtin::HostWriteFile => {
                let [EvalValue::String(path), EvalValue::String(contents)] = arguments.as_slice()
                else {
                    return Err(error(span, "host_write_file needs path and text strings"));
                };
                let path = self.host_path(path);
                std::fs::write(&path, contents).map_err(|cause| {
                    error(span, format!("cannot write '{}': {cause}", path.display()))
                })?;
                Ok(EvalValue::Unit)
            }
            Builtin::HostEnv => {
                let [EvalValue::String(name)] = arguments.as_slice() else {
                    return Err(error(span, "host_env needs a variable name string"));
                };
                let value = std::env::var(name).map_err(|cause| {
                    error(
                        span,
                        format!("cannot read environment variable '{name}': {cause}"),
                    )
                })?;
                Ok(EvalValue::String(value))
            }
            Builtin::HostRun => {
                let [EvalValue::String(program)] = arguments.as_slice() else {
                    return Err(error(span, "host_run needs a program path string"));
                };
                let executable = if Path::new(program).components().count() > 1 {
                    self.host_path(program)
                } else {
                    PathBuf::from(program)
                };
                let status = Command::new(&executable)
                    .current_dir(&self.source_dir)
                    .status()
                    .map_err(|cause| {
                        error(
                            span,
                            format!("cannot launch '{}': {cause}", executable.display()),
                        )
                    })?;
                let code = status
                    .code()
                    .ok_or_else(|| error(span, "host process ended without an exit code"))?;
                Ok(EvalValue::Integer(BigInt::from(code)))
            }
            Builtin::FailBuild => {
                let [EvalValue::String(message)] = arguments.as_slice() else {
                    return Err(error(span, "fail_build needs a message string"));
                };
                Err(error(span, message.clone()))
            }
            Builtin::PcPrint => Err(error(span, "pc_print requires a runtime PC_IO capability")),
            Builtin::DfSendMessage
            | Builtin::DfNumFromI32
            | Builtin::DfLocationFromI32
            | Builtin::DfSoundFromStr
            | Builtin::DfGameSetNum
            | Builtin::DfGameIncrementNum
            | Builtin::DfGameGetNum
            | Builtin::DfSendNum => Err(error(span, "DiamondFire operation requires DF runtime")),
        }
    }

    fn host_path(&self, path: &str) -> PathBuf {
        let path = Path::new(path);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.source_dir.join(path)
        }
    }
}

fn binary<'a>(
    operator: BinaryOp,
    left: EvalValue<'a>,
    right: EvalValue<'a>,
    span: &Range<usize>,
) -> Result<EvalValue<'a>, Diagnostic> {
    let result = match (left, right) {
        (EvalValue::Integer(a), EvalValue::Integer(b)) => match operator {
            BinaryOp::Add => EvalValue::Integer(a + b),
            BinaryOp::Subtract => EvalValue::Integer(a - b),
            BinaryOp::Multiply => EvalValue::Integer(a * b),
            BinaryOp::Divide if b == BigInt::from(0) => {
                return Err(error(
                    span,
                    "division by zero during compile-time execution",
                ));
            }
            BinaryOp::Divide => EvalValue::Integer(a / b),
            BinaryOp::Equal => EvalValue::Boolean(a == b),
            BinaryOp::NotEqual => EvalValue::Boolean(a != b),
            BinaryOp::Less => EvalValue::Boolean(a < b),
            BinaryOp::LessEqual => EvalValue::Boolean(a <= b),
            BinaryOp::Greater => EvalValue::Boolean(a > b),
            BinaryOp::GreaterEqual => EvalValue::Boolean(a >= b),
        },
        (EvalValue::Boolean(a), EvalValue::Boolean(b)) => match operator {
            BinaryOp::Equal => EvalValue::Boolean(a == b),
            BinaryOp::NotEqual => EvalValue::Boolean(a != b),
            _ => return Err(error(span, "invalid boolean operation")),
        },
        (EvalValue::String(a), EvalValue::String(b)) => match operator {
            BinaryOp::Equal => EvalValue::Boolean(a == b),
            BinaryOp::NotEqual => EvalValue::Boolean(a != b),
            _ => return Err(error(span, "invalid string operation")),
        },
        _ => return Err(error(span, "invalid operands for compile-time operation")),
    };
    Ok(result)
}

fn error(span: &Range<usize>, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span: span.clone(),
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Target, plan};
    use crate::frontend::{parse, typecheck};
    use std::path::Path;

    fn build(source: &str, target: Target) -> Result<super::BuildPlan, String> {
        let parsed = parse(source).map_err(|error| error.message)?;
        let typed =
            typecheck::check_for_target(parsed, Some(target)).map_err(|error| error.message)?;
        plan(&typed, target, Path::new(".")).map_err(|error| error.message)
    }

    #[test]
    fn registration_references_runtime_function_without_running_it() {
        let source = "fn mystery() -> i32 { 0 } fn pc_main() -> i32 { 1 / mystery() } \
                      comp build = comp fn() { register_pc_entry(pc_main); }";
        let plan = build(source, Target::Pc).expect("registration should not execute pc_main");
        assert_eq!(plan.pc_entry.as_deref(), Some("pc_main"));
    }

    #[test]
    fn ordinary_if_inside_build_selects_target_registration() {
        let source = "fn pc_main() -> i32 { 0 } fn df_main() {} \
                      comp build = comp fn() { \
                        if build_target() == \"pc\" { \
                          register_pc_entry(pc_main); \
                        } else { register_df_handler(\"plot_startup\", df_main); }; \
                      }";
        assert_eq!(
            build(source, Target::Pc).unwrap().pc_entry.as_deref(),
            Some("pc_main")
        );
        assert_eq!(
            build(source, Target::Df).unwrap().df_handlers[0].event,
            "plot_startup"
        );
    }

    #[test]
    fn missing_and_duplicate_registrations_are_reported() {
        let missing = "comp build = comp fn() {}";
        assert!(
            build(missing, Target::Pc)
                .unwrap_err()
                .contains("did not register a PC entry")
        );

        let duplicate = "fn pc_main() -> i32 { 0 } \
                         comp build = comp fn() { \
                           register_pc_entry(pc_main); \
                           register_pc_entry(pc_main); \
                         }";
        assert!(
            build(duplicate, Target::Pc)
                .unwrap_err()
                .contains("already registered")
        );
    }

    #[test]
    fn compile_time_calculation_controls_registration() {
        let source = "fn twice(x: i32) -> i32 { x * 2 } fn pc_main() -> i32 { 0 } \
                      comp build = comp fn() { \
                        if twice(21) == 42 { register_pc_entry(pc_main); }; \
                      }";
        build(source, Target::Pc).expect("computed condition should register entry");
        let not_selected = source.replace("twice(21) == 42", "twice(20) == 42");
        assert!(
            build(&not_selected, Target::Pc)
                .unwrap_err()
                .contains("did not register a PC entry")
        );
    }
}
