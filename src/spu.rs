//! SPU (Sound Processing Unit) — modelo funcional.
//!
//! - RAM de 512 KiB, registradores de 24 vozes, DMA (canal 4) e escrita manual.
//! - Decodificação SPU-ADPCM (BRR), envelope ADSR simplificado e mistura estéreo
//!   a 44100 Hz. Sem reverb por enquanto.

pub const SPU_BASE: u32 = 0x1F80_1C00;
pub const SPU_END: u32 = 0x1F80_1E00;
pub const SPU_RAM_SIZE: usize = 512 * 1024;
const VOICES: usize = 24;

const PHASE_OFF: u8 = 0;
const PHASE_ATTACK: u8 = 1;
const PHASE_DECAY: u8 = 2;
const PHASE_SUSTAIN: u8 = 3;
const PHASE_RELEASE: u8 = 4;

/// Coeficientes do filtro ADPCM (f0, f1) por filtro 0..4.
const F0: [i32; 5] = [0, 60, 115, 98, 122];
const F1: [i32; 5] = [0, 0, -52, -55, -60];

pub struct Spu {
    pub ram: Vec<u8>,
    /// 0x1F801C00..0x1F801DFF em palavras de 16 bits.
    pub regs: [u16; 0x100],
    pub transfer_addr: u32,
    pub log: u32,
    pub dma_words: u64,
    pub key_on_count: u64,
    pub key_on_nonzero: u64,
    pub last_nonzero_mask: u32,
    pub key_off_count: u64,
    /// Diagnostico: key-ons por voz (24).
    pub kon_by_voice: [u64; 24],
    pub last_key_mask: u32,
    pub last_pitch: u16,
    pub dma_dst_min: u32,
    pub dma_dst_max: u32,
    pub wr_min: u32,
    pub wr_max: u32,
    pub xfer_writes: u64,
    pub dma_src_min: u32,
    pub dma_src_max: u32,
    pub dma_nonzero: u64,
    pub dma_probe_done: bool,
    pub samples_total: u64,
    pub debug_events: bool,
    pub mix_raw_peak: i32,
    /// SPU_SOLO=<voz>: mistura so' essa voz (diagnostico).
    pub solo: Option<usize>,
    pub mix_nonzero: u64,

    // ---- estado das vozes ----
    addr: [u32; VOICES],
    loop_addr: [u32; VOICES],
    counter: [u32; VOICES],
    env: [i32; VOICES],
    phase: [u8; VOICES],
    buf: [[i16; 28]; VOICES],
    old: [i16; VOICES],
    older: [i16; VOICES],
    keyed: [bool; VOICES],
    /// Diagnostico: frame (aprox.) em que a voz nasceu / recebeu key-off.
    on_frame: [u32; VOICES],
    off_frame: [u32; VOICES],
    note_logs: u32,
    endx: u32,
    /// Amostras estéreo empilhadas aguardando o consumidor de áudio.
    pub out: Vec<i16>,
}

impl Spu {
    pub fn new() -> Self {
        Self {
            ram: vec![0; SPU_RAM_SIZE],
            regs: [0; 0x100],
            transfer_addr: 0,
            log: 0,
            dma_words: 0,
            key_on_count: 0,
            key_on_nonzero: 0,
            last_nonzero_mask: 0,
            key_off_count: 0,
            kon_by_voice: [0; 24],
            last_key_mask: 0,
            last_pitch: 0,
            dma_dst_min: 0xFFFF_FFFF,
            dma_dst_max: 0,
            wr_min: 0xFFFF_FFFF,
            wr_max: 0,
            xfer_writes: 0,
            dma_src_min: 0xFFFF_FFFF,
            dma_src_max: 0,
            dma_nonzero: 0,
            dma_probe_done: false,
            samples_total: 0,
            debug_events: false,
            mix_raw_peak: 0,
            solo: std::env::var("SPU_SOLO").ok().and_then(|v| v.parse().ok()),
            mix_nonzero: 0,
            addr: [0; VOICES],
            loop_addr: [0; VOICES],
            counter: [0; VOICES],
            env: [0; VOICES],
            phase: [PHASE_OFF; VOICES],
            buf: [[0; 28]; VOICES],
            old: [0; VOICES],
            older: [0; VOICES],
            keyed: [false; VOICES],
            on_frame: [0; VOICES],
            off_frame: [0; VOICES],
            note_logs: 0,
            endx: 0,
            out: Vec::new(),
        }
    }

    #[inline]
    fn reg_index(phys: u32) -> Option<usize> {
        if (SPU_BASE..SPU_END).contains(&phys) {
            Some(((phys - SPU_BASE) / 2) as usize)
        } else {
            None
        }
    }

