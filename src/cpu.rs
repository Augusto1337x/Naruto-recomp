use crate::hle::{handle_bios, Hle};
use crate::memory::Memory;
use crate::gte::Gte;

/// Endereco-sentinela para onde o callback de leitura "retorna"; o interpretador
/// restaura o contexto salvo ao encontrar este PC.
pub const CB_TRAMPOLINE: u32 = 0xDEAD_0000;

#[derive(Debug, Clone)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct CpuContext {
    pub regs: [u32; 32],
    pub hi: u32,
    pub lo: u32,
    pub pc: u32,
    pub cop0: [u32; 32],
    pub instructions: u64,
    /// Ultimo PC executado (para o trace de saltos).
    pub last_pc: u32,
    /// Ultimos (de -> para) de transicoes nao sequenciais (ring de 32).
    pub jump_trace: [(u32, u32); 32],
    pub jump_i: u32,
    pub gte: Gte,
}

impl CpuContext {
    pub fn new(entry_point: u32, initial_sp: u32) -> Self {
        let mut regs = [0u32; 32];
        regs[29] = if initial_sp != 0 { initial_sp } else { 0x801F_FF00 };
        Self {
            regs,
            hi: 0,
            lo: 0,
            pc: entry_point,
            cop0: [0; 32],
            instructions: 0,
            last_pc: entry_point,
            jump_trace: [(0, 0); 32],
            jump_i: 0,
            gte: Gte::new(),
        }
    }

    #[inline(always)]
    pub fn read_reg(&self, index: usize) -> u32 {
        if index == 0 { 0 } else { self.regs[index] }
    }

    #[inline(always)]
    pub fn write_reg(&mut self, index: usize, value: u32) {
        if index != 0 {
            self.regs[index] = value;
        }
    }

