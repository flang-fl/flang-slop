use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{self, AbiParam, InstBuilder};
use cranelift_codegen::settings;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_module::{DataDescription, FuncId, Linkage, Module, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};
use num_bigint::BigInt;

use crate::comptime::BuildPlan;
use crate::frontend::TypedProgram;
use crate::frontend::ast::{
    BinaryOp, Binding, Block, Expr, ExprKind, Function, Item, Statement, UnaryOp,
};
use crate::frontend::typecheck::{StructDef, Type};

pub fn build_pc(typed: &TypedProgram, plan: &BuildPlan, output: &Path) -> Result<PathBuf, String> {
    let entry = plan
        .pc_entry
        .as_deref()
        .ok_or("build plan has no PC entry")?;
    let functions = collect_functions(typed);
    let reachable = reachable_functions(entry, &functions)?;

    let isa = cranelift_native::builder()
        .map_err(|message| format!("unsupported native host: {message}"))?
        .finish(settings::Flags::new(settings::builder()))
        .map_err(|error| format!("cannot configure Cranelift: {error}"))?;
    let builder = ObjectBuilder::new(isa, "flang", default_libcall_names())
        .map_err(|error| format!("cannot create object builder: {error}"))?;
    let mut module = ObjectModule::new(builder);
    let pointer_type = module.target_config().pointer_type();

    let mut ids = HashMap::new();
    for name in &reachable {
        let function = functions[name];
        let signature = signature(&module, function, &typed.structs)?;
        let id = module
            .declare_function(&format!("flang_{name}"), Linkage::Local, &signature)
            .map_err(|error| format!("cannot declare {name}: {error}"))?;
        ids.insert(name.clone(), id);
    }

    let mut write_signature = module.make_signature();
    write_signature.params.push(AbiParam::new(ir::types::I32));
    write_signature.params.push(AbiParam::new(pointer_type));
    write_signature.params.push(AbiParam::new(pointer_type));
    write_signature.returns.push(AbiParam::new(pointer_type));
    let write_id = module
        .declare_function("write", Linkage::Import, &write_signature)
        .map_err(|error| format!("cannot declare host write: {error}"))?;

    for name in &reachable {
        define_user_function(
            &mut module,
            ids[name],
            functions[name],
            typed,
            &ids,
            write_id,
            pointer_type,
        )
        .map_err(|error| format!("in function '{name}': {error}"))?;
    }
    define_main(&mut module, ids[entry], functions[entry])?;

    let object = module
        .finish()
        .emit()
        .map_err(|error| format!("cannot emit object file: {error}"))?;
    let temporary = tempfile::tempdir()
        .map_err(|error| format!("cannot create temporary directory: {error}"))?;
    let object_path = temporary.path().join("flang.o");
    fs::write(&object_path, object)
        .map_err(|error| format!("cannot write object file: {error}"))?;
    let status = Command::new("cc")
        .arg(&object_path)
        .arg("-o")
        .arg(output)
        .output()
        .map_err(|error| format!("cannot launch C linker: {error}"))?;
    if !status.status.success() {
        return Err(format!(
            "linker failed: {}",
            String::from_utf8_lossy(&status.stderr).trim()
        ));
    }
    Ok(output.to_path_buf())
}

fn collect_functions(typed: &TypedProgram) -> HashMap<String, &Function> {
    let mut functions = HashMap::new();
    for item in &typed.program.items {
        match item {
            Item::Function { name, function, .. } => {
                if !function.compile_time_only {
                    functions.insert(name.text.clone(), function);
                }
            }
            Item::Binding { binding, .. } => {
                if let ExprKind::Function(function) = &binding.value.kind {
                    if !function.compile_time_only {
                        functions.insert(binding.name.text.clone(), function.as_ref());
                    }
                }
            }
        }
    }
    functions
}

fn reachable_functions(
    entry: &str,
    functions: &HashMap<String, &Function>,
) -> Result<Vec<String>, String> {
    if !functions.contains_key(entry) {
        return Err(format!("PC entry '{entry}' is not a runtime function"));
    }
    let mut seen = HashSet::new();
    let mut pending = vec![entry.to_owned()];
    while let Some(name) = pending.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let mut calls = Vec::new();
        find_calls_in_block(&functions[&name].body, &mut calls);
        for called in calls {
            if functions.contains_key(called) {
                pending.push(called.to_owned());
            }
        }
    }
    let mut names: Vec<_> = seen.into_iter().collect();
    names.sort();
    Ok(names)
}

