// GERADO por tools/lift_mips.py -- nao editar a mao.
#![allow(dead_code, unused_variables, unused_mut, unused_assignments)]
use crate::cpu::CpuContext;
use crate::hle::{handle_bios, handle_psyq, Hle};
use crate::memory::Memory;
/// Chamada direta de HLE no ponto de entrada (match por endereco, sem busca linear).
pub fn hle_call(target: u32, cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) -> bool {
    match target {
        0x8003bf6c => { handle_psyq("CD_sync", cpu, mem, hle); true }
        0x8003c1ec => { handle_psyq("CD_ready", cpu, mem, hle); true }
        0x8003c4b4 => { handle_psyq("CD_cw", cpu, mem, hle); true }
        0x8003cb58 => { handle_psyq("CD_init", cpu, mem, hle); true }
        0x8003cd38 => { handle_psyq("CD_datasync", cpu, mem, hle); true }
        0x80039e78 => { handle_psyq("CdInit", cpu, mem, hle); true }
        0x8003d1c8 => { handle_psyq("CdControl", cpu, mem, hle); true }
        0x8003d304 => { handle_psyq("CdControlF", cpu, mem, hle); true }
        0x8003d438 => { handle_psyq("CdControlB", cpu, mem, hle); true }
        0x8003dcd8 => { handle_psyq("CdRead", cpu, mem, hle); true }
        0x8003aa38 => { handle_psyq("CdRead2", cpu, mem, hle); true }
        0x8003de74 => { handle_psyq("CdReadSync", cpu, mem, hle); true }
        0x8003a048 => { handle_psyq("CdSearchFile", cpu, mem, hle); true }
        0x8002d070 => { handle_psyq("ReadFileByName", cpu, mem, hle); true }
        0x8002d7f8 => { handle_psyq("ReadFileById", cpu, mem, hle); true }
        0x8002d160 => { handle_psyq("ReadById", cpu, mem, hle); true }
        0x8002d118 => { handle_psyq("WaitRead", cpu, mem, hle); true }
        0x8001796c => { handle_psyq("CdBusy", cpu, mem, hle); true }
        0x80035aa8 => { handle_psyq("InitHeap3", cpu, mem, hle); true }
        0x80035b08 => { handle_psyq("malloc3", cpu, mem, hle); true }
        0x80035bb8 => { handle_psyq("free3", cpu, mem, hle); true }
        0x8003f324 => { handle_psyq("DrawSync", cpu, mem, hle); true }
        0x80037138 => { handle_psyq("VSync", cpu, mem, hle); true }
        0x8002df30 => { handle_psyq("PoolAlloc", cpu, mem, hle); true }
        0x8002dfe4 => { handle_psyq("PoolFree", cpu, mem, hle); true }
        0x8003f810 => { handle_psyq("ClearOt", cpu, mem, hle); true }
        0x80045a68 => { handle_psyq("GsDrawOt", cpu, mem, hle); true }
        0x8003f5d0 => { handle_psyq("LoadImage", cpu, mem, hle); true }
        0x80035708 => { handle_bios(160, 57, cpu, mem, hle); true }
        0x80035718 => { handle_bios(160, 112, cpu, mem, hle); true }
        0x80035728 => { handle_bios(176, 8, cpu, mem, hle); true }
        0x80035738 => { handle_bios(176, 9, cpu, mem, hle); true }
        0x80035748 => { handle_bios(176, 11, cpu, mem, hle); true }
        0x80035758 => { handle_bios(176, 12, cpu, mem, hle); true }
        0x80035798 => { handle_bios(176, 50, cpu, mem, hle); true }
        0x800357a8 => { handle_bios(176, 51, cpu, mem, hle); true }
        0x800357b8 => { handle_bios(176, 52, cpu, mem, hle); true }
        0x800357c8 => { handle_bios(176, 53, cpu, mem, hle); true }
        0x800357d8 => { handle_bios(176, 54, cpu, mem, hle); true }
        0x800357e8 => { handle_bios(176, 67, cpu, mem, hle); true }
        0x80035a98 => { handle_bios(176, 66, cpu, mem, hle); true }
        0x80037348 => { handle_bios(176, 91, cpu, mem, hle); true }
        0x80037358 => { handle_bios(192, 10, cpu, mem, hle); true }
        0x80037a90 => { handle_bios(160, 114, cpu, mem, hle); true }
        0x80037aa8 => { handle_bios(176, 23, cpu, mem, hle); true }
        0x80037ab8 => { handle_bios(176, 24, cpu, mem, hle); true }
        0x80037ac8 => { handle_bios(176, 25, cpu, mem, hle); true }
        0x8003e518 => { handle_bios(160, 68, cpu, mem, hle); true }
        0x80041ea8 => { handle_bios(160, 73, cpu, mem, hle); true }
        0x800465a8 => { handle_bios(192, 2, cpu, mem, hle); true }
        0x800465b8 => { handle_bios(192, 3, cpu, mem, hle); true }
        0x80054c88 => { handle_bios(160, 171, cpu, mem, hle); true }
        0x80054c98 => { handle_bios(160, 172, cpu, mem, hle); true }
        0x80054ca8 => { handle_bios(176, 93, cpu, mem, hle); true }
        0x80054cf8 => { handle_bios(176, 78, cpu, mem, hle); true }
        0x80054d08 => { handle_bios(176, 80, cpu, mem, hle); true }
        0x800550a8 => { handle_bios(176, 18, cpu, mem, hle); true }
        0x800550b8 => { handle_bios(176, 19, cpu, mem, hle); true }
        0x800550c8 => { handle_bios(176, 21, cpu, mem, hle); true }
        0x800551e8 => { handle_bios(176, 74, cpu, mem, hle); true }
        0x800551f8 => { handle_bios(176, 75, cpu, mem, hle); true }
        0x80055208 => { handle_bios(176, 76, cpu, mem, hle); true }
        0x80055878 => { handle_bios(176, 79, cpu, mem, hle); true }
        0x80055888 => { handle_bios(176, 92, cpu, mem, hle); true }
        0x80039718 => { handle_bios(176, 7, cpu, mem, hle); true }
        0x8004a868 => { handle_bios(176, 10, cpu, mem, hle); true }
        _ => false,
    }
}

