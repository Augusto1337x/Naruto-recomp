//! Testes de LWL/LWR/SWL/SWR (MIPS R3000A, little-endian).
//!
//! Como usar: salve como `src/cpu_unaligned_tests.rs` e, no fim de `src/cpu.rs`, adicione:
//!
//! ```ignore
//! #[cfg(test)]
//! #[path = "cpu_unaligned_tests.rs"]
//! mod unaligned_tests;
//! ```
//!
//! Rode com `cargo test unaligned`.
//!
//! A referência abaixo é escrita byte a byte, direto da definição das instruções,
//! de propósito sem máscaras: assim ela não repete o mesmo erro da implementação.
//!
//! Definição (offset k = addr & 3, bytes numerados do menos significativo: byte j = (w >> 8j) & 0xFF):
//!   LWL: bytes mem[0..=k]   vão para rt[3-k..=3]   (o resto de rt é mantido)
//!   LWR: bytes mem[k..=3]   vão para rt[0..=3-k]   (o resto de rt é mantido)
//!   SWL: bytes rt[3-k..=3]  vão para mem[0..=k]    (o resto da memória é mantido)
//!   SWR: bytes rt[0..=3-k]  vão para mem[k..=3]    (o resto da memória é mantido)

use super::CpuContext;
use crate::memory::Memory;

const OP_LWL: u32 = 0x22;
const OP_LWR: u32 = 0x26;
const OP_SWL: u32 = 0x2A;
const OP_SWR: u32 = 0x2E;
const OP_LW: u32 = 0x23;
const OP_SW: u32 = 0x2B;

const BASE: usize = 8; // $t0 = registrador-base
const RT: usize = 9; // $t1 = registrador de dados

/// Endereço alinhado usado nos testes (RAM, KSEG0).
const A: u32 = 0x8001_0000;

fn byte(w: u32, j: u32) -> u32 {
    (w >> (8 * j)) & 0xFF
}

fn put_byte(w: u32, j: u32, b: u32) -> u32 {
    (w & !(0xFFu32 << (8 * j))) | (b << (8 * j))
}

fn ref_lwl(rt: u32, mem: u32, k: u32) -> u32 {
    let mut r = rt;
    for i in 0..=k {
        r = put_byte(r, 3 - k + i, byte(mem, i));
    }
    r
}

fn ref_lwr(rt: u32, mem: u32, k: u32) -> u32 {
    let mut r = rt;
    for i in k..=3 {
        r = put_byte(r, i - k, byte(mem, i));
    }
    r
}

fn ref_swl(rt: u32, mem: u32, k: u32) -> u32 {
    let mut m = mem;
    for i in 0..=k {
        m = put_byte(m, i, byte(rt, 3 - k + i));
    }
    m
}

fn ref_swr(rt: u32, mem: u32, k: u32) -> u32 {
    let mut m = mem;
    for i in k..=3 {
        m = put_byte(m, i, byte(rt, i - k));
    }
    m
}

fn enc(op: u32, rs: usize, rt: usize, imm: i16) -> u32 {
    (op << 26) | ((rs as u32) << 21) | ((rt as u32) << 16) | (imm as u16 as u32)
}

fn run(cpu: &mut CpuContext, mem: &mut Memory, ins: u32) {
    cpu.execute(ins, 0x8001_8000, mem).expect("execute falhou");
}

fn cpu() -> CpuContext {
    CpuContext::new(0x8001_8000, 0x801F_FF00)
}

/// Padrões de 32 bits em que cada byte é distinto e nunca 0x00/0xFF,
/// para um byte no lugar errado não passar despercebido.
const PATTERNS: &[(u32, u32)] = &[
    (0x1122_3344, 0xAABB_CCDD),
    (0x0102_0304, 0xF1E2_D3C4),
    (0x8070_6050, 0x1357_9BDF),
    (0xDEAD_BEEF, 0x2468_ACE0),
];

/// Executa uma instrução com offset k e devolve (rt depois, memória depois).
fn exec_one(op: u32, rt0: u32, mem0: u32, k: u32) -> (u32, u32) {
    let mut c = cpu();
    let mut m = Memory::new();
    m.write_u32(A, mem0);
    c.write_reg(BASE, A + k);
    c.write_reg(RT, rt0);
    run(&mut c, &mut m, enc(op, BASE, RT, 0));
    (c.read_reg(RT), m.read_u32(A))
}

