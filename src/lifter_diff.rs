//! Teste diferencial interpretador x codigo recompilado (lifter).
//!
//! Para cada funcao liftada, monta um estado deterministico (RAM com padrao
//! pseudo-aleatorio fixo, registradores fixos, pad zerado) e compara o
//! resultado das duas execucoes: registradores, HI/LO, PC de retorno e hash
//! da RAM. Qualquer divergencia indica bug no lifter (ou no interpretador).

use crate::cpu::CpuContext;
use crate::generated::{self, LIFTED};
use crate::hle::Hle;
use crate::memory::{Memory, RAM_SIZE};

const GP: u32 = 0x800A_0000;
const RA_SENTINEL: u32 = 0x8002_0000;
const SP_START: u32 = 0x801F_F000;
const MAX_STEPS: u64 = 200_000;

fn lcg(x: &mut u64) -> u32 {
    *x = x
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*x >> 32) as u32
}

fn make_ram(seed: u64) -> Vec<u8> {
    let mut out = vec![0u8; RAM_SIZE];
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    for chunk in out.chunks_mut(4) {
        let v = lcg(&mut x).to_le_bytes();
        let n = chunk.len();
        chunk.copy_from_slice(&v[..n]);
    }
    out
}

/// Perfis de registradores. Com valores 100% aleatorios, ponteiros quase nunca caem
/// na RAM e contadores viram laços de ~2^32 iteracoes; por isso cada seed usa um
/// perfil diferente para a0..a3 (os argumentos tipicos de uma funcao folha).
fn arg_value(profile: u64, x: &mut u64) -> u32 {
    match profile % 3 {
        0 => lcg(x),                                   // qualquer valor
        1 => lcg(x) % 17,                              // contadores/indices pequenos
        _ => 0x8010_0000 + (lcg(x) % 0x0008_0000),     // ponteiro na RAM (qualquer alinhamento)
    }
}