/// Pontos onde o callback assincrono do CD pode ser disparado.
pub fn hle_fire_point(target: u32) -> bool {
    matches!(target, 0x8001796c | 0x8002d118 | 0x80037138 | 0x8003bf6c | 0x8003de74)
}


const DISPATCH_MAX_STEPS: u64 = 2_000_000;

/// Fallback interpretado de uma chamada: roda a partir de `target` ate' voltar
/// ao `ra_expected` (ou detectar retorno nao-padrao/tail call).
fn interp_call(
    cpu: &mut CpuContext,
    mem: &mut Memory,
    hle: &mut Hle,
    target: u32,
    ra_expected: u32,
) -> bool {
    cpu.pc = target;
    let mut steps: u64 = 0;
    let mut done = true;
    while cpu.pc != ra_expected {
        if steps >= DISPATCH_MAX_STEPS {
            done = false;
            break;
        }
        let ins = mem.read_u32(cpu.pc);
        let is_jr = (ins >> 26) == 0 && (ins & 0x3F) == 0x08;
        if cpu.step(mem, hle).is_err() {
            done = false;
            break;
        }
        steps += 1;
        if is_jr && cpu.pc != ra_expected {
            done = false;
            break;
        }
    }
    done
}

/// Despacho de chamada (jal/jalr/tail call). Ordem: HLE (PsyQ/BIOS) -> funcao
/// gerada -> interpretador ate' voltar ao `ra_expected`. Devolve false quando a
/// chamada nao retorna ao RA esperado (tail call/longjmp/ra reescrito): o
/// chamador deve devolver ao loop principal, que segue no interpretador.
pub fn dispatch(
    cpu: &mut CpuContext,
    mem: &mut Memory,
    hle: &mut Hle,
    target: u32,
    ra_expected: u32,
) -> bool {
    if hle_call(target, cpu, mem, hle) {
        cpu.pc = cpu.regs[31];
        // Mesmo comportamento do Cpu::step: em VSync/CdReadSync/CdBusy pode
        // haver um callback de leitura do CD pendente para rodar agora.
        if cpu.pc == ra_expected && hle_fire_point(target) && hle.cb_depth == 0 {
            if let Some((cb, arg)) = hle.cb_queue.pop_front() {
                let saved = cpu.regs;
                hle.cb_frames.push((saved, cpu.pc));
                hle.cb_depth += 1;
                cpu.regs[4] = arg;
                cpu.regs[31] = crate::cpu::CB_TRAMPOLINE;
                cpu.pc = cb;
                let mut steps: u64 = 0;
                while cpu.pc != ra_expected && steps < DISPATCH_MAX_STEPS {
                    if cpu.step(mem, hle).is_err() {
                        break;
                    }
                    steps += 1;
                }
                return cpu.pc == ra_expected;
            }
        }
        return cpu.pc == ra_expected;
    }
    if !hle.lift_skip.contains(&target) {
        if let Some(f) = lookup(hle.overlay_id, target) {
            f(cpu, mem, hle);
            return cpu.pc == ra_expected;
        }
    }
    interp_call(cpu, mem, hle, target, ra_expected)
}