#[test]
fn unaligned_lwl_todos_os_offsets() {
    for &(rt0, mem0) in PATTERNS {
        for k in 0..4 {
            let (rt, mem) = exec_one(OP_LWL, rt0, mem0, k);
            assert_eq!(
                rt,
                ref_lwl(rt0, mem0, k),
                "LWL k={k} rt0={rt0:08X} mem={mem0:08X}"
            );
            assert_eq!(mem, mem0, "LWL não pode alterar a memória (k={k})");
        }
    }
}

#[test]
fn unaligned_lwr_todos_os_offsets() {
    for &(rt0, mem0) in PATTERNS {
        for k in 0..4 {
            let (rt, mem) = exec_one(OP_LWR, rt0, mem0, k);
            assert_eq!(
                rt,
                ref_lwr(rt0, mem0, k),
                "LWR k={k} rt0={rt0:08X} mem={mem0:08X}"
            );
            assert_eq!(mem, mem0, "LWR não pode alterar a memória (k={k})");
        }
    }
}

#[test]
fn unaligned_swl_todos_os_offsets() {
    for &(rt0, mem0) in PATTERNS {
        for k in 0..4 {
            let (rt, mem) = exec_one(OP_SWL, rt0, mem0, k);
            assert_eq!(
                mem,
                ref_swl(rt0, mem0, k),
                "SWL k={k} rt={rt0:08X} mem0={mem0:08X}"
            );
            assert_eq!(rt, rt0, "SWL não pode alterar o registrador (k={k})");
        }
    }
}

#[test]
fn unaligned_swr_todos_os_offsets() {
    for &(rt0, mem0) in PATTERNS {
        for k in 0..4 {
            let (rt, mem) = exec_one(OP_SWR, rt0, mem0, k);
            assert_eq!(
                mem,
                ref_swr(rt0, mem0, k),
                "SWR k={k} rt={rt0:08X} mem0={mem0:08X}"
            );
            assert_eq!(rt, rt0, "SWR não pode alterar o registrador (k={k})");
        }
    }
}

/// Casos de borda escritos à mão, para o caso de a referência estar errada
/// do mesmo jeito que a implementação.
#[test]
fn unaligned_valores_conhecidos() {
    let rt = 0xAABB_CCDDu32;
    let mem = 0x1122_3344u32;
    // SWL: off=3 grava a palavra inteira; off=0 grava só o byte 0 (= byte alto de rt).
    assert_eq!(exec_one(OP_SWL, rt, mem, 3).1, 0xAABB_CCDD);
    assert_eq!(exec_one(OP_SWL, rt, mem, 0).1, 0x1122_33AA);
    assert_eq!(exec_one(OP_SWL, rt, mem, 1).1, 0x1122_AABB);
    assert_eq!(exec_one(OP_SWL, rt, mem, 2).1, 0x11AA_BBCC);
    // SWR: off=0 grava a palavra inteira; off=3 grava só o byte 3 (= byte baixo de rt).
    assert_eq!(exec_one(OP_SWR, rt, mem, 0).1, 0xAABB_CCDD);
    assert_eq!(exec_one(OP_SWR, rt, mem, 1).1, 0xBBCC_DD44);
    assert_eq!(exec_one(OP_SWR, rt, mem, 2).1, 0xCCDD_3344);
    assert_eq!(exec_one(OP_SWR, rt, mem, 3).1, 0xDD22_3344);
    // LWL: off=3 carrega a palavra inteira; off=0 carrega só o byte alto.
    let r0 = 0x5566_7788u32;
    assert_eq!(exec_one(OP_LWL, r0, mem, 3).0, 0x1122_3344);
    assert_eq!(exec_one(OP_LWL, r0, mem, 0).0, 0x4466_7788);
    assert_eq!(exec_one(OP_LWL, r0, mem, 1).0, 0x3344_7788);
    assert_eq!(exec_one(OP_LWL, r0, mem, 2).0, 0x2233_4488);
    // LWR: off=0 carrega a palavra inteira; off=3 carrega só o byte baixo.
    assert_eq!(exec_one(OP_LWR, r0, mem, 0).0, 0x1122_3344);
    assert_eq!(exec_one(OP_LWR, r0, mem, 1).0, 0x5511_2233);
    assert_eq!(exec_one(OP_LWR, r0, mem, 2).0, 0x5566_1122);
    assert_eq!(exec_one(OP_LWR, r0, mem, 3).0, 0x5566_7711);
}

