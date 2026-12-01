use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine;
use flate2::Compression;
use flate2::GzBuilder;
use num_bigint::BigInt;
use serde_json::{Value as JsonValue, json};

use crate::comptime::BuildPlan;
use crate::dfir;
use crate::frontend::TypedProgram;
use crate::frontend::ast::{
    BinaryOp, Binding, Block, Expr, ExprKind, Function, Item, Statement, UnaryOp,
};
use crate::frontend::typecheck::{StructDef, Type};

pub fn build_df(typed: &TypedProgram, plan: &BuildPlan, output: &Path) -> Result<PathBuf, String> {
    let functions = collect_functions(typed);
    let mut items = Vec::new();
    let mut pending_functions = Vec::new();
    for handler in &plan.df_handlers {
        let event = dfir::event(&handler.event)
            .ok_or_else(|| format!("unknown DF event '{}'", handler.event))?;
        let block = event["block"].as_str().unwrap();
        let action = event["action"].as_str().unwrap();
        let mut lowerer = Lowerer {
            functions: &functions,
            structs: &typed.structs,
            expression_types: &typed.expression_types,
            scopes: Vec::new(),
            blocks: vec![
                json!({"id":"block", "block":block, "action":action, "args":{"items":[]}}),
            ],
            call_depth: 0,
            referenced: HashSet::new(),
            temp_count: 0,
            temp_prefix: handler.function.clone(),
        };
        let function = functions.get(&handler.function).ok_or_else(|| {
            format!(
                "DF handler '{}' is not a runtime function",
                handler.function
            )
        })?;
        if function.result.is_some() {
            return Err(format!(
                "DF handler '{}' must return unit",
                handler.function
            ));
        }
        let entry_args = match (handler.event.as_str(), function.parameters.as_slice()) {
            (_, []) => Vec::new(),
            (_, [parameter]) if block == "event" && parameter.ty.name.text == "DF_PLAYER" => {
                vec![Value::Player]
            }
            _ => {
                return Err(format!(
                    "DF handler '{}' has unsupported parameters for '{}'",
                    handler.function, handler.event
                ));
            }
        };
        lowerer.call(&handler.function, entry_args)?;
        pending_functions.extend(lowerer.referenced);
        items.push(template_item(
            &handler.event,
            lowerer.blocks,
            Some(&handler.event),
        )?);
    }
    let mut emitted_functions = HashSet::new();
    while let Some(name) = pending_functions.pop() {
        if !emitted_functions.insert(name.clone()) {
            continue;
        }
        let function = functions
            .get(&name)
            .ok_or_else(|| format!("DF runtime function '{name}' is unavailable"))?;
        let mut header_items = Vec::new();
        let result_destinations = if let Some(result) = &function.result {
            let is_struct = typed.structs.contains_key(&result.name.text);
            Some(
                df_result_slots(
                    &typed.structs,
                    &result.name.text,
                    &mut header_items,
                    true,
                    &mut |slot| {
                        if is_struct {
                            format!("@__flang_result_{slot}")
                        } else {
                            "@__flang_result".to_owned()
                        }
                    },
                )
                .map_err(|error| {
                    if error.starts_with("unsupported DF result type") {
                        format!(
                            "DF function '{name}' has an unsupported result type '{}': {error}",
                            result.name.text
                        )
                    } else {
                        format!("DF function '{name}': {error}")
                    }
                })?,
            )
        } else {
            None
        };
        let args = if function.parameters.len() == 1
            && function.parameters[0].ty.name.text == "DF_PLAYER"
        {
            vec![Value::Player]
        } else {
            function
                .parameters
                .iter()
                .map(|parameter| {
                    df_parameter_value(
                        &typed.structs,
                        &parameter.ty.name.text,
                        &format!("@__flang_arg_{}", parameter.name.text),
                        &mut header_items,
                    )
                })
                .collect::<Result<Vec<_>, String>>()?
        };
        let mut lowerer = Lowerer {
            functions: &functions,
            structs: &typed.structs,
            expression_types: &typed.expression_types,
            scopes: Vec::new(),
            blocks: vec![json!({
                "id":"block", "block":"func", "data":format!("flang_{name}"),
                "args":{"items":header_items}
            })],
            call_depth: 0,
            referenced: HashSet::new(),
            temp_count: 0,
            temp_prefix: name.clone(),
        };
        let result = lowerer.call(&name, args)?;
        if let (Some(result_ty), Some(destinations)) = (&function.result, &result_destinations) {
            lowerer.set_result_fields(&result_ty.name.text, destinations, &result)?;
            lowerer.blocks.push(json!({
                "id":"block", "block":"control", "action":"Return", "args":{"items":[]}
            }));
        }
        pending_functions.extend(lowerer.referenced);
        items.push(template_item(
            &format!("function:{name}"),
            lowerer.blocks,
            None,
        )?);
    }
    let artifact = serde_json::to_string_pretty(&items)
        .map_err(|error| format!("cannot serialize DF item list: {error}"))?;
    fs::write(output, format!("{artifact}\n"))
        .map_err(|error| format!("cannot write DF item list '{}': {error}", output.display()))?;
    Ok(output.to_path_buf())
}

