//! flang compiler library: frontend, staged evaluator, and DiamondFire backend.

pub mod ast;
pub mod df;
pub mod lexer;
pub mod parser;
pub mod sema;
pub mod source;
pub mod types;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use source::Diag;

pub use sema::Compiler;

/// Compile a root file for DiamondFire: load it, run its compile-time `build`
/// entry, lower registered handlers and the functions they reach, and
/// optimize each code line.
pub fn compile_df(path: &Path) -> Result<Compiler, (Compiler, Diag)> {
    let mut compiler = Compiler::new();
    let result = (|| {
        let root = compiler.load_path(path)?;
        compiler.run_build(root)?;
        if compiler.handlers.is_empty() && compiler.lines.is_empty() {
            compiler.warnings.push(Diag::global("`build` registered no DiamondFire handlers"));
        }
        compiler.lower()?;
        if let Some(d) = compiler.check_impls().into_iter().next() {
            return Err(d);
        }
        for line in &mut compiler.lines {
            df::ir::optimize(line);
        }
        df::split::split_long_lines(&mut compiler.lines);
        Ok(())
    })();
    match result {
        Ok(()) => Ok(compiler),
        Err(d) => Err((compiler, d)),
    }
}

/// Everything an editor needs from one analysis run.
pub struct Analysis {
    pub compiler: Compiler,
    pub diags: Vec<Diag>,
}

/// Analyze `root` for editor tooling, reading open buffers from `overlays`.
///
/// Unlike [`compile_df`], this keeps going after the build to check runtime
/// functions it did not reach, and it skips the build when the root file has
/// no `build` entry (a library file).
pub fn analyze(root: &Path, overlays: HashMap<PathBuf, String>, std_path: Option<PathBuf>) -> Analysis {
    let mut compiler = Compiler::new();
    compiler.overlays = overlays;
    compiler.std_path = std_path;
    compiler.recover = true;
    let mut diags = Vec::new();
    let root_ty = match compiler.load_path(root) {
        Ok(ty) => ty,
        Err(d) => {
            diags.push(d);
            return Analysis { compiler, diags };
        }
    };
    let has_build = matches!(root_ty, types::Ty::Struct(sid) if compiler.structs[sid as usize].decls.contains_key("build"));
    if has_build {
        if let Err(d) = compiler.run_build(root_ty).and_then(|_| compiler.lower()) {
            diags.push(d);
        }
    }
    if compiler.completion.is_none() {
        let std_file = compiler.sources.files.iter().position(|f| f.name == "std/df.fl").map(|i| source::FileId(i as u32));
        // Checking unreached functions lowers them; those lines are not part of the build.
        let built = compiler.lines.len();
        diags.extend(compiler.check_unreached(std_file));
        compiler.lines.truncate(built);
    }
    diags.append(&mut compiler.recovered);
    diags.append(&mut compiler.warnings);
    let mut seen = std::collections::HashSet::new();
    diags.retain(|d| d.message != "completion" && d.message != sema::POISON && seen.insert((d.message.clone(), d.span)));
    Analysis { compiler, diags }
}
