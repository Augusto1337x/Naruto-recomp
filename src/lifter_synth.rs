//! Testes do lifter com funcoes MIPS escritas a mao (`tools/lift_synth.py`).
//!
//! Nao dependem do EXE do jogo: o codigo sintetico e gerado em
//! `src/generated_synth.rs` por `LIFT_SYNTH=1 python tools/lift_mips.py`.
//! Cada teste compara interpretador x codigo gerado (registradores, HI/LO, PC e
//! hash da RAM) e tambem reporta panics (ex.: divisao com overflow no Rust).

use crate::cpu::CpuContext;
use crate::generated_synth::{self as g, SYNTH_BASE, SYNTH_ENTRIES, SYNTH_WORDS};
use crate::hle::Hle;
use crate::memory::{Memory, RAM_SIZE};
use std::panic::{catch_unwind, AssertUnwindSafe};

const RA_SENTINEL: u32 = 0x8002_0000;
const SP: u32 = 0x801F_F000;
const GP: u32 = 0x800A_0000;
const DATA_A: u32 = 0x8010_0000;
const DATA_B: u32 = 0x8011_0000;
const MAX_STEPS: u64 = 10_000;

const REG_A0: usize = 4;
const REG_A1: usize = 5;

fn lcg(x: &mut u64) -> u32 {
    *x = x
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*x >> 32) as u32
}

fn entry_of(name: &str) -> u32 {
    SYNTH_ENTRIES
        .iter()
        .find(|(n, _)| *n == name)
        .unwrap_or_else(|| panic!("entrada sintetica '{name}' nao existe"))
        .1
}

fn setup(entry: u32, args: &[(usize, u32)]) -> (CpuContext, Memory, Hle) {
    let mut mem = Memory::new();
    // RAM com padrao fixo, para leituras/escritas desalinhadas terem o que misturar.
    let mut x = 0x1234_5678_9ABC_DEF0u64;
    for chunk in mem.ram.chunks_mut(4) {
        let v = lcg(&mut x).to_le_bytes();
        let n = chunk.len();
        chunk.copy_from_slice(&v[..n]);
    }
    assert_eq!(mem.ram.len(), RAM_SIZE);
    for (i, w) in SYNTH_WORDS.iter().enumerate() {
        mem.write_u32(SYNTH_BASE + 4 * i as u32, *w);
    }
    let mut cpu = CpuContext::new(entry, SP);
    let mut y = 0xCAFE_F00D_1234_5678u64;
    for i in 1..32 {
        cpu.regs[i] = lcg(&mut y);
    }
    cpu.regs[28] = GP;
    cpu.regs[29] = SP;
    cpu.regs[31] = RA_SENTINEL;
    for &(r, v) in args {
        cpu.regs[r] = v;
    }
    let hle = Hle::new(Vec::new(), Vec::new(), String::new());
    (cpu, mem, hle)
}