fn df_parameter_type(ty: &str) -> Option<&'static str> {
    match ty {
        "str" | "DfString" => Some("txt"),
        "i32" | "DfNum" => Some("num"),
        "DfLocation" => Some("loc"),
        "DfSound" => Some("snd"),
        _ => None,
    }
}

fn df_result_slots(
    structs: &HashMap<String, StructDef>,
    ty: &str,
    items: &mut Vec<JsonValue>,
    header: bool,
    name_for_slot: &mut impl FnMut(usize) -> String,
) -> Result<Value, String> {
    if let Some(definition) = structs.get(ty) {
        let mut fields = HashMap::new();
        for (field, field_ty) in &definition.fields {
            fields.insert(
                field.clone(),
                df_result_slots(structs, &type_name(field_ty), items, header, name_for_slot)?,
            );
        }
        return Ok(Value::Struct(fields));
    }
    let slot = items.len();
    if slot >= 27 {
        return Err("DF function outputs exceed the 27-slot chest limit".to_owned());
    }
    let name = name_for_slot(slot);
    let value = match ty {
        "i32" | "DfNum" => Value::NumberVar {
            name: name.clone(),
            known: None,
        },
        "DfString" | "DfLocation" | "DfSound" => Value::LineVar(name.clone()),
        _ => return Err(format!("unsupported DF result type '{ty}'")),
    };
    let item = if header {
        parameter_item(&name, "var", "result", slot)
    } else {
        json!({"item":df_item(&value)?,"slot":slot})
    };
    items.push(item);
    Ok(value)
}

fn df_parameter_value(
    structs: &HashMap<String, StructDef>,
    ty: &str,
    name: &str,
    items: &mut Vec<JsonValue>,
) -> Result<Value, String> {
    if let Some(definition) = structs.get(ty) {
        let mut fields = HashMap::new();
        for (field, field_ty) in &definition.fields {
            let field_name = format!("@__flang_field_{}", items.len());
            fields.insert(
                field.clone(),
                df_parameter_value(structs, &type_name(field_ty), &field_name, items)?,
            );
        }
        return Ok(Value::Struct(fields));
    }
    let pattern = df_parameter_type(ty)
        .ok_or_else(|| format!("DF function has unsupported parameter type '{ty}'"))?;
    if items.len() >= 27 {
        return Err("DF function parameters exceed the 27-slot chest limit".to_owned());
    }
    items.push(parameter_item(name, pattern, name, items.len()));
    Ok(if ty == "i32" || ty == "DfNum" {
        Value::NumberVar {
            name: name.to_owned(),
            known: None,
        }
    } else {
        Value::LineVar(name.to_owned())
    })
}

fn type_name(ty: &Type) -> String {
    match ty {
        Type::Struct(name) => name.clone(),
        Type::I32 => "i32".to_owned(),
        Type::DfNum => "DfNum".to_owned(),
        Type::DfString => "DfString".to_owned(),
        Type::DfLocation => "DfLocation".to_owned(),
        Type::DfSound => "DfSound".to_owned(),
        Type::Str => "str".to_owned(),
        other => format!("{other:?}"),
    }
}

fn append_df_call_items(
    structs: &HashMap<String, StructDef>,
    ty: &str,
    value: &Value,
    items: &mut Vec<JsonValue>,
) -> Result<(), String> {
    if let Some(definition) = structs.get(ty) {
        let Value::Struct(fields) = value else {
            return Err("DF struct argument is unavailable".to_owned());
        };
        for (name, field_ty) in &definition.fields {
            let field = fields
                .get(name)
                .ok_or_else(|| format!("missing DF struct field '{name}'"))?;
            append_df_call_items(structs, &type_name(field_ty), field, items)?;
        }
    } else {
        df_parameter_type(ty).ok_or_else(|| format!("unsupported DF parameter type '{ty}'"))?;
        if items.len() >= 27 {
            return Err("DF function arguments exceed the 27-slot chest limit".to_owned());
        }
        items.push(json!({"item":df_item(value)?,"slot":items.len()}));
    }
    Ok(())
}

fn parameter_item(name: &str, ty: &str, description: &str, slot: usize) -> JsonValue {
    json!({
        "item":{
            "id":"pn_el",
            "data":{
                "name":name,
                "type":ty,
                "plural":false,
                "optional":false,
                "description":description,
                "note":""
            },
            "version":0
        },
        "slot":slot
    })
}

fn template_item(
    label: &str,
    blocks: Vec<JsonValue>,
    event: Option<&str>,
) -> Result<JsonValue, String> {
    let code = json!({"blocks":blocks});
    let encoded = encode_template(&code)?;
    let template_data = json!({
        "author":"flang",
        "name":format!("flang: {label}"),
        "version":1,
        "code":encoded,
    });
    let template_text = serde_json::to_string(&template_data)
        .map_err(|error| format!("cannot serialize DF template metadata: {error}"))?;
    let name_text = serde_json::to_string(&json!({
        "text":format!("flang: {label}"),
        "italic":false,
    }))
    .map_err(|error| format!("cannot serialize DF item name: {error}"))?;
    let custom_data = format!(
        "{{PublicBukkitValues:{{\"hypercube:codetemplatedata\":{}}}}}",
        snbt_string(&template_text)
    );
    let components = format!(
        "{{\"minecraft:custom_data\":{custom_data},\"minecraft:custom_name\":{}}}",
        snbt_string(&name_text)
    );
    let item_nbt = format!("{{components:{components},count:1,id:\"minecraft:ender_chest\"}}");
    let give_command = format!(
        "/give @s minecraft:ender_chest[minecraft:custom_data={custom_data},minecraft:custom_name={}]",
        snbt_string(&name_text)
    );
    Ok(json!({
        "event":event,
        "name":label,
        "item_nbt":item_nbt,
        "give_command":give_command,
    }))
}

