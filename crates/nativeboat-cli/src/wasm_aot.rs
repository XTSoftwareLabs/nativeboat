//! WebAssembly modules compiled ahead of time, as the `webAssembly` setting
//! names them: each module's functions become the Rust functions of a crate
//! of their own, which the program registers at startup (see the runtime's
//! `wasm_aot`). The runtime's decoder reads and validates the module, and
//! its body compiler resolves each function's structured control into jumps
//! with the operand-stack heights they land at; a function is translated
//! from those instructions. Its locals and operand slots become variables
//! (`l0`, `s0`, ...), holding values as the interpreter's slots do, and the
//! instructions that jumps land on start the arms of a dispatch loop.
//!
//! Functions that use references stay interpreted: those with reference
//! parameters, results or locals, and those with instructions that make,
//! test or store references, or that call functions of reference types.

use std::collections::BTreeSet;
use std::fmt::Write as _;

#[allow(dead_code)]
#[path = "../../nativeboat-native/src/wasm/compile.rs"]
mod compile;
#[allow(dead_code)]
#[path = "../../nativeboat-native/src/wasm/decode.rs"]
mod decode;
#[allow(dead_code)]
#[path = "../../nativeboat-native/src/wasm/types.rs"]
mod types;

use compile::{Body, Op, Target};
use decode::{ExternKind, Module};
// The decoder's modules import the types from here, their parent.
use types::{FuncType, GlobalType, Limits, TableType, ValType};

/// A module translated to Rust.
#[derive(Debug)]
pub(crate) struct Translation {
    pub(crate) source: String,
    /// How many of the module's functions compile.
    pub(crate) compiled: usize,
    /// How many functions the module defines.
    pub(crate) functions: usize,
}

/// Translates a module's functions into a crate's source, which defines the
/// `MODULE` the program registers.
pub(crate) fn translate(bytes: Vec<u8>) -> Result<Translation, String> {
    let hashes = decode::module_hashes(&bytes);
    let length = bytes.len();
    let module = decode::decode(bytes).map_err(|error| error.describe())?;
    let plans: Vec<Option<Plan>> = (0..module.bodies.len())
        .map(|index| plan(&module, index))
        .collect();
    let mut source = String::from(
        "#![no_std]\n#![allow(warnings, clippy::all)]\nextern crate nativeboat_native;\n\
         use nativeboat_native::wasm_aot::{binary, load, store, unary, Compiled, Entry, Machine, Trap};\n",
    );
    let translator = Translator {
        module: &module,
        plans: &plans,
        imported: module.imported(ExternKind::Func) as u32,
    };
    for (index, plan) in plans.iter().enumerate() {
        if let Some(plan) = plan {
            translator.function(&mut source, index, plan);
        }
    }
    let entries: Vec<String> = plans
        .iter()
        .enumerate()
        .map(|(index, plan)| match plan {
            Some(_) => format!("Some(e{index} as Entry)"),
            None => "None".to_owned(),
        })
        .collect();
    let _ = writeln!(
        source,
        "pub static MODULE: Compiled = Compiled {{ length: {length}, hashes: [{:#x}, {:#x}], functions: &[{}] }};",
        hashes[0],
        hashes[1],
        entries.join(", ")
    );
    Ok(Translation {
        source,
        compiled: plans.iter().flatten().count(),
        functions: plans.len(),
    })
}

/// What translating a function needs to know of its instructions: the
/// operand-stack height before each one that runs, and the instructions
/// branches land on.
#[derive(Debug)]
struct Plan {
    heights: Vec<Option<u32>>,
    leaders: BTreeSet<usize>,
}

/// Whether a function type has only numeric parameters and results.
fn numeric(ty: &FuncType) -> bool {
    !ty.params
        .iter()
        .chain(&ty.results)
        .any(|ty| ty.is_reference())
}