pub fn f_801f0000(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let mut r = cpu.regs;
    let mut hi = cpu.hi;
    let mut lo = cpu.lo;
    let mut pc: u32 = 0x801f0000;
    loop {
        match pc {
            0x801f0000 => {
                r[2] = r[2].wrapping_add(1i32 as u32);
                pc = 0x801f0004;
            }
            0x801f0004 => {
                let c = r[4] != 0u32;
                r[4] = r[4].wrapping_add(-1i32 as u32);
                if c { pc = 0x801f0000; } else { pc = 0x801f000c; }
            }
            0x801f000c => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }
        }
    }
}

pub fn f_801f0014(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let mut r = cpu.regs;
    let mut hi = cpu.hi;
    let mut lo = cpu.lo;
    let mut pc: u32 = 0x801f0014;
    loop {
        match pc {
            0x801f0014 => {
                let c = (r[4] as i32) < 0;
                r[4] = 0u32.wrapping_sub(r[4]);
                if c { pc = 0x801f0028; } else { pc = 0x801f001c; }
            }
            0x801f001c => {
                r[2] = 0u32 | 1u32;
                pc = 0x801f0020;
            }
            0x801f0020 => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            0x801f0028 => {
                r[2] = 0u32 | 2u32;
                pc = 0x801f002c;
            }
            0x801f002c => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }
        }
    }
}

pub fn f_801f0034(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let mut r = cpu.regs;
    let mut hi = cpu.hi;
    let mut lo = cpu.lo;
    let mut pc: u32 = 0x801f0034;
    loop {
        match pc {
            0x801f0034 => {
                let c = r[4] == r[5];
                r[4] = r[5].wrapping_add(0u32);
                if c { pc = 0x801f0048; } else { pc = 0x801f003c; }
            }
            0x801f003c => {
                r[2] = 0u32 | 1u32;
                pc = 0x801f0040;
            }
            0x801f0040 => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            0x801f0048 => {
                r[2] = 0u32 | 2u32;
                pc = 0x801f004c;
            }
            0x801f004c => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }
        }
    }
}

