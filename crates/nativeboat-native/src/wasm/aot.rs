//! WebAssembly compiled ahead of time. The compiler translates the
//! functions of the `.wasm` files an application lists into Rust, a crate
//! per module, which the program registers at startup by the module's
//! length and hashes. An instance of a registered module runs the compiled
//! form of each function the compiler could translate, and the interpreter
//! runs the rest: the two call each other freely, with the operand slots the
//! interpreter uses (`i32`s zero-extended, floats as their bits).
//!
//! Compiled code reaches the instance through a [`Machine`]: its memory, as
//! a [`View`] it rereads after every call and `memory.grow`, its globals and
//! tables, and the functions it does not call directly. Each compiled
//! function first checks that the native stack has room, so deep recursion
//! traps as it does in V8 rather than overflowing the stack.

#[allow(unused_imports)]
use crate::prelude::*;

use super::decode::Module;
use super::exec::{self, Func, Host, Instance, Ref, Val};
use super::{FuncType, ValType};
use alloc::rc::Rc;
use core::sync::atomic::{AtomicPtr, Ordering};

pub use super::exec::{Trap, binary, unary};

/// A compiled function's entry: the function's parameters in the slots on
/// the way in, its results in them on the way out. The slots are as many as
/// the larger of the two counts.
pub type Entry = fn(&mut Machine<'_>, &mut [u64]) -> Result<(), Trap>;

/// The functions compiled of one module.
#[derive(Debug)]
pub struct Compiled {
    /// The length of the module's bytes.
    pub length: usize,
    /// The hashes of its bytes, as [`super::decode::module_hashes`] makes
    /// them.
    pub hashes: [u64; 2],
    /// The entry of each function the module defines, or `None` for those
    /// the interpreter runs.
    pub functions: &'static [Option<Entry>],
}

static NONE: &[&Compiled] = &[];
static MODULES: AtomicPtr<&'static [&'static Compiled]> =
    AtomicPtr::new(core::ptr::addr_of!(NONE).cast_mut());

/// Registers the modules the program's compiled crates hold, once, before
/// any module is instantiated.
pub fn register(modules: &'static &'static [&'static Compiled]) {
    MODULES.store(core::ptr::from_ref(modules).cast_mut(), Ordering::Release);
}

/// The compiled functions of a module, when the program has them.
pub(crate) fn compiled_for(module: &Module) -> Option<&'static Compiled> {
    // SAFETY: the pointer is a static's address, as `register` stored it.
    let modules: &'static [&'static Compiled] = unsafe { *MODULES.load(Ordering::Acquire) };
    let mut hashes = None;
    let found = modules.iter().copied().find(|compiled| {
        compiled.length == module.bytes.len()
            && compiled.functions.len() == module.bodies.len()
            && *hashes.get_or_insert_with(|| super::decode::module_hashes(&module.bytes))
                == compiled.hashes
            // Compiled code holds no references: a function with reference
            // locals never runs compiled.
            && compiled
                .functions
                .iter()
                .zip(&module.bodies)
                .all(|(entry, body)| entry.is_none() || !body.references)
    });
    trace(module, found);
    found
}

/// Reports on standard error, when `NATIVEBOAT_TRACE_WASM` is set, how
/// much of each module instantiated runs compiled.
fn trace(module: &Module, compiled: Option<&Compiled>) {
    let name = crate::JsStr::from("NATIVEBOAT_TRACE_WASM");
    if crate::platform::environment_value(&name).is_none() {
        return;
    }
    let length = module.bytes.len();
    let line = match compiled {
        Some(compiled) => format!(
            "wasm module of {length} bytes runs {} of {} functions compiled\n",
            compiled.functions.iter().flatten().count(),
            compiled.functions.len()
        ),
        None => format!("wasm module of {length} bytes runs interpreted\n"),
    };
    crate::platform::write_stderr(&line);
}

/// The compiled entry of a function an instance defines.
pub(crate) fn entry_of(instance: &Instance, index: u32) -> Option<Entry> {
    instance
        .compiled?
        .functions
        .get(index as usize)
        .copied()
        .flatten()
}

/// The native stack compiled code leaves to what it calls, the host and the
/// system: below it, a compiled call traps.
const STACK_MARGIN: usize = 256 << 10;

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
}