fn encode_template(code: &JsonValue) -> Result<String, String> {
    let bytes =
        serde_json::to_vec(code).map_err(|error| format!("cannot serialize DF code: {error}"))?;
    let mut encoder = GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), Compression::best());
    encoder
        .write_all(&bytes)
        .map_err(|error| format!("cannot compress DF code: {error}"))?;
    let compressed = encoder
        .finish()
        .map_err(|error| format!("cannot finish DF compression: {error}"))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(compressed))
}

fn snbt_string(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn collect_functions(program: &TypedProgram) -> HashMap<String, &Function> {
    let mut functions = HashMap::new();
    for item in &program.program.items {
        match item {
            Item::Function { name, function, .. } if !function.compile_time_only => {
                functions.insert(name.text.clone(), function);
            }
            Item::Binding { binding, .. } => {
                if let ExprKind::Function(function) = &binding.value.kind {
                    if !function.compile_time_only {
                        functions.insert(binding.name.text.clone(), function.as_ref());
                    }
                }
            }
            _ => {}
        }
    }
    functions
}

#[derive(Clone, Debug)]
enum Value {
    Integer {
        number: BigInt,
        exact: bool,
    },
    NumberVar {
        name: String,
        known: Option<BigInt>,
    },
    GameNumVar(String),
    LineVar(String),
    Struct(HashMap<String, Value>),
    Boolean(bool),
    Condition {
        left: Box<Value>,
        operator: BinaryOp,
        right: Box<Value>,
        negated: bool,
    },
    Text(String),
    Location {
        x: i32,
        y: i32,
        z: i32,
    },
    Sound(String),
    GameValue(String),
    Player,
    Unit,
}

enum Flow {
    Value(Value),
    Return(Value),
}

// Backend IR for one DF action. Item positions and default tags are kept here
// until the final template JSON is serialized.
struct DfAction {
    block: String,
    action: String,
    items: Vec<(usize, JsonValue)>,
    tags: Vec<(usize, String, String)>,
}

impl DfAction {
    fn new(block: &str, action: &str) -> Self {
        Self {
            block: block.to_owned(),
            action: action.to_owned(),
            items: Vec::new(),
            tags: Vec::new(),
        }
    }

    fn arg(mut self, slot: usize, item: JsonValue) -> Self {
        self.items.push((slot, item));
        self
    }

    fn default_tag(mut self, slot: usize, tag: &str, option: &str) -> Self {
        self.tags.push((slot, tag.to_owned(), option.to_owned()));
        self
    }

    fn encode(self) -> JsonValue {
        let mut items: Vec<_> = self
            .items
            .into_iter()
            .map(|(slot, item)| json!({"item":item,"slot":slot}))
            .collect();
        for (slot, tag, option) in self.tags {
            items.push(json!({
                "item":{"id":"bl_tag","data":{
                    "tag":tag,"option":option,"block":self.block,"action":self.action
                },"version":0},
                "slot":slot
            }));
        }
        json!({"id":"block","block":self.block,"action":self.action,"args":{"items":items}})
    }
}

struct Lowerer<'a> {
    functions: &'a HashMap<String, &'a Function>,
    structs: &'a HashMap<String, StructDef>,
    expression_types: &'a BTreeMap<(usize, usize), Type>,
    scopes: Vec<HashMap<String, Value>>,
    blocks: Vec<JsonValue>,
    call_depth: usize,
    referenced: HashSet<String>,
    temp_count: usize,
    temp_prefix: String,
}

