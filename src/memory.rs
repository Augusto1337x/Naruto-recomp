use crate::cdxa::CdXa;
use crate::gpu::Gpu;
use crate::spu::Spu;
use byteorder::{ByteOrder, LittleEndian};
use std::collections::HashMap;

pub const RAM_SIZE: usize = 2 * 1024 * 1024;
pub const SCRATCHPAD_SIZE: usize = 1024;
#[allow(dead_code)]
pub const RAM_BASE: u32 = 0x8000_0000;
pub const SCRATCHPAD_BASE: u32 = 0x1F80_0000;

/// PC da instrucao em execucao (so' atualizado com WATCH_RAM ligado).
pub static CUR_PC: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// WATCH_RAM=endereco_hex,tamanho: loga escritas que tocam esse intervalo.
pub fn ram_watch_range() -> Option<(usize, usize)> {
    static R: std::sync::OnceLock<Option<(usize, usize)>> = std::sync::OnceLock::new();
    *R.get_or_init(|| {
        let v = std::env::var("WATCH_RAM").ok()?;
        let mut it = v.split(',');
        let a = u32::from_str_radix(it.next()?.trim().trim_start_matches("0x"), 16).ok()? & 0x1F_FFFF;
        let n: usize = it.next().and_then(|t| t.trim().parse().ok()).unwrap_or(4);
        Some((a as usize, n))
    })
}

