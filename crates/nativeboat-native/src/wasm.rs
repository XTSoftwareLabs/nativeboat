//! WebAssembly modules, run by the runtime itself: [`decode`] reads and
//! validates the binary format, [`compile`] turns each function body into
//! instructions with resolved branches, and [`exec`] instantiates modules
//! and runs their code. The JavaScript API over it is
//! `internalBinding('wasm')` ([`crate::wasm_binding`]) and
//! `internal/webassembly`.
//!
//! The core specification's instructions are supported with the finished
//! proposals JavaScript engines enable: sign extension, saturating float to
//! integer conversion, bulk memory, reference types, multiple values,
//! mutable globals and extended constant expressions. SIMD, threads,
//! exception handling, multiple memories and memory64 are not.

#[allow(unused_imports)]
use crate::prelude::*;

pub mod aot;
pub(crate) mod compile;
pub(crate) mod decode;
pub(crate) mod exec;
mod types;

pub(crate) use types::{FuncType, GlobalType, Limits, TableType, ValType};

#[cfg(test)]
mod tests;