impl Lowerer<'_> {
    fn const_expr(&self, expr: &Expr) -> Result<Value, String> {
        match &expr.kind {
            ExprKind::Integer(text) => Ok(Value::Integer {
                number: text
                    .replace('_', "")
                    .parse()
                    .map_err(|_| "invalid integer literal".to_owned())?,
                exact: true,
            }),
            ExprKind::Boolean(value) => Ok(Value::Boolean(*value)),
            ExprKind::String(value) => Ok(Value::Text(value.clone())),
            ExprKind::Name(name) => self
                .scopes
                .iter()
                .rev()
                .find_map(|scope| scope.get(&name.text))
                .filter(|value| {
                    matches!(
                        value,
                        Value::Integer { .. } | Value::Boolean(_) | Value::Text(_)
                    )
                })
                .cloned()
                .ok_or_else(|| {
                    format!("'{}' is not a compile-time constant in DF code", name.text)
                }),
            ExprKind::Unary {
                operator: UnaryOp::Negate,
                value,
            } => match self.const_expr(value)? {
                Value::Integer { number, exact } => Ok(Value::Integer {
                    number: -number,
                    exact,
                }),
                _ => Err("invalid constant negation".to_owned()),
            },
            ExprKind::Unary {
                operator: UnaryOp::Not,
                value,
            } => match self.const_expr(value)? {
                Value::Boolean(value) => Ok(Value::Boolean(!value)),
                _ => Err("invalid constant negation".to_owned()),
            },
            ExprKind::Binary {
                operator,
                left,
                right,
            } => binary(*operator, self.const_expr(left)?, self.const_expr(right)?),
            _ => Err("comp if condition is not evaluable in the DF backend yet".to_owned()),
        }
    }

    fn binary(
        &mut self,
        operator: BinaryOp,
        left: Value,
        right: Value,
        result_type: &Type,
    ) -> Result<Value, String> {
        match operator {
            BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply | BinaryOp::Divide => {
                let known = if *result_type == Type::I32 {
                    let a = known_number(&left)?;
                    let b = known_number(&right)?;
                    let known = match operator {
                        BinaryOp::Add => a + b,
                        BinaryOp::Subtract => a - b,
                        BinaryOp::Multiply => a * b,
                        BinaryOp::Divide if b == BigInt::from(0) => {
                            return Err("DF division by zero".to_owned());
                        }
                        BinaryOp::Divide => a / b,
                        _ => unreachable!(),
                    };
                    check_i32(&known)?;
                    Some(known)
                } else if *result_type == Type::DfNum {
                    if matches!(operator, BinaryOp::Divide)
                        && known_number(&right).is_ok_and(|number| number == BigInt::from(0))
                    {
                        return Err("DF division by zero".to_owned());
                    }
                    None
                } else {
                    return Err("DF arithmetic needs i32 or DfNum operands".to_owned());
                };
                let action = match operator {
                    BinaryOp::Add => "+",
                    BinaryOp::Subtract => "-",
                    BinaryOp::Multiply => "x",
                    BinaryOp::Divide => "/",
                    _ => unreachable!(),
                };
                let name = self.next_temp();
                self.blocks.push(
                    DfAction::new("set_var", action)
                        .arg(
                            0,
                            df_item(&Value::NumberVar {
                                name: name.clone(),
                                known: None,
                            })?,
                        )
                        .arg(1, df_item(&left)?)
                        .arg(2, df_item(&right)?)
                        .encode(),
                );
                Ok(Value::NumberVar { name, known })
            }
            _ => Ok(Value::Condition {
                left: Box::new(left),
                operator,
                right: Box::new(right),
                negated: false,
            }),
        }
    }

    fn emit_if_condition(&mut self, condition: Value) -> Result<(), String> {
        let (left, action, right, negated) = match condition {
            Value::Boolean(value) => (Value::Boolean(value), "=", Value::Boolean(true), false),
            Value::Condition {
                left,
                operator,
                right,
                negated,
            } => {
                let action = match operator {
                    BinaryOp::Equal => "=",
                    BinaryOp::NotEqual => "!=",
                    BinaryOp::Less => "<",
                    BinaryOp::LessEqual => "<=",
                    BinaryOp::Greater => ">",
                    BinaryOp::GreaterEqual => ">=",
                    _ => return Err("unsupported DF condition operator".to_owned()),
                };
                (*left, action, *right, negated)
            }
            _ => return Err("DF if condition must be a bool".to_owned()),
        };
        let mut block = json!({
            "id":"block", "block":"if_var", "action":action,
            "args":{"items":[
                {"item":df_item(&left)?,"slot":0},
                {"item":df_item(&right)?,"slot":1}
            ]}
        });
        if negated {
            block["attribute"] = json!("NOT");
        }
        self.blocks.push(block);
        Ok(())
    }

    fn call(&mut self, name: &str, args: Vec<Value>) -> Result<Value, String> {
        if self.call_depth >= 64 {
            return Err(format!("DF call depth exceeded while lowering '{name}'"));
        }
        let function = self
            .functions
            .get(name)
            .ok_or_else(|| format!("DF runtime function '{name}' is unavailable"))?;
        if function.parameters.len() != args.len() {
            return Err(format!("DF call to '{name}' has wrong argument count"));
        }
        let scope = function
            .parameters
            .iter()
            .zip(args)
            .map(|(parameter, value)| {
                let value = match value {
                    Value::Integer { number, .. } if parameter.ty.name.text == "i32" => {
                        check_i32(&number)?;
                        Value::Integer {
                            number,
                            exact: false,
                        }
                    }
                    other => other,
                };
                Ok((parameter.name.text.clone(), value))
            })
            .collect::<Result<HashMap<_, _>, String>>()?;
        self.scopes.push(scope);
        self.call_depth += 1;
        let result = self.block_contents(&function.body);
        self.call_depth -= 1;
        self.scopes.pop();
        match result? {
            Flow::Value(value) | Flow::Return(value) => {
                if let Value::Integer { number, .. } = &value {
                    if function
                        .result
                        .as_ref()
                        .is_some_and(|ty| ty.name.text == "i32")
                    {
                        check_i32(number)?;
                    }
                }
                Ok(value)
            }
        }
    }

    fn block(&mut self, block: &Block) -> Result<Flow, String> {
        self.scopes.push(HashMap::new());
        let result = self.block_contents(block);
        self.scopes.pop();
        result
    }

    fn block_contents(&mut self, block: &Block) -> Result<Flow, String> {
        for statement in &block.statements {
            match statement {
                Statement::Binding(Binding { name, value, .. }) => {
                    let value = match self.expr(value)? {
                        Flow::Value(value) => value,
                        returned => return Ok(returned),
                    };
                    self.scopes
                        .last_mut()
                        .expect("DF function scope exists")
                        .insert(name.text.clone(), value);
                }
                Statement::Expr(expr) => {
                    if let Flow::Return(value) = self.expr(expr)? {
                        return Ok(Flow::Return(value));
                    }
                }
                Statement::Return { value, .. } => {
                    let value = if let Some(expr) = value {
                        match self.expr(expr)? {
                            Flow::Value(value) | Flow::Return(value) => value,
                        }
                    } else {
                        Value::Unit
                    };
                    return Ok(Flow::Return(value));
                }
            }
        }
        match &block.tail {
            Some(expr) => self.expr(expr),
            None => Ok(Flow::Value(Value::Unit)),
        }
    }

    fn expr(&mut self, expr: &Expr) -> Result<Flow, String> {
        let value = match &expr.kind {
            ExprKind::StructType(_) => {
                return Err("struct type value is unavailable at DF runtime".to_owned());
            }
            ExprKind::StructLiteral { fields, .. } => {
                let mut values = HashMap::new();
                for (name, field) in fields {
                    let Flow::Value(value) = self.expr(field)? else {
                        return Err("return in struct field is unsupported".to_owned());
                    };
                    values.insert(name.text.clone(), value);
                }
                Value::Struct(values)
            }
            ExprKind::DfIr {
                block,
                action,
                arguments,
                tags,
                default_tags,
            } => {
                if block.text == "game_value" {
                    let spec = dfir::game_value(action)
                        .ok_or_else(|| format!("unknown DF game value '{action}'"))?;
                    Value::GameValue(spec["icon"]["name"].as_str().unwrap().to_owned())
                } else {
                    let spec = dfir::action(&block.text, action)
                        .ok_or_else(|| format!("unknown DF action '{} {}'", block.text, action))?;
                    let sign_name = spec["action"].as_str().unwrap();
                    let mut emitted = DfAction::new(&block.text, sign_name);
                    for (slot, argument) in arguments.iter().enumerate() {
                        let Flow::Value(value) = self.expr(argument)? else {
                            return Err("return in #dfir argument is unsupported".to_owned());
                        };
                        let specs = spec["args"].as_array().unwrap();
                        let expected = specs[slot.min(specs.len() - 1)]["type"]
                            .as_str()
                            .unwrap_or("NONE");
                        if expected == "VARIABLE"
                            && !matches!(
                                value,
                                Value::NumberVar { .. } | Value::GameNumVar(_) | Value::LineVar(_)
                            )
                        {
                            return Err(format!(
                                "DF action '{} {}' argument {} requires a variable reference",
                                block.text,
                                sign_name,
                                slot + 1
                            ));
                        }
                        emitted = emitted.arg(slot, df_item(&value)?);
                    }
                    for tag in spec["tags"].as_array().unwrap() {
                        let name = tag["name"].as_str().unwrap();
                        let explicit = tags
                            .iter()
                            .find(|(key, _)| key == name)
                            .map(|(_, value)| value.as_str());
                        let option = explicit.or_else(|| {
                            if *default_tags {
                                tag["default"].as_str()
                            } else {
                                None
                            }
                        });
                        if let Some(option) = option {
                            emitted = emitted.default_tag(
                                tag["slot"].as_u64().unwrap() as usize,
                                name,
                                option,
                            );
                        }
                    }
                    self.blocks.push(emitted.encode());
                    Value::Unit
                }
            }
            ExprKind::Integer(text) => Value::Integer {
                number: text
                    .replace('_', "")
                    .parse()
                    .map_err(|_| "invalid DF integer literal".to_owned())?,
                exact: true,
            },
            ExprKind::Boolean(value) => Value::Boolean(*value),
            ExprKind::String(value) => Value::Text(value.clone()),
            ExprKind::Name(name) => self
                .scopes
                .iter()
                .rev()
                .find_map(|scope| scope.get(&name.text))
                .cloned()
                .ok_or_else(|| format!("DF runtime value '{}' is unavailable", name.text))?,
            ExprKind::Block(block) => return self.block(block),
            ExprKind::If {
                compile_time,
                condition,
                then_block,
                else_block,
            } => {
                if *compile_time {
                    let Value::Boolean(selected) = self.const_expr(condition)? else {
                        return Err("comp if needs a compile-time boolean condition".to_owned());
                    };
                    return match (selected, else_block) {
                        (true, _) => self.block(then_block),
                        (false, Some(block)) => self.block(block),
                        (false, None) => Ok(Flow::Value(Value::Unit)),
                    };
                }
                let Flow::Value(condition) = self.expr(condition)? else {
                    return Err("return in DF condition is unsupported".to_owned());
                };
                self.emit_if_condition(condition)?;
                self.blocks
                    .push(json!({"id":"bracket","direct":"open","type":"norm"}));
                let then_result = self.block(then_block)?;
                if !matches!(then_result, Flow::Value(Value::Unit)) {
                    return Err("DF runtime if branches must finish with unit for now".to_owned());
                }
                self.blocks
                    .push(json!({"id":"bracket","direct":"close","type":"norm"}));
                if let Some(block) = else_block {
                    self.blocks.push(json!({"id":"block","block":"else"}));
                    self.blocks
                        .push(json!({"id":"bracket","direct":"open","type":"norm"}));
                    let else_result = self.block(block)?;
                    if !matches!(else_result, Flow::Value(Value::Unit)) {
                        return Err(
                            "DF runtime if branches must finish with unit for now".to_owned()
                        );
                    }
                    self.blocks
                        .push(json!({"id":"bracket","direct":"close","type":"norm"}));
                }
                return Ok(Flow::Value(Value::Unit));
            }
            ExprKind::Call { callee, arguments } => {
                let ExprKind::Name(name) = &callee.kind else {
                    return Err("indirect DF calls are not supported yet".to_owned());
                };
                let mut args = Vec::new();
                for argument in arguments {
                    match self.expr(argument)? {
                        Flow::Value(value) => args.push(value),
                        returned => return Ok(returned),
                    }
                }
                if let Some(value) = self.df_builtin(&name.text, &args)? {
                    value
                } else {
                    let function = self.functions.get(&name.text).ok_or_else(|| {
                        format!("DF runtime function '{}' is unavailable", name.text)
                    })?;
                    if function.parameters.len() != args.len()
                        || (function.parameters.len() == 1
                            && function.parameters[0].ty.name.text == "DF_PLAYER"
                            && !matches!(args.as_slice(), [Value::Player]))
                        || (function
                            .parameters
                            .iter()
                            .any(|parameter| parameter.ty.name.text == "DF_PLAYER")
                            && !(function.parameters.len() == 1
                                && matches!(args.as_slice(), [Value::Player])))
                    {
                        return Err(format!(
                            "DF call to '{}' has unsupported parameters",
                            name.text
                        ));
                    }
                    let mut call_items = Vec::new();
                    self.referenced.insert(name.text.clone());
                    let result = if let Some(result_type) = &function.result {
                        let base = self.next_temp();
                        let is_struct = self.structs.contains_key(&result_type.name.text);
                        df_result_slots(
                            self.structs,
                            &result_type.name.text,
                            &mut call_items,
                            false,
                            &mut |slot| {
                                if is_struct {
                                    format!("{base}_{slot}")
                                } else {
                                    base.clone()
                                }
                            },
                        )
                        .map_err(|error| {
                            if error.starts_with("unsupported DF result type") {
                                format!(
                                    "DF call to '{}' has an unsupported result type '{}': {error}",
                                    name.text, result_type.name.text
                                )
                            } else {
                                format!("DF call to '{}': {error}", name.text)
                            }
                        })?
                    } else {
                        Value::Unit
                    };
                    for (parameter, argument) in function.parameters.iter().zip(&args) {
                        if parameter.ty.name.text != "DF_PLAYER" {
                            append_df_call_items(
                                self.structs,
                                &parameter.ty.name.text,
                                argument,
                                &mut call_items,
                            )?;
                        }
                    }
                    self.blocks.push(json!({
                        "id":"block", "block":"call_func", "data":format!("flang_{}", name.text), "args":{"items":call_items}
                    }));
                    result
                }
            }
            ExprKind::Unary { operator, value } => {
                let Flow::Value(value) = self.expr(value)? else {
                    return Err("return in DF unary expression is unsupported".to_owned());
                };
                let is_df_num = self
                    .expression_types
                    .get(&(expr.span.start, expr.span.end))
                    .is_some_and(|ty| *ty == Type::DfNum);
                match (operator, value) {
                    (UnaryOp::Negate, value) if is_df_num => {
                        let name = self.next_temp();
                        self.blocks.push(
                            DfAction::new("set_var", "-")
                                .arg(
                                    0,
                                    df_item(&Value::NumberVar {
                                        name: name.clone(),
                                        known: None,
                                    })?,
                                )
                                .arg(
                                    1,
                                    df_item(&Value::Integer {
                                        number: BigInt::from(0),
                                        exact: false,
                                    })?,
                                )
                                .arg(2, df_item(&value)?)
                                .encode(),
                        );
                        Value::NumberVar { name, known: None }
                    }
                    (UnaryOp::Negate, Value::Integer { number, exact }) => Value::Integer {
                        number: -number,
                        exact,
                    },
                    (UnaryOp::Not, Value::Boolean(value)) => Value::Boolean(!value),
                    (
                        UnaryOp::Not,
                        Value::Condition {
                            left,
                            operator,
                            right,
                            negated,
                        },
                    ) => Value::Condition {
                        left,
                        operator,
                        right,
                        negated: !negated,
                    },
                    _ => return Err("invalid DF unary expression".to_owned()),
                }
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let Flow::Value(left) = self.expr(left)? else {
                    return Err("return in DF binary expression is unsupported".to_owned());
                };
                let Flow::Value(right) = self.expr(right)? else {
                    return Err("return in DF binary expression is unsupported".to_owned());
                };
                let result_type = self
                    .expression_types
                    .get(&(expr.span.start, expr.span.end))
                    .ok_or_else(|| "missing type for DF binary expression".to_owned())?
                    .clone();
                self.binary(*operator, left, right, &result_type)?
            }
            ExprKind::Member { object, member } => {
                let Flow::Value(object) = self.expr(object)? else {
                    return Err("return in field access is unsupported".to_owned());
                };
                let Value::Struct(fields) = object else {
                    return Err("field access needs a struct value".to_owned());
                };
                fields
                    .get(&member.text)
                    .cloned()
                    .ok_or_else(|| format!("missing DF struct field '{}'", member.text))?
            }
            ExprKind::Function(_) | ExprKind::Variant(_) => {
                return Err("expression is not supported by the DF backend yet".to_owned());
            }
        };
        Ok(Flow::Value(value))
    }

    fn send_message(&mut self, text: &str) -> Result<(), String> {
        if text.chars().count() > 10_000 {
            return Err("DF text exceeds the 10000 character limit".to_owned());
        }
        self.send_message_item(df_item(&Value::Text(text.to_owned()))?)
    }

    fn send_message_item(&mut self, message: JsonValue) -> Result<(), String> {
        let spec = dfir::action("player_action", "SendMessage").unwrap();
        let mut action = DfAction::new("player_action", "SendMessage").arg(0, message);
        for tag in spec["tags"].as_array().unwrap() {
            action = action.default_tag(
                tag["slot"].as_u64().unwrap() as usize,
                tag["name"].as_str().unwrap(),
                tag["default"].as_str().unwrap(),
            );
        }
        self.blocks.push(action.encode());
        Ok(())
    }

    fn df_builtin(&mut self, name: &str, args: &[Value]) -> Result<Option<Value>, String> {
        let value = match name {
            "df_send_message" => {
                let [Value::Player, Value::Text(text)] = args else {
                    return Err("df_send_message needs a DF_PLAYER and text".to_owned());
                };
                self.send_message(text)?;
                Value::Unit
            }
            "df_num" => {
                let [value @ Value::Integer { .. } | value @ Value::NumberVar { .. }] = args else {
                    return Err("df_num needs an i32 value".to_owned());
                };
                value.clone()
            }
            "df_location" => {
                let [x, y, z] = args else {
                    return Err("df_location needs x, y, z coordinates".to_owned());
                };
                let coordinate = |value: &Value| -> Result<i32, String> {
                    let number = known_number(value).map_err(|_| {
                        "df_location currently needs statically known i32 coordinates".to_owned()
                    })?;
                    check_i32(&number)?;
                    number
                        .to_string()
                        .parse::<i32>()
                        .map_err(|_| "location coordinate does not fit i32".to_owned())
                };
                Value::Location {
                    x: coordinate(x)?,
                    y: coordinate(y)?,
                    z: coordinate(z)?,
                }
            }
            "df_sound" => {
                let [Value::Text(id)] = args else {
                    return Err("df_sound needs a statically known sound ID".to_owned());
                };
                if !dfir::sound_id_exists(id) {
                    return Err(format!(
                        "unknown Minecraft sound ID '{id}' in the bundled action dump"
                    ));
                }
                Value::Sound(id.clone())
            }
            "df_game_set_num" => {
                let [Value::Text(key), value] = args else {
                    return Err("df_game_set_num needs a constant key and DfNum".to_owned());
                };
                let variable = game_variable(key)?;
                self.blocks.push(
                    DfAction::new("set_var", "=")
                        .arg(0, df_item(&Value::GameNumVar(variable))?)
                        .arg(1, df_item(value)?)
                        .encode(),
                );
                Value::Unit
            }
            "df_game_increment_num" => {
                let [Value::Text(key)] = args else {
                    return Err("df_game_increment_num needs a constant key".to_owned());
                };
                let variable = Value::GameNumVar(game_variable(key)?);
                self.blocks.push(
                    DfAction::new("set_var", "+=")
                        .arg(0, df_item(&variable)?)
                        .arg(
                            1,
                            df_item(&Value::Integer {
                                number: BigInt::from(1),
                                exact: false,
                            })?,
                        )
                        .encode(),
                );
                variable
            }
            "df_game_get_num" => {
                let [Value::Text(key)] = args else {
                    return Err("df_game_get_num needs a constant key".to_owned());
                };
                Value::GameNumVar(game_variable(key)?)
            }
            "df_send_num" => {
                let [
                    Value::Player,
                    number @ (Value::Integer { .. }
                    | Value::NumberVar { .. }
                    | Value::GameNumVar(_)),
                ] = args
                else {
                    return Err("df_send_num needs a DF_PLAYER and DfNum".to_owned());
                };
                self.send_message_item(df_item(number)?)?;
                Value::Unit
            }
            _ => return Ok(None),
        };
        Ok(Some(value))
    }

    fn set_var(&mut self, name: &str, value: &Value) -> Result<(), String> {
        self.blocks.push(
            DfAction::new("set_var", "=")
                .arg(0, df_item(&Value::LineVar(name.to_owned()))?)
                .arg(1, df_item(value)?)
                .encode(),
        );
        Ok(())
    }

    fn set_result_fields(
        &mut self,
        ty: &str,
        destinations: &Value,
        result: &Value,
    ) -> Result<(), String> {
        if let Some(definition) = self.structs.get(ty) {
            let Value::Struct(destination_fields) = destinations else {
                return Err("DF result destination is not a struct".to_owned());
            };
            let Value::Struct(result_fields) = result else {
                return Err("DF result is not a struct".to_owned());
            };
            let fields = definition.fields.clone();
            for (field, field_ty) in fields {
                let destination = destination_fields
                    .get(&field)
                    .ok_or_else(|| format!("missing DF result destination field '{field}'"))?;
                let value = result_fields
                    .get(&field)
                    .ok_or_else(|| format!("missing DF result field '{field}'"))?;
                self.set_result_fields(&type_name(&field_ty), destination, value)?;
            }
            return Ok(());
        }
        let name = match destinations {
            Value::NumberVar { name, .. } | Value::LineVar(name) => name,
            _ => return Err("DF result destination must be a variable".to_owned()),
        };
        self.set_var(name, result)
    }

    fn next_temp(&mut self) -> String {
        let name = format!("@__flang_{}_{}", self.temp_prefix, self.temp_count);
        self.temp_count += 1;
        name
    }
}