/// The lowest stack address compiled code may use on this thread or fiber.
fn stack_limit() -> usize {
    let (mut low, mut high) = (0, 0);
    // SAFETY: writes the running stack's bounds to the two locals.
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    low + STACK_MARGIN
}

/// Runs a compiled function of an instance with its parameters in `slots`,
/// leaving its results there.
pub(crate) fn run(
    host: &mut dyn Host,
    instance: &Rc<Instance>,
    entry: Entry,
    slots: &mut [u64],
) -> Result<(), Trap> {
    let mut machine = Machine {
        host,
        instance,
        limit: stack_limit(),
    };
    entry(&mut machine, slots)
}

/// Where an instance's memory is and how long it is, for compiled code's
/// accesses until it calls out or grows the memory.
#[derive(Clone, Copy, Debug)]
pub struct View {
    bytes: *mut u8,
    length: usize,
}

/// Reads `N` bytes at `address + offset` of a memory.
#[inline(always)]
pub fn load<const N: usize>(view: View, address: u64, offset: u32) -> Result<[u8; N], Trap> {
    let at = address as u32 as usize + offset as usize;
    if at + N > view.length {
        return Err(Trap::MemoryOutOfBounds);
    }
    // SAFETY: in bounds of the memory's bytes, which nothing resized since
    // the view was taken.
    Ok(unsafe { core::ptr::read_unaligned(view.bytes.add(at).cast::<[u8; N]>()) })
}

/// Writes `N` bytes at `address + offset` of a memory.
#[inline(always)]
pub fn store<const N: usize>(
    view: View,
    address: u64,
    offset: u32,
    bytes: [u8; N],
) -> Result<(), Trap> {
    let at = address as u32 as usize + offset as usize;
    if at + N > view.length {
        return Err(Trap::MemoryOutOfBounds);
    }
    // SAFETY: as for `load`.
    unsafe { core::ptr::write_unaligned(view.bytes.add(at).cast::<[u8; N]>(), bytes) };
    Ok(())
}

/// The instance compiled code runs in, and its host.
pub struct Machine<'a> {
    host: &'a mut dyn Host,
    instance: &'a Rc<Instance>,
    limit: usize,
}

impl core::fmt::Debug for Machine<'_> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Machine")
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}

