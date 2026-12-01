use std::collections::{BTreeMap, HashMap, HashSet};

use num_bigint::BigInt;

use crate::comptime::Target;
use crate::dfir;

use super::Diagnostic;
use super::ast::{
    BinaryOp, Binding, Block, Expr, ExprKind, Function, Item, Name, Program, Statement, TypeName,
    UnaryOp,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    I32,
    Bool,
    Str,
    PcIo,
    DfPlayer,
    DfNum,
    DfLocation,
    DfSound,
    DfString,
    Struct(String),
    Type,
    Unit,
    Never,
    Function(Signature),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub parameters: Vec<ParameterType>,
    pub result: Box<Type>,
    pub compile_time_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterType {
    pub ty: Type,
    pub compile_time: bool,
}

#[derive(Debug)]
pub struct TypedProgram {
    pub program: Program,
    /// Keyed by the expression's start and end byte offsets in the source.
    pub expression_types: BTreeMap<(usize, usize), Type>,
    pub structs: HashMap<String, StructDef>,
    pub warnings: Vec<Diagnostic>,
}

#[derive(Debug, Clone)]
pub struct StructDef {
    pub fields: Vec<(String, Type)>,
}

#[derive(Clone)]
struct Value {
    ty: Type,
    known_at_compile_time: bool,
    constant: Option<Constant>,
    builtin: Option<Builtin>,
}

#[derive(Clone)]
enum Constant {
    Integer(BigInt),
    Boolean(bool),
    String(String),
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
    DfGameSetNum,
    DfGameIncrementNum,
    DfGameGetNum,
    DfSendNum,
    DfNumFromI32,
    DfLocationFromI32,
    DfSoundFromStr,
}

impl Value {
    fn new(ty: Type, known_at_compile_time: bool) -> Self {
        Self {
            ty,
            known_at_compile_time,
            constant: None,
            builtin: None,
        }
    }

    fn constant(ty: Type, constant: Constant) -> Self {
        Self {
            ty,
            known_at_compile_time: true,
            constant: Some(constant),
            builtin: None,
        }
    }

    fn builtin(signature: Signature, builtin: Builtin) -> Self {
        Self {
            ty: Type::Function(signature),
            known_at_compile_time: true,
            constant: None,
            builtin: Some(builtin),
        }
    }
}

struct Checker {
    globals: HashMap<String, Value>,
    structs: HashMap<String, StructDef>,
    scopes: Vec<HashMap<String, Value>>,
    expression_types: BTreeMap<(usize, usize), Type>,
    warnings: Vec<Diagnostic>,
    compile_time_context: bool,
    expected_result: Option<Type>,
    saw_return: bool,
    target: Option<Target>,
}

#[cfg(test)]
pub fn check(program: Program) -> Result<TypedProgram, Diagnostic> {
    check_for_target(program, None)
}

pub fn check_for_target(
    program: Program,
    target: Option<Target>,
) -> Result<TypedProgram, Diagnostic> {
    let mut checker = Checker {
        globals: builtins(),
        structs: collect_structs(&program)?,
        scopes: Vec::new(),
        expression_types: BTreeMap::new(),
        warnings: Vec::new(),
        compile_time_context: true,
        expected_result: None,
        saw_return: false,
        target,
    };

    let mut seen = HashSet::new();
    for item in &program.items {
        let name = match item {
            Item::Function { name, .. } => name,
            Item::Binding { binding, .. } => &binding.name,
        };
        if !seen.insert(name.text.as_str()) || checker.globals.contains_key(&name.text) {
            return Err(error(
                &name.span,
                format!("duplicate definition '{}'", name.text),
            ));
        }
        match item {
            Item::Function { name, function, .. } => {
                let signature = checker.signature(function)?;
                checker.globals.insert(
                    name.text.clone(),
                    Value::new(Type::Function(signature), true),
                );
            }
            Item::Binding { binding, .. } => {
                if let ExprKind::Function(function) = &binding.value.kind {
                    let signature = checker.signature(function)?;
                    checker.globals.insert(
                        name.text.clone(),
                        Value::new(Type::Function(signature), binding.compile_time),
                    );
                }
            }
        }
    }

    for item in &program.items {
        if let Item::Binding { binding, .. } = item {
            checker.binding(binding, true)?;
        }
    }
    for item in &program.items {
        if let Item::Function { function, .. } = item {
            checker.function_body(function)?;
        }
    }

    Ok(TypedProgram {
        program,
        expression_types: checker.expression_types,
        structs: checker.structs,
        warnings: checker.warnings,
    })
}

fn collect_structs(program: &Program) -> Result<HashMap<String, StructDef>, Diagnostic> {
    let declarations: HashMap<_, _> = program
        .items
        .iter()
        .filter_map(|item| {
            let Item::Binding { binding, .. } = item else {
                return None;
            };
            let ExprKind::StructType(fields) = &binding.value.kind else {
                return None;
            };
            Some((binding.name.text.clone(), (binding, fields)))
        })
        .collect();
    let mut structs = HashMap::new();
    for (name, (binding, fields)) in &declarations {
        if !binding.compile_time {
            return Err(error(&binding.span, "a struct type needs a 'comp' binding"));
        }
        if builtin_type(name).is_some() {
            return Err(error(
                &binding.name.span,
                format!("cannot redefine built-in type '{name}'"),
            ));
        }
        let mut seen = HashSet::new();
        let mut resolved = Vec::new();
        for field in *fields {
            if !seen.insert(field.name.text.as_str()) {
                return Err(error(
                    &field.name.span,
                    format!("duplicate field '{}'", field.name.text),
                ));
            }
            let ty = match builtin_type(&field.ty.name.text) {
                Some(ty) => ty,
                None if declarations.contains_key(&field.ty.name.text) => {
                    Type::Struct(field.ty.name.text.clone())
                }
                None => {
                    return Err(error(
                        &field.ty.name.span,
                        format!("unknown type '{}'", field.ty.name.text),
                    ));
                }
            };
            if matches!(
                ty,
                Type::Unit | Type::Never | Type::Type | Type::Function(_)
            ) {
                return Err(error(&field.ty.name.span, "unsupported struct field type"));
            }
            resolved.push((field.name.text.clone(), ty));
        }
        structs.insert(name.clone(), StructDef { fields: resolved });
    }
    fn visit(
        name: &str,
        structs: &HashMap<String, StructDef>,
        active: &mut HashSet<String>,
        done: &mut HashSet<String>,
    ) -> Result<(), String> {
        if done.contains(name) {
            return Ok(());
        }
        if !active.insert(name.to_owned()) {
            return Err(format!("recursive value struct '{name}'"));
        }
        for (_, ty) in &structs[name].fields {
            if let Type::Struct(child) = ty {
                visit(child, structs, active, done)?;
            }
        }
        active.remove(name);
        done.insert(name.to_owned());
        Ok(())
    }
    let mut active = HashSet::new();
    let mut done = HashSet::new();
    for (name, (binding, _)) in &declarations {
        visit(name, &structs, &mut active, &mut done)
            .map_err(|message| error(&binding.span, message))?;
    }
    Ok(structs)
}

fn builtin_type(name: &str) -> Option<Type> {
    Some(match name {
        "i32" => Type::I32,
        "bool" => Type::Bool,
        "str" => Type::Str,
        "PC_IO" => Type::PcIo,
        "DF_PLAYER" => Type::DfPlayer,
        "DfNum" => Type::DfNum,
        "DfLocation" => Type::DfLocation,
        "DfSound" => Type::DfSound,
        "DfString" => Type::DfString,
        "unit" => Type::Unit,
        _ => return None,
    })
}

fn builtins() -> HashMap<String, Value> {
    let mut builtins = HashMap::new();
    let function_type = |result| {
        Type::Function(Signature {
            parameters: Vec::new(),
            result: Box::new(result),
            compile_time_only: false,
        })
    };
    let signature = |parameters: Vec<Type>, result| Signature {
        parameters: parameters
            .into_iter()
            .map(|ty| ParameterType {
                ty,
                compile_time: false,
            })
            .collect(),
        result: Box::new(result),
        compile_time_only: true,
    };
    builtins.insert(
        "build_target".to_owned(),
        Value::builtin(signature(Vec::new(), Type::Str), Builtin::BuildTarget),
    );
    builtins.insert(
        "register_pc_entry".to_owned(),
        Value::builtin(
            signature(vec![function_type(Type::I32)], Type::Unit),
            Builtin::RegisterPcEntry,
        ),
    );
    builtins.insert(
        "register_df_handler".to_owned(),
        Value::builtin(
            signature(vec![Type::Str, function_type(Type::Unit)], Type::Unit),
            Builtin::RegisterDfHandler,
        ),
    );
    builtins.insert(
        "host_read_file".to_owned(),
        Value::builtin(signature(vec![Type::Str], Type::Str), Builtin::HostReadFile),
    );
    builtins.insert(
        "host_write_file".to_owned(),
        Value::builtin(
            signature(vec![Type::Str, Type::Str], Type::Unit),
            Builtin::HostWriteFile,
        ),
    );
    builtins.insert(
        "host_env".to_owned(),
        Value::builtin(signature(vec![Type::Str], Type::Str), Builtin::HostEnv),
    );
    builtins.insert(
        "host_run".to_owned(),
        Value::builtin(signature(vec![Type::Str], Type::I32), Builtin::HostRun),
    );
    builtins.insert(
        "fail_build".to_owned(),
        Value::builtin(signature(vec![Type::Str], Type::Unit), Builtin::FailBuild),
    );
    builtins.insert(
        "pc_print".to_owned(),
        Value::builtin(
            Signature {
                parameters: vec![
                    ParameterType {
                        ty: Type::PcIo,
                        compile_time: false,
                    },
                    ParameterType {
                        ty: Type::Str,
                        compile_time: false,
                    },
                ],
                result: Box::new(Type::Unit),
                compile_time_only: false,
            },
            Builtin::PcPrint,
        ),
    );
    builtins.insert(
        "df_send_message".to_owned(),
        Value::builtin(
            Signature {
                parameters: vec![
                    ParameterType {
                        ty: Type::DfPlayer,
                        compile_time: false,
                    },
                    ParameterType {
                        ty: Type::Str,
                        compile_time: false,
                    },
                ],
                result: Box::new(Type::Unit),
                compile_time_only: false,
            },
            Builtin::DfSendMessage,
        ),
    );
    for (name, parameters, result, builtin) in [
        (
            "df_game_get_num",
            vec![Type::Str],
            Type::DfNum,
            Builtin::DfGameGetNum,
        ),
        (
            "df_num",
            vec![Type::I32],
            Type::DfNum,
            Builtin::DfNumFromI32,
        ),
        (
            "df_location",
            vec![Type::I32, Type::I32, Type::I32],
            Type::DfLocation,
            Builtin::DfLocationFromI32,
        ),
        (
            "df_sound",
            vec![Type::Str],
            Type::DfSound,
            Builtin::DfSoundFromStr,
        ),
        (
            "df_game_set_num",
            vec![Type::Str, Type::DfNum],
            Type::Unit,
            Builtin::DfGameSetNum,
        ),
        (
            "df_game_increment_num",
            vec![Type::Str],
            Type::DfNum,
            Builtin::DfGameIncrementNum,
        ),
        (
            "df_send_num",
            vec![Type::DfPlayer, Type::DfNum],
            Type::Unit,
            Builtin::DfSendNum,
        ),
    ] {
        let signature = Signature {
            parameters: parameters
                .into_iter()
                .map(|ty| ParameterType {
                    ty,
                    compile_time: false,
                })
                .collect(),
            result: Box::new(result),
            compile_time_only: false,
        };
        builtins.insert(name.to_owned(), Value::builtin(signature, builtin));
    }
    builtins
}

impl Checker {
    fn signature(&self, function: &Function) -> Result<Signature, Diagnostic> {
        let mut parameters = Vec::with_capacity(function.parameters.len());
        for parameter in &function.parameters {
            parameters.push(ParameterType {
                ty: self.resolve_type(&parameter.ty)?,
                compile_time: parameter.compile_time,
            });
        }
        let result = function
            .result
            .as_ref()
            .map(|ty| self.resolve_type(ty))
            .transpose()?
            .unwrap_or(Type::Unit);
        Ok(Signature {
            parameters,
            result: Box::new(result),
            compile_time_only: function.compile_time_only,
        })
    }

    fn resolve_type(&self, ty: &TypeName) -> Result<Type, Diagnostic> {
        builtin_type(&ty.name.text)
            .or_else(|| {
                self.structs
                    .contains_key(&ty.name.text)
                    .then(|| Type::Struct(ty.name.text.clone()))
            })
            .ok_or_else(|| error(&ty.name.span, format!("unknown type '{}'", ty.name.text)))
    }

    fn function_body(&mut self, function: &Function) -> Result<(), Diagnostic> {
        let signature = self.signature(function)?;
        let saved_context = self.compile_time_context;
        let saved_result = self.expected_result.take();
        let saved_return = self.saw_return;
        let saved_scopes = std::mem::take(&mut self.scopes);
        self.compile_time_context = function.compile_time_only;
        self.expected_result = Some((*signature.result).clone());
        self.saw_return = false;
        self.scopes.push(HashMap::new());
        for (parameter, ty) in function.parameters.iter().zip(&signature.parameters) {
            self.insert_local(
                &parameter.name,
                Value::new(
                    ty.ty.clone(),
                    function.compile_time_only || parameter.compile_time,
                ),
            )?;
        }
        let body = self.block_contents(&function.body)?;
        let saw_return = self.saw_return;
        self.scopes.pop();
        self.scopes = saved_scopes;
        self.compile_time_context = saved_context;
        self.expected_result = saved_result;
        self.saw_return = saved_return;

        if saw_return {
            if body.ty != Type::Never {
                return Err(error(
                    &function.body.span,
                    "function uses 'return' but a path can finish without returning",
                ));
            }
        } else {
            self.expect_type(&signature.result, &body.ty, &function.body.span)?;
            self.ensure_i32_fit(&body, &function.body.span)?;
        }
        Ok(())
    }

    fn binding(&mut self, binding: &Binding, top_level: bool) -> Result<(), Diagnostic> {
        if matches!(binding.value.kind, ExprKind::StructType(_))
            && (!top_level || !binding.compile_time)
        {
            return Err(error(
                &binding.span,
                "struct types currently need a top-level 'comp' binding",
            ));
        }
        let value = self.expr(&binding.value)?;
        self.ensure_i32_fit(&value, &binding.value.span)?;
        if binding.compile_time && !value.known_at_compile_time {
            return Err(error(
                &binding.value.span,
                "compile-time binding needs a compile-time-known value",
            ));
        }
        let mut stored = value;
        stored.known_at_compile_time &= binding.compile_time || !binding.mutable;
        if !stored.known_at_compile_time {
            stored.constant = None;
        }
        if top_level {
            self.globals.insert(binding.name.text.clone(), stored);
        } else {
            self.insert_local(&binding.name, stored)?;
        }
        Ok(())
    }

    fn block(&mut self, block: &Block) -> Result<Value, Diagnostic> {
        self.scopes.push(HashMap::new());
        let result = self.block_contents(block);
        self.scopes.pop();
        result
    }

    fn block_contents(&mut self, block: &Block) -> Result<Value, Diagnostic> {
        let mut definitely_returns = false;
        for statement in &block.statements {
            match statement {
                Statement::Binding(binding) => self.binding(binding, false)?,
                Statement::Expr(expr) => {
                    let value = self.expr(expr)?;
                    self.ensure_i32_fit(&value, &expr.span)?;
                    definitely_returns |= value.ty == Type::Never;
                }
                Statement::Return { value, span } => {
                    let expected = self
                        .expected_result
                        .clone()
                        .ok_or_else(|| error(span, "'return' is only allowed inside a function"))?;
                    let actual = if let Some(expr) = value {
                        let actual = self.expr(expr)?;
                        self.ensure_i32_fit(&actual, &expr.span)?;
                        actual.ty
                    } else {
                        Type::Unit
                    };
                    self.expect_type(&expected, &actual, span)?;
                    self.saw_return = true;
                    definitely_returns = true;
                }
            }
        }
        let tail = if let Some(expr) = &block.tail {
            let tail = self.expr(expr)?;
            self.ensure_i32_fit(&tail, &expr.span)?;
            tail
        } else {
            Value::new(Type::Unit, true)
        };
        if definitely_returns || tail.ty == Type::Never {
            Ok(Value::new(Type::Never, false))
        } else {
            Ok(tail)
        }
    }

    fn expr(&mut self, expr: &Expr) -> Result<Value, Diagnostic> {
        let value = match &expr.kind {
            ExprKind::StructType(_) => Value::new(Type::Type, true),
            ExprKind::StructLiteral { ty, fields } => {
                let definition =
                    self.structs.get(&ty.text).cloned().ok_or_else(|| {
                        error(&ty.span, format!("unknown struct type '{}'", ty.text))
                    })?;
                let mut seen = HashSet::new();
                let mut all_known = true;
                for (name, field_expr) in fields {
                    if !seen.insert(name.text.as_str()) {
                        return Err(error(
                            &name.span,
                            format!("duplicate field '{}'", name.text),
                        ));
                    }
                    let expected = definition
                        .fields
                        .iter()
                        .find(|(field, _)| field == &name.text)
                        .map(|(_, ty)| ty)
                        .ok_or_else(|| {
                            error(
                                &name.span,
                                format!("unknown field '{}' on struct '{}'", name.text, ty.text),
                            )
                        })?;
                    let actual = self.expr(field_expr)?;
                    self.expect_type(expected, &actual.ty, &field_expr.span)?;
                    self.ensure_i32_fit(&actual, &field_expr.span)?;
                    all_known &= actual.known_at_compile_time;
                }
                for (name, _) in &definition.fields {
                    if !seen.contains(name.as_str()) {
                        return Err(error(
                            &expr.span,
                            format!("missing field '{name}' in struct '{}'", ty.text),
                        ));
                    }
                }
                Value::new(Type::Struct(ty.text.clone()), all_known)
            }
            ExprKind::DfIr {
                block,
                action,
                arguments,
                tags,
                default_tags,
            } => {
                if self.compile_time_context {
                    return Err(error(
                        &expr.span,
                        "#dfir is only available in runtime functions",
                    ));
                }
                if self.target == Some(Target::Pc) {
                    return Err(error(
                        &expr.span,
                        "#dfir is only available for the DF target",
                    ));
                }
                if block.text == "game_value" {
                    if !arguments.is_empty() || !tags.is_empty() || *default_tags {
                        return Err(error(
                            &expr.span,
                            "DF game values do not take args or tags yet",
                        ));
                    }
                    let spec = dfir::game_value(action).ok_or_else(|| {
                        error(&expr.span, format!("unknown DF game value '{action}'"))
                    })?;
                    let ty = match spec["icon"]["returnType"].as_str() {
                        Some("TEXT") => Type::DfString,
                        Some("NUMBER") => Type::DfNum,
                        Some("LOCATION") => Type::DfLocation,
                        _ => {
                            return Err(error(
                                &expr.span,
                                format!("DF game value '{action}' has an unsupported result type"),
                            ));
                        }
                    };
                    Value::new(ty, false)
                } else {
                    if !matches!(
                        block.text.as_str(),
                        "player_action" | "game_action" | "set_var" | "select_obj"
                    ) {
                        return Err(error(
                            &block.span,
                            "#dfir supports action blocks, not event headers",
                        ));
                    }
                    let spec = dfir::action(&block.text, action).ok_or_else(|| {
                        error(
                            &expr.span,
                            format!("unknown DF action '{} {}'", block.text, action),
                        )
                    })?;
                    if spec["legacy"] == true {
                        let replacement = spec["replacement"].as_str().unwrap_or("");
                        let suffix = if replacement.is_empty() {
                            String::new()
                        } else {
                            format!("; use '{replacement}' instead")
                        };
                        self.warnings.push(Diagnostic {
                            span: expr.span.clone(),
                            message: format!(
                                "DF action '{} {}' is legacy{suffix}",
                                block.text,
                                spec["action"].as_str().unwrap()
                            ),
                        });
                    }
                    let specs = spec["args"].as_array().unwrap();
                    let required = specs
                        .iter()
                        .filter(|s| s["optional"] == false && s["type"] != "NONE")
                        .count();
                    let plural = specs.last().is_some_and(|s| s["plural"] == true);
                    let first_tag_slot = spec["tags"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|tag| tag["slot"].as_u64())
                        .min()
                        .unwrap_or(27) as usize;
                    if arguments.len() < required
                        || (!plural && arguments.len() > specs.len())
                        || arguments.len() > first_tag_slot
                    {
                        return Err(error(
                            &expr.span,
                            format!(
                                "DF action '{} {}' expects {}{} arguments (up to {first_tag_slot} available code slots)",
                                block.text,
                                action,
                                required,
                                if plural { " or more" } else { "" }
                            ),
                        ));
                    }
                    for (index, argument) in arguments.iter().enumerate() {
                        let actual = self.expr(argument)?;
                        let spec = &specs[index.min(specs.len() - 1)];
                        let expected = spec["type"].as_str().unwrap_or("NONE");
                        let valid = match expected {
                            "VARIABLE" => matches!(actual.ty, Type::I32 | Type::DfNum),
                            "NUMBER" => matches!(actual.ty, Type::I32 | Type::DfNum),
                            "TEXT" | "COMPONENT" => {
                                matches!(
                                    actual.ty,
                                    Type::Str | Type::I32 | Type::DfNum | Type::DfString
                                )
                            }
                            "LOCATION" => matches!(actual.ty, Type::DfLocation),
                            "SOUND" => matches!(actual.ty, Type::DfSound),
                            "ANY_TYPE" => matches!(
                                actual.ty,
                                Type::Str
                                    | Type::I32
                                    | Type::DfNum
                                    | Type::DfLocation
                                    | Type::DfSound
                                    | Type::DfString
                            ),
                            _ => false,
                        };
                        if !valid {
                            return Err(error(
                                &argument.span,
                                format!(
                                    "DF argument {} needs {}; this source form currently supports text, numbers, locations, and sounds",
                                    index + 1,
                                    expected
                                ),
                            ));
                        }
                        self.ensure_i32_fit(&actual, &argument.span)?;
                    }
                    let mut seen = HashSet::new();
                    for (name, option) in tags {
                        if !seen.insert(name.clone()) {
                            return Err(error(&expr.span, format!("duplicate DF tag '{name}'")));
                        }
                        let tag = dfir::tag(spec, name).ok_or_else(|| {
                            error(
                                &expr.span,
                                format!("unknown DF tag '{name}' for action '{action}'"),
                            )
                        })?;
                        if !tag["options"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|value| value == option)
                        {
                            return Err(error(
                                &expr.span,
                                format!("invalid option '{option}' for DF tag '{name}'"),
                            ));
                        }
                    }
                    if !*default_tags
                        && spec["tags"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|tag| !seen.contains(tag["name"].as_str().unwrap()))
                    {
                        return Err(error(
                            &expr.span,
                            "DF action tags must all be specified or include '..default'",
                        ));
                    }
                    Value::new(Type::Unit, false)
                }
            }
            ExprKind::Integer(text) => {
                let normalized = text.replace('_', "");
                let integer = normalized
                    .parse::<BigInt>()
                    .map_err(|_| error(&expr.span, "invalid integer literal"))?;
                Value::constant(Type::I32, Constant::Integer(integer))
            }
            ExprKind::String(text) => Value::constant(Type::Str, Constant::String(text.clone())),
            ExprKind::Boolean(value) => Value::constant(Type::Bool, Constant::Boolean(*value)),
            ExprKind::Name(name) => self.lookup(name)?,
            ExprKind::Function(function) => {
                let signature = self.signature(function)?;
                self.function_body(function)?;
                Value::new(Type::Function(signature), true)
            }
            ExprKind::Block(block) => self.block(block)?,
            ExprKind::If {
                compile_time,
                condition,
                then_block,
                else_block,
            } => self.if_expr(*compile_time, condition, then_block, else_block.as_ref())?,
            ExprKind::Call { callee, arguments } => self.call(callee, arguments, &expr.span)?,
            ExprKind::Unary { operator, value } => {
                let value = self.expr(value)?;
                let expected = match operator {
                    UnaryOp::Negate if value.ty == Type::DfNum => Type::DfNum,
                    UnaryOp::Negate => Type::I32,
                    UnaryOp::Not => Type::Bool,
                };
                self.expect_type(&expected, &value.ty, &expr.span)?;
                let constant = match (operator, value.constant) {
                    (UnaryOp::Negate, Some(Constant::Integer(number))) => {
                        Some(Constant::Integer(-number))
                    }
                    (UnaryOp::Not, Some(Constant::Boolean(boolean))) => {
                        Some(Constant::Boolean(!boolean))
                    }
                    _ => None,
                };
                Value {
                    ty: expected,
                    known_at_compile_time: value.known_at_compile_time,
                    constant,
                    builtin: None,
                }
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => self.binary(*operator, left, right, &expr.span)?,
            ExprKind::Member { object, member } => {
                let object = self.expr(object)?;
                let Type::Struct(name) = &object.ty else {
                    return Err(error(&member.span, "field access needs a struct value"));
                };
                let ty = self.structs[name]
                    .fields
                    .iter()
                    .find(|(field, _)| field == &member.text)
                    .map(|(_, ty)| ty.clone())
                    .ok_or_else(|| {
                        error(
                            &member.span,
                            format!("unknown field '{}' on struct '{name}'", member.text),
                        )
                    })?;
                Value::new(ty, object.known_at_compile_time)
            }
            ExprKind::Variant(_) => {
                return Err(error(
                    &expr.span,
                    "variant expressions are not supported in this core subset",
                ));
            }
        };
        self.expression_types
            .insert((expr.span.start, expr.span.end), value.ty.clone());
        Ok(value)
    }

    fn if_expr(
        &mut self,
        compile_time: bool,
        condition: &Expr,
        then_block: &Block,
        else_block: Option<&Block>,
    ) -> Result<Value, Diagnostic> {
        let condition_type = self.expr(condition)?;
        self.expect_type(&Type::Bool, &condition_type.ty, &condition.span)?;
        if compile_time {
            let Some(Constant::Boolean(selected)) = condition_type.constant else {
                return Err(error(
                    &condition.span,
                    "compile-time condition is not evaluable in this prototype stage",
                ));
            };
            let chosen = if selected {
                Some(then_block)
            } else {
                else_block
            };
            let saved_context = self.compile_time_context;
            self.compile_time_context = true;
            let result = match chosen {
                Some(block) => self.block(block),
                None => Ok(Value::new(Type::Unit, true)),
            };
            self.compile_time_context = saved_context;
            return result;
        }
        let then_value = self.block(then_block)?;
        let else_value = if let Some(block) = else_block {
            self.block(block)?
        } else {
            self.expect_type(&Type::Unit, &then_value.ty, &then_block.span)?;
            Value::new(Type::Unit, true)
        };
        let ty = if then_value.ty == Type::Never {
            else_value.ty.clone()
        } else if else_value.ty == Type::Never {
            then_value.ty.clone()
        } else {
            self.expect_type(
                &then_value.ty,
                &else_value.ty,
                else_block.map_or(&then_block.span, |block| &block.span),
            )?;
            then_value.ty.clone()
        };
        Ok(Value::new(ty, false))
    }

    fn call(
        &mut self,
        callee: &Expr,
        arguments: &[Expr],
        span: &std::ops::Range<usize>,
    ) -> Result<Value, Diagnostic> {
        let callee_value = self.expr(callee)?;
        let builtin = callee_value.builtin;
        let Type::Function(signature) = callee_value.ty else {
            return Err(error(&callee.span, "value is not callable"));
        };
        if signature.compile_time_only && !self.compile_time_context {
            return Err(error(
                span,
                "compile-time-only function cannot be called at runtime",
            ));
        }
        if arguments.len() != signature.parameters.len() {
            return Err(error(
                span,
                format!(
                    "expected {} argument(s), found {}",
                    signature.parameters.len(),
                    arguments.len()
                ),
            ));
        }
        let mut all_known = true;
        for (index, (argument, parameter)) in
            arguments.iter().zip(&signature.parameters).enumerate()
        {
            let value = self.expr(argument)?;
            if matches!(builtin, Some(Builtin::RegisterPcEntry)) && index == 0 {
                if !is_pc_entry_type(&value.ty) {
                    return Err(error(
                        &argument.span,
                        "PC entry must be fn() -> i32 or fn(PC_IO) -> i32",
                    ));
                }
            } else if matches!(builtin, Some(Builtin::RegisterDfHandler)) && index == 1 {
                if !is_df_handler_type(&value.ty) {
                    return Err(error(
                        &argument.span,
                        "DF handler must be fn() or fn(DF_PLAYER), returning unit",
                    ));
                }
            } else {
                self.expect_type(&parameter.ty, &value.ty, &argument.span)?;
            }
            self.ensure_i32_fit(&value, &argument.span)?;
            if parameter.compile_time && !value.known_at_compile_time {
                return Err(error(
                    &argument.span,
                    "argument must be known at compile time",
                ));
            }
            if signature.compile_time_only && !value.known_at_compile_time {
                return Err(error(
                    &argument.span,
                    "compile-time-only call needs compile-time-known arguments",
                ));
            }
            all_known &= value.known_at_compile_time;
        }
        if let Some(Builtin::BuildTarget) = builtin {
            let target = self.target.ok_or_else(|| {
                error(
                    span,
                    "build_target() requires a selected target; pass --target",
                )
            })?;
            return Ok(Value::constant(
                Type::Str,
                Constant::String(target.to_string()),
            ));
        }
        Ok(Value::new(
            *signature.result,
            self.compile_time_context && all_known && callee_value.known_at_compile_time,
        ))
    }

    fn binary(
        &mut self,
        operator: BinaryOp,
        left: &Expr,
        right: &Expr,
        span: &std::ops::Range<usize>,
    ) -> Result<Value, Diagnostic> {
        let left = self.expr(left)?;
        let right = self.expr(right)?;
        let result = match operator {
            BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply | BinaryOp::Divide => {
                if !matches!(&left.ty, Type::I32 | Type::DfNum) {
                    return Err(error(span, "arithmetic needs i32 or DfNum operands"));
                }
                self.expect_type(&left.ty, &right.ty, span)?;
                if left.ty == Type::I32 && (left.constant.is_none() || right.constant.is_none()) {
                    self.ensure_i32_fit(&left, span)?;
                    self.ensure_i32_fit(&right, span)?;
                }
                left.ty.clone()
            }
            BinaryOp::Less | BinaryOp::LessEqual | BinaryOp::Greater | BinaryOp::GreaterEqual => {
                if !matches!(&left.ty, Type::I32 | Type::DfNum) {
                    return Err(error(span, "ordering needs i32 or DfNum operands"));
                }
                self.expect_type(&left.ty, &right.ty, span)?;
                if left.ty == Type::I32 {
                    self.ensure_i32_fit(&left, span)?;
                    self.ensure_i32_fit(&right, span)?;
                }
                Type::Bool
            }
            BinaryOp::Equal | BinaryOp::NotEqual => {
                self.expect_type(&left.ty, &right.ty, span)?;
                if matches!(&left.ty, Type::Struct(_)) {
                    return Err(error(span, "struct equality is not defined yet"));
                }
                self.ensure_i32_fit(&left, span)?;
                self.ensure_i32_fit(&right, span)?;
                Type::Bool
            }
        };
        let constant = match (&left.constant, &right.constant) {
            (Some(Constant::Integer(a)), Some(Constant::Integer(b))) => match operator {
                BinaryOp::Add => Some(Constant::Integer(a + b)),
                BinaryOp::Subtract => Some(Constant::Integer(a - b)),
                BinaryOp::Multiply => Some(Constant::Integer(a * b)),
                BinaryOp::Divide if *b == BigInt::from(0) => {
                    return Err(error(span, "division by zero in compile-time arithmetic"));
                }
                BinaryOp::Divide => Some(Constant::Integer(a / b)),
                BinaryOp::Equal => Some(Constant::Boolean(a == b)),
                BinaryOp::NotEqual => Some(Constant::Boolean(a != b)),
                BinaryOp::Less => Some(Constant::Boolean(a < b)),
                BinaryOp::LessEqual => Some(Constant::Boolean(a <= b)),
                BinaryOp::Greater => Some(Constant::Boolean(a > b)),
                BinaryOp::GreaterEqual => Some(Constant::Boolean(a >= b)),
            },
            (Some(Constant::Boolean(a)), Some(Constant::Boolean(b))) => match operator {
                BinaryOp::Equal => Some(Constant::Boolean(a == b)),
                BinaryOp::NotEqual => Some(Constant::Boolean(a != b)),
                _ => None,
            },
            (Some(Constant::String(a)), Some(Constant::String(b))) => match operator {
                BinaryOp::Equal => Some(Constant::Boolean(a == b)),
                BinaryOp::NotEqual => Some(Constant::Boolean(a != b)),
                _ => None,
            },
            _ => None,
        };
        Ok(Value {
            ty: result,
            known_at_compile_time: left.known_at_compile_time && right.known_at_compile_time,
            constant,
            builtin: None,
        })
    }

    fn lookup(&self, name: &Name) -> Result<Value, Diagnostic> {
        for scope in self.scopes.iter().rev() {
            if let Some(value) = scope.get(&name.text) {
                return Ok(value.clone());
            }
        }
        self.globals
            .get(&name.text)
            .cloned()
            .ok_or_else(|| error(&name.span, format!("unknown name '{}'", name.text)))
    }

    fn insert_local(&mut self, name: &Name, value: Value) -> Result<(), Diagnostic> {
        let scope = self.scopes.last_mut().expect("a local scope exists");
        if scope.insert(name.text.clone(), value).is_some() {
            return Err(error(
                &name.span,
                format!("duplicate binding '{}'", name.text),
            ));
        }
        Ok(())
    }

    fn expect_type(
        &self,
        expected: &Type,
        actual: &Type,
        span: &std::ops::Range<usize>,
    ) -> Result<(), Diagnostic> {
        if expected == actual || *actual == Type::Never {
            Ok(())
        } else {
            Err(error(
                span,
                format!("type mismatch: expected {expected:?}, found {actual:?}"),
            ))
        }
    }

    fn ensure_i32_fit(
        &self,
        value: &Value,
        span: &std::ops::Range<usize>,
    ) -> Result<(), Diagnostic> {
        if let Some(Constant::Integer(number)) = &value.constant {
            if number < &BigInt::from(i32::MIN) || number > &BigInt::from(i32::MAX) {
                return Err(error(span, "integer value does not fit i32"));
            }
        }
        Ok(())
    }
}

fn error(span: &std::ops::Range<usize>, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span: span.clone(),
        message: message.into(),
    }
}

fn is_pc_entry_type(ty: &Type) -> bool {
    let Type::Function(signature) = ty else {
        return false;
    };
    if signature.compile_time_only || *signature.result != Type::I32 {
        return false;
    }
    signature.parameters.is_empty()
        || signature.parameters.as_slice()
            == [ParameterType {
                ty: Type::PcIo,
                compile_time: false,
            }]
}

fn is_df_handler_type(ty: &Type) -> bool {
    let Type::Function(signature) = ty else {
        return false;
    };
    if signature.compile_time_only || *signature.result != Type::Unit {
        return false;
    }
    signature.parameters.is_empty()
        || signature.parameters.as_slice()
            == [ParameterType {
                ty: Type::DfPlayer,
                compile_time: false,
            }]
}

#[cfg(test)]
mod tests {
    use super::{Type, check};
    use crate::frontend::parse;

    fn checked(source: &str) -> Result<super::TypedProgram, String> {
        let program = parse(source).map_err(|error| error.message)?;
        check(program).map_err(|error| error.message)
    }

    #[test]
    fn checks_forward_calls_and_retains_expression_types() {
        let typed = checked("fn first() -> i32 { second(21) } fn second(x: i32) -> i32 { x * 2 }")
            .expect("forward call should check");
        assert!(typed.expression_types.values().any(|ty| *ty == Type::I32));
    }

    #[test]
    fn rejects_unknown_names_and_wrong_arity() {
        assert!(
            checked("fn bad() -> i32 { missing }")
                .unwrap_err()
                .contains("unknown name 'missing'")
        );
        assert!(
            checked("fn f(x: i32) -> i32 { x } fn bad() -> i32 { f() }")
                .unwrap_err()
                .contains("expected 1 argument(s), found 0")
        );
    }

    #[test]
    fn checks_branch_types_and_one_armed_if() {
        assert!(
            checked("fn bad(flag: bool) -> i32 { if flag { 1 } else { false } }")
                .unwrap_err()
                .contains("type mismatch")
        );
        assert!(
            checked("fn bad(flag: bool) { if flag { 1 } }")
                .unwrap_err()
                .contains("type mismatch")
        );
        checked("fn okay(flag: bool) { if flag {} }").expect("unit branches should check");
    }

    #[test]
    fn compile_only_calls_require_compile_context() {
        let source = "comp only = comp fn() -> i32 { 1 } fn bad() -> i32 { only() }";
        assert!(
            checked(source)
                .unwrap_err()
                .contains("compile-time-only function cannot be called at runtime")
        );
        checked("comp only = comp fn() -> i32 { 1 } comp build = comp fn() { let x = only(); }")
            .expect("compile-time function may call another compile-time function");
    }

    #[test]
    fn inactive_compile_time_branch_is_not_type_checked() {
        checked("fn example() { comp if true {} else { unknown_name; }; }")
            .expect("only selected branch should be checked");
    }

    #[test]
    fn exact_constant_arithmetic_checks_the_final_i32_value() {
        checked("fn edge() -> i32 { 2_147_483_648 - 1 }")
            .expect("an exact intermediate may exceed i32");
        checked("fn min() -> i32 { -2_147_483_648 }")
            .expect("i32 minimum uses a large positive literal before negation");
        assert!(
            checked("fn overflow() -> i32 { 2_147_483_648 }")
                .unwrap_err()
                .contains("does not fit i32")
        );
        assert!(
            checked("fn bad(x: i32) -> i32 { x + 2_147_483_648 }")
                .unwrap_err()
                .contains("does not fit i32")
        );
    }

    #[test]
    fn checks_compile_time_arguments_from_known_values() {
        checked("fn f(comp x: i32) -> i32 { x } fn caller() -> i32 { let x = 1; f(x) }")
            .expect("an immutable literal binding remains known");
        assert!(
            checked("fn f(comp x: i32) -> i32 { x } fn caller(x: i32) -> i32 { f(x) }")
                .unwrap_err()
                .contains("argument must be known at compile time")
        );
        checked("comp f = comp fn(x: i32) -> i32 { comp y = x; y }")
            .expect("all parameters of a compile-time-only function are known during calls");
    }

    #[test]
    fn pc_output_requires_an_explicit_capability() {
        checked("comp main = fn(io: PC_IO) -> i32 { pc_print(io, \"ok\"); 0 }")
            .expect("entry can pass its capability to output");
        assert!(
            checked("fn bad() { pc_print(1, \"no\"); }")
                .unwrap_err()
                .contains("expected PcIo")
        );
    }
}