fn find_calls_in_block<'a>(block: &'a Block, calls: &mut Vec<&'a str>) {
    for statement in &block.statements {
        match statement {
            Statement::Binding(Binding { value, .. }) | Statement::Expr(value) => {
                find_calls_in_expr(value, calls)
            }
            Statement::Return {
                value: Some(value), ..
            } => find_calls_in_expr(value, calls),
            Statement::Return { value: None, .. } => {}
        }
    }
    if let Some(tail) = &block.tail {
        find_calls_in_expr(tail, calls);
    }
}

fn find_calls_in_expr<'a>(expr: &'a Expr, calls: &mut Vec<&'a str>) {
    match &expr.kind {
        ExprKind::DfIr { .. } => {}
        ExprKind::Call { callee, arguments } => {
            if let ExprKind::Name(name) = &callee.kind {
                calls.push(&name.text);
            }
            find_calls_in_expr(callee, calls);
            for argument in arguments {
                find_calls_in_expr(argument, calls);
            }
        }
        ExprKind::If {
            condition,
            then_block,
            else_block,
            ..
        } => {
            find_calls_in_expr(condition, calls);
            find_calls_in_block(then_block, calls);
            if let Some(block) = else_block {
                find_calls_in_block(block, calls);
            }
        }
        ExprKind::Block(block) => find_calls_in_block(block, calls),
        ExprKind::Unary { value, .. } => find_calls_in_expr(value, calls),
        ExprKind::Binary { left, right, .. } => {
            find_calls_in_expr(left, calls);
            find_calls_in_expr(right, calls);
        }
        ExprKind::Member { object, .. } => find_calls_in_expr(object, calls),
        ExprKind::StructLiteral { fields, .. } => {
            for (_, value) in fields {
                find_calls_in_expr(value, calls);
            }
        }
        _ => {}
    }
}

fn signature(
    module: &ObjectModule,
    function: &Function,
    structs: &HashMap<String, StructDef>,
) -> Result<ir::Signature, String> {
    let mut signature = module.make_signature();
    for parameter in &function.parameters {
        let ty = native_type(&parameter.ty.name.text, structs)?;
        for part in lowered_types(&ty, module.target_config().pointer_type(), structs)? {
            signature.params.push(AbiParam::new(part));
        }
    }
    if let Some(result) = &function.result {
        let ty = native_type(&result.name.text, structs)?;
        for part in lowered_types(&ty, module.target_config().pointer_type(), structs)? {
            signature.returns.push(AbiParam::new(part));
        }
    }
    Ok(signature)
}

fn define_main(
    module: &mut ObjectModule,
    entry_id: FuncId,
    entry: &Function,
) -> Result<(), String> {
    let mut signature = module.make_signature();
    signature.returns.push(AbiParam::new(ir::types::I32));
    let id = module
        .declare_function("main", Linkage::Export, &signature)
        .map_err(|error| format!("cannot declare PC main: {error}"))?;
    let mut context = module.make_context();
    context.func.signature = signature;
    let entry_ref = module.declare_func_in_func(entry_id, &mut context.func);
    let mut builder_context = FunctionBuilderContext::new();
    {
        let mut builder = FunctionBuilder::new(&mut context.func, &mut builder_context);
        let block = builder.create_block();
        builder.switch_to_block(block);
        let arguments = if entry.parameters.is_empty() {
            Vec::new()
        } else if entry.parameters.len() == 1 && entry.parameters[0].ty.name.text == "PC_IO" {
            vec![builder.ins().iconst(ir::types::I32, 1)]
        } else {
            return Err("PC entry must accept no parameters or one PC_IO".to_owned());
        };
        let call = builder.ins().call(entry_ref, &arguments);
        let result = builder.inst_results(call)[0];
        builder.ins().return_(&[result]);
        builder.seal_all_blocks();
        builder.finalize(module.target_config());
    }
    module
        .define_function(id, &mut context)
        .map_err(|error| format!("cannot define PC main: {error}"))?;
    Ok(())
}