    /// Executa uma instrução, tratando branch delay slot.
    pub fn step(&mut self, mem: &mut Memory, hle: &mut Hle) -> Result<(), String> {
        // Trace de saltos: registra toda transicao de PC nao sequencial.
        if self.instructions > 0 && self.pc != self.last_pc.wrapping_add(4) {
            self.jump_trace[(self.jump_i & 31) as usize] = (self.last_pc, self.pc);
            self.jump_i = self.jump_i.wrapping_add(1);
        }
        self.last_pc = self.pc;
        // Retorno de callback de leitura de CD: restaura o contexto interrompido.
        if self.pc == CB_TRAMPOLINE {
            if let Some((regs, ret)) = hle.cb_frames.pop() {
                self.regs = regs;
                self.pc = ret;
                hle.cb_depth = hle.cb_depth.saturating_sub(1);
            } else {
                self.pc = 0;
            }
            self.instructions += 1;
            return Ok(());
        }
        // Callbacks de VBlank (IRQ 0 + VSyncCallback): executam no proximo
        // passo, com contexto salvo, sem o atraso artificial da fila de CD.
        if hle.cb_depth == 0 {
            if let Some((cb, arg)) = hle.vblank_queue.pop_front() {
                hle.cb_frames.push((self.regs, self.pc));
                hle.cb_depth += 1;
                *hle.cb_hits.entry(cb).or_insert(0) += 1;
                self.regs[4] = arg;
                self.regs[31] = CB_TRAMPOLINE;
                self.pc = cb;
                self.instructions += 1;
                return Ok(());
            }
        }
        // Pump de callbacks do CD: como a IRQ, dispara o callback pendente
        // depois de um pequeno atraso, mesmo que o jogo esteja num loop de espera
        // (ex.: loader do menu que nao chama VSync/CdReadSync).
        if hle.cb_depth == 0
            && (!hle.cb_queue.is_empty() || !hle.read_queue.is_empty())
            && self.instructions >= hle.cb_at
        {
            if let Some((cb, arg)) = hle.next_pending(mem) {
                hle.cb_frames.push((self.regs, self.pc));
                hle.cb_depth += 1;
                self.regs[4] = arg;
                self.regs[31] = CB_TRAMPOLINE;
                self.pc = cb;
                if !hle.cb_queue.is_empty() || !hle.read_queue.is_empty() {
                    hle.cb_at = self.instructions.saturating_add(5000);
                }
                self.instructions += 1;
                return Ok(());
            }
        }
        // Chamada de BIOS feita por `jr $t2` direto (fora dos stubs conhecidos).
        if self.pc == 0xA0 || self.pc == 0xB0 || self.pc == 0xC0 {
            let vec = self.pc as u8;
            let func = (self.regs[9] & 0xFF) as u8; // $t1
            handle_bios(vec, func, self, mem, hle);
            self.pc = self.regs[31];
            self.instructions += 1;
            return Ok(());
        }
        {
            // HLE no ponto de entrada: tabela direta gerada (PsyQ + stubs BIOS).
            // `hle_fire_point` marca VSync/CdReadSync/CdBusy/CD_sync/WaitRead, onde
            // o callback do CD (assincrono) pode ser disparado.
            let fire_point = crate::generated::hle_fire_point(self.pc);
            if crate::generated::hle_call(self.pc, self, mem, hle) {
                let ret = self.regs[31];
                if hle.cb_depth == 0 && fire_point {
                    if let Some((cb, arg)) = hle.next_pending(mem) {
                        hle.cb_frames.push((self.regs, ret));
                        hle.cb_depth += 1;
                        self.regs[4] = arg;
                        self.regs[31] = CB_TRAMPOLINE;
                        self.pc = cb;
                        self.instructions += 1;
                        return Ok(());
                    }
                }
                self.pc = ret;
                self.instructions += 1;
                return Ok(());
            }
        }
        // Despacho hibrido: se o PC for entrada de uma funcao recompilada, roda
        // o codigo gerado; senao cai no interpretador. Opt-in por USE_LIFTED=1
        // para nao alterar a linha de base golden do interpretador.
        if hle.use_lifted && !hle.lift_skip.contains(&self.pc) {
            if let Some(f) = crate::generated::lookup(hle.overlay_id, self.pc) {
                hle.lifted_calls += 1;
                hle.lifted_addrs.insert(self.pc);
                f(self, mem, hle);
                self.instructions += 1;
                return Ok(());
            }
        }

        let pc = self.pc;
        let ins = mem.read_u32(pc);
        let next = pc.wrapping_add(4);
        self.pc = next;
        let branch = self.execute(ins, pc, mem)?;
        if let Some(target) = branch {
            // Delay slot: executa a instrução em pc+4 antes de saltar.
            let delay_ins = mem.read_u32(next);
            let _ = self.execute(delay_ins, next, mem)?;
            if target == 0xA0 || target == 0xB0 || target == 0xC0 {
                let vec = target as u8;
                let func = (self.regs[9] & 0xFF) as u8; // $t1 definido no delay slot
                handle_bios(vec, func, self, mem, hle);
                self.pc = self.regs[31];
            } else {
                self.pc = target;
            }
        }
        self.instructions += 1;
        Ok(())
    }