pub fn f_801f0054(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let mut r = cpu.regs;
    let mut hi = cpu.hi;
    let mut lo = cpu.lo;
    let mut pc: u32 = 0x801f0054;
    loop {
        match pc {
            0x801f0054 => {
                let c = (r[4] as i32) > 0;
                r[4] = 0u32.wrapping_add(0u32);
                if c { pc = 0x801f0068; } else { pc = 0x801f005c; }
            }
            0x801f005c => {
                r[2] = 0u32 | 1u32;
                pc = 0x801f0060;
            }
            0x801f0060 => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            0x801f0068 => {
                r[2] = 0u32 | 2u32;
                pc = 0x801f006c;
            }
            0x801f006c => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }
        }
    }
}

pub fn f_801f0074(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let mut r = cpu.regs;
    let mut hi = cpu.hi;
    let mut lo = cpu.lo;
    let mut pc: u32 = 0x801f0074;
    loop {
        match pc {
            0x801f0074 => {
                let t = r[31];
                r[31] = 0u32.wrapping_add(0u32);
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }
        }
    }
}

pub fn f_801f007c(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let mut r = cpu.regs;
    let mut hi = cpu.hi;
    let mut lo = cpu.lo;
    let mut pc: u32 = 0x801f007c;
    loop {
        match pc {
            0x801f007c => {
                { let a = (r[4].wrapping_add(0i32 as u32)); let al = a & !3; let word = mem.read_u32(al); let sh = (a & 3) * 8; let mask = 0xFFFF_FF00u32 << (24 - sh); r[2] = (r[2] & mask) | (word >> sh); }
                pc = 0x801f0080;
            }
            0x801f0080 => {
                { let a = (r[4].wrapping_add(3i32 as u32)); let al = a & !3; let word = mem.read_u32(al); let sh = (a & 3) * 8; let mask = 0x00FF_FFFFu32 >> sh; r[2] = (r[2] & mask) | (word << (24 - sh)); }
                pc = 0x801f0084;
            }
            0x801f0084 => {
                { let a = (r[5].wrapping_add(0i32 as u32)); let al = a & !3; let word = mem.read_u32(al); let sh = (a & 3) * 8; let keep = if sh == 0 { 0 } else { (1u32 << sh) - 1 }; mem.write_u32(al, (word & keep) | (r[2] << sh)); }
                pc = 0x801f0088;
            }
            0x801f0088 => {
                { let a = (r[5].wrapping_add(3i32 as u32)); let al = a & !3; let word = mem.read_u32(al); let off = a & 3; let sh = 8 * (off + 1); let keep = if sh >= 32 { 0 } else { 0xFFFF_FFFFu32 << sh }; mem.write_u32(al, (word & keep) | (r[2] >> (24 - off * 8))); }
                pc = 0x801f008c;
            }
            0x801f008c => {
                { let a = (r[4].wrapping_add(0i32 as u32)); let al = a & !3; let word = mem.read_u32(al); let sh = (a & 3) * 8; let mask = 0x00FF_FFFFu32 >> sh; r[3] = (r[3] & mask) | (word << (24 - sh)); }
                pc = 0x801f0090;
            }
            0x801f0090 => {
                { let a = (r[4].wrapping_add(2i32 as u32)); let al = a & !3; let word = mem.read_u32(al); let sh = (a & 3) * 8; let mask = 0xFFFF_FF00u32 << (24 - sh); r[8] = (r[8] & mask) | (word >> sh); }
                pc = 0x801f0094;
            }
            0x801f0094 => {
                { let a = (r[5].wrapping_add(1i32 as u32)); let al = a & !3; let word = mem.read_u32(al); let off = a & 3; let sh = 8 * (off + 1); let keep = if sh >= 32 { 0 } else { 0xFFFF_FFFFu32 << sh }; mem.write_u32(al, (word & keep) | (r[8] >> (24 - off * 8))); }
                pc = 0x801f0098;
            }
            0x801f0098 => {
                { let a = (r[5].wrapping_add(2i32 as u32)); let al = a & !3; let word = mem.read_u32(al); let sh = (a & 3) * 8; let keep = if sh == 0 { 0 } else { (1u32 << sh) - 1 }; mem.write_u32(al, (word & keep) | (r[3] << sh)); }
                pc = 0x801f009c;
            }
            0x801f009c => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }
        }
    }
}