fn hash_ram(ram: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in ram {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[derive(PartialEq, Debug)]
struct State {
    regs: [u32; 32],
    hi: u32,
    lo: u32,
    pc: u32,
    ram: u64,
}

fn run_interp(entry: u32, args: &[(usize, u32)]) -> Result<State, String> {
    catch_unwind(AssertUnwindSafe(|| {
        let (mut c, mut m, mut h) = setup(entry, args);
        let mut steps = 0;
        while c.pc != RA_SENTINEL {
            if steps >= MAX_STEPS {
                return Err("interpretador nao terminou".to_string());
            }
            c.step(&mut m, &mut h)?;
            steps += 1;
        }
        Ok(State { regs: c.regs, hi: c.hi, lo: c.lo, pc: c.pc, ram: hash_ram(&m.ram) })
    }))
    .unwrap_or_else(|_| Err("PANIC no interpretador".to_string()))
}

fn run_lifted(entry: u32, args: &[(usize, u32)]) -> Result<State, String> {
    let f = g::lookup(0xFFFF, entry).ok_or("funcao nao liftada")?;
    catch_unwind(AssertUnwindSafe(|| {
        let (mut c, mut m, mut h) = setup(entry, args);
        f(&mut c, &mut m, &mut h);
        // Fallback: se bailou (tail call/ra!=esperado), continua no interpretador.
        let mut steps = 0;
        while c.pc != RA_SENTINEL {
            if steps >= MAX_STEPS {
                return Err("hibrido nao terminou".to_string());
            }
            c.step(&mut m, &mut h)?;
            steps += 1;
        }
        Ok(State { regs: c.regs, hi: c.hi, lo: c.lo, pc: c.pc, ram: hash_ram(&m.ram) })
    }))
    .unwrap_or_else(|_| Err("PANIC no codigo gerado".to_string()))
}

fn describe(a: &State, b: &State) -> String {
    let mut s = String::new();
    for i in 0..32 {
        if a.regs[i] != b.regs[i] {
            s += &format!(" r{i}: interp={:08X} lifted={:08X};", a.regs[i], b.regs[i]);
        }
    }
    if a.hi != b.hi { s += &format!(" hi: {:08X} vs {:08X};", a.hi, b.hi); }
    if a.lo != b.lo { s += &format!(" lo: {:08X} vs {:08X};", a.lo, b.lo); }
    if a.pc != b.pc { s += &format!(" pc: {:08X} vs {:08X};", a.pc, b.pc); }
    if a.ram != b.ram { s += " RAM diverge;"; }
    s
}

/// Roda todos os casos e falha listando as divergencias (ate 6).
fn check(name: &str, cases: Vec<Vec<(usize, u32)>>) {
    let entry = entry_of(name);
    let mut bad: Vec<String> = Vec::new();
    for args in &cases {
        let a = run_interp(entry, args);
        let b = run_lifted(entry, args);
        match (&a, &b) {
            (Ok(x), Ok(y)) if x == y => {}
            (Ok(x), Ok(y)) => bad.push(format!("args={args:X?}:{}", describe(x, y))),
            _ => bad.push(format!("args={args:X?}: interp={:?} lifted={:?}",
                a.as_ref().map(|_| "ok"), b.as_ref().map(|_| "ok"))),
        }
    }
    assert!(
        bad.is_empty(),
        "{name}: {}/{} casos divergem. Exemplos:\n  {}",
        bad.len(),
        cases.len(),
        bad.iter().take(6).cloned().collect::<Vec<_>>().join("\n  ")
    );
}

#[test]
fn synth_delay_slot_bne_usa_registrador_antigo() {
    check("delay_bne_count", (0u32..=6).map(|a| vec![(REG_A0, a)]).collect());
}

#[test]
fn synth_delay_slot_bltz_usa_registrador_antigo() {
    let vals = [0u32, 1, 5, 0xFFFF_FFFF, 0xFFFF_FFFB, 0x8000_0000, 0x7FFF_FFFF];
    check("delay_bltz_neg", vals.iter().map(|&a| vec![(REG_A0, a)]).collect());
}

#[test]
fn synth_delay_slot_beq_usa_registradores_antigos() {
    let pares = [(1u32, 1u32), (1, 2), (0, 0), (5, 0), (0, 5)];
    check(
        "delay_beq_copy",
        pares.iter().map(|&(a, b)| vec![(REG_A0, a), (REG_A1, b)]).collect(),
    );
}

#[test]
fn synth_delay_slot_bgtz_usa_registrador_antigo() {
    let vals = [0u32, 1, 5, 0xFFFF_FFFF];
    check("delay_bgtz_clear", vals.iter().map(|&a| vec![(REG_A0, a)]).collect());
}

#[test]
fn synth_jr_ra_le_o_alvo_antes_do_slot() {
    check("jr_ra_slot_clobbers_ra", vec![vec![]]);
}

#[test]
fn synth_desalinhados_em_qualquer_alinhamento() {
    let mut cases = Vec::new();
    for ka in 0..4u32 {
        for kb in 0..4u32 {
            cases.push(vec![(REG_A0, DATA_A + ka), (REG_A1, DATA_B + kb)]);
        }
    }
    check("unaligned_copy", cases);
}

#[test]
fn synth_call_nested_jal() {
    let vals = [0u32, 1, 5, 42, 0x7FFF_FFFF, 0xFFFF_FFFF];
    check(
        "call_nested",
        vals.iter().map(|&a| vec![(REG_A0, a)]).collect(),
    );
}

#[test]
fn synth_call_jalr() {
    let vals = [0u32, 1, 42, 0xFFFF_FFFF];
    check(
        "call_jalr",
        vals.iter().map(|&a| vec![(REG_A0, a)]).collect(),
    );
}

#[test]
fn synth_tail_jump() {
    let vals = [0u32, 1, 42, 0xFFFF_FFFF];
    check(
        "tail_jump",
        vals.iter().map(|&a| vec![(REG_A0, a)]).collect(),
    );
}

#[test]
fn synth_alu_mult_div_valores_de_borda() {
    let vals = [
        0u32, 1, 2, 3, 7, 31, 32, 33, 0xFFFF_FFFF, 0xFFFF_FFFE, 0x8000_0000, 0x7FFF_FFFF,
        0x1234_5678, 0xDEAD_BEEF,
    ];
    let mut cases = Vec::new();
    for &a in &vals {
        for &b in &vals {
            cases.push(vec![(REG_A0, a), (REG_A1, b)]);
        }
    }
    check("alu_edges", cases);
}

/// Valores de referencia do R3000A (nao dependem do interpretador estar certo):
/// divisao por zero, i32::MIN / -1 e mult com sinal/sem sinal.
/// alu_edges: v0/v1 = mult lo/hi, t0/t1 = multu lo/hi, t2/t3 = div lo/hi, t4/t5 = divu lo/hi.
#[test]
fn synth_valores_de_referencia_do_hardware() {
    let entry = entry_of("alu_edges");
    let run = |a: u32, b: u32| {
        let i = run_interp(entry, &[(REG_A0, a), (REG_A1, b)]).expect("interp");
        let l = run_lifted(entry, &[(REG_A0, a), (REG_A1, b)]).expect("lifted");
        assert_eq!(i, l, "interp != lifted para a={a:08X} b={b:08X}");
        i.regs
    };
    // (a, b, div_lo, div_hi, divu_lo, divu_hi)
    let casos: &[(u32, u32, u32, u32, u32, u32)] = &[
        (7, 0, 0xFFFF_FFFF, 7, 0xFFFF_FFFF, 7),                   // a >= 0 / 0
        (0xFFFF_FFF9, 0, 1, 0xFFFF_FFF9, 0xFFFF_FFFF, 0xFFFF_FFF9), // a < 0 / 0 (a = -7)
        (0x8000_0000, 0xFFFF_FFFF, 0x8000_0000, 0, 0, 0x8000_0000), // MIN / -1
        (7, 2, 3, 1, 3, 1),
        (0xFFFF_FFF9, 2, 0xFFFF_FFFD, 0xFFFF_FFFF, 0x7FFF_FFFC, 1), // -7 / 2 = -3 resto -1
    ];
    for &(a, b, dlo, dhi, ulo, uhi) in casos {
        let r = run(a, b);
        assert_eq!((r[10], r[11]), (dlo, dhi), "div  a={a:08X} b={b:08X}");
        assert_eq!((r[12], r[13]), (ulo, uhi), "divu a={a:08X} b={b:08X}");
    }
    // mult/multu de 0xFFFFFFFF * 0xFFFFFFFF: com sinal = (-1)*(-1) = 1; sem sinal = 0xFFFFFFFE_00000001
    let r = run(0xFFFF_FFFF, 0xFFFF_FFFF);
    assert_eq!((r[2], r[3]), (1, 0), "mult");
    assert_eq!((r[8], r[9]), (1, 0xFFFF_FFFE), "multu");
}