fn known_number(value: &Value) -> Result<BigInt, String> {
    match value {
        Value::Integer { number, .. } => Ok(number.clone()),
        Value::NumberVar {
            known: Some(number),
            ..
        } => Ok(number.clone()),
        _ => Err("DF arithmetic currently needs a statically known i32 value".to_owned()),
    }
}

fn df_item(value: &Value) -> Result<JsonValue, String> {
    match value {
        Value::Integer { number, .. } => {
            check_i32(number)?;
            Ok(json!({"id":"num","data":{"name":number.to_string()},"version":0}))
        }
        Value::NumberVar { name, .. } | Value::LineVar(name) => Ok(json!({
            "id":"var","data":{"name":name,"scope":"line"},"version":0
        })),
        Value::GameNumVar(name) => Ok(json!({
            "id":"var","data":{"name":name,"scope":"unsaved"},"version":0
        })),
        Value::Boolean(value) => Ok(json!({
            "id":"num","data":{"name":if *value {"1"} else {"0"}},"version":0
        })),
        Value::Text(value) => Ok(json!({"id":"txt","data":{"name":value},"version":0})),
        Value::Location { x, y, z } => Ok(json!({
            "id":"loc", "data":{"isBlock":false,"loc":{
                "x":x,"y":y,"z":z,"pitch":0,"yaw":0
            }}, "version":0
        })),
        Value::Sound(id) => {
            let (version, mapping_version) = dfir::sound_versions();
            Ok(json!({
                "id":"snd", "version":version,
                "data":{"sound":id,"pitch":1.0,"vol":1.0,"mappingVersion":mapping_version}
            }))
        }
        Value::GameValue(name) => Ok(json!({
            "id":"g_val", "version":dfir::game_value_version(),
            "data":{"type":name,"target":"Default"}
        })),
        _ => Err("DF value cannot be encoded as a code item yet".to_owned()),
    }
}