#[inline(always)]
fn ram_watch(off: usize, width: usize, val: u32) {
    if let Some((a, n)) = ram_watch_range() {
        if off < a + n && a < off + width {
            eprintln!(
                "[watch] escrita 0x{:08X} ({} bytes) = 0x{:X} pc~0x{:08X}",
                0x8000_0000 + off as u32, width, val,
                CUR_PC.load(std::sync::atomic::Ordering::Relaxed)
            );
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Memory {
    pub ram: Vec<u8>,
    pub scratchpad: Vec<u8>,
    pub mmio: HashMap<u32, u32>,
    pub mmio_warnings: u32,
    pub gpu: Gpu,
    pub spu: Spu,
    pub cdxa: CdXa,
    pub spu_dma_madr: u32,
    pub spu_dma_bcr: u32,
}

impl Memory {
    pub fn new() -> Self {
        Self {
            ram: vec![0; RAM_SIZE],
            scratchpad: vec![0; SCRATCHPAD_SIZE],
            mmio: HashMap::new(),
            mmio_warnings: 0,
            gpu: Gpu::new(),
            spu: Spu::new(),
            cdxa: CdXa::new(),
            spu_dma_madr: 0,
            spu_dma_bcr: 0,
        }
    }

    #[inline(always)]
    fn translate_addr(addr: u32) -> u32 {
        addr & 0x1FFF_FFFF
    }

    #[inline(always)]
    pub fn ram_offset(addr: u32) -> Option<usize> {
        let phys = Self::translate_addr(addr);
        if phys < RAM_SIZE as u32 {
            Some(phys as usize)
        } else {
            None
        }
    }

    pub fn load_bytes(&mut self, addr: u32, bytes: &[u8]) -> Result<(), String> {
        let off = Self::ram_offset(addr)
            .ok_or_else(|| format!("load fora da RAM: 0x{:08X}", addr))?;
        if off + bytes.len() > self.ram.len() {
            return Err(format!("load passa do fim da RAM: 0x{:08X} + {}", addr, bytes.len()));
        }
        self.ram[off..off + bytes.len()].copy_from_slice(bytes);
        Ok(())
    }

    #[inline(always)]
    fn is_scratchpad(phys: u32) -> bool {
        (SCRATCHPAD_BASE..SCRATCHPAD_BASE + SCRATCHPAD_SIZE as u32).contains(&phys)
    }

    fn mmio_read(&mut self, phys: u32, width: usize) -> u32 {
        let mask = if width >= 4 {
            0xFFFF_FFFF
        } else {
            (1u32 << (width * 8)) - 1
        };
        // GPUREAD: pixels da leitura de VRAM (GP0 C0) lidos pela CPU.
        if phys == 0x1F80_1810 {
            return self.gpu.read_gpuread() & mask;
        }
        // GPUSTAT: bits de ready + DMA request (0x400) para os loops de sync.
        if phys == 0x1F80_1814 {
            return 0x1C00_0400;
        }
        // DMA CHCR (GPU e OTC): reporta "concluído" (sem bit de start).
        if phys == 0x1F80_10A8 || phys == 0x1F80_10E8 {
            return 0;
        }
        // Registradores "write/read-back": SPU, timers, etc.
        if (0x1F80_1C00..0x1F80_1E00).contains(&phys) {
            return self.spu.read(phys) & mask;
        }
        if let Some(v) = self.mmio.get(&phys) {
            return *v & mask;
        }
        // Valores "seguros" para não travar o boot; o resto é logado.
        let val = match phys {
            0x1F80_1814 => 0x1C00_0400,
            // IRQ status: nada pendente
            0x1F80_1070 => 0,
            _ => 0,
        };
        if self.mmio_warnings < 200 {
            eprintln!(
                "[mmio] leitura {} bits de 0x{:08X} -> 0x{:08X}",
                width * 8, phys, val
            );
            self.mmio_warnings += 1;
        }
        val
    }

    fn mmio_write(&mut self, phys: u32, val: u32, width: usize) {
        let mask = if width >= 4 {
            0xFFFF_FFFF
        } else {
            (1u32 << (width * 8)) - 1
        };
        let val = val & mask;
        if (0x1F80_1C00..0x1F80_1E00).contains(&phys) {
            self.spu.write(phys, val, width);
            return;
        }
        match phys {
            // DMA SPU (canal 4): MADR / BCR / CHCR
            0x1F80_10C0 => {
                self.spu_dma_madr = val;
                self.mmio.insert(phys, val);
                return;
            }
            0x1F80_10C4 => {
                self.spu_dma_bcr = val;
                self.mmio.insert(phys, val);
                return;
            }
            0x1F80_10C8 => {
                if val & 0x0100_0000 != 0 {
                    let bcr = self.spu_dma_bcr;
                    let words = if bcr >> 16 != 0 {
                        ((bcr & 0xFFFF) as usize).max(1)
                            * ((bcr >> 16) as usize).max(1)
                    } else {
                        (bcr & 0xFFFF) as usize
                    };
                    let madr = self.spu_dma_madr;
                    let ram = &self.ram;
                    self.spu.dma_write_from_ram(ram, madr, words);
                }
                self.mmio.insert(phys, val & !0x0100_0000);
                return;
            }
            // GP0: comandos de render
            0x1F80_1810 => {
                self.gpu.write_gp0(val);
                return;
            }
            // GP1: comandos de controle
            0x1F80_1814 => {
                self.gpu.write_gp1(val);
                return;
            }
            // DMA GPU: MADR
            0x1F80_10A0 => {
                self.gpu.dma_madr = val;
                self.mmio.insert(phys, val);
                return;
            }
            // DMA GPU: BCR
            0x1F80_10A4 => {
                self.gpu.dma_bcr = val;
                self.mmio.insert(phys, val);
                return;
            }
            // DMA GPU: CHCR (bit 24 = start; mode nos bits 9-10)
            0x1F80_10A8 => {
                if val & 0x0100_0000 != 0 {
                    let madr = self.gpu.dma_madr;
                    let bcr = self.gpu.dma_bcr;
                    let mode = (val >> 9) & 3;
                    // Bit 0 da CHCR = direcao: 1 = RAM->GPU (comandos/pixels),
                    // 0 = GPU->RAM (leitura de VRAM, usada por StoreImage).
                    let to_ram = val & 1 == 0;
                    if std::env::var("LOG_DMA_BLOCK").is_ok() {
                        eprintln!(
                            "[dma] mode={} chcr=0x{:08X} bcr=0x{:08X} madr=0x{:08X} dir={}",
                            mode,
                            val,
                            bcr,
                            madr,
                            if to_ram { "gpu->ram" } else { "ram->gpu" }
                        );
                    }
                    let words = |bcr: u32, mode: u32| -> usize {
                        match mode {
                            // Sync mode 0: manual/block (BCR low 16 = words)
                            0 => {
                                let w = (bcr & 0xFFFF) as usize;
                                if w == 0 { 0x10000 } else { w }
                            }
                            // Sync mode 1: request (block size * block count)
                            1 => {
                                let size = (bcr & 0xFFFF) as usize;
                                let count = ((bcr >> 16) & 0xFFFF) as usize;
                                let s = if size == 0 { 0x10000 } else { size };
                                s * count.max(1)
                            }
                            _ => 0,
                        }
                    };
                    match mode {
                        0 | 1 => {
                            let n = words(bcr, mode);
                            if to_ram {
                                self.gpu.read_back(&mut self.ram, madr, n);
                            } else {
                                let ram = &self.ram;
                                self.gpu.process_block(ram, madr, n);
                            }
                        }
                        // Sync mode 2: linked list (GPU ordering table)
                        _ => {
                            let ram = &self.ram;
                            self.gpu.process_dma(ram, madr);
                        }
                    }
                }
                self.mmio.insert(phys, val);
                return;
            }
            _ => {}
        }
        self.mmio.insert(phys, val);
        if self.mmio_warnings < 200 {
            eprintln!(
                "[mmio] escrita {} bits em 0x{:08X} <- 0x{:08X}",
                width * 8, phys, val & mask
            );
            self.mmio_warnings += 1;
        }
    }

    pub fn read_u8(&mut self, addr: u32) -> u8 {
        let phys = Self::translate_addr(addr);
        if let Some(off) = Self::ram_offset(addr) {
            self.ram[off]
        } else if Self::is_scratchpad(phys) {
            self.scratchpad[(phys - SCRATCHPAD_BASE) as usize]
        } else {
            self.mmio_read(phys, 1) as u8
        }
    }

    pub fn read_u16(&mut self, addr: u32) -> u16 {
        let phys = Self::translate_addr(addr);
        if let Some(off) = Self::ram_offset(addr) {
            if off + 1 < self.ram.len() {
                LittleEndian::read_u16(&self.ram[off..])
            } else {
                0
            }
        } else if Self::is_scratchpad(phys) && phys + 1 < SCRATCHPAD_BASE + SCRATCHPAD_SIZE as u32 {
            LittleEndian::read_u16(&self.scratchpad[(phys - SCRATCHPAD_BASE) as usize..])
        } else {
            self.mmio_read(phys, 2) as u16
        }
    }

    pub fn read_u32(&mut self, addr: u32) -> u32 {
        let phys = Self::translate_addr(addr);
        if let Some(off) = Self::ram_offset(addr) {
            if off + 3 < self.ram.len() {
                LittleEndian::read_u32(&self.ram[off..])
            } else {
                0
            }
        } else if Self::is_scratchpad(phys) && phys + 3 < SCRATCHPAD_BASE + SCRATCHPAD_SIZE as u32 {
            LittleEndian::read_u32(&self.scratchpad[(phys - SCRATCHPAD_BASE) as usize..])
        } else {
            self.mmio_read(phys, 4)
        }
    }

    pub fn write_u8(&mut self, addr: u32, val: u8) {
        let phys = Self::translate_addr(addr);
        if let Some(off) = Self::ram_offset(addr) {
            ram_watch(off, 1, val as u32);
            self.ram[off] = val;
        } else if Self::is_scratchpad(phys) {
            self.scratchpad[(phys - SCRATCHPAD_BASE) as usize] = val;
        } else {
            self.mmio_write(phys, val as u32, 1);
        }
    }

    pub fn write_u16(&mut self, addr: u32, val: u16) {
        let phys = Self::translate_addr(addr);
        if let Some(off) = Self::ram_offset(addr) {
            if off + 1 < self.ram.len() {
                ram_watch(off, 2, val as u32);
                LittleEndian::write_u16(&mut self.ram[off..], val);
            }
        } else if Self::is_scratchpad(phys) && phys + 1 < SCRATCHPAD_BASE + SCRATCHPAD_SIZE as u32 {
            LittleEndian::write_u16(&mut self.scratchpad[(phys - SCRATCHPAD_BASE) as usize..], val);
        } else {
            self.mmio_write(phys, val as u32, 2);
        }
    }

    pub fn write_u32(&mut self, addr: u32, val: u32) {
        let phys = Self::translate_addr(addr);
        if let Some(off) = Self::ram_offset(addr) {
            if off + 3 < self.ram.len() {
                ram_watch(off, 4, val);
                LittleEndian::write_u32(&mut self.ram[off..], val);
            }
        } else if Self::is_scratchpad(phys) && phys + 3 < SCRATCHPAD_BASE + SCRATCHPAD_SIZE as u32 {
            LittleEndian::write_u32(&mut self.scratchpad[(phys - SCRATCHPAD_BASE) as usize..], val);
        } else {
            self.mmio_write(phys, val, 4);
        }
    }

    pub fn read_cstring(&mut self, addr: u32, max: usize) -> String {
        let mut out = Vec::new();
        for i in 0..max {
            let b = self.read_u8(addr.wrapping_add(i as u32));
            if b == 0 {
                break;
            }
            out.push(b);
        }
        String::from_utf8_lossy(&out).to_string()
    }
}