fn define_user_function(
    module: &mut ObjectModule,
    id: FuncId,
    function: &Function,
    typed: &TypedProgram,
    ids: &HashMap<String, FuncId>,
    write_id: FuncId,
    pointer_type: ir::Type,
) -> Result<(), String> {
    let mut context = module.make_context();
    context.func.signature = signature(module, function, &typed.structs)?;
    context.func.name = ir::UserFuncName::user(0, id.as_u32());
    let target_config = module.target_config();
    let mut builder_context = FunctionBuilderContext::new();
    {
        let builder = FunctionBuilder::new(&mut context.func, &mut builder_context);
        let mut lowerer = Lowerer {
            builder,
            module,
            typed,
            ids,
            write_id,
            pointer_type,
            scopes: Vec::new(),
            data_count: 0,
        };
        let entry_block = lowerer.builder.create_block();
        lowerer
            .builder
            .append_block_params_for_function_params(entry_block);
        lowerer.builder.switch_to_block(entry_block);
        let parameters = lowerer.builder.block_params(entry_block).to_vec();
        let mut parameter_scope = HashMap::new();
        let mut offset = 0;
        for parameter in &function.parameters {
            let ty = native_type(&parameter.ty.name.text, &typed.structs)?;
            let (value, used) = Lowered::from_block(&ty, &parameters[offset..], &typed.structs)?;
            offset += used;
            parameter_scope.insert(parameter.name.text.clone(), value);
        }
        lowerer.scopes.push(parameter_scope);
        if let Some(value) = lowerer.block(&function.body)? {
            lowerer.builder.ins().return_(&value.values());
        }
        lowerer.builder.seal_all_blocks();
        lowerer.builder.finalize(target_config);
    }
    module
        .define_function(id, &mut context)
        .map_err(|error| format!("Cranelift rejected function: {error}"))?;
    Ok(())
}

#[derive(Clone)]
enum Lowered {
    Scalar(ir::Value),
    Text(ir::Value, ir::Value),
    Struct(Vec<(String, Lowered)>),
    Unit,
}

impl Lowered {
    fn values(&self) -> Vec<ir::Value> {
        match self {
            Self::Scalar(value) => vec![*value],
            Self::Text(pointer, length) => vec![*pointer, *length],
            Self::Struct(fields) => fields
                .iter()
                .flat_map(|(_, field)| field.values())
                .collect(),
            Self::Unit => Vec::new(),
        }
    }

    fn scalar(&self) -> Result<ir::Value, String> {
        match self {
            Self::Scalar(value) => Ok(*value),
            _ => Err("expected a scalar runtime value".to_owned()),
        }
    }

    fn from_block(
        ty: &Type,
        values: &[ir::Value],
        structs: &HashMap<String, StructDef>,
    ) -> Result<(Self, usize), String> {
        match ty {
            Type::I32 | Type::Bool | Type::PcIo => Ok((Self::Scalar(values[0]), 1)),
            Type::Str => Ok((Self::Text(values[0], values[1]), 2)),
            Type::Unit => Ok((Self::Unit, 0)),
            Type::Struct(name) => {
                let mut fields = Vec::new();
                let mut offset = 0;
                for (field, field_ty) in &structs[name].fields {
                    let (value, used) = Self::from_block(field_ty, &values[offset..], structs)?;
                    offset += used;
                    fields.push((field.clone(), value));
                }
                Ok((Self::Struct(fields), offset))
            }
            _ => Err(format!("cannot lower value of type {ty:?}")),
        }
    }
}

struct Lowerer<'a, 'b, 'c> {
    builder: FunctionBuilder<'a>,
    module: &'b mut ObjectModule,
    typed: &'c TypedProgram,
    ids: &'c HashMap<String, FuncId>,
    write_id: FuncId,
    pointer_type: ir::Type,
    scopes: Vec<HashMap<String, Lowered>>,
    data_count: usize,
}