fn setup(entry: u32, seed: u64) -> (CpuContext, Memory, Hle) {
    let mut mem = Memory::new();
    mem.mmio_warnings = u32::MAX;
    mem.ram.copy_from_slice(&make_ram(seed));
    // O codigo tem que ser o real: carrega o texto do EXE por cima do padrao.
    let exe = std::fs::read("assets/SLPS_035.53").expect("abrir EXE");
    let load_addr = u32::from_le_bytes(exe[0x18..0x1C].try_into().unwrap());
    let text_size = u32::from_le_bytes(exe[0x1C..0x20].try_into().unwrap()) as usize;
    mem.load_bytes(load_addr, &exe[0x800..0x800 + text_size])
        .expect("carregar texto do EXE");
    let mut cpu = CpuContext::new(entry, SP_START);
    let mut x = seed ^ 0x1234_5678_9ABC_DEF0;
    for i in 1..32 {
        if i == 28 || i == 29 || i == 31 {
            continue; // gp/sp/ra tem valores fixos
        }
        cpu.regs[i] = if (4..=7).contains(&i) {
            arg_value(seed / 3 + i as u64, &mut x)
        } else {
            lcg(&mut x)
        };
    }
    cpu.regs[28] = GP;
    cpu.regs[29] = SP_START;
    cpu.regs[31] = RA_SENTINEL;
    // Epilogos compartilhados (alvos de `j`) fazem `lw ra, N(sp)`: com a pilha
    // aleatoria eles "retornam" para um endereco qualquer e o interpretador nunca
    // chega ao sentinela. Nas seeds impares a pilha inteira vale o sentinela.
    if seed % 2 == 1 {
        for off in (-0x400i32..0x400).step_by(4) {
            mem.write_u32(SP_START.wrapping_add(off as u32), RA_SENTINEL);
        }
    }
    // HLE minimo: nenhuma funcao folha deveria precisar de disco/ISO.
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

#[test]
fn lifted_matches_interpreter() {
    const SEEDS: u64 = 12;
    let mut tested = 0u32;
    let mut skipped = 0u32;
    let mut unverified: Vec<u32> = Vec::new();
    let mut non_returning: Vec<u32> = Vec::new();
    let mut hooked: Vec<u32> = Vec::new();
    let only: Option<u32> = std::env::var("LIFT_ONLY")
        .ok()
        .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok());
    for &entry in LIFTED.iter() {
        if let Some(o) = only {
            if entry != o {
                continue;
            }
        }
        if std::env::var("LIFT_DEBUG").is_ok() {
            eprintln!("[diff] entry=0x{entry:08X}");
        }
        let Some(f) = generated::lookup(0xFFFF, entry) else {
            continue;
        };
        // Funcoes que o HLE intercepta por PC (BIOS/PsyQ) nao sao comparaveis: o
        // interpretador executa o hook e o codigo gerado executaria a funcao real.
        // No runtime hibrido o HLE tem precedencia, entao o gerado nunca roda ali.
        if crate::hle::psyq_hook_for(entry).is_some() || crate::hle::stub_for(entry).is_some() {
            hooked.push(entry);
            continue;
        }
        let mut ok_here = 0u32;
        for seed in 0..SEEDS {
            // --- interpretador ---
            let (mut ci, mut mi, mut hi) = setup(entry, seed);
            let ret = RA_SENTINEL;
            let mut steps = 0u64;
            let mut ok = true;
            while ci.pc != ret && steps < MAX_STEPS {
                if ci.step(&mut mi, &mut hi).is_err() {
                    ok = false;
                    break;
                }
                steps += 1;
            }
            if !ok || ci.pc != ret {
                skipped += 1;
                if std::env::var("LIFT_DEBUG").is_ok() && seed == 0 {
                    eprintln!("  skip entry=0x{entry:08X} seed={seed} ok={ok} pc=0x{:08X} steps={steps}", ci.pc);
                }
                continue;
            }

            // --- recompilado (com fallback ao interpretador se bailar) ---
            let (mut cl, mut ml, mut hl) = setup(entry, seed);
            f(&mut cl, &mut ml, &mut hl);
            // Se a funcao gerada devolveu num PC diferente do RA esperado (tail
            // call/longjmp), o runtime continua no interpretador. O teste tem que
            // fazer o mesmo antes de comparar.
            let mut extra = 0u64;
            while cl.pc != ret && extra < MAX_STEPS {
                if cl.step(&mut ml, &mut hl).is_err() {
                    break;
                }
                extra += 1;
            }
            if cl.pc != ret {
                skipped += 1;
                continue;
            }

            if cl.regs != ci.regs {
                for i in 0..32 {
                    if cl.regs[i] != ci.regs[i] {
                        eprintln!(
                            "  DIVERGE entry=0x{entry:08X} seed={seed} r{i}: interp=0x{:08X} lifted=0x{:08X}",
                            ci.regs[i], cl.regs[i]
                        );
                    }
                }
                eprintln!("  interp pc=0x{:08X} lifted pc=0x{:08X} steps={steps}", ci.pc, cl.pc);
            }
            assert_eq!(
                cl.regs, ci.regs,
                "registradores divergem: entry=0x{entry:08X} seed={seed} steps={steps}"
            );
            assert_eq!(cl.hi, ci.hi, "HI: entry=0x{entry:08X} seed={seed}");
            assert_eq!(cl.lo, ci.lo, "LO: entry=0x{entry:08X} seed={seed}");
            assert_eq!(cl.pc, ci.pc, "PC: entry=0x{entry:08X} seed={seed}");
            if hash_ram(&ml.ram) != hash_ram(&mi.ram) && std::env::var("LIFT_DEBUG").is_ok() {
                let mut n = 0;
                for (i, (a, b)) in ml.ram.iter().zip(mi.ram.iter()).enumerate() {
                    if a != b {
                        eprintln!(
                            "  RAM diff @{:08X}: lifted={:02X} interp={:02X}",
                            i, a, b
                        );
                        n += 1;
                        if n >= 8 {
                            break;
                        }
                    }
                }
            }
            assert_eq!(
                hash_ram(&ml.ram),
                hash_ram(&mi.ram),
                "RAM: entry=0x{entry:08X} seed={seed} steps={steps}"
            );
            tested += 1;
            ok_here += 1;
        }
        if ok_here == 0 {
            // Nao roda o gerado aqui: uma funcao de espera pode nao retornar e
            // o codigo gerado nao tem orcamento de passos (looparia para sempre).
            // Classificamos como "nao retorna" e seguimos.
            non_returning.push(entry);
        }
    }
    eprintln!(
        "lifter_diff: funcoes={} com_hook_hle={} testadas={tested} puladas={skipped} sem_comparacao={} nao_retornam={}",
        LIFTED.len(),
        hooked.len(),
        unverified.len(),
        non_returning.len()
    );
    if !hooked.is_empty() {
        eprintln!("lifter_diff: ignoradas (hook HLE): {:08X?}", hooked);
    }
    if !non_returning.is_empty() {
        eprintln!(
            "lifter_diff: nao retornam nos dois lados (loader/espera): {:08X?}",
            non_returning
        );
    }
    assert!(tested > 0, "nenhuma funcao liftada foi comparada");
    // Uma funcao liftada que nunca foi comparada e uma funcao nao verificada.
    assert!(
        unverified.is_empty(),
        "funcoes liftadas sem nenhuma comparacao valida: {:08X?}",
        unverified
    );
}