    #[inline]
    fn voice_start(v: usize) -> usize {
        v * 8
    }

    fn sync_endx(&mut self) {
        // ENDX (0x1D9C/0x1D9E) e' lido pelo jogo para saber se a voz terminou.
        // Mantemos as duas metades no banco de registradores para que leituras
        // de 16 e 32 bits funcionem.
        self.regs[0xCE] = (self.endx & 0xFFFF) as u16;
        self.regs[0xCF] = ((self.endx >> 16) & 0xFF) as u16;
    }

    fn key_on(&mut self, low: u32, high: u32) {
        let mask = low | (high << 16);
        self.last_key_mask = mask;
        self.endx &= !mask;
        self.sync_endx();
        for v in 0..VOICES {
            if mask & (1 << v) != 0 {
                self.start_voice(v);
                self.kon_by_voice[v] += 1;
                if let Ok(target) = std::env::var("LOG_VAG") {
                    if target.parse::<usize>().ok() == Some(v) {
                        let mut a = (self.addr[v] as usize) & 0x7_FFF0;
                        for k in 0..48 {
                            let h = self.ram[a];
                            let f = self.ram[a + 1];
                            eprintln!(
                                "[vag] v={} blk={} addr=0x{:05X} shift={} filt={} flags=0x{:02X}",
                                v,
                                k,
                                a,
                                h & 0x0F,
                                (h >> 4) & 7,
                                f
                            );
                            if f & 0x01 != 0 {
                                break;
                            }
                            a = (a + 16) & 0x7_FFFF;
                        }
                    }
                }
                if std::env::var("LOG_KON").is_ok() {
                    let b = Self::voice_start(v);
                    eprintln!(
                        "[kon] f={} v={} start=0x{:05X} pitch=0x{:04X} vol=0x{:04X}/0x{:04X} a1=0x{:04X}",
                        (self.samples_total / 735) as u32,
                        v,
                        self.addr[v],
                        self.regs[b + 2],
                        self.regs[b],
                        self.regs[b + 1],
                        self.regs[b + 4]
                    );
                }
            }
        }
        self.key_on_count += 1;
        if mask & 0x00FF_FFFF != 0 {
            self.key_on_nonzero += 1;
            self.last_nonzero_mask = mask & 0x00FF_FFFF;
            if self.debug_events {
                eprintln!(
                    "[spu-kon] mask=0x{:06X} sample={}",
                    mask & 0x00FF_FFFF,
                    self.samples_total
                );
            }
        }
        if self.log < 80 {
            self.log += 1;
            eprintln!("[spu] key-on mask=0x{:06X}", mask & 0xFFFFFF);
        }
    }

    fn key_off(&mut self, low: u32, high: u32) {
        let mask = low | (high << 16);
        for v in 0..VOICES {
            if mask & (1 << v) != 0 && self.phase[v] != PHASE_OFF {
                self.phase[v] = PHASE_RELEASE;
                self.off_frame[v] = (self.samples_total / 735) as u32;
            }
        }
        self.key_off_count += 1;
        if mask & 0x00FF_FFFF != 0 && self.debug_events {
            eprintln!(
                "[spu-koff] mask=0x{:06X} sample={}",
                mask & 0x00FF_FFFF,
                self.samples_total
            );
        }
        if self.log < 80 {
            self.log += 1;
            eprintln!("[spu] key-off mask=0x{:06X}", mask & 0xFFFFFF);
        }
    }

    fn start_voice(&mut self, v: usize) {
        let b = Self::voice_start(v);
        let mut start = (self.regs[b + 3] as u32 & 0xFFFF) * 8;
        // Todas as amostras do jogo tem um bloco inicial de 16 bytes zerado
        // antes do primeiro bloco ADPCM real. Se pularmos esse bloco, a nota
        // ja' comeca audivel (e o retrigger do sequenciador nao a mantem muda).
        let a0 = (start as usize) & 0x7_FFFF;
        if a0 + 16 < self.ram.len()
            && self.ram[a0] == 0
            && self.ram[a0 + 1] == 0
            && self.ram[a0 + 16] != 0
        {
            start = (start + 16) & 0x7_FFFF;
        }
        self.addr[v] = start & 0x7_FFFF;
        self.loop_addr[v] = self.addr[v];
        self.counter[v] = 0;
        self.env[v] = 0;
        self.phase[v] = PHASE_ATTACK;
        self.old[v] = 0;
        self.older[v] = 0;
        self.keyed[v] = true;
        self.on_frame[v] = (self.samples_total / 735) as u32;
        self.off_frame[v] = 0;
        self.load_block(v);
    }