pub fn f_801f00a4(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let mut r = cpu.regs;
    let mut hi = cpu.hi;
    let mut lo = cpu.lo;
    let mut pc: u32 = 0x801f00a4;
    loop {
        match pc {
            0x801f00a4 => {
                { let p = (r[4] as i32 as i64) * (r[5] as i32 as i64); hi = (p >> 32) as u32; lo = p as u32; }
                pc = 0x801f00a8;
            }
            0x801f00a8 => {
                r[2] = lo;
                pc = 0x801f00ac;
            }
            0x801f00ac => {
                r[3] = hi;
                pc = 0x801f00b0;
            }
            0x801f00b0 => {
                { let p = (r[4] as u64) * (r[5] as u64); hi = (p >> 32) as u32; lo = p as u32; }
                pc = 0x801f00b4;
            }
            0x801f00b4 => {
                r[8] = lo;
                pc = 0x801f00b8;
            }
            0x801f00b8 => {
                r[9] = hi;
                pc = 0x801f00bc;
            }
            0x801f00bc => {
                { let a = r[4] as i32; let b = r[5] as i32; if b == 0 { lo = if a >= 0 { 0xFFFF_FFFF } else { 1 }; hi = a as u32; } else { lo = a.wrapping_div(b) as u32; hi = a.wrapping_rem(b) as u32; } }
                pc = 0x801f00c0;
            }
            0x801f00c0 => {
                r[10] = lo;
                pc = 0x801f00c4;
            }
            0x801f00c4 => {
                r[11] = hi;
                pc = 0x801f00c8;
            }
            0x801f00c8 => {
                { let a = r[4]; let b = r[5]; if b == 0 { lo = 0xFFFF_FFFF; hi = a; } else { lo = a / b; hi = a % b; } }
                pc = 0x801f00cc;
            }
            0x801f00cc => {
                r[12] = lo;
                pc = 0x801f00d0;
            }
            0x801f00d0 => {
                r[13] = hi;
                pc = 0x801f00d4;
            }
            0x801f00d4 => {
                r[14] = ((r[4] as i32) < (r[5] as i32)) as u32;
                pc = 0x801f00d8;
            }
            0x801f00d8 => {
                r[15] = (r[4] < r[5]) as u32;
                pc = 0x801f00dc;
            }
            0x801f00dc => {
                r[16] = ((r[4] as i32) >> 31) as u32;
                pc = 0x801f00e0;
            }
            0x801f00e0 => {
                r[17] = r[4] >> 1;
                pc = 0x801f00e4;
            }
            0x801f00e4 => {
                r[18] = r[4] << 7;
                pc = 0x801f00e8;
            }
            0x801f00e8 => {
                r[19] = ((r[4] as i32) >> (r[5] & 31)) as u32;
                pc = 0x801f00ec;
            }
            0x801f00ec => {
                r[20] = r[4] >> (r[5] & 31);
                pc = 0x801f00f0;
            }
            0x801f00f0 => {
                r[21] = r[4] << (r[5] & 31);
                pc = 0x801f00f4;
            }
            0x801f00f4 => {
                r[22] = !(r[4] | r[5]);
                pc = 0x801f00f8;
            }
            0x801f00f8 => {
                r[23] = r[4] ^ r[5];
                pc = 0x801f00fc;
            }
            0x801f00fc => {
                r[24] = (32768u32) << 16;
                pc = 0x801f0100;
            }
            0x801f0100 => {
                r[24] = r[24] | 65535u32;
                pc = 0x801f0104;
            }
            0x801f0104 => {
                r[25] = r[4] & 65535u32;
                pc = 0x801f0108;
            }
            0x801f0108 => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }
        }
    }
}