    fn execute(&mut self, ins: u32, pc: u32, mem: &mut Memory) -> Result<Option<u32>, String> {
        let op = ins >> 26;
        let rs = ((ins >> 21) & 0x1F) as usize;
        let rt = ((ins >> 16) & 0x1F) as usize;
        let rd = ((ins >> 11) & 0x1F) as usize;
        let shamt = (ins >> 6) & 0x1F;
        let funct = ins & 0x3F;
        let imm = ins & 0xFFFF;
        let simm = (imm as i16) as i32 as u32; // sign-extended
        let target = (pc & 0xF000_0000) | ((ins & 0x03FF_FFFF) << 2);

        match op {
            0x00 => {
                match funct {
                    0x00 => self.write_reg(rd, self.read_reg(rt) << shamt), // sll
                    0x02 => self.write_reg(rd, self.read_reg(rt) >> shamt), // srl
                    0x03 => self.write_reg(rd, ((self.read_reg(rt) as i32) >> shamt) as u32), // sra
                    0x04 => {
                        let s = self.read_reg(rs) & 0x1F;
                        self.write_reg(rd, self.read_reg(rt) << s)
                    }
                    0x06 => {
                        let s = self.read_reg(rs) & 0x1F;
                        self.write_reg(rd, self.read_reg(rt) >> s)
                    }
                    0x07 => {
                        let s = self.read_reg(rs) & 0x1F;
                        self.write_reg(rd, ((self.read_reg(rt) as i32) >> s) as u32)
                    }
                    0x08 => return Ok(Some(self.read_reg(rs))), // jr
                    0x09 => {
                        let target = self.read_reg(rs);
                        self.write_reg(rd, pc.wrapping_add(8)); // jalr
                        return Ok(Some(target));
                    }
                    0x0C => {
                        eprintln!("[cpu] syscall em 0x{:08X} (ignorado)", pc);
                        return Ok(None);
                    }
                    0x0D => {
                        eprintln!("[cpu] break em 0x{:08X} (ignorado)", pc);
                        return Ok(None);
                    }
                    0x10 => self.write_reg(rd, self.hi), // mfhi
                    0x11 => self.hi = self.read_reg(rs),  // mthi
                    0x12 => self.write_reg(rd, self.lo),  // mflo
                    0x13 => self.lo = self.read_reg(rs),  // mtlo
                    0x18 => {
                        let a = self.read_reg(rs) as i32 as i64;
                        let b = self.read_reg(rt) as i32 as i64;
                        let p = a.wrapping_mul(b);
                        self.hi = (p >> 32) as u32;
                        self.lo = p as u32;
                    }
                    0x19 => {
                        let a = self.read_reg(rs) as u64;
                        let b = self.read_reg(rt) as u64;
                        let p = a.wrapping_mul(b);
                        self.hi = (p >> 32) as u32;
                        self.lo = p as u32;
                    }
                    0x1A => {
                        let a = self.read_reg(rs) as i32;
                        let b = self.read_reg(rt) as i32;
                        if b == 0 {
                            self.lo = if a >= 0 { 0xFFFF_FFFF } else { 1 };
                            self.hi = a as u32;
                        } else {
                            self.lo = a.wrapping_div(b) as u32;
                            self.hi = a.wrapping_rem(b) as u32;
                        }
                    }
                    0x1B => {
                        let a = self.read_reg(rs);
                        let b = self.read_reg(rt);
                        if b == 0 {
                            self.lo = 0xFFFF_FFFF;
                            self.hi = a;
                        } else {
                            self.lo = a / b;
                            self.hi = a % b;
                        }
                    }
                    0x20 => self.write_reg(rd, self.read_reg(rs).wrapping_add(self.read_reg(rt))), // add
                    0x21 => self.write_reg(rd, self.read_reg(rs).wrapping_add(self.read_reg(rt))), // addu
                    0x22 => self.write_reg(rd, self.read_reg(rs).wrapping_sub(self.read_reg(rt))), // sub
                    0x23 => self.write_reg(rd, self.read_reg(rs).wrapping_sub(self.read_reg(rt))), // subu
                    0x24 => self.write_reg(rd, self.read_reg(rs) & self.read_reg(rt)), // and
                    0x25 => self.write_reg(rd, self.read_reg(rs) | self.read_reg(rt)), // or
                    0x26 => self.write_reg(rd, self.read_reg(rs) ^ self.read_reg(rt)), // xor
                    0x27 => self.write_reg(rd, !(self.read_reg(rs) | self.read_reg(rt))), // nor
                    0x2A => self.write_reg(rd, ((self.read_reg(rs) as i32) < (self.read_reg(rt) as i32)) as u32), // slt
                    0x2B => self.write_reg(rd, (self.read_reg(rs) < self.read_reg(rt)) as u32), // sltu
                    _ => return Err(format!(
                    "SPECIAL desconhecida funct=0x{:02X} word=0x{:08X} em 0x{:08X}",
                    funct, ins, pc
                )),
                }
            }
            0x01 => {
                let taken = match rt {
                    0x00 => (self.read_reg(rs) as i32) < 0, // bltz
                    0x01 => (self.read_reg(rs) as i32) >= 0, // bgez
                    0x10 | 0x11 => true, // bltzal/bgezal: link e branch
                    _ => false,
                };
                if matches!(rt, 0x10 | 0x11) {
                    self.write_reg(31, pc.wrapping_add(8));
                }
                if taken {
                    return Ok(Some(pc.wrapping_add(4).wrapping_add(simm << 2)));
                }
            }
            0x02 => return Ok(Some(target)), // j
            0x03 => {
                self.write_reg(31, pc.wrapping_add(8)); // jal
                return Ok(Some(target));
            }
            0x04 => {
                if self.read_reg(rs) == self.read_reg(rt) {
                    return Ok(Some(pc.wrapping_add(4).wrapping_add(simm << 2)));
                }
            }
            0x05 => {
                if self.read_reg(rs) != self.read_reg(rt) {
                    return Ok(Some(pc.wrapping_add(4).wrapping_add(simm << 2)));
                }
            }
            0x06 => {
                if (self.read_reg(rs) as i32) <= 0 {
                    return Ok(Some(pc.wrapping_add(4).wrapping_add(simm << 2)));
                }
            }
            0x07 => {
                if (self.read_reg(rs) as i32) > 0 {
                    return Ok(Some(pc.wrapping_add(4).wrapping_add(simm << 2)));
                }
            }
            0x08 => self.write_reg(rt, self.read_reg(rs).wrapping_add(simm)), // addi
            0x09 => self.write_reg(rt, self.read_reg(rs).wrapping_add(simm)), // addiu
            0x0A => self.write_reg(rt, ((self.read_reg(rs) as i32) < (simm as i32)) as u32), // slti
            0x0B => self.write_reg(rt, (self.read_reg(rs) < simm) as u32), // sltiu
            0x0C => self.write_reg(rt, self.read_reg(rs) & imm), // andi
            0x0D => self.write_reg(rt, self.read_reg(rs) | imm), // ori
            0x0E => self.write_reg(rt, self.read_reg(rs) ^ imm), // xori
            0x0F => self.write_reg(rt, imm << 16), // lui
            0x10 => {
                match rs {
                    0x00 => self.write_reg(rt, self.cop0[rd]), // mfc0
                    0x04 => self.cop0[rd] = self.read_reg(rt), // mtc0
                    _ => {}
                }
            }
            0x12 => {
                // COP2/GTE
                match rs {
                    0x00 => {
                        // MFC2
                        let v = self.gte.read_data(rd as u32);
                        self.write_reg(rt, v);
                    }
                    0x02 => {
                        // CFC2
                        let v = self.gte.read_ctrl(rd as u32);
                        self.write_reg(rt, v);
                    }
                    0x04 => {
                        // MTC2
                        let v = self.read_reg(rt);
                        self.gte.write_data(rd as u32, v);
                    }
                    0x06 => {
                        // CTC2
                        let v = self.read_reg(rt);
                        self.gte.write_ctrl(rd as u32, v);
                    }
                    _ => {
                        // GTE command (rs >= 0x10)
                        self.gte.execute(ins);
                    }
                }
            }
            0x20 => {
                let addr = self.read_reg(rs).wrapping_add(simm);
                let v = mem.read_u8(addr) as i8 as i32 as u32;
                self.write_reg(rt, v);
            }
            0x21 => {
                let addr = self.read_reg(rs).wrapping_add(simm);
                let v = mem.read_u16(addr) as i16 as i32 as u32;
                self.write_reg(rt, v);
            }
            0x22 => {
                // lwl
                let addr = self.read_reg(rs).wrapping_add(simm);
                let aligned = addr & !3;
                let word = mem.read_u32(aligned);
                let align = (addr & 3) * 8;
                let mask = 0x00FF_FFFFu32 >> align;
                let val = (self.read_reg(rt) & mask) | (word << (24 - align));
                self.write_reg(rt, val);
            }
            0x23 => {
                let addr = self.read_reg(rs).wrapping_add(simm);
                self.write_reg(rt, mem.read_u32(addr));
            }
            0x24 => {
                let addr = self.read_reg(rs).wrapping_add(simm);
                self.write_reg(rt, mem.read_u8(addr) as u32);
            }
            0x25 => {
                let addr = self.read_reg(rs).wrapping_add(simm);
                self.write_reg(rt, mem.read_u16(addr) as u32);
            }
            0x26 => {
                // lwr
                let addr = self.read_reg(rs).wrapping_add(simm);
                let aligned = addr & !3;
                let word = mem.read_u32(aligned);
                let align = (addr & 3) * 8;
                let mask = 0xFFFF_FF00u32 << (24 - align);
                let val = (self.read_reg(rt) & mask) | (word >> align);
                self.write_reg(rt, val);
            }
            0x28 => {
                let addr = self.read_reg(rs).wrapping_add(simm);
                mem.write_u8(addr, self.read_reg(rt) as u8);
            }
            0x29 => {
                let addr = self.read_reg(rs).wrapping_add(simm);
                mem.write_u16(addr, self.read_reg(rt) as u16);
            }
            0x2A => {
                // swl (little-endian): grava os bytes ALTOS de rt em mem[off..3].
                // keep = bytes baixos de mem que NAO sao tocados (0 quando off==3).
                let addr = self.read_reg(rs).wrapping_add(simm);
                let aligned = addr & !3;
                let word = mem.read_u32(aligned);
                let off = addr & 3;
                let sh = 8 * (off + 1);
                let keep = if sh >= 32 { 0 } else { 0xFFFF_FFFFu32 << sh };
                let val = (word & keep) | (self.read_reg(rt) >> (24 - off * 8));
                mem.write_u32(aligned, val);
            }
            0x2B => {
                let addr = self.read_reg(rs).wrapping_add(simm);
                mem.write_u32(addr, self.read_reg(rt));
            }
            0x2E => {
                // swr (little-endian): grava os bytes BAIXOS de rt em mem[0..off].
                // keep = bytes baixos iniciais de mem (0 quando off==0).
                let addr = self.read_reg(rs).wrapping_add(simm);
                let aligned = addr & !3;
                let word = mem.read_u32(aligned);
                let align = (addr & 3) * 8;
                let keep = if align == 0 { 0 } else { (1u32 << align) - 1 };
                let val = (word & keep) | (self.read_reg(rt) << align);
                mem.write_u32(aligned, val);
            }
            0x32 => {
                // LWC2: carrega word direto no registrador de dados do GTE.
                let addr = self.read_reg(rs).wrapping_add(simm);
                let v = mem.read_u32(addr);
                self.gte.write_data(rt as u32, v);
            }
            0x3A => {
                // SWC2: grava word do registrador de dados do GTE.
                let addr = self.read_reg(rs).wrapping_add(simm);
                let v = self.gte.read_data(rt as u32);
                mem.write_u32(addr, v);
            }
            0x30 | 0x31 | 0x33 | 0x38 | 0x39 | 0x3B | 0x3E | 0x3F => {
                // LWC0/SWC0 e cache: ignorados por enquanto.
            }
            _ => return Err(format!("opcode desconhecido 0x{:02X} em 0x{:08X}", op, pc)),
        }
        Ok(None)
    }
}

#[cfg(test)]
#[path = "cpu_unaligned_tests.rs"]
mod unaligned_tests;