    /// Decodifica o bloco de 16 bytes atual para `buf[v]` e aplica loop/end.
    fn load_block(&mut self, v: usize) {
        // Blocos ADPCM tem 16 bytes: o endereco do bloco alinha em 16, nao em
        // 32. Com a mascara antiga (& 0x7FFE0) o endereco voltava para o mesmo
        // bloco a cada avanco de 16 bytes -- a voz repetia um unico bloco de 28
        // amostras para sempre, o que soa como um bipe em ~1575 Hz (44100/28).
        let addr = (self.addr[v] as usize) & 0x7_FFF0;
        let header = self.ram[addr];
        let flags = self.ram[addr + 1];
        let shift = (header & 0x0F) as u32;
        let filter = ((header >> 4) & 0x07) as usize;
        let (f0, f1) = if filter < 5 {
            (F0[filter], F1[filter])
        } else {
            (0, 0)
        };
        let mut old = self.old[v] as i32;
        let mut older = self.older[v] as i32;
        for i in 0..28 {
            let byte = self.ram[addr + 2 + i / 2];
            let nib = if i % 2 == 0 { byte & 0x0F } else { byte >> 4 };
            let nib_s = if nib & 8 != 0 {
                nib as i32 - 16
            } else {
                nib as i32
            };
            let s = (nib_s << 12) >> shift.min(12);
            let sample = (s + ((old * f0 + older * f1 + 32) >> 6)).clamp(-32768, 32767);
            self.buf[v][i] = sample as i16;
            older = old;
            old = sample;
        }
        self.old[v] = old as i16;
        self.older[v] = older as i16;

        // Loop start
        if flags & 0x04 != 0 {
            self.loop_addr[v] = addr as u32;
        }
        let next = ((addr + 16) & 0x7_FFFF) as u32;
        self.addr[v] = next;
        if flags & 0x01 != 0 {
            // Loop end
            self.endx |= 1 << v;
            self.sync_endx();
            if flags & 0x02 != 0 {
                // End+Mute: volta para o loop e silencia
                self.addr[v] = self.loop_addr[v];
                self.env[v] = 0;
                self.phase[v] = PHASE_RELEASE;
            } else {
                // End+Repeat
                self.addr[v] = self.loop_addr[v];
            }
        }
    }

    fn adsr_tick(&mut self, v: usize) {
        let b = Self::voice_start(v);
        let a1 = self.regs[b + 4] as u32;
        let a2 = self.regs[b + 5] as u32;
        match self.phase[v] {
            PHASE_ATTACK => {
                let shift = ((a1 >> 10) & 0x1F).min(11);
                let step = (a1 >> 8) & 3;
                let inc = ((7 - step as i32) << (11 - shift)).max(1);
                self.env[v] += inc;
                if self.env[v] >= 0x7FFF {
                    self.env[v] = 0x7FFF;
                    self.phase[v] = PHASE_DECAY;
                }
            }
            PHASE_DECAY => {
                let shift = ((a1 >> 4) & 0x0F).min(11);
                let sustain = (((a1 & 0x0F) + 1) * 0x800) as i32;
                let dec = (8i32 << (11 - shift)).max(1);
                self.env[v] -= dec;
                if self.env[v] <= sustain {
                    self.env[v] = sustain;
                    self.phase[v] = PHASE_SUSTAIN;
                }
            }
            PHASE_SUSTAIN => {}
            PHASE_RELEASE => {
                // ADSR2 (voice+0x0A): bits 0-4 = release shift, bit 5 = modo.
                // Antes usavamos (a2 >> 16), que e' sempre 0 num registrador de
                // 16 bits -> release instantaneo (todo som virava clique/bipe).
                let shift = ((a2 & 0x1F) as u32).min(11);
                let dec = (8i32 << (11 - shift)).max(1);
                self.env[v] -= dec;
                if self.env[v] <= 0 {
                    self.env[v] = 0;
                    self.phase[v] = PHASE_OFF;
                    self.keyed[v] = false;
                    if std::env::var("LOG_NOTE").is_ok() && self.note_logs < 200 {
                        self.note_logs += 1;
                        let f = (self.samples_total / 735) as u32;
                        let on = self.on_frame[v];
                        let off = self.off_frame[v];
                        eprintln!(
                            "[note] v={} on={} off={} die={} total={} pos_off={} start=0x{:05X} pitch={} a1=0x{:04X} a2=0x{:04X}",
                            v,
                            on,
                            off,
                            f,
                            f.saturating_sub(on),
                            if off != 0 { f.saturating_sub(off) } else { u32::MAX },
                            self.addr[v],
                            self.regs[Self::voice_start(v) + 2],
                            self.regs[Self::voice_start(v) + 4],
                            self.regs[Self::voice_start(v) + 5]
                        );
                    }
                }
            }
            _ => {}
        }
    }