pub fn f_801f0110(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let mut r = cpu.regs;
    let mut hi = cpu.hi;
    let mut lo = cpu.lo;
    let mut pc: u32 = 0x801f0110;
    loop {
        match pc {
            0x801f0110 => {
                r[2] = r[4].wrapping_add(1i32 as u32);
                pc = 0x801f0114;
            }
            0x801f0114 => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }
        }
    }
}

pub fn f_801f011c(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let mut r = cpu.regs;
    let mut hi = cpu.hi;
    let mut lo = cpu.lo;
    let mut pc: u32 = 0x801f011c;
    loop {
        match pc {
            0x801f011c => {
                r[29] = r[29].wrapping_add(-24i32 as u32);
                pc = 0x801f0120;
            }
            0x801f0120 => {
                mem.write_u32((r[29].wrapping_add(20i32 as u32)), r[31]);
                pc = 0x801f0124;
            }
            0x801f0124 => {
                r[31] = 0x801f012c;
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo;
                let ok = dispatch(cpu, mem, hle, 0x801f0110, 0x801f012c);
                r = cpu.regs; hi = cpu.hi; lo = cpu.lo;
                if !ok { return; }
                pc = 0x801f012c;
            }
            0x801f012c => {
                r[2] = r[2].wrapping_add(r[2]);
                pc = 0x801f0130;
            }
            0x801f0130 => {
                r[31] = mem.read_u32((r[29].wrapping_add(20i32 as u32)));
                pc = 0x801f0134;
            }
            0x801f0134 => {
                r[29] = r[29].wrapping_add(24i32 as u32);
                pc = 0x801f0138;
            }
            0x801f0138 => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }
        }
    }
}

pub fn f_801f0140(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let mut r = cpu.regs;
    let mut hi = cpu.hi;
    let mut lo = cpu.lo;
    let mut pc: u32 = 0x801f0140;
    loop {
        match pc {
            0x801f0140 => {
                r[29] = r[29].wrapping_add(-24i32 as u32);
                pc = 0x801f0144;
            }
            0x801f0144 => {
                mem.write_u32((r[29].wrapping_add(20i32 as u32)), r[31]);
                pc = 0x801f0148;
            }
            0x801f0148 => {
                r[25] = (32799u32) << 16;
                pc = 0x801f014c;
            }
            0x801f014c => {
                r[25] = r[25] | 272u32;
                pc = 0x801f0150;
            }
            0x801f0150 => {
                let target = r[25];
                r[31] = 0x801f0158;
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo;
                let ok = dispatch(cpu, mem, hle, target, 0x801f0158);
                r = cpu.regs; hi = cpu.hi; lo = cpu.lo;
                if !ok { return; }
                pc = 0x801f0158;
            }
            0x801f0158 => {
                r[2] = r[2].wrapping_add(r[2]);
                pc = 0x801f015c;
            }
            0x801f015c => {
                r[31] = mem.read_u32((r[29].wrapping_add(20i32 as u32)));
                pc = 0x801f0160;
            }
            0x801f0160 => {
                r[29] = r[29].wrapping_add(24i32 as u32);
                pc = 0x801f0164;
            }
            0x801f0164 => {
                let t = r[31];
                
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;
                return;
            }
            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }
        }
    }
}

pub fn f_801f016c(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let mut r = cpu.regs;
    let mut hi = cpu.hi;
    let mut lo = cpu.lo;
    let mut pc: u32 = 0x801f016c;
    loop {
        match pc {
            0x801f016c => {
                
                let target = 0x801f0110;
                let ret = r[31];
                cpu.regs = r; cpu.hi = hi; cpu.lo = lo;
                dispatch(cpu, mem, hle, target, ret);
                return;
            }
            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }
        }
    }
}