fn game_variable(key: &str) -> Result<String, String> {
    if key.is_empty()
        || key.len() > 64
        || !key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(
            "DF game variable key must be 1–64 ASCII letters, digits, or underscores".to_owned(),
        );
    }
    Ok(format!("__flang_game_{key}"))
}

fn binary(operator: BinaryOp, left: Value, right: Value) -> Result<Value, String> {
    match (left, right) {
        (
            Value::Integer {
                number: a,
                exact: a_exact,
            },
            Value::Integer {
                number: b,
                exact: b_exact,
            },
        ) => Ok(match operator {
            BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply | BinaryOp::Divide => {
                let number = match operator {
                    BinaryOp::Add => a + b,
                    BinaryOp::Subtract => a - b,
                    BinaryOp::Multiply => a * b,
                    BinaryOp::Divide if b == BigInt::from(0) => {
                        return Err("DF division by zero".to_owned());
                    }
                    BinaryOp::Divide => a / b,
                    _ => unreachable!(),
                };
                let exact = a_exact && b_exact;
                if !exact {
                    check_i32(&number)?;
                }
                Value::Integer { number, exact }
            }
            BinaryOp::Equal => Value::Boolean(a == b),
            BinaryOp::NotEqual => Value::Boolean(a != b),
            BinaryOp::Less => Value::Boolean(a < b),
            BinaryOp::LessEqual => Value::Boolean(a <= b),
            BinaryOp::Greater => Value::Boolean(a > b),
            BinaryOp::GreaterEqual => Value::Boolean(a >= b),
        }),
        (Value::Boolean(a), Value::Boolean(b)) => match operator {
            BinaryOp::Equal => Ok(Value::Boolean(a == b)),
            BinaryOp::NotEqual => Ok(Value::Boolean(a != b)),
            _ => Err("invalid DF boolean operation".to_owned()),
        },
        (Value::Text(a), Value::Text(b)) => match operator {
            BinaryOp::Equal => Ok(Value::Boolean(a == b)),
            BinaryOp::NotEqual => Ok(Value::Boolean(a != b)),
            _ => Err("invalid DF text operation".to_owned()),
        },
        _ => Err("invalid DF binary operands".to_owned()),
    }
}

fn check_i32(number: &BigInt) -> Result<(), String> {
    if number < &BigInt::from(i32::MIN) || number > &BigInt::from(i32::MAX) {
        Err("DF i32 arithmetic overflow in specialized function".to_owned())
    } else {
        Ok(())
    }
}