/// Padrão real de uso: leitura de u32 em endereço qualquer = LWR(addr) + LWL(addr+3).
#[test]
fn unaligned_lw_composto_em_qualquer_endereco() {
    let bytes: Vec<u8> = (0..16u8).map(|i| 0x10 + i * 7).collect();
    for off in 0..8u32 {
        let mut c = cpu();
        let mut m = Memory::new();
        for (i, b) in bytes.iter().enumerate() {
            m.write_u8(A + i as u32, *b);
        }
        let addr = A + off;
        let esperado = u32::from_le_bytes([
            bytes[off as usize],
            bytes[off as usize + 1],
            bytes[off as usize + 2],
            bytes[off as usize + 3],
        ]);
        c.write_reg(BASE, addr);
        c.write_reg(RT, 0xCAFE_BABE); // lixo: tem que ser totalmente sobrescrito
        run(&mut c, &mut m, enc(OP_LWR, BASE, RT, 0));
        run(&mut c, &mut m, enc(OP_LWL, BASE, RT, 3));
        assert_eq!(c.read_reg(RT), esperado, "lw não alinhado em +{off}");
    }
}

/// Padrão real de uso: escrita de u32 em endereço qualquer = SWR(addr) + SWL(addr+3).
/// Também confere que os bytes vizinhos não são tocados (o bug do jogo corrompia a palavra).
#[test]
fn unaligned_sw_composto_preserva_vizinhos() {
    for off in 0..8u32 {
        let mut c = cpu();
        let mut m = Memory::new();
        for i in 0..16u32 {
            m.write_u8(A + i, 0xE0 + i as u8);
        }
        let antes: Vec<u8> = (0..16u32).map(|i| m.read_u8(A + i)).collect();
        let valor = 0x1234_5678u32;
        let addr = A + off;
        c.write_reg(BASE, addr);
        c.write_reg(RT, valor);
        run(&mut c, &mut m, enc(OP_SWR, BASE, RT, 0));
        run(&mut c, &mut m, enc(OP_SWL, BASE, RT, 3));
        let depois: Vec<u8> = (0..16u32).map(|i| m.read_u8(A + i)).collect();
        let mut esperado = antes.clone();
        for (i, b) in valor.to_le_bytes().iter().enumerate() {
            esperado[off as usize + i] = *b;
        }
        assert_eq!(depois, esperado, "sw não alinhado em +{off}");
    }
}

/// O deslocamento imediato com sinal tem que entrar no cálculo do endereço (offset negativo).
#[test]
fn unaligned_imediato_negativo() {
    let mut c = cpu();
    let mut m = Memory::new();
    m.write_u32(A, 0x1122_3344);
    c.write_reg(BASE, A + 8); // base + (-6) = A + 2
    c.write_reg(RT, 0xAABB_CCDD);
    run(&mut c, &mut m, enc(OP_SWL, BASE, RT, -6));
    assert_eq!(m.read_u32(A), ref_swl(0xAABB_CCDD, 0x1122_3344, 2));
}

/// Sanidade: LW/SW alinhados continuam funcionando (a mesma `execute` serve a todos).
#[test]
fn unaligned_lw_sw_alinhados() {
    let mut c = cpu();
    let mut m = Memory::new();
    c.write_reg(BASE, A);
    c.write_reg(RT, 0x0BAD_F00D);
    run(&mut c, &mut m, enc(OP_SW, BASE, RT, 4));
    c.write_reg(RT, 0);
    run(&mut c, &mut m, enc(OP_LW, BASE, RT, 4));
    assert_eq!(c.read_reg(RT), 0x0BAD_F00D);
}