pub fn lookup(overlay: u32, pc: u32) -> Option<fn(&mut CpuContext, &mut Memory, &mut Hle)> {
    let _ = overlay;
    match pc {
        0x801f0000 => Some(f_801f0000),
        0x801f0014 => Some(f_801f0014),
        0x801f0034 => Some(f_801f0034),
        0x801f0054 => Some(f_801f0054),
        0x801f0074 => Some(f_801f0074),
        0x801f007c => Some(f_801f007c),
        0x801f00a4 => Some(f_801f00a4),
        0x801f0110 => Some(f_801f0110),
        0x801f011c => Some(f_801f011c),
        0x801f0140 => Some(f_801f0140),
        0x801f016c => Some(f_801f016c),
        _ => None,
    }
}

pub const LIFTED: &[u32] = &[
    0x801f0000,
    0x801f0014,
    0x801f0034,
    0x801f0054,
    0x801f0074,
    0x801f007c,
    0x801f00a4,
    0x801f0110,
    0x801f011c,
    0x801f0140,
    0x801f016c,
];

pub const SYNTH_BASE: u32 = 0x801f0000;
pub const SYNTH_WORDS: &[u32] = &[
    0x24420001,
    0x1480fffe,
    0x2484ffff,
    0x03e00008,
    0x00000000,
    0x04800004,
    0x00042023,
    0x34020001,
    0x03e00008,
    0x00000000,
    0x34020002,
    0x03e00008,
    0x00000000,
    0x10850004,
    0x00a02021,
    0x34020001,
    0x03e00008,
    0x00000000,
    0x34020002,
    0x03e00008,
    0x00000000,
    0x1c800004,
    0x00002021,
    0x34020001,
    0x03e00008,
    0x00000000,
    0x34020002,
    0x03e00008,
    0x00000000,
    0x03e00008,
    0x0000f821,
    0x98820000,
    0x88820003,
    0xb8a20000,
    0xa8a20003,
    0x88830000,
    0x98880002,
    0xa8a80001,
    0xb8a30002,
    0x03e00008,
    0x00000000,
    0x00850018,
    0x00001012,
    0x00001810,
    0x00850019,
    0x00004012,
    0x00004810,
    0x0085001a,
    0x00005012,
    0x00005810,
    0x0085001b,
    0x00006012,
    0x00006810,
    0x0085702a,
    0x0085782b,
    0x000487c3,
    0x00048842,
    0x000491c0,
    0x00a49807,
    0x00a4a006,
    0x00a4a804,
    0x0085b027,
    0x0085b826,
    0x3c188000,
    0x3718ffff,
    0x3099ffff,
    0x03e00008,
    0x00000000,
    0x24820001,
    0x03e00008,
    0x00000000,
    0x27bdffe8,
    0xafbf0014,
    0x0c07c044,
    0x00000000,
    0x00421021,
    0x8fbf0014,
    0x27bd0018,
    0x03e00008,
    0x00000000,
    0x27bdffe8,
    0xafbf0014,
    0x3c19801f,
    0x37390110,
    0x0320f809,
    0x00000000,
    0x00421021,
    0x8fbf0014,
    0x27bd0018,
    0x03e00008,
    0x00000000,
    0x0807c044,
    0x00000000,
];
pub const SYNTH_ENTRIES: &[(&str, u32)] = &[
    ("delay_bne_count", 0x801f0000),
    ("delay_bltz_neg", 0x801f0014),
    ("delay_beq_copy", 0x801f0034),
    ("delay_bgtz_clear", 0x801f0054),
    ("jr_ra_slot_clobbers_ra", 0x801f0074),
    ("unaligned_copy", 0x801f007c),
    ("alu_edges", 0x801f00a4),
    ("call_helper", 0x801f0110),
    ("call_nested", 0x801f011c),
    ("call_jalr", 0x801f0140),
    ("tail_jump", 0x801f016c),
];
