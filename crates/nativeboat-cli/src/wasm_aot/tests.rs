use super::translate;

const I32: u8 = 0x7F;
const I64: u8 = 0x7E;
const FUNCREF: u8 = 0x70;
const EXTERNREF: u8 = 0x6F;

fn u(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}

fn name(text: &str) -> Vec<u8> {
    let mut out = u(text.len() as u64);
    out.extend_from_slice(text.as_bytes());
    out
}

fn vector(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = u(items.len() as u64);
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

fn func_type(params: &[u8], results: &[u8]) -> Vec<u8> {
    let mut out = vec![0x60];
    out.extend(u(params.len() as u64));
    out.extend_from_slice(params);
    out.extend(u(results.len() as u64));
    out.extend_from_slice(results);
    out
}

/// A function body: local groups and instructions, without the final
/// `end`.
fn body(locals: &[(u32, u8)], code: &[u8]) -> Vec<u8> {
    let mut content = u(locals.len() as u64);
    for (count, ty) in locals {
        content.extend(u(u64::from(*count)));
        content.push(*ty);
    }
    content.extend_from_slice(code);
    content.push(0x0B);
    let mut out = u(content.len() as u64);
    out.extend(content);
    out
}

fn export(name_text: &str, kind: u8, index: u32) -> Vec<u8> {
    let mut out = name(name_text);
    out.push(kind);
    out.extend(u(u64::from(index)));
    out
}

/// `main(x)`: every instruction the translation handles, in an order that
/// runs without trapping for `x = 0`.
fn main_code() -> Vec<u8> {
    let mut code = vec![
        // Compiled calls of no, one and two results; an import's call.
        0x10, 4, 0x41, 1, 0x41, 2, 0x10, 3, 0x1A, 0x1A, 0x20, 0, 0x10, 9, 0x1A, 0x10, 0, 0x21, 1,
        // call_indirect (type 1) of table 0's element 0.
        0x20, 0, 0x41, 0, 0x11, 1, 0, 0x1A, // select
        0x41, 1, 0x41, 2, 0x20, 0, 0x1B, 0x1A, // local.tee
        0x41, 5, 0x22, 1, 0x1A, // globals
        0x23, 0, 0x24, 0, // memory.size, memory.grow
        0x3F, 0, 0x40, 0, 0x1A, // a unary and a binary instruction
        0x20, 0, 0x45, 0x1A, 0x20, 0, 0x20, 0, 0x6C, 0x1A,
        // memory.init, data.drop, memory.copy, memory.fill
        0x41, 0, 0x41, 0, 0x41, 0, 0xFC, 8, 0, 0, 0xFC, 9, 0, 0x41, 0, 0x41, 0, 0x41, 0, 0xFC, 10,
        0, 0, 0x41, 0, 0x41, 0, 0x41, 0, 0xFC, 11, 0, // table.size
        0xFC, 16, 0, 0x1A, // fused: local copy, constant set, adds and loads
        0x20, 0, 0x21, 1, 0x41, 9, 0x21, 1, 0x3F, 0, 0x41, 3, 0x6A, 0x1A, 0x20, 0, 0x41, 3, 0x6A,
        0x1A, 0x20, 0, 0x28, 2, 0, 0x1A, 0x20, 0, 0x2D, 0, 0, 0x1A,
    ];
    // Every load, from the address memory.size gives.
    for load in 0x28..=0x35 {
        code.extend([0x3F, 0, load, 0, 0, 0x1A]);
    }
    // Every store.
    let stores: [(u8, &[u8]); 9] = [
        (0x36, &[0x41, 7]),
        (0x37, &[0x42, 7]),
        (0x38, &[0x43, 0, 0, 0x80, 0x3F]),
        (0x39, &[0x44, 0, 0, 0, 0, 0, 0, 0xF0, 0x3F]),
        (0x3A, &[0x41, 8]),
        (0x3B, &[0x41, 9]),
        (0x3C, &[0x42, 10]),
        (0x3D, &[0x42, 11]),
        (0x3E, &[0x42, 12]),
    ];
    for (store, value) in stores {
        code.extend([0x3F, 0]);
        code.extend_from_slice(value);
        code.extend([store, 0, 0]);
    }
    code.extend([
        // A block's value moved down past an operand, and one in place.
        0x02, I32, 0x41, 1, 0x41, 2, 0x0C, 0, 0x0B, 0x1A, 0x02, I32, 0x41, 7, 0x0C, 0, 0x0B, 0x1A,
        // br_if, br_table (with a repeated case and the default as a case),
        // if/else, an if that traps, and a loop entered from above.
        0x02, 0x40, 0x20, 0, 0x0D, 0, 0x0B, 0x02, 0x40, 0x02, 0x40, 0x02, 0x40, 0x20, 0, 0x0E, 4, 0,
        1, 0, 2, 2, 0x0B, 0x20, 0, 0x21, 1, 0x0B, 0x20, 0, 0x21, 1, 0x0B, 0x20, 0, 0x04, 0x40,
        0x41, 1, 0x1A, 0x05, 0x41, 2, 0x1A, 0x0B, 0x20, 0, 0x04, 0x40, 0x00, 0x0B, 0x41, 0, 0x21,
        1, 0x03, 0x40, 0x20, 1, 0x0D, 0, 0x0B, // return
        0x20, 1, 0x0F,
    ]);
    code
}

/// A module with `main`, functions the translation leaves to the
/// interpreter, and `swap`, `sum` and `fac`, which compute.
pub(crate) fn every_instruction_module() -> Vec<u8> {
    let mut imports = vec![name("env")];
    imports[0].extend(name("f"));
    imports[0].extend([0, 5]);
    let mut g = name("env");
    g.extend(name("g"));
    g.extend([0, 3]);
    imports.push(g);
    let global = vec![I32, 1, 0x41, 3, 0x0B];
    let mut elem = vec![0, 0x41, 0, 0x0B];
    elem.extend(vector(&[u(9)]));
    let mut data = vec![1];
    data.extend(name("abcd"));
    // sum(n): a loop adding n, n - 1, ... 1 into a local.
    let sum = [
        0x02, 0x40, 0x03, 0x40, 0x20, 0, 0x45, 0x0D, 1, 0x20, 1, 0x20, 0, 0x6A, 0x21, 1, 0x20, 0,
        0x41, 1, 0x6B, 0x21, 0, 0x0C, 0, 0x0B, 0x0B, 0x20, 1,
    ];
    // fac(n) = n == 0 ? 1 : n * fac(n - 1), over i64.
    let fac = [
        0x20, 0, 0x50, 0x04, I64, 0x42, 1, 0x05, 0x20, 0, 0x20, 0, 0x42, 1, 0x7D, 0x10, 11, 0x7E,
        0x0B,
    ];
    let mut out = b"\0asm\x01\0\0\0".to_vec();
    let sections: [(u8, Vec<u8>); 11] = [
        (
            1,
            vector(&[
                func_type(&[], &[]),
                func_type(&[I32], &[I32]),
                func_type(&[I32, I32], &[I32, I32]),
                func_type(&[EXTERNREF], &[]),
                func_type(&[I64], &[I64]),
                func_type(&[], &[I32]),
            ]),
        ),
        (2, vector(&imports)),
        (3, vector(&[1, 2, 0, 3, 0, 0, 0, 1, 1, 4].map(u))),
        (4, vector(&[vec![FUNCREF, 0, 1]])),
        (5, vector(&[vec![1, 1, 2]])),
        (6, vector(&[global])),
        (
            7,
            vector(&[
                export("main", 0, 2),
                export("swap", 0, 3),
                export("sum", 0, 10),
                export("fac", 0, 11),
                export("memory", 2, 0),
            ]),
        ),
        (9, vector(&[elem])),
        (12, u(1)),
        (
            10,
            vector(&[
                body(&[(1, I32)], &main_code()),
                // swap(a, b) = (b, a)
                body(&[], &[0x20, 1, 0x20, 0]),
                body(&[], &[]),
                // A reference parameter, a reference local and a reference
                // instruction keep these interpreted.
                body(&[], &[]),
                body(&[(1, EXTERNREF)], &[]),
                body(&[], &[0xD0, EXTERNREF, 0x1A]),
                // A loop that never ends, and code after it no branch
                // reaches.
                body(&[], &[0x03, 0x40, 0x0C, 0, 0x0B, 0x41, 1, 0x1A]),
                // inc(x) = x + 1
                body(&[], &[0x20, 0, 0x41, 1, 0x6A]),
                body(&[(1, I32)], &sum),
                body(&[], &fac),
            ]),
        ),
        (11, vector(&[data])),
    ];
    for (id, content) in sections {
        out.push(id);
        out.extend(u(content.len() as u64));
        out.extend(content);
    }
    out
}

#[test]
fn functions_translate_into_a_crate() {
    let translation = translate(every_instruction_module()).unwrap();
    assert_eq!((translation.compiled, translation.functions), (7, 10));
    let source = &translation.source;
    for expected in [
        "fn f0(m: &mut Machine<'_>, mut l0: u64) -> Result<u64, Trap> {",
        "fn f1(m: &mut Machine<'_>, mut l0: u64, mut l1: u64) -> Result<[u64; 2], Trap> {",
        "fn f2(m: &mut Machine<'_>) -> Result<(), Trap> {",
        // Compiled calls, an import's and an indirect one.
        "f2(m)?; v = m.view();",
        "let r = f1(m, s0, s1)?; s0 = r[0]; s1 = r[1]; v = m.view();",
        "s0 = f7(m, s0)?; v = m.view();",
        "{ let mut a: [u64; 1] = [0]; m.call(0, &mut a)?; s0 = a[0]; } v = m.view();",
        "m.call_indirect(0, 1, s1, &mut a)?;",
        "if s2 as u32 == 0 { s0 = s1; }",
        "s0 = unary(0x45, s0)?;",
        "s0 = binary(0x6c, s0, s1)?;",
        "s0 = m.memory_grow(s0); v = m.view();",
        "m.memory_init(0, s0, s1, s2)?;",
        "s0 = { let b = load::<1>(v, s0, 0)?; i64::from(b[0] as i8) as u64 };",
        "{ let x = s1; store::<8>(v, s0, 0, x.to_le_bytes())?; }",
        // A block's value moves down; br_table cases share arms.
        "s0 = s1; pc = ",
        "0 | 2 => {",
        "return Ok([s0, s1]);",
        "s[..2].copy_from_slice(&r); Ok(())",
        "Some(e0 as Entry), Some(e1 as Entry), Some(e2 as Entry), None, None, None, Some(e6 as Entry)",
    ] {
        assert!(source.contains(expected), "{expected}\n{source}");
    }
    // Code after the endless loop is left out.
    let dead = source.split("fn f6(").nth(1).unwrap();
    let dead = dead.split("fn e6(").next().unwrap();
    assert!(!dead.contains("s0 = 0x1;"), "{dead}");
    let error = translate(b"not wasm".to_vec()).unwrap_err();
    assert!(error.contains("expected magic word"), "{error}");
}