impl Lowerer<'_, '_, '_> {
    fn block(&mut self, block: &Block) -> Result<Option<Lowered>, String> {
        self.scopes.push(HashMap::new());
        let result = self.block_contents(block);
        self.scopes.pop();
        result
    }

    fn block_contents(&mut self, block: &Block) -> Result<Option<Lowered>, String> {
        for statement in &block.statements {
            match statement {
                Statement::Binding(binding) => {
                    let Some(value) = self.expr(&binding.value)? else {
                        return Ok(None);
                    };
                    self.scopes
                        .last_mut()
                        .expect("block scope exists")
                        .insert(binding.name.text.clone(), value);
                }
                Statement::Expr(expr) => {
                    if self.expr(expr)?.is_none() {
                        return Ok(None);
                    }
                }
                Statement::Return { value, .. } => {
                    let value = if let Some(expr) = value {
                        let Some(value) = self.expr(expr)? else {
                            return Ok(None);
                        };
                        value
                    } else {
                        Lowered::Unit
                    };
                    self.builder.ins().return_(&value.values());
                    return Ok(None);
                }
            }
        }
        if let Some(tail) = &block.tail {
            self.expr(tail)
        } else {
            Ok(Some(Lowered::Unit))
        }
    }

    fn expr(&mut self, expr: &Expr) -> Result<Option<Lowered>, String> {
        if matches!(expr.kind, ExprKind::DfIr { .. }) {
            return Err("#dfir is only available for the DF target".to_owned());
        }
        if let Some(number) = fold_integer(expr) {
            let number = number
                .to_string()
                .parse::<i32>()
                .map_err(|_| "integer value does not fit i32".to_owned())?;
            return Ok(Some(Lowered::Scalar(
                self.builder.ins().iconst(ir::types::I32, i64::from(number)),
            )));
        }
        let value = match &expr.kind {
            ExprKind::Boolean(value) => {
                Lowered::Scalar(self.builder.ins().iconst(ir::types::I8, i64::from(*value)))
            }
            ExprKind::String(text) => self.string(text)?,
            ExprKind::Name(name) => self
                .scopes
                .iter()
                .rev()
                .find_map(|scope| scope.get(&name.text))
                .cloned()
                .ok_or_else(|| format!("runtime value '{}' is not available", name.text))?,
            ExprKind::StructLiteral { ty, fields } => {
                let definition = &self.typed.structs[&ty.text];
                let mut values = HashMap::new();
                for (name, field) in fields {
                    let Some(value) = self.expr(field)? else {
                        return Ok(None);
                    };
                    values.insert(name.text.clone(), value);
                }
                Lowered::Struct(
                    definition
                        .fields
                        .iter()
                        .map(|(name, _)| {
                            (
                                name.clone(),
                                values.remove(name).expect("checked struct field"),
                            )
                        })
                        .collect(),
                )
            }
            ExprKind::Member { object, member } => {
                let Some(object) = self.expr(object)? else {
                    return Ok(None);
                };
                let Lowered::Struct(fields) = object else {
                    return Err("field access needs a struct value".to_owned());
                };
                fields
                    .into_iter()
                    .find(|(name, _)| name == &member.text)
                    .map(|(_, value)| value)
                    .ok_or_else(|| format!("missing struct field '{}'", member.text))?
            }
            ExprKind::Block(block) => return self.block(block),
            ExprKind::If {
                compile_time,
                condition,
                then_block,
                else_block,
            } => {
                if *compile_time {
                    return Err(
                        "explicit compile-time if in runtime code is not lowered yet".to_owned(),
                    );
                }
                return self.if_expr(expr, condition, then_block, else_block.as_ref());
            }
            ExprKind::Call { callee, arguments } => {
                return self.call(callee, arguments);
            }
            ExprKind::Unary { operator, value } => {
                let Some(value) = self.expr(value)? else {
                    return Ok(None);
                };
                let value = value.scalar()?;
                let lowered = match operator {
                    UnaryOp::Negate => {
                        let wide = self.builder.ins().sextend(ir::types::I64, value);
                        let negated = self.builder.ins().ineg(wide);
                        self.checked_i32(negated)
                    }
                    UnaryOp::Not => self.builder.ins().icmp_imm_s(IntCC::Equal, value, 0),
                };
                Lowered::Scalar(lowered)
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let Some(left) = self.expr(left)? else {
                    return Ok(None);
                };
                let Some(right) = self.expr(right)? else {
                    return Ok(None);
                };
                self.binary(*operator, left, right)?
            }
            ExprKind::Integer(_) => unreachable!("integer literals are handled above"),
            ExprKind::Function(_) => {
                return Err("runtime function values are not lowered yet".to_owned());
            }
            ExprKind::DfIr { .. } | ExprKind::StructType(_) | ExprKind::Variant(_) => {
                return Err("member and variant expressions are not lowered for PC yet".to_owned());
            }
        };
        Ok(Some(value))
    }

    fn if_expr(
        &mut self,
        expr: &Expr,
        condition: &Expr,
        then_block: &Block,
        else_block: Option<&Block>,
    ) -> Result<Option<Lowered>, String> {
        let Some(condition) = self.expr(condition)? else {
            return Ok(None);
        };
        let condition = condition.scalar()?;
        let then_ir = self.builder.create_block();
        let else_ir = self.builder.create_block();
        let merge_ir = self.builder.create_block();
        let ty = self
            .typed
            .expression_types
            .get(&(expr.span.start, expr.span.end))
            .ok_or("missing checked type for if expression")?;
        for ir_ty in lowered_types(ty, self.pointer_type, &self.typed.structs)? {
            self.builder.append_block_param(merge_ir, ir_ty);
        }
        self.builder
            .ins()
            .brif(condition, then_ir, &[], else_ir, &[]);

        self.builder.switch_to_block(then_ir);
        let then_value = self.block(then_block)?;
        if let Some(value) = &then_value {
            let args: Vec<ir::BlockArg> = value.values().into_iter().map(Into::into).collect();
            self.builder.ins().jump(merge_ir, &args);
        }

        self.builder.switch_to_block(else_ir);
        let else_value = if let Some(block) = else_block {
            self.block(block)?
        } else {
            Some(Lowered::Unit)
        };
        if let Some(value) = &else_value {
            let args: Vec<ir::BlockArg> = value.values().into_iter().map(Into::into).collect();
            self.builder.ins().jump(merge_ir, &args);
        }
        if then_value.is_none() && else_value.is_none() {
            return Ok(None);
        }
        self.builder.switch_to_block(merge_ir);
        Lowered::from_block(ty, self.builder.block_params(merge_ir), &self.typed.structs)
            .map(|(value, _)| Some(value))
    }

    fn call(&mut self, callee: &Expr, arguments: &[Expr]) -> Result<Option<Lowered>, String> {
        let ExprKind::Name(name) = &callee.kind else {
            return Err("indirect runtime calls are not lowered yet".to_owned());
        };
        if name.text == "pc_print" {
            let Some(io) = self.expr(&arguments[0])? else {
                return Ok(None);
            };
            let Some(text) = self.expr(&arguments[1])? else {
                return Ok(None);
            };
            let io = io.scalar()?;
            let Lowered::Text(pointer, length) = text else {
                return Err("pc_print needs a string literal or local string".to_owned());
            };
            let write_ref = self
                .module
                .declare_func_in_func(self.write_id, self.builder.func);
            self.builder.ins().call(write_ref, &[io, pointer, length]);
            return Ok(Some(Lowered::Unit));
        }
        let id = self
            .ids
            .get(&name.text)
            .copied()
            .ok_or_else(|| format!("runtime call to '{}' is not available", name.text))?;
        let mut values = Vec::new();
        for argument in arguments {
            let Some(value) = self.expr(argument)? else {
                return Ok(None);
            };
            values.extend(value.values());
        }
        let function_ref = self.module.declare_func_in_func(id, self.builder.func);
        let call = self.builder.ins().call(function_ref, &values);
        let results = self.builder.inst_results(call);
        let Some(Type::Function(signature)) = self
            .typed
            .expression_types
            .get(&(callee.span.start, callee.span.end))
        else {
            return Err("missing checked function type".to_owned());
        };
        Lowered::from_block(&signature.result, results, &self.typed.structs)
            .map(|(value, _)| Some(value))
    }

    fn binary(
        &mut self,
        operator: BinaryOp,
        left: Lowered,
        right: Lowered,
    ) -> Result<Lowered, String> {
        let left = left.scalar()?;
        let right = right.scalar()?;
        let result = match operator {
            BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply | BinaryOp::Divide => {
                let a = self.builder.ins().sextend(ir::types::I64, left);
                let b = self.builder.ins().sextend(ir::types::I64, right);
                let wide = match operator {
                    BinaryOp::Add => self.builder.ins().iadd(a, b),
                    BinaryOp::Subtract => self.builder.ins().isub(a, b),
                    BinaryOp::Multiply => self.builder.ins().imul(a, b),
                    BinaryOp::Divide => self.builder.ins().sdiv(a, b),
                    _ => unreachable!(),
                };
                self.checked_i32(wide)
            }
            BinaryOp::Equal => self.builder.ins().icmp(IntCC::Equal, left, right),
            BinaryOp::NotEqual => self.builder.ins().icmp(IntCC::NotEqual, left, right),
            BinaryOp::Less => self.builder.ins().icmp(IntCC::SignedLessThan, left, right),
            BinaryOp::LessEqual => {
                self.builder
                    .ins()
                    .icmp(IntCC::SignedLessThanOrEqual, left, right)
            }
            BinaryOp::Greater => self
                .builder
                .ins()
                .icmp(IntCC::SignedGreaterThan, left, right),
            BinaryOp::GreaterEqual => {
                self.builder
                    .ins()
                    .icmp(IntCC::SignedGreaterThanOrEqual, left, right)
            }
        };
        Ok(Lowered::Scalar(result))
    }

    fn checked_i32(&mut self, wide: ir::Value) -> ir::Value {
        let below = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::SignedLessThan, wide, i64::from(i32::MIN));
        self.builder
            .ins()
            .trapnz(below, ir::TrapCode::unwrap_user(1));
        let above =
            self.builder
                .ins()
                .icmp_imm_s(IntCC::SignedGreaterThan, wide, i64::from(i32::MAX));
        self.builder
            .ins()
            .trapnz(above, ir::TrapCode::unwrap_user(1));
        self.builder.ins().ireduce(ir::types::I32, wide)
    }

    fn string(&mut self, text: &str) -> Result<Lowered, String> {
        let mut contents = text.as_bytes().to_vec();
        let length = contents.len();
        contents.push(0);
        let name = format!("flang_str_{}_{}", self.builder.func.name, self.data_count);
        self.data_count += 1;
        let id = self
            .module
            .declare_data(&name, Linkage::Local, false, false)
            .map_err(|error| format!("cannot declare string data: {error}"))?;
        let mut data = DataDescription::new();
        data.define(contents.into_boxed_slice());
        self.module
            .define_data(id, &data)
            .map_err(|error| format!("cannot define string data: {error}"))?;
        let global = self.module.declare_data_in_func(id, self.builder.func);
        let pointer = self.builder.ins().symbol_value(self.pointer_type, global);
        let length = self.builder.ins().iconst(self.pointer_type, length as i64);
        Ok(Lowered::Text(pointer, length))
    }
}