    /// Gera `frames` amostras estéreo entrelaçadas (L,R) a 44100 Hz.
    pub fn mix(&mut self, frames: usize) {
        self.samples_total += frames as u64;
        let main_l = self.regs[0xC0] as i16 as i32;
        let main_r = self.regs[0xC1] as i16 as i32;
        self.out.reserve(frames * 2);
        for _ in 0..frames {
            let mut l: i64 = 0;
            let mut r: i64 = 0;
            for v in 0..VOICES {
                if self.phase[v] == PHASE_OFF || !self.keyed[v] {
                    continue;
                }
                // SPU_SOLO=<voz>: toca so' essa voz (diagnostico de instrumento).
                if let Some(s) = self.solo {
                    if v != s {
                        continue;
                    }
                }
                self.adsr_tick(v);
                if self.env[v] <= 0 {
                    continue;
                }
                let b = Self::voice_start(v);
                let pitch = self.regs[b + 2] as u32;
                // Counter é 12.12: bit 12+ seleciona a amostra.
                self.counter[v] = self.counter[v].wrapping_add(pitch.max(1));
                let mut idx = (self.counter[v] >> 12) as usize;
                let mut guard = 0;
                while idx >= 28 && guard < 8 {
                    self.counter[v] = self.counter[v].saturating_sub(28 << 12);
                    self.load_block(v);
                    idx = (self.counter[v] >> 12) as usize;
                    guard += 1;
                }
                let idx = idx.min(27);
                let s = self.buf[v][idx] as i64;
                if s != 0 {
                    self.mix_nonzero += 1;
                }
                self.mix_raw_peak = self.mix_raw_peak.max((s as i32).abs());
                let env = self.env[v].max(0) as i64;
                let vl = self.regs[b] as i16 as i64;
                let vr = self.regs[b + 1] as i16 as i64;
                let samp = (s * env) >> 15;
                l += (samp * vl) >> 15;
                r += (samp * vr) >> 15;
            }
            let l = ((l * main_l as i64) >> 15).clamp(-32768, 32767) as i16;
            let r = ((r * main_r as i64) >> 15).clamp(-32768, 32767) as i16;
            self.out.push(l);
            self.out.push(r);
        }
    }