/// The heights and branch targets of a function the translation handles.
fn plan(module: &Module, index: usize) -> Option<Plan> {
    let body: &Body = &module.bodies[index];
    if body.references || !numeric(&module.types[module.funcs[index] as usize]) {
        return None;
    }
    let globals: Vec<GlobalType> = module.global_types();
    let mut heights = vec![None; body.ops.len()];
    let mut leaders = BTreeSet::from([0]);
    let mut pending = vec![(0usize, 0u32)];
    while let Some((start, height)) = pending.pop() {
        let (mut pc, mut height) = (start, height);
        // Validation makes every path to an instruction arrive at the same
        // height, so each is followed once.
        while heights[pc].is_none() {
            heights[pc] = Some(height);
            let mut branch = |target: &Target| {
                leaders.insert(target.pc as usize);
                pending.push((target.pc as usize, target.height + target.arity));
            };
            match body.ops[pc] {
                Op::Unreachable | Op::Return => break,
                Op::Jump(target) => {
                    branch(&Target {
                        pc: target,
                        height,
                        arity: 0,
                    });
                    break;
                }
                Op::JumpIfZero(target) => {
                    height -= 1;
                    branch(&Target {
                        pc: target,
                        height,
                        arity: 0,
                    });
                }
                Op::Br(target) => {
                    branch(&target);
                    break;
                }
                Op::BrIf(target) => {
                    height -= 1;
                    branch(&target);
                }
                Op::BrTable { start, count } => {
                    body.targets[start as usize..(start + count) as usize]
                        .iter()
                        .for_each(&mut branch);
                    break;
                }
                op => {
                    let (pops, pushes) = effect(module, &globals, op)?;
                    height = height - pops + pushes;
                }
            }
            pc += 1;
        }
    }
    Some(Plan { heights, leaders })
}

/// How many operands an instruction that does not branch takes and leaves,
/// or `None` for those the translation does not handle.
fn effect(module: &Module, globals: &[GlobalType], op: Op) -> Option<(u32, u32)> {
    let call =
        |ty: &FuncType| numeric(ty).then_some((ty.params.len() as u32, ty.results.len() as u32));
    Some(match op {
        Op::Call(func) => call(module.func_type(func)?)?,
        Op::CallIndirect { ty, .. } => {
            let (pops, pushes) = call(&module.types[ty as usize])?;
            (pops + 1, pushes)
        }
        Op::GlobalGet(global) if !globals[global as usize].ty.is_reference() => (0, 1),
        Op::GlobalSet(global) if !globals[global as usize].ty.is_reference() => (1, 0),
        Op::Drop | Op::LocalSet(_) => (1, 0),
        Op::Select => (3, 1),
        Op::LocalGet(_)
        | Op::Const(_)
        | Op::MemorySize
        | Op::TableSize(_)
        | Op::LocalI32AddConst(..)
        | Op::LocalI32Load(..)
        | Op::LocalI32Load8U(..) => (0, 1),
        Op::LocalGet2(..) => (0, 2),
        Op::LocalTee(_) | Op::DataDrop(_) | Op::LocalCopy(..) | Op::LocalSetConst(..) => (0, 0),
        Op::Numeric(code) if !compile::is_unary(code) => (2, 1),
        Op::Numeric(_)
        | Op::I32AddConst(_)
        | Op::MemoryGrow
        | Op::I32Load(_)
        | Op::I64Load(_)
        | Op::F32Load(_)
        | Op::F64Load(_)
        | Op::I32Load8S(_)
        | Op::I32Load8U(_)
        | Op::I32Load16S(_)
        | Op::I32Load16U(_)
        | Op::I64Load8S(_)
        | Op::I64Load8U(_)
        | Op::I64Load16S(_)
        | Op::I64Load16U(_)
        | Op::I64Load32S(_)
        | Op::I64Load32U(_) => (1, 1),
        Op::I32Store(_)
        | Op::I64Store(_)
        | Op::F32Store(_)
        | Op::F64Store(_)
        | Op::I32Store8(_)
        | Op::I32Store16(_)
        | Op::I64Store8(_)
        | Op::I64Store16(_)
        | Op::I64Store32(_) => (2, 0),
        Op::MemoryInit(_) | Op::MemoryCopy | Op::MemoryFill => (3, 0),
        // References and the tables that hold them.
        _ => return None,
    })
}