impl Machine<'_> {
    /// Checks that the native stack has room for another compiled call.
    #[inline(always)]
    pub fn enter(&self) -> Result<(), Trap> {
        let marker = 0u8;
        let pointer = core::ptr::addr_of!(marker) as usize;
        if pointer < self.limit {
            return Err(Trap::StackOverflow);
        }
        Ok(())
    }

    /// The instance's memory, as it is now.
    #[inline(always)]
    pub fn view(&self) -> View {
        let (bytes, length) = exec::memory_view(&self.instance.memory);
        View { bytes, length }
    }

    /// A numeric global's slot.
    pub fn global(&self, index: u32) -> u64 {
        numeric_slot(&self.instance.globals()[index as usize].value.borrow())
    }

    /// Sets a numeric global from a slot.
    pub fn set_global(&self, index: u32, slot: u64) {
        let global = &self.instance.globals()[index as usize];
        *global.value.borrow_mut() = numeric_val(global.ty.ty, slot);
    }

    /// Calls a function of the instance's index space that is not called
    /// directly: an import, or one the interpreter runs.
    pub fn call(&mut self, index: u32, slots: &mut [u64]) -> Result<(), Trap> {
        let func = self.instance.funcs()[index as usize].clone();
        self.call_func(&func, slots)
    }

    /// `call_indirect`: calls the function at `element` of a table, which
    /// must have the module's type `ty`.
    pub fn call_indirect(
        &mut self,
        table: u32,
        ty: u32,
        element: u64,
        slots: &mut [u64],
    ) -> Result<(), Trap> {
        let func = {
            let elements = self.instance.tables[table as usize].elements.borrow();
            match elements.get(element as u32 as usize) {
                None => return Err(Trap::TableOutOfBounds),
                Some(None) => return Err(Trap::NullFunction),
                Some(Some(Ref::Func(func))) => func.clone(),
                Some(Some(Ref::Extern(_))) => return Err(Trap::SignatureMismatch),
            }
        };
        if func.ty() != &self.instance.module.types[ty as usize] {
            return Err(Trap::SignatureMismatch);
        }
        self.call_func(&func, slots)
    }

    fn call_func(&mut self, func: &Rc<Func>, slots: &mut [u64]) -> Result<(), Trap> {
        if let Func::Wasm {
            instance, index, ..
        } = &**func
            && let Some(entry) = entry_of(instance, *index)
        {
            let mut machine = Machine {
                host: &mut *self.host,
                instance,
                limit: self.limit,
            };
            return entry(&mut machine, slots);
        }
        let ty: &FuncType = func.ty();
        let args = ty
            .params
            .iter()
            .zip(slots.iter())
            .map(|(&param, &slot)| numeric_val(param, slot))
            .collect();
        let results = exec::invoke(&mut *self.host, func, args)?;
        for (slot, value) in slots.iter_mut().zip(results) {
            *slot = numeric_slot(&value);
        }
        Ok(())
    }

    /// `memory.size`.
    pub fn memory_size(&self) -> u64 {
        self.instance
            .memory
            .as_ref()
            .map_or(0, |memory| u64::from(memory.pages()))
    }

    /// `memory.grow`: the previous size in pages, or -1.
    pub fn memory_grow(&self, delta: u64) -> u64 {
        self.instance
            .memory
            .as_ref()
            .and_then(|memory| memory.grow(delta as u32))
            .map_or(u64::from(u32::MAX), u64::from)
    }

    /// `memory.copy`.
    pub fn memory_copy(&self, destination: u64, source: u64, length: u64) -> Result<(), Trap> {
        let (destination, source, length) = (
            destination as u32 as usize,
            source as u32 as usize,
            length as u32 as usize,
        );
        let memory = self.instance.memory.as_ref().expect("a memory");
        let mut bytes = memory.bytes.borrow_mut();
        if source + length > bytes.len() || destination + length > bytes.len() {
            return Err(Trap::MemoryOutOfBounds);
        }
        bytes.copy_within(source..source + length, destination);
        Ok(())
    }

    /// `memory.fill`.
    pub fn memory_fill(&self, destination: u64, value: u64, length: u64) -> Result<(), Trap> {
        let (destination, length) = (destination as u32 as usize, length as u32 as usize);
        let memory = self.instance.memory.as_ref().expect("a memory");
        let mut bytes = memory.bytes.borrow_mut();
        let Some(range) = bytes.get_mut(destination..destination + length) else {
            return Err(Trap::MemoryOutOfBounds);
        };
        range.fill(value as u8);
        Ok(())
    }

    /// `memory.init` of a data segment.
    pub fn memory_init(
        &self,
        data: u32,
        destination: u64,
        source: u64,
        length: u64,
    ) -> Result<(), Trap> {
        exec::memory_init(
            self.instance,
            data,
            destination as u32,
            source as u32,
            length as u32,
        )
    }

    /// `data.drop`.
    pub fn data_drop(&self, data: u32) {
        self.instance.dropped.borrow_mut()[data as usize] = true;
    }

    /// `table.size`.
    pub fn table_size(&self, table: u32) -> u64 {
        u64::from(self.instance.tables[table as usize].size())
    }
}

/// A numeric value from its slot. Compiled functions pass no references;
/// a reference slot would be null.
pub(super) fn numeric_val(ty: ValType, slot: u64) -> Val {
    match ty {
        ValType::I32 => Val::I32(slot as i32),
        ValType::I64 => Val::I64(slot as i64),
        ValType::F32 => Val::F32(slot as u32),
        ValType::F64 => Val::F64(slot),
        ValType::FuncRef | ValType::ExternRef => Val::Ref(None),
    }
}

/// A numeric value's slot, or a null reference's for a reference.
pub(super) fn numeric_slot(value: &Val) -> u64 {
    match *value {
        Val::I32(value) => u64::from(value as u32),
        Val::I64(value) => value as u64,
        Val::F32(bits) => u64::from(bits),
        Val::F64(bits) => bits,
        Val::Ref(_) => 0,
    }
}