    pub fn take_output(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.out)
    }

    /// (vozes ativas, maior envelope, primeira voz ativa)
    pub fn active_stats(&self) -> (usize, i32, usize) {
        let mut n = 0usize;
        let mut maxenv = 0i32;
        let mut first = usize::MAX;
        for v in 0..VOICES {
            if self.keyed[v] && self.phase[v] != PHASE_OFF {
                n += 1;
                if self.env[v] > maxenv {
                    maxenv = self.env[v];
                }
                if first == usize::MAX {
                    first = v;
                }
            }
        }
        (n, maxenv, if first == usize::MAX { 0 } else { first })
    }

    pub fn voice_regs(&self, v: usize) -> [u16; 8] {
        let b = Self::voice_start(v);
        let mut r = [0u16; 8];
        r.copy_from_slice(&self.regs[b..b + 8]);
        r
    }

    pub fn voice_env(&self, v: usize) -> i32 {
        self.env[v]
    }

    /// (addr, counter, pitch, phase, buf[0..4])
    pub fn voice_state(&self, v: usize) -> (u32, u32, u16, u8, [i16; 4]) {
        let b = Self::voice_start(v);
        let mut b4 = [0i16; 4];
        b4.copy_from_slice(&self.buf[v][0..4]);
        (self.addr[v], self.counter[v], self.regs[b + 2], self.phase[v], b4)
    }

    /// Pico do bloco ADPCM apontado pelo endereco de inicio da voz.
    pub fn voice_block_peak(&self, v: usize) -> i32 {
        let addr = (self.addr[v] as usize) & 0x7_FFE0;
        let mut peak = 0i32;
        for &s in &self.buf[v] {
            peak = peak.max((s as i32).abs());
        }
        let _ = addr;
        peak
    }

    pub fn write(&mut self, phys: u32, val: u32, width: usize) {
        let Some(idx) = Self::reg_index(phys) else { return };
        let words = if width >= 4 { 2 } else { 1 };
        for k in 0..words {
            if idx + k < self.regs.len() {
                self.regs[idx + k] = ((val >> (16 * k)) & 0xFFFF) as u16;
            }
        }
        let reg = phys - SPU_BASE;
        let lo16 = (val & 0xFFFF) as u32;
        let hi16 = ((val >> 16) & 0xFFFF) as u32;
        match reg {
            // Key-on: 0x1D88 = vozes 0-15 e 0x1D8A = vozes 16-23. Um `sw` em
            // 0x1D88 escreve as duas metades de uma vez: precisa acionar as 24
            // vozes (antes so' a metade baixa era acionada, entao as vozes
            // 16-23 nunca nasciam e os SFX/BGM que o libspu alocava la' sumiam).
            0x188 => {
                let high = if width >= 4 { hi16 & 0xFF } else { 0 };
                self.key_on(lo16, high);
            }
            0x18A => self.key_on(0, lo16 & 0xFF),
            // Key-off: mesmo par (0x1D8C / 0x1D8E).
            0x18C => {
                let high = if width >= 4 { hi16 & 0xFF } else { 0 };
                self.key_off(lo16, high);
            }
            0x18E => self.key_off(0, lo16 & 0xFF),
            // ENDX (0x1D9C/0x1D9E): escrever limpa os flags das 24 vozes.
            0x19C => {
                self.endx = 0;
                self.regs[0xCE] = 0;
                self.regs[0xCF] = 0;
            }
            0x1AA => {
                if self.log < 80 {
                    self.log += 1;
                    eprintln!(
                        "[spu] ATTR <- 0x{:04X} (enable={} unmute={} mode={})",
                        self.regs[idx],
                        (self.regs[idx] >> 15) & 1,
                        (self.regs[idx] >> 14) & 1,
                        (self.regs[idx] >> 4) & 3
                    );
                }
            }
            0x1A6 => {
                self.transfer_addr = ((self.regs[idx] as u32) & 0xFFFF) * 8;
                self.xfer_writes += 1;
            }
            0x1A8 => {
                let a = (self.transfer_addr as usize) & 0x7_FFFF;
                let v = self.regs[idx];
                if a + 1 < self.ram.len() {
                    self.ram[a] = (v & 0xFF) as u8;
                    self.ram[a + 1] = (v >> 8) as u8;
                    self.transfer_addr = ((a + 2) as u32) & 0x7_FFFF;
                    self.wr_min = self.wr_min.min(a as u32);
                    self.wr_max = self.wr_max.max((a + 1) as u32);
                }
            }
            _ => {}
        }
        if reg < 0x180 && reg % 0x10 == 4 {
            let p = self.regs[idx];
            if p != 0 && p != self.last_pitch {
                self.last_pitch = p;
            }
        }
    }

    pub fn read(&self, phys: u32) -> u32 {
        if let Some(idx) = Self::reg_index(phys) {
            let lo = self.regs[idx] as u32;
            let hi = if idx + 1 < self.regs.len() {
                self.regs[idx + 1] as u32
            } else {
                0
            };
            lo | (hi << 16)
        } else {
            0
        }
    }

    pub fn dma_write_from_ram(&mut self, main_ram: &[u8], madr: u32, words: usize) {
        let mut src = (madr & 0x1F_FFFF) as usize;
        let mut dst = (self.transfer_addr as usize) & 0x7_FFFF;
        for _ in 0..words {
            if src + 4 > main_ram.len() || dst + 4 > self.ram.len() {
                break;
            }
            self.ram[dst..dst + 4].copy_from_slice(&main_ram[src..src + 4]);
            self.dma_nonzero += main_ram[src..src + 4].iter().filter(|b| **b != 0).count() as u64;
            if !self.dma_probe_done && (0x21F50..0x21F70).contains(&dst) {
                self.dma_probe_done = true;
                let end = (src + 16).min(main_ram.len());
                eprintln!(
                    "[spu-dma] dst=0x{:X} src=0x{:X} src16={:02X?}",
                    dst,
                    src,
                    &main_ram[src..end]
                );
            }
            self.dma_src_min = self.dma_src_min.min(src as u32);
            self.dma_src_max = self.dma_src_max.max((src + 3) as u32);
            self.dma_dst_min = self.dma_dst_min.min(dst as u32);
            self.dma_dst_max = self.dma_dst_max.max((dst + 3) as u32);
            src += 4;
            dst += 4;
            self.dma_words += 1;
        }
        self.transfer_addr = (dst as u32) & 0x7_FFFF;
    }

    pub fn summary(&self) {
        eprintln!(
            "[spu] resumo: dma_words={} key_on={} key_off={} last_mask=0x{:06X} transfer=0x{:05X}",
            self.dma_words, self.key_on_count, self.key_off_count, self.last_key_mask,
            self.transfer_addr
        );
    }
}