/// The values `count` slots from `from` hold, as call arguments.
fn slots(from: u32, count: u32) -> Vec<String> {
    (from..from + count)
        .map(|slot| format!("s{slot}"))
        .collect()
}

struct Translator<'a> {
    module: &'a Module,
    plans: &'a [Option<Plan>],
    /// How many functions the module imports, which come first in its
    /// function index space.
    imported: u32,
}

impl Translator<'_> {
    /// A compiled function `f{index}`, of its parameters, and the entry
    /// `e{index}` the interpreter calls it through.
    fn function(&self, source: &mut String, index: usize, plan: &Plan) {
        let body = &self.module.bodies[index];
        let results = self.module.types[self.module.funcs[index] as usize]
            .results
            .len();
        let parameters: String = (0..body.params)
            .map(|local| format!(", mut l{local}: u64"))
            .collect();
        let returned = match results {
            0 => "()".to_owned(),
            1 => "u64".to_owned(),
            count => format!("[u64; {count}]"),
        };
        let _ = writeln!(
            source,
            "fn f{index}(m: &mut Machine<'_>{parameters}) -> Result<{returned}, Trap> {{\nm.enter()?;"
        );
        for local in body.params..body.locals {
            let _ = writeln!(source, "let mut l{local}: u64 = 0;");
        }
        for slot in 0..body.max_height {
            let _ = writeln!(source, "let mut s{slot}: u64 = 0;");
        }
        source.push_str("let mut v = m.view();\nlet mut pc: u32 = 0;\nloop {\nmatch pc {\n");
        let mut open = false;
        for (pc, op) in body.ops.iter().enumerate() {
            let Some(height) = plan.heights[pc] else {
                continue;
            };
            if plan.leaders.contains(&pc) {
                if open {
                    let _ = writeln!(source, "pc = {pc};\n}}");
                }
                let _ = writeln!(source, "{pc} => {{");
                open = true;
            }
            if self.instruction(source, body, *op, height) {
                source.push_str("}\n");
                open = false;
            }
        }
        source.push_str("_ => return Err(Trap::Unreachable),\n}\n}\n}\n");
        let arguments: String = (0..body.params)
            .map(|slot| format!(", s[{slot}]"))
            .collect();
        let call = format!("f{index}(m{arguments})");
        let _ = writeln!(
            source,
            "fn e{index}(m: &mut Machine<'_>, s: &mut [u64]) -> Result<(), Trap> {{ {} }}",
            match results {
                0 => call,
                1 => format!("s[0] = {call}?; Ok(())"),
                count => format!("let r = {call}?; s[..{count}].copy_from_slice(&r); Ok(())"),
            }
        );
    }

    /// One instruction, at operand height `height`; whether it ends its
    /// arm, as branches that always jump do.
    fn instruction(&self, source: &mut String, body: &Body, op: Op, height: u32) -> bool {
        // The slot `depth` below the top.
        let top = |depth: u32| format!("s{}", height - depth);
        // A load of `size` bytes, converted from `b`, and a store of the
        // bytes made of `x`.
        let load = |size: u32, offset: u32, convert: &str| {
            format!(
                "{0} = {{ let b = load::<{size}>(v, {0}, {offset})?; {convert} }};",
                top(1)
            )
        };
        let store = |size: u32, offset: u32, bytes: &str| {
            format!(
                "{{ let x = {}; store::<{size}>(v, {}, {offset}, {bytes})?; }}",
                top(1),
                top(2)
            )
        };
        let line = match op {
            Op::Unreachable => "return Err(Trap::Unreachable);".to_owned(),
            Op::Jump(target) => format!("pc = {target}; continue;"),
            Op::JumpIfZero(target) => {
                format!("if {} as u32 == 0 {{ pc = {target}; continue; }}", top(1))
            }
            Op::Br(target) => branch(&target, height),
            Op::BrIf(target) => format!(
                "if {} as u32 != 0 {{ {} }}",
                top(1),
                branch(&target, height - 1)
            ),
            Op::BrTable { start, count } => {
                let targets = &body.targets[start as usize..(start + count) as usize];
                let (default, cases) = targets.split_last().expect("a default target");
                let mut arms = String::new();
                let mut seen: Vec<&Target> = Vec::new();
                for target in cases {
                    if target == default || seen.contains(&target) {
                        continue;
                    }
                    seen.push(target);
                    let indexes: Vec<String> = cases
                        .iter()
                        .enumerate()
                        .filter(|(_, case)| *case == target)
                        .map(|(index, _)| index.to_string())
                        .collect();
                    let _ = write!(
                        arms,
                        "{} => {{ {} }} ",
                        indexes.join(" | "),
                        branch(target, height - 1)
                    );
                }
                format!(
                    "match {} as u32 {{ {arms}_ => {{ {} }} }}",
                    top(1),
                    branch(default, height - 1)
                )
            }
            Op::Return => {
                let results = body.results;
                let value = match results {
                    0 => "()".to_owned(),
                    1 => top(1),
                    count => format!("[{}]", slots(height - count, count).join(", ")),
                };
                format!("return Ok({value});")
            }
            Op::Call(func) => {
                let ty = self.module.func_type(func).expect("a validated call");
                let (params, results) = (ty.params.len() as u32, ty.results.len() as u32);
                let base = height - params;
                let compiled = func
                    .checked_sub(self.imported)
                    .is_some_and(|index| self.plans[index as usize].is_some());
                if compiled {
                    let arguments: String = slots(base, params)
                        .iter()
                        .map(|slot| format!(", {slot}"))
                        .collect();
                    let call = format!("f{}(m{arguments})?", func - self.imported);
                    let assign = match results {
                        0 => format!("{call};"),
                        1 => format!("s{base} = {call};"),
                        count => {
                            let moves: String = (0..count)
                                .map(|result| format!(" s{} = r[{result}];", base + result))
                                .collect();
                            format!("let r = {call};{moves}")
                        }
                    };
                    format!("{assign} v = m.view();")
                } else {
                    call_through(&format!("m.call({func}, &mut a)?;"), base, params, results)
                }
            }
            Op::CallIndirect { ty, table } => {
                let signature = &self.module.types[ty as usize];
                let params = signature.params.len() as u32;
                let results = signature.results.len() as u32;
                let element = top(1);
                let base = height - 1 - params;
                call_through(
                    &format!("m.call_indirect({table}, {ty}, {element}, &mut a)?;"),
                    base,
                    params,
                    results,
                )
            }
            Op::Select => format!("if {} as u32 == 0 {{ {} = {}; }}", top(1), top(3), top(2)),
            Op::LocalGet(local) => format!("{} = l{local};", top(0)),
            Op::LocalSet(local) | Op::LocalTee(local) => format!("l{local} = {};", top(1)),
            Op::GlobalGet(global) => format!("{} = m.global({global});", top(0)),
            Op::GlobalSet(global) => format!("m.set_global({global}, {});", top(1)),
            Op::MemorySize => format!("{} = m.memory_size();", top(0)),
            Op::MemoryGrow => format!("{0} = m.memory_grow({0}); v = m.view();", top(1)),
            Op::Const(bits) => format!("{} = {bits:#x};", top(0)),
            Op::Numeric(code) if compile::is_unary(code) => {
                format!("{0} = unary({code:#x}, {0})?;", top(1))
            }
            Op::Numeric(code) => {
                format!("{} = binary({code:#x}, {}, {})?;", top(2), top(2), top(1))
            }
            Op::MemoryInit(data) => format!(
                "m.memory_init({data}, {}, {}, {})?;",
                top(3),
                top(2),
                top(1)
            ),
            Op::DataDrop(data) => format!("m.data_drop({data});"),
            Op::MemoryCopy => format!("m.memory_copy({}, {}, {})?;", top(3), top(2), top(1)),
            Op::MemoryFill => format!("m.memory_fill({}, {}, {})?;", top(3), top(2), top(1)),
            Op::TableSize(table) => format!("{} = m.table_size({table});", top(0)),
            Op::LocalGet2(first, second) => {
                format!("s{height} = l{first}; s{} = l{second};", height + 1)
            }
            Op::LocalCopy(from, to) => format!("l{to} = l{from};"),
            Op::LocalSetConst(local, bits) => format!("l{local} = {bits:#x};"),
            Op::I32AddConst(constant) => format!(
                "{0} = u64::from(({0} as u32).wrapping_add({constant:#x}));",
                top(1)
            ),
            Op::LocalI32AddConst(local, constant) => format!(
                "{} = u64::from((l{local} as u32).wrapping_add({constant:#x}));",
                top(0)
            ),
            Op::LocalI32Load(local, offset) => format!(
                "{} = u64::from(u32::from_le_bytes(load::<4>(v, l{local}, {offset})?));",
                top(0)
            ),
            Op::LocalI32Load8U(local, offset) => {
                format!(
                    "{} = u64::from(load::<1>(v, l{local}, {offset})?[0]);",
                    top(0)
                )
            }
            Op::I32Load(offset) | Op::F32Load(offset) | Op::I64Load32U(offset) => {
                load(4, offset, "u64::from(u32::from_le_bytes(b))")
            }
            Op::I64Load(offset) | Op::F64Load(offset) => load(8, offset, "u64::from_le_bytes(b)"),
            Op::I32Load8S(offset) => load(1, offset, "u64::from(i32::from(b[0] as i8) as u32)"),
            Op::I32Load8U(offset) | Op::I64Load8U(offset) => load(1, offset, "u64::from(b[0])"),
            Op::I32Load16S(offset) => load(
                2,
                offset,
                "u64::from(i32::from(i16::from_le_bytes(b)) as u32)",
            ),
            Op::I32Load16U(offset) | Op::I64Load16U(offset) => {
                load(2, offset, "u64::from(u16::from_le_bytes(b))")
            }
            Op::I64Load8S(offset) => load(1, offset, "i64::from(b[0] as i8) as u64"),
            Op::I64Load16S(offset) => load(2, offset, "i64::from(i16::from_le_bytes(b)) as u64"),
            Op::I64Load32S(offset) => load(4, offset, "i64::from(i32::from_le_bytes(b)) as u64"),
            Op::I32Store(offset) | Op::F32Store(offset) | Op::I64Store32(offset) => {
                store(4, offset, "(x as u32).to_le_bytes()")
            }
            Op::I64Store(offset) | Op::F64Store(offset) => store(8, offset, "x.to_le_bytes()"),
            Op::I32Store8(offset) | Op::I64Store8(offset) => store(1, offset, "[x as u8]"),
            Op::I32Store16(offset) | Op::I64Store16(offset) => {
                store(2, offset, "(x as u16).to_le_bytes()")
            }
            // `drop` leaves its value in a slot no one reads; plans leave out
            // the instructions of references.
            _ => String::new(),
        };
        source.push_str(&line);
        source.push('\n');
        matches!(
            op,
            Op::Unreachable | Op::Jump(_) | Op::Br(_) | Op::BrTable { .. } | Op::Return
        )
    }
}

/// A branch from operand height `height`: the branch's values move down to
/// the target's height, then the loop dispatches to the target.
fn branch(target: &Target, height: u32) -> String {
    let mut moves = String::new();
    for value in 0..target.arity {
        let (to, from) = (target.height + value, height - target.arity + value);
        if to != from {
            let _ = write!(moves, "s{to} = s{from}; ");
        }
    }
    format!("{moves}pc = {}; continue;", target.pc)
}

/// A call through slots: the arguments from slot `base` in, the call, and
/// the results back from slot `base`.
fn call_through(call: &str, base: u32, params: u32, results: u32) -> String {
    let mut arguments = slots(base, params);
    arguments.resize(params.max(results) as usize, "0".to_owned());
    let moves: String = (0..results)
        .map(|result| format!(" s{} = a[{result}];", base + result))
        .collect();
    format!(
        "{{ let mut a: [u64; {}] = [{}]; {call}{moves} }} v = m.view();",
        arguments.len(),
        arguments.join(", ")
    )
}

#[cfg(test)]
pub(crate) mod tests;