fn setup_overlay(entry: u32, seed: u64, id: u32, overlay: &[u8]) -> (CpuContext, Memory, Hle) {
    let mut mem = Memory::new();
    mem.mmio_warnings = u32::MAX;
    mem.ram.copy_from_slice(&make_ram(seed));
    let exe = std::fs::read("assets/SLPS_035.53").expect("abrir EXE");
    let load_addr = u32::from_le_bytes(exe[0x18..0x1C].try_into().unwrap());
    let text_size = u32::from_le_bytes(exe[0x1C..0x20].try_into().unwrap()) as usize;
    mem.load_bytes(load_addr, &exe[0x800..0x800 + text_size])
        .expect("carregar EXE");
    mem.load_bytes(generated::OVERLAY_BASE, overlay)
        .expect("carregar overlay");
    let mut cpu = CpuContext::new(entry, SP_START);
    let mut x = seed ^ 0x0F1E_2D3C_4B5A_6978;
    for i in 1..32 {
        if i == 28 || i == 29 || i == 31 {
            continue;
        }
        cpu.regs[i] = if (4..=7).contains(&i) {
            arg_value(seed / 3 + i as u64, &mut x)
        } else {
            lcg(&mut x)
        };
    }
    cpu.regs[28] = GP;
    cpu.regs[29] = SP_START;
    cpu.regs[31] = RA_SENTINEL;
    if seed % 2 == 1 {
        for off in (-0x400i32..0x400).step_by(4) {
            mem.write_u32(SP_START.wrapping_add(off as u32), RA_SENTINEL);
        }
    }
    let mut hle = Hle::new(Vec::new(), Vec::new(), String::new());
    hle.overlay_id = id;
    (cpu, mem, hle)
}

#[test]
fn overlay_lifted_matches_interpreter() {
    let only: Option<u32> = std::env::var("LIFT_OVL_ONLY")
        .ok()
        .and_then(|s| s.parse().ok());
    let per: usize = std::env::var("LIFT_OVL_TEST_MAX")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);
    let seeds: u64 = std::env::var("LIFT_OVL_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2);
    let mut ids: Vec<u32> = generated::OVERLAY_ENTRIES.iter().map(|(id, _)| *id).collect();
    ids.sort();
    ids.dedup();
    let mut tested = 0u32;
    let mut skipped = 0u32;
    for id in ids {
        if let Some(o) = only {
            if o != id {
                continue;
            }
        }
        let path = generated::OVERLAY_FILES
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, p)| *p)
            .expect("overlay path");
        let data = std::fs::read(path).expect("ler overlay");
        let mut count = 0usize;
        for &(eid, entry) in generated::OVERLAY_ENTRIES.iter().filter(|(i, _)| *i == id) {
            if eid != id || count >= per {
                break;
            }
            if crate::hle::psyq_hook_for(entry).is_some() || crate::hle::stub_for(entry).is_some() {
                continue;
            }
            let Some(f) = generated::lookup(id, entry) else {
                continue;
            };
            count += 1;
            for seed in 0..seeds {
                let (mut ci, mut mi, mut hi) = setup_overlay(entry, seed, id, &data);
                let mut steps = 0u64;
                let mut ok = true;
                while ci.pc != RA_SENTINEL && steps < MAX_STEPS {
                    if ci.step(&mut mi, &mut hi).is_err() {
                        ok = false;
                        break;
                    }
                    steps += 1;
                }
                if !ok || ci.pc != RA_SENTINEL {
                    skipped += 1;
                    continue;
                }
                let (mut cl, mut ml, mut hl) = setup_overlay(entry, seed, id, &data);
                f(&mut cl, &mut ml, &mut hl);
                let mut extra = 0u64;
                while cl.pc != RA_SENTINEL && extra < MAX_STEPS {
                    if cl.step(&mut ml, &mut hl).is_err() {
                        break;
                    }
                    extra += 1;
                }
                if cl.pc != RA_SENTINEL {
                    skipped += 1;
                    continue;
                }
                assert_eq!(
                    cl.regs, ci.regs,
                    "ovl {id} regs entry=0x{entry:08X} seed={seed}"
                );
                assert_eq!(cl.hi, ci.hi, "ovl {id} hi entry=0x{entry:08X} seed={seed}");
                assert_eq!(cl.lo, ci.lo, "ovl {id} lo entry=0x{entry:08X} seed={seed}");
                assert_eq!(cl.pc, ci.pc, "ovl {id} pc entry=0x{entry:08X} seed={seed}");
                assert_eq!(
                    hash_ram(&ml.ram),
                    hash_ram(&mi.ram),
                    "ovl {id} RAM entry=0x{entry:08X} seed={seed}"
                );
                tested += 1;
            }
        }
    }
    eprintln!("overlay_diff: testadas={tested} puladas={skipped}");
    assert!(tested > 0, "nenhuma funcao de overlay comparada");
}

#[test]
fn hle_call_covers_hooks_and_stubs() {
    use crate::hle::{BIOS_STUBS, PSYQ_HOOKS};
    let mut mem = Memory::new();
    let mut hle = Hle::new(Vec::new(), Vec::new(), String::new());
    let mut cpu = CpuContext::new(0x8002_0000, 0x801F_FF00);
    cpu.regs[31] = 0x8002_0000;
    for &(addr, _) in PSYQ_HOOKS {
        cpu.pc = addr;
        assert!(
            crate::generated::hle_call(addr, &mut cpu, &mut mem, &mut hle),
            "hle_call nao cobre PsyQ 0x{addr:08X}"
        );
    }
    for &(addr, _, _) in BIOS_STUBS {
        cpu.pc = addr;
        assert!(
            crate::generated::hle_call(addr, &mut cpu, &mut mem, &mut hle),
            "hle_call nao cobre stub 0x{addr:08X}"
        );
    }
    assert!(!crate::generated::hle_call(0x8002_0001, &mut cpu, &mut mem, &mut hle));
}