fn lowered_types(
    ty: &Type,
    pointer_type: ir::Type,
    structs: &HashMap<String, StructDef>,
) -> Result<Vec<ir::Type>, String> {
    Ok(match ty {
        Type::I32 | Type::PcIo => vec![ir::types::I32],
        Type::Bool => vec![ir::types::I8],
        Type::Str => vec![pointer_type, pointer_type],
        Type::Unit | Type::Never => Vec::new(),
        Type::Struct(name) => structs[name]
            .fields
            .iter()
            .map(|(_, field)| lowered_types(field, pointer_type, structs))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect(),
        other => return Err(format!("cannot lower value of type {other:?}")),
    })
}

fn native_type(name: &str, structs: &HashMap<String, StructDef>) -> Result<Type, String> {
    Ok(match name {
        "i32" => Type::I32,
        "bool" => Type::Bool,
        "str" => Type::Str,
        "unit" => Type::Unit,
        "PC_IO" => Type::PcIo,
        name if structs.contains_key(name) => Type::Struct(name.to_owned()),
        _ => return Err(format!("runtime type '{name}' is not supported on PC")),
    })
}

fn fold_integer(expr: &Expr) -> Option<BigInt> {
    match &expr.kind {
        ExprKind::Integer(text) => text.replace('_', "").parse().ok(),
        ExprKind::Unary {
            operator: UnaryOp::Negate,
            value,
        } => Some(-fold_integer(value)?),
        ExprKind::Binary {
            operator,
            left,
            right,
        } => {
            let left = fold_integer(left)?;
            let right = fold_integer(right)?;
            match operator {
                BinaryOp::Add => Some(left + right),
                BinaryOp::Subtract => Some(left - right),
                BinaryOp::Multiply => Some(left * right),
                BinaryOp::Divide if right != BigInt::from(0) => Some(left / right),
                _ => None,
            }
        }
        _ => None,
    }
}
