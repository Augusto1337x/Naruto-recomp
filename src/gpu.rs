use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write};

const VRAM_W: usize = 1024;
const VRAM_H: usize = 512;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Gpu {
    pub vram: Vec<u16>,
    gp0: Vec<u32>,
    gp0_len: usize,
    draw_mode: u32,
    pub draw_area: (u32, u32, u32, u32),
    pub draw_offset: (i32, i32),
    pub display: (u32, u32, u32, u32),
    /// Display start/modo latcheados na borda do VSync (GP1 05/08).
    pub display_latched: (u32, u32, u32, u32),
    /// Copia da area exibida tirada no instante do VSync (ver `snapshot_display`).
    pub present: Vec<u16>,
    /// (largura, altura) de `present`.
    pub present_wh: (u32, u32),
    pub gp1_05: (u32, u32),
    pub gp1_08: u32,
    pub last_e3: u32,
    pub last_e4: u32,
    pub last_e5: u32,
    pub dma_madr: u32,
    pub dma_bcr: u32,
    pub commands: u64,
    pub fill_count: u64,
    pub rect_count: u64,
    pub upload_count: u64,
    pub poly_count: u64,
    #[serde(with = "serde_big_array::BigArray")]
    pub op_count: [u64; 256],
    last_cmd: u8,
    #[serde(with = "serde_big_array::BigArray")]
    pub desync_after: [u64; 256],
    desync_prints: u32,
    last_words: Vec<u32>,
    pub words_dma: u64,
    pub words_block: u64,
    pub words_direct: u64,
    pub cur_src: u8,
    /// Endereco RAM da palavra GP0 em processamento (0 = escrita direta/MMIO).
    pub cur_addr: u32,
    /// No' da lista encadeada (DMA tipo 2) sendo percorrido.
    pub cur_node: u32,
    /// Setado quando um comando E3/E4 deixou a area de desenho invalida
    /// (min > max) -- sinal de pacote corrompido/lixo interpretado como GP0.
    pub area_bad: bool,
    pub trace_area: bool,
    /// Area valida anterior ao ultimo E3 (para SANITIZE_GP0 poder voltar).
    pub area_pre_e3: (u32, u32, u32, u32),
    /// Ultima area que era geometricamente valida (min <= max).
    pub last_valid_area: (u32, u32, u32, u32),
    /// Historico curto dos pacotes executados: (primeira palavra, endereco RAM).
    pub hist: Vec<(u32, u32)>,
    /// Ultimas palavras escritas direto em GP0 pela CPU (MMIO).
    pub mmio_hist: Vec<u32>,
    /// Estado da transferencia VRAM->CPU (GP0 C0h) para leitura de volta via DMA.
    pub read_origin: (u32, u32),
    pub read_size: (u32, u32),
    pub read_cursor: u32,
    pub readback_count: u64,
    pub sanitize_area: bool,
    pub dma_calls: u64,
    pub dma_nodes: u64,
    pub dma_stop_end: u64,
    pub dma_stop_zero: u64,
    pub dma_stop_guard: u64,
    pub dma_stop_ram: u64,
    pub trace_dma: bool,
    pub trace_count: u32,
    pub uploads: u64,
    pub debug_rect: u32,
    pub debug_flat: u32,
    pub debug_box: u32,
    pub debug_top: u32,
    pub order_dump: bool,
    pub order_count: u32,
    pub order_poly: u32,
    pub poly_px: u32,
    pub poly_watch: bool,
    pub poly_watch_n: u32,
    pub tex_window: (u32, u32, u32, u32),
    /// SPR_AT=x,y: loga toda primitiva que cobre esse pixel de tela (diagnostico).
    pub spr_at: Option<(i32, i32)>,
    pub spr_prints: u32,
    pub cur_vsync: u32,
    pub spr_lo: u32,
    pub spr_hi: u32,
    pub combos: HashMap<u32, u64>,
    pub depth_hist: [u64; 4],
    pub clut_hist: HashMap<u16, u64>,
    pub tpage_filter: u32,
    pub texmode_filter: i32, // -1 = todos, 0 = so 4bpp, 1 = so 8bpp, 2 = so 16bpp
    pub copy_count: u64,
    /// Regioes de VRAM monitoradas (env VRAM_WATCH="x,y,w,h;x,y,w,h").
    pub watch: Vec<(u32, u32, u32, u32)>,
    pub watch_logs: u32,
}

fn parse_watch() -> Vec<(u32, u32, u32, u32)> {
    let Ok(v) = std::env::var("VRAM_WATCH") else { return Vec::new() };
    v.split(';')
        .filter_map(|r| {
            let n: Vec<u32> = r.split(',').filter_map(|t| t.trim().parse().ok()).collect();
            (n.len() == 4).then(|| (n[0], n[1], n[2], n[3]))
        })
        .collect()
}

/// LOG_FRAMEORDER=de,ate: ordem dos eventos por quadro (VSync, GP1(05), DMA de
/// desenho, LoadImage) numa janela de vsyncs. O HLE atualiza FRAME_VS.
pub static FRAME_VS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn frame_order_on() -> bool {
    use std::sync::OnceLock;
    static R: OnceLock<Option<(u32, u32)>> = OnceLock::new();
    let r = R.get_or_init(|| {
        let v = std::env::var("LOG_FRAMEORDER").ok()?;
        let n: Vec<u32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
        (n.len() == 2).then(|| (n[0], n[1]))
    });
    match r {
        Some((a, b)) => {
            let vs = FRAME_VS.load(std::sync::atomic::Ordering::Relaxed);
            vs >= *a && vs <= *b
        }
        None => false,
    }
}

impl Gpu {
    /// Loga (limitado) escritas que intersectam uma regiao de VRAM monitorada.
    pub fn watch_hit(&mut self, kind: &str, x: u32, y: u32, w: u32, h: u32) {
        if self.watch.is_empty() || self.watch_logs >= 400 {
            return;
        }
        let (x0, x1, y0, y1) = (x & 0x3FF, (x & 0x3FF) + w, y & 0x1FF, (y & 0x1FF) + h);
        for &(wx, wy, ww, wh) in &self.watch {
            if x0 < wx + ww && wx < x1 && y0 < wy + wh && wy < y1 {
                self.watch_logs += 1;
                println!(
                    "[vram-watch] {} dst=({},{}) {}x{} toca ({},{},{}x{}) cmds={}",
                    kind, x, y, w, h, wx, wy, ww, wh, self.commands
                );
                break;
            }
        }
    }

    pub fn new() -> Self {
        Self {
            watch: parse_watch(),
            watch_logs: 0,
            vram: vec![0; VRAM_W * VRAM_H],
            gp0: Vec::with_capacity(16),
            gp0_len: 0,
            draw_mode: 0,
            draw_area: (0, 0, 1023, 511),
            draw_offset: (0, 0),
            display: (0, 0, 640, 480),
            display_latched: (0, 0, 640, 480),
            present: Vec::new(),
            present_wh: (0, 0),
            gp1_05: (0, 0),
            gp1_08: 0,
            last_e3: 0,
            last_e4: 0,
            last_e5: 0,
            dma_madr: 0,
            dma_bcr: 0,
            commands: 0,
            fill_count: 0,
            rect_count: 0,
            upload_count: 0,
            poly_count: 0,
            op_count: [0; 256],
            last_cmd: 0,
            desync_after: [0; 256],
            desync_prints: 0,
            last_words: Vec::new(),
            words_dma: 0,
            words_block: 0,
            words_direct: 0,
            cur_src: 0,
            cur_addr: 0,
            cur_node: 0,
            area_bad: false,
            trace_area: std::env::var("LOG_DRAWAREA").is_ok()
                || std::env::var("SANITIZE_GP0").is_ok(),
            area_pre_e3: (0, 0, 1023, 511),
            last_valid_area: (0, 0, 1023, 511),
            hist: Vec::new(),
            mmio_hist: Vec::new(),
            read_origin: (0, 0),
            read_size: (1, 1),
            read_cursor: 0,
            readback_count: 0,
            sanitize_area: std::env::var("SANITIZE_GP0").is_ok(),
            dma_calls: 0,
            dma_nodes: 0,
            dma_stop_end: 0,
            dma_stop_zero: 0,
            dma_stop_guard: 0,
            dma_stop_ram: 0,
            trace_dma: false,
            trace_count: 0,
            uploads: 0,
            debug_rect: 0,
            debug_flat: 0,
            debug_box: 0,
            debug_top: 0,
            order_dump: false,
            order_count: 0,
            order_poly: 0,
            poly_px: 0,
            poly_watch: false,
            poly_watch_n: 0,
            tex_window: (0, 0, 0, 0),
            spr_at: std::env::var("SPR_AT").ok().and_then(|s| {
                let mut it = s.split(',');
                let x = it.next()?.trim().parse().ok()?;
                let y = it.next()?.trim().parse().ok()?;
                Some((x, y))
            }),
            spr_prints: 0,
            cur_vsync: 0,
            spr_lo: std::env::var("SPR_FROM")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
            spr_hi: std::env::var("SPR_TO")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(u32::MAX),
            combos: HashMap::new(),
            depth_hist: [0; 4],
            clut_hist: HashMap::new(),
            tpage_filter: 0xFFFF,
            texmode_filter: -1,
            copy_count: 0,
        }
    }

    #[inline(always)]
    fn idx(x: u32, y: u32) -> usize {
        ((y & 0x1FF) as usize) * VRAM_W + ((x & 0x3FF) as usize)
    }

    pub fn write_gp1(&mut self, word: u32) {
        let cmd = word >> 24;
        match cmd {
            0x03 => {} // display enable
            0x05 => {
                let x = (word & 0x3FF) as u32;
                let y = ((word >> 10) & 0x1FF) as u32;
                self.gp1_05 = (x, y);
                if frame_order_on() {
                    println!("[fo] vs={} GP1(05) display=({},{}) gpu_cmds={} area={:?}", FRAME_VS.load(std::sync::atomic::Ordering::Relaxed), x, y, self.commands, self.draw_area);
                }
                self.display.0 = x;
                self.display.1 = y;
            }
            0x08 => {
                self.gp1_08 = word;
                // GP1(08h): bits 0-1 = largura (256/320/512/640), bit 6 = 368,
                // bit 2 = altura (0 = 240, 1 = 480).
                let w = if word & 0x40 != 0 {
                    368
                } else {
                    match word & 3 {
                        0 => 256,
                        1 => 320,
                        2 => 512,
                        _ => 640,
                    }
                };
                let h = if word & 0x04 != 0 { 480 } else { 240 };
                self.display.2 = w;
                self.display.3 = h;
            }
            _ => {}
        }
    }

    pub fn write_gp0(&mut self, word: u32) {
        if self.cur_src == 0 {
            self.mmio_hist.push(word);
            if self.mmio_hist.len() > 12 {
                self.mmio_hist.remove(0);
            }
        }
        match self.cur_src {
            1 => self.words_dma += 1,
            2 => self.words_block += 1,
            _ => self.words_direct += 1,
        }
        if self.gp0.is_empty() {
            let cmd = word >> 24;
            self.gp0_len = gp0_length(cmd, word);
        }
        self.gp0.push(word);
        if self.gp0[0] >> 24 == 0xA0 && self.gp0.len() == 3 {
            let wh = self.gp0[2];
            let w = (wh & 0xFFFF) as usize;
            let h = (wh >> 16) as usize;
            self.gp0_len = 3 + (w * h + 1) / 2;
        }
        if self.gp0_len != usize::MAX && self.gp0.len() >= self.gp0_len {
            self.execute();
        } else if self.gp0_len == usize::MAX {
            let c = self.gp0[0] >> 24;
            if (0x40..=0x5F).contains(&c) && c & 0x08 != 0 {
                let min = if c & 0x10 != 0 { 4 } else { 3 };
                if self.gp0.len() > min && (word & 0xF000_F000) == 0x5000_5000 {
                    self.execute();
                }
            }
        }
    }

    pub fn process_dma(&mut self, ram: &[u8], start: u32) {
        let fo = frame_order_on();
        let (c0, p0) = (self.commands, self.poly_count);
        if fo {
            println!("[fo] vs={} DrawOTag inicio=0x{:08X} area={:?} ofs={:?}",
                FRAME_VS.load(std::sync::atomic::Ordering::Relaxed), start, self.draw_area, self.draw_offset);
        }
        self.process_dma_inner(ram, start);
        if fo {
            println!("[fo]        -> cmds={} polys={} area_final={:?}",
                self.commands - c0, self.poly_count - p0, self.draw_area);
        }
    }

    fn process_dma_inner(&mut self, ram: &[u8], start: u32) {
        self.cur_src = 1;
        self.dma_calls += 1;
        let verbose = self.dma_calls <= 4 || (self.trace_dma && self.trace_count < 8);
        if self.trace_dma && self.trace_count < 8 {
            self.trace_count += 1;
        }
        let mut addr = (start & 0x1F_FFFF) as usize;
        let mut guard = 0;
        if verbose {
            println!("[gpu-dma] chamada {} start=0x{:08X} (off 0x{:X})", self.dma_calls, start, addr);
        }
        loop {
            if addr + 4 > ram.len() {
                self.dma_stop_ram += 1;
                if verbose { println!("[gpu-dma]   parou: fora da RAM em 0x{:X}", addr); }
                break;
            }
            if guard > 100_000 {
                self.dma_stop_guard += 1;
                break;
            }
            let header = u32::from_le_bytes([
                ram[addr], ram[addr + 1], ram[addr + 2], ram[addr + 3],
            ]);
            let count = (header >> 24) as usize;
            let next = (header & 0x00FF_FFFF) as usize;
            if verbose && guard < 8 {
                println!(
                    "[gpu-dma]   node @0x{:X} header=0x{:08X} count={} next=0x{:X}",
                    addr, header, count, next
                );
            }
            self.dma_nodes += 1;
            self.cur_node = addr as u32;
            let mut p = addr + 4;
            for _ in 0..count {
                if p + 4 > ram.len() {
                    break;
                }
                let word = u32::from_le_bytes([
                    ram[p], ram[p + 1], ram[p + 2], ram[p + 3],
                ]);
                self.cur_addr = p as u32;
                self.write_gp0(word);
                if self.area_bad {
                    self.area_bad = false;
                    if self.trace_area {
                        println!(
                            "[area-bad] via DMA: chamada={} node=0x{:08X} header=0x{:08X} palavra=@0x{:08X} ultimo_cmd=0x{:02X}",
                            self.dma_calls, self.cur_node, header, self.cur_addr, self.last_cmd
                        );
                        dump_ram(ram, self.cur_addr as usize, 64, 32);
                    }
                }
                p += 4;
            }
            if next == 0x00FF_FFFF {
                self.dma_stop_end += 1;
                if verbose { println!("[gpu-dma]   parou: terminator 0xFFFFFF"); }
                break;
            }
            if next == 0 {
                self.dma_stop_zero += 1;
                if verbose { println!("[gpu-dma]   parou: next=0"); }
                break;
            }
            addr = next & 0x1F_FFFF;
            guard += 1;
        }
        self.cur_src = 0;
    }

    pub fn process_block(&mut self, ram: &[u8], start: u32, words: usize) {        self.cur_src = 2;
        let mut p = (start & 0x1F_FFFF) as usize;
        if std::env::var("LOG_DMA_BLOCK").is_ok() {
            let mut w = [0u32; 8];
            for (k, slot) in w.iter_mut().enumerate() {
                let a = p + k * 4;
                if a + 4 <= ram.len() {
                    *slot = u32::from_le_bytes([ram[a], ram[a + 1], ram[a + 2], ram[a + 3]]);
                }
            }
            let mut before = [0u32; 4];
            for (k, slot) in before.iter_mut().enumerate() {
                let a = p.saturating_sub(16) + k * 4;
                if a + 4 <= ram.len() {
                    *slot = u32::from_le_bytes([ram[a], ram[a + 1], ram[a + 2], ram[a + 3]]);
                }
            }
            eprintln!(
                "[dma-block] start=0x{:08X} words={} pend={} pend_cmd=0x{:02X} pend_len={} mmio={:08X?} before={:08X?} first={:08X?}",
                start,
                words,
                self.gp0.len(),
                self.gp0.first().map(|w| w >> 24).unwrap_or(0),
                self.gp0_len,
                self.mmio_hist,
                before,
                w
            );
        }
        for _ in 0..words {
            if p + 4 > ram.len() {
                break;
            }
            let word = u32::from_le_bytes([
                ram[p], ram[p + 1], ram[p + 2], ram[p + 3],
            ]);
            self.cur_addr = p as u32;
            self.write_gp0(word);
            if self.area_bad {
                self.area_bad = false;
                if self.trace_area {
                    println!(
                        "[area-bad] via BLOCO: palavra=@0x{:08X} ultimo_cmd=0x{:02X}",
                        self.cur_addr, self.last_cmd
                    );
                    dump_ram(ram, self.cur_addr as usize, 64, 32);
                }
            }
            p += 4;
        }
        self.cur_src = 0;
    }

    /// GPU -> RAM: copia a area marcada por GP0(C0h) da VRAM para a RAM.
    /// Chamado quando a CHCR indica direcao "para a RAM" (bit 0 = 0).
    /// GPUREAD (0x1F801810): proxima palavra (2 pixels) da leitura de VRAM
    /// iniciada pelo GP0 C0. A libgpu le pequenos StoreImage assim, pela CPU,
    /// em vez de DMA (ex.: as paletas que o tabuleiro le para montar a
    /// animacao de cor das casinhas). Antes a porta devolvia 0.
    pub fn read_gpuread(&mut self) -> u32 {
        let (ox, oy) = self.read_origin;
        let w = self.read_size.0.max(1);
        let h = self.read_size.1.max(1);
        let total = (w * h) as u32;
        let mut word = 0u32;
        for k in 0..2 {
            let n = self.read_cursor;
            if n < total {
                self.read_cursor += 1;
                let c = self.vram[Self::idx(ox + (n % w), oy + (n / w))];
                word |= (c as u32) << (k * 16);
            }
        }
        word
    }

    pub fn read_back(&mut self, ram: &mut [u8], start: u32, words: usize) {
        let (ox, oy) = self.read_origin;
        let w = self.read_size.0.max(1);
        let h = self.read_size.1.max(1);
        let total = (w * h) as u32;
        let mut p = (start & 0x1F_FFFF) as usize;
        if std::env::var("LOG_DMA_BLOCK").is_ok() {
            eprintln!(
                "[readback-dma] dest=0x{:08X} words={} origem=({},{}) wh=({},{})",
                start, words, ox, oy, w, h
            );
        }
        for _ in 0..words {
            if p + 4 > ram.len() {
                break;
            }
            let mut word = 0u32;
            for k in 0..2 {
                let n = self.read_cursor;
                self.read_cursor += 1;
                let c = if n < total {
                    let x = ox + (n % w);
                    let y = oy + (n / w);
                    self.vram[Self::idx(x, y)]
                } else {
                    0
                };
                word |= (c as u32) << (k * 16);
            }
            ram[p..p + 4].copy_from_slice(&word.to_le_bytes());
            p += 4;
        }
    }

    fn execute(&mut self) {
        let cmd = self.gp0[0] >> 24;
        self.commands += 1;
        self.op_count[cmd as usize] += 1;
        if self.trace_area {
            self.hist.push((self.gp0[0], self.cur_addr));
            if self.hist.len() > 16 {
                self.hist.remove(0);
            }
        }
        if cmd == 0x00 && self.last_cmd != 0x00 {
            self.desync_after[self.last_cmd as usize] += 1;
            if self.desync_prints < 12 {
                let lw: Vec<String> = self
                    .last_words
                    .iter()
                    .map(|w| format!("{:08X}", w))
                    .collect();
                println!(
                    "[gpu-desync] 0x00 depois de 0x{:02X} words=[{}]",
                    self.last_cmd,
                    lw.join(" ")
                );
                self.desync_prints += 1;
            }
        }
        match cmd {
            0x02 => {
                self.fill_count += 1;
                // fill rect: word0=color, word1=xy, word2=wh
                if self.gp0.len() >= 3 {
                    if let Some((wx, wy)) = self.spr_at {
                        let x0 = self.gp0[1] & 0x3FF;
                        let y0 = (self.gp0[1] >> 16) & 0x1FF;
                        let w0 = self.gp0[2] & 0x3FF;
                        let h0 = (self.gp0[2] >> 16) & 0x1FF;
                        if self.spr_prints < 200
                            && w0 <= 400
                            && h0 <= 300
                            && self.cur_vsync >= self.spr_lo
                            && self.cur_vsync <= self.spr_hi
                            && wx as u32 >= x0
                            && (wx as u32) < x0 + w0
                            && wy as u32 >= y0
                            && (wy as u32) < y0 + h0
                        {
                            self.spr_prints += 1;
                            println!(
                                "[spr-at] FILL@({},{}) {}x{} cor=0x{:06X}",
                                x0, y0, w0, h0, self.gp0[0] & 0x00FF_FFFF
                            );
                        }
                    }
                    let color = rgb24_to_555(self.gp0[0]);
                    let x = self.gp0[1] & 0x3F0;
                    let y = (self.gp0[1] >> 16) & 0x1FF;
                    let w = ((self.gp0[2] & 0x3FF) + 0xF) & !0xF;
                    let h = (self.gp0[2] >> 16) & 0x1FF;
                    self.watch_hit("GP0-02 Fill", x, y, w, h);
                    for dy in 0..h {
                        for dx in 0..w {
                            let i = Self::idx(x + dx, y + dy);
                            self.vram[i] = color;
                        }
                    }
                }
            }
            0xA0 => {
                self.upload_count += 1;
                if std::env::var("LOG_DMA_BLOCK").is_ok() {
                    let xy = self.gp0.get(1).copied().unwrap_or(0);
                    let wh = self.gp0.get(2).copied().unwrap_or(0);
                    let dx = xy & 0x3FF;
                    let dy = (xy >> 16) & 0x1FF;
                    let dw = wh & 0xFFFF;
                    let dh = wh >> 16;
                    // CLUTs do board (256x1): mostra a fonte que chegou do DMA.
                    if std::env::var("LOG_CLUT").is_ok() && dh <= 1 && dw >= 128 {
                        let nz = self.gp0.iter().skip(3).filter(|w| **w != 0).count();
                        let first: Vec<String> = self
                            .gp0
                            .iter()
                            .skip(3)
                            .take(4)
                            .map(|w| format!("{:08X}", w))
                            .collect();
                        eprintln!(
                            "[clut] dst=({},{}) wh=({},{}) addr=0x{:X} palavras_nao_zero={}/{} [{}]",
                            dx,
                            dy,
                            dw,
                            dh,
                            self.cur_addr,
                            nz,
                            self.gp0.len().saturating_sub(3),
                            first.join(" ")
                        );
                    }
                }
                if self.upload_count <= 40 {
                    let xy = self.gp0.get(1).copied().unwrap_or(0);
                    let wh = self.gp0.get(2).copied().unwrap_or(0);
                    println!(
                        "[gpu-upload] x={} y={} w={} h={} words={}",
                        xy & 0x3FF,
                        (xy >> 16) & 0x1FF,
                        wh & 0xFFFF,
                        wh >> 16,
                        self.gp0.len().saturating_sub(3)
                    );
                }
                // CPU -> VRAM
                if self.gp0.len() >= 3 {
                    let x = self.gp0[1] & 0x3FF;
                    let y = (self.gp0[1] >> 16) & 0x1FF;
                    let w = (self.gp0[2] & 0xFFFF) as usize;
                    let h = (self.gp0[2] >> 16) as usize;
                    let total = w * h;
                    self.watch_hit("GP0-A0", x, y, w as u32, h as u32);
                    let mut pixel = 0usize;
                    let mut p = 3usize;
                    while pixel < total && p < self.gp0.len() {
                        let word = self.gp0[p];
                        let px = (pixel % w) as u32;
                        let py = (pixel / w) as u32;
                        self.vram[Self::idx(x + px, y + py)] = (word & 0xFFFF) as u16;
                        pixel += 1;
                        if pixel < total {
                            let px2 = (pixel % w) as u32;
                            let py2 = (pixel / w) as u32;
                            self.vram[Self::idx(x + px2, y + py2)] = (word >> 16) as u16;
                            pixel += 1;
                        }
                        p += 1;
                    }
                }
            }
            0xC0..=0xDF => {
                // VRAM -> CPU: guarda a origem/tamanho. Os pixels saem pelo
                // DMA GPU->RAM (read_back), nao pelo FIFO de comandos.
                self.readback_count += 1;
                if self.gp0.len() >= 3 {
                    let xy = self.gp0[1];
                    let wh = self.gp0[2];
                    self.read_origin = (xy & 0x3FF, (xy >> 16) & 0x1FF);
                    self.read_size = ((wh & 0xFFFF).max(1), ((wh >> 16) & 0x1FF).max(1));
                    self.read_cursor = 0;
                    if std::env::var("LOG_DMA_BLOCK").is_ok() {
                        eprintln!(
                            "[readback] origem=({},{}) wh=({},{})",
                            self.read_origin.0,
                            self.read_origin.1,
                            self.read_size.0,
                            self.read_size.1
                        );
                    }
                }
            }
            0x60..=0x7F => {
                self.rect_count += 1;                if cmd & 0x04 != 0 {
                    *self.combos.entry(self.draw_mode & 0x3FF).or_insert(0) += 1;
                    self.depth_hist[((self.draw_mode >> 7) & 3) as usize] += 1;
                    if let Some(w2) = self.gp0.get(2) {
                        *self.clut_hist.entry((w2 >> 16) as u16).or_insert(0) += 1;
                    }
                }
                if self.trace_dma && self.debug_rect < 40 && cmd & 0x04 != 0 {
                    self.debug_rect += 1;
                    let uv = self.gp0.get(2).copied().unwrap_or(0);
                    let xy = self.gp0.get(1).copied().unwrap_or(0);
                    let wh = self.gp0.get(3).copied().unwrap_or(0);
                    let pal = (uv >> 16) & 0xFFFF;
                    let cx = ((pal & 0x3F) * 16) as u32;
                    let cy = ((pal >> 6) & 0x1FF) as u32;
                    let mut c = String::new();
                    for k in 0..8u32 {
                        c.push_str(&format!(" {:04X}", self.vram[Self::idx((cx + k) & 0x3FF, cy)]));
                    }
                    println!(
                        "[spr] cmd=0x{:02X} dmode=0x{:03X} bit4={} semi={} off=({},{}) dst=({},{}) {}x{} uv=({},{}) clut=({},{}) c0:{}",
                        cmd,
                        self.draw_mode & 0x3FF,
                        (self.draw_mode >> 4) & 1,
                        (self.draw_mode >> 5) & 3,
                        self.draw_offset.0,
                        self.draw_offset.1,
                        xy & 0x3FF,
                        (xy >> 16) & 0x1FF,
                        wh & 0xFFFF,
                        wh >> 16,
                        uv & 0xFF,
                        (uv >> 8) & 0xFF,
                        cx,
                        cy,
                        c
                    );
                }
                if self.order_dump && cmd & 0x04 != 0 && self.order_count < 400 {
                    self.order_count += 1;
                    let xy = self.gp0.get(1).copied().unwrap_or(0);
                    let wh = self.gp0.get(3).copied().unwrap_or(0);
                    let x = (xy & 0x7FF) as i32 + self.draw_offset.0;
                    let y = ((xy >> 16) & 0x7FF) as i32 + self.draw_offset.1;
                    let uv = self.gp0.get(2).copied().unwrap_or(0);
                    println!(
                        "[order] #{} cmd=0x{:02X} dst=({},{}) {}x{} dmode=0x{:03X} semi={} uv=({},{}) clut=0x{:04X} tw=({},{},{},{})",
                        self.order_count,
                        cmd,
                        x,
                        y,
                        wh & 0xFFFF,
                        wh >> 16,
                        self.draw_mode & 0x3FF,
                        (cmd >> 1) & 1,
                        uv & 0xFF,
                        (uv >> 8) & 0xFF,
                        (uv >> 16) & 0xFFFF,
                        self.tex_window.0,
                        self.tex_window.1,
                        self.tex_window.2,
                        self.tex_window.3
                    );
                }
                if self.trace_dma && cmd & 0x04 != 0 && self.debug_top < 60 {
                    let xy = self.gp0.get(1).copied().unwrap_or(0);
                    let wh = self.gp0.get(3).copied().unwrap_or(0);
                    let x = (xy & 0x7FF) as i32 + self.draw_offset.0;
                    let y = ((xy >> 16) & 0x7FF) as i32 + self.draw_offset.1;
                    if y < 160 && x < 320 {
                        self.debug_top += 1;
                        let uv = self.gp0.get(2).copied().unwrap_or(0);
                        println!(
                            "[topspr] cmd=0x{:02X} semi={} dmode=0x{:03X} dst=({},{}) {}x{} uv=({},{}) clut=0x{:04X}",
                            cmd,
                            (cmd >> 1) & 1,
                            self.draw_mode & 0x3FF,
                            x,
                            y,
                            wh & 0xFFFF,
                            wh >> 16,
                            uv & 0xFF,
                            (uv >> 8) & 0xFF,
                            (uv >> 16) & 0xFFFF
                        );
                    }
                }
                if self.trace_dma && cmd & 0x04 != 0 && self.debug_box < 40 {
                    let xy = self.gp0.get(1).copied().unwrap_or(0);
                    let wh = self.gp0.get(3).copied().unwrap_or(0);
                    let x = (xy & 0x7FF) as i32 + self.draw_offset.0;
                    let y = ((xy >> 16) & 0x7FF) as i32 + self.draw_offset.1;
                    if x >= 110 && x < 320 && y >= 130 && y < 236 {
                        self.debug_box += 1;
                        let uv = self.gp0.get(2).copied().unwrap_or(0);
                        let pal = (uv >> 16) & 0xFFFF;
                        let cx = ((pal & 0x3F) * 16) as u32;
                        let cy = ((pal >> 6) & 0x1FF) as u32;
                        let mut c = String::new();
                        for k in 0..6u32 {
                            c.push_str(&format!(" {:04X}", self.vram[Self::idx((cx + k) & 0x3FF, cy)]));
                        }
                        println!(
                            "[boxspr] cmd=0x{:02X} dst=({},{}) {}x{} uv=({},{}) tpage=0x{:03X} clut=0x{:04X} c0:{}",
                            cmd,
                            x,
                            y,
                            wh & 0xFFFF,
                            wh >> 16,
                            uv & 0xFF,
                            (uv >> 8) & 0xFF,
                            self.draw_mode & 0x3FF,
                            (uv >> 16) & 0xFFFF,
                            c
                        );
                    }
                }
                if self.trace_dma && cmd & 0x04 == 0 && self.debug_flat < 24 {
                    self.debug_flat += 1;
                    let xy = self.gp0.get(1).copied().unwrap_or(0);
                    let wh = self.gp0.get(2).copied().unwrap_or(0);
                    let rgb = self.gp0[0] & 0x00FF_FFFF;
                    println!(
                        "[flat] cmd=0x{:02X} semi={} dmode=0x{:03X} area={:?} off=({},{}) dst=({},{}) {}x{} rgb=0x{:06X}",
                        cmd,
                        (cmd >> 1) & 1,
                        self.draw_mode & 0x3FF,
                        self.draw_area,
                        self.draw_offset.0,
                        self.draw_offset.1,
                        xy & 0x3FF,
                        (xy >> 16) & 0x1FF,
                        wh & 0xFFFF,
                        wh >> 16,
                        rgb
                    );
                }
                self.draw_rect_command(cmd);
            }
            0x80..=0x9F => {
                // VRAM -> VRAM copy (MoveImage). Importante para copiar CLUTs.
                self.copy_count += 1;
                let src = self.gp0.get(1).copied().unwrap_or(0);
                let dst = self.gp0.get(2).copied().unwrap_or(0);
                let wh = self.gp0.get(3).copied().unwrap_or(0);
                let sx = src & 0x3FF;
                let sy = (src >> 16) & 0x1FF;
                let dx = dst & 0x3FF;
                let dy = (dst >> 16) & 0x1FF;
                let w = wh & 0xFFFF;
                let h = (wh >> 16) & 0x1FF;
                if dy >= 500 || sy >= 500 {
                    println!(
                        "[gpu-copy] src=({},{}) dst=({},{}) {}x{}",
                        sx, sy, dx, dy, w, h
                    );
                }
                self.watch_hit("GP0-80 MoveImage", dx, dy, w, h);
                let mut tmp = Vec::with_capacity((w * h) as usize);
                for yy in 0..h {
                    for xx in 0..w {
                        tmp.push(self.vram[Self::idx(sx + xx, sy + yy)]);
                    }
                }
                let mut k = 0usize;
                for yy in 0..h {
                    for xx in 0..w {
                        self.vram[Self::idx(dx + xx, dy + yy)] = tmp[k];
                        k += 1;
                    }
                }
            }
            0x20..=0x3F => {
                self.poly_count += 1;
                if self.poly_watch && cmd & 0x04 != 0 && self.poly_watch_n < 80 {
                    let quad = cmd & 0x08 != 0;
                    let n = if quad { 4 } else { 3 };
                    let mut pts = String::new();
                    let mut minx = i32::MAX;
                    let mut miny = i32::MAX;
                    let mut maxx = i32::MIN;
                    let mut maxy = i32::MIN;
                    let mut i = 1usize;
                    for _ in 0..n {
                        let v = self.gp0.get(i).copied().unwrap_or(0);
                        i += 1;
                        let t = self.gp0.get(i).copied().unwrap_or(0);
                        i += 1;
                        let x = sext11(v) + self.draw_offset.0;
                        let y = sext11(v >> 16) + self.draw_offset.1;
                        minx = minx.min(x);
                        maxx = maxx.max(x);
                        miny = miny.min(y);
                        maxy = maxy.max(y);
                        pts.push_str(&format!(" ({},{})uv({},{})", x, y, t & 0xFF, (t >> 8) & 0xFF));
                    }
                    if maxx - minx >= 140 || maxy - miny >= 140 {
                        self.poly_watch_n += 1;
                        println!(
                            "[bigpoly] cmd=0x{:02X} dmode=0x{:03X} semi={} span=({},{}){}",
                            cmd,
                            self.draw_mode & 0x3FF,
                            (cmd >> 1) & 1,
                            maxx - minx,
                            maxy - miny,
                            pts
                        );
                    }
                }
                if self.order_dump && cmd & 0x04 != 0 && self.order_poly < 60 {
                    self.order_poly += 1;
                    let quad = cmd & 0x08 != 0;
                    let n = if quad { 4 } else { 3 };
                    let mut pts = String::new();
                    let mut i = 1usize;
                    for _ in 0..n {
                        let v = self.gp0.get(i).copied().unwrap_or(0);
                        i += 1;
                        let t = self.gp0.get(i).copied().unwrap_or(0);
                        i += 1;
                        pts.push_str(&format!(
                            " ({},{})uv({},{})",
                            sext11(v) + self.draw_offset.0,
                            sext11(v >> 16) + self.draw_offset.1,
                            t & 0xFF,
                            (t >> 8) & 0xFF
                        ));
                    }
                    println!(
                        "[opoly] cmd=0x{:02X} dmode=0x{:03X}{}",
                        cmd,
                        self.draw_mode & 0x3FF,
                        pts
                    );
                }
                self.draw_polygon(cmd);
                if self.order_dump && cmd == 0x2C && self.order_poly < 60 {
                    let raw: Vec<u32> = (0..9)
                        .map(|k| self.gp0.get(k).copied().unwrap_or(0))
                        .collect();
                    println!("[opoly] rx={:08X?} px={}", raw, self.poly_px);
                }
            }
            0x40..=0x5F => self.draw_line(cmd),
            0xE1 => {
                self.draw_mode = self.gp0[0] & 0xFFFFFF;
                if self.order_dump {
                    println!("[e1] 0x{:06X}", self.draw_mode);
                }
            }
            0xE2 => {
                let w = self.gp0[0];
                self.tex_window = (
                    w & 0x1F,
                    (w >> 5) & 0x1F,
                    (w >> 10) & 0x1F,
                    (w >> 15) & 0x1F,
                );
            }
            0xE3 => {
                self.last_e3 = self.gp0[0];
                self.area_pre_e3 = self.draw_area;
                let x = self.gp0[0] & 0x3FF;
                let y = (self.gp0[0] >> 10) & 0x1FF;
                self.draw_area.0 = x;
                self.draw_area.1 = y;
            }
            0xE4 => {
                self.last_e4 = self.gp0[0];
                let x = self.gp0[0] & 0x3FF;
                let y = (self.gp0[0] >> 10) & 0x1FF;
                self.draw_area.2 = x;
                self.draw_area.3 = y;
            }
            0xE5 => {
                self.last_e5 = self.gp0[0];
                let x = (self.gp0[0] & 0x7FF) as i32;
                let y = ((self.gp0[0] >> 11) & 0x7FF) as i32;
                self.draw_offset = (
                    if x & 0x400 != 0 { x - 0x800 } else { x },
                    if y & 0x400 != 0 { y - 0x800 } else { y },
                );
            }
            _ => {}
        }
        if cmd == 0xE4 {
            // O E3 sozinho deixa a area transitoriamente "ao contrario" quando o
            // jogo alterna entre os bancos de VRAM (0..239 <-> 256..495). O teste
            // definitivo so' faz sentido depois do E4 (canto inferior direito).
            let (x0, y0, x1, y1) = self.draw_area;
            if x1 < x0 || y1 < y0 {
                self.area_bad = true;
                if self.trace_area {
                    let hs: Vec<String> = self
                        .hist
                        .iter()
                        .map(|(w, a)| format!("{:08X}@0x{:X}", w, a))
                        .collect();
                    println!("[area-bad] historico: {}", hs.join(" "));
                }
                if self.sanitize_area {
                    // SANITIZE_GP0: comando de area vindo de lixo (pacote
                    // corrompido). Volta para a ultima area valida em vez de
                    // deixar a GPU sem desenhar nada.
                    println!(
                        "[area-bad] E3/E4 invertidos ignorados: area={:?} -> mantida {:?}",
                        (x0, y0, x1, y1), self.last_valid_area
                    );
                    self.draw_area = self.last_valid_area;
                }
            }
        }
        if cmd == 0xE3 || cmd == 0xE4 || cmd == 0xE5 {
            let (x0, y0, x1, y1) = self.draw_area;
            if x1 >= x0 && y1 >= y0 {
                self.last_valid_area = self.draw_area;
            }
        }
        if cmd != 0x00 {
            self.last_cmd = cmd as u8;
            self.last_words.clear();
            self.last_words.extend_from_slice(&self.gp0);
        }
        self.gp0.clear();
        self.gp0_len = 0;
    }

    /// Poligonos GP0 20h-3Fh: triangulo/quad, liso/gouraud, sem/com textura.
    fn draw_polygon(&mut self, cmd: u32) {
        self.poly_px = 0;
        let textured = cmd & 0x04 != 0;
        let quad = cmd & 0x08 != 0;
        let gouraud = cmd & 0x10 != 0;
        let n = if quad { 4 } else { 3 };
        let first = self.gp0[0] & 0x00FF_FFFF;
        let mut pos = [(0i32, 0i32); 4];
        let mut col = [first; 4];
        let mut uv = [(0i64, 0i64); 4];
        let mut clut = 0u32;
        let mut tpage: Option<u32> = None;
        let mut i = 1usize;
        for k in 0..n {
            if k > 0 && gouraud {
                col[k] = self.gp0.get(i).copied().unwrap_or(0) & 0x00FF_FFFF;
                i += 1;
            }
            let v = self.gp0.get(i).copied().unwrap_or(0);
            i += 1;
            pos[k] = (
                sext11(v) + self.draw_offset.0,
                sext11(v >> 16) + self.draw_offset.1,
            );
            if textured {
                let t = self.gp0.get(i).copied().unwrap_or(0);
                i += 1;
                uv[k] = ((t & 0xFF) as i64, ((t >> 8) & 0xFF) as i64);
                if k == 0 {
                    clut = t >> 16;
                }
                if k == 1 {
                    tpage = Some(t >> 16);
                }
            }
        }
        // A "texpage" do poligono (2a word de UV) atualiza o modo de textura corrente.
        if let Some(tp) = tpage {
            self.draw_mode = (self.draw_mode & !0x1FF) | (tp & 0x1FF);
        }
        if let Some((wx, wy)) = self.spr_at {
            if self.spr_prints < 200
                && self.cur_vsync >= self.spr_lo
                && self.cur_vsync <= self.spr_hi
            {
                let x0 = (0..n).map(|k| pos[k].0).min().unwrap_or(0);
                let x1 = (0..n).map(|k| pos[k].0).max().unwrap_or(0);
                let y0 = (0..n).map(|k| pos[k].1).min().unwrap_or(0);
                let y1 = (0..n).map(|k| pos[k].1).max().unwrap_or(0);
                if wx >= x0 && wx <= x1 && wy >= y0 && wy <= y1 {
                    self.spr_prints += 1;
                    println!(
                        "[spr-at] POLY@({},{})..({},{}) cmd=0x{:02X} tex={} raw={} semi={} dmode=0x{:03X} clut=0x{:04X} uv={:?} cor=0x{:06X}",
                        x0, y0, x1, y1, cmd, textured,
                        cmd & 0x01 != 0, cmd & 0x02 != 0,
                        self.draw_mode & 0x3FF, clut, uv, first
                    );
                }
            }
        }
        if textured {
            if self.tpage_filter != 0xFFFF
                && (self.draw_mode & 0x3FF) != (self.tpage_filter & 0x3FF)
            {
                return;
            }
            if self.texmode_filter >= 0
                && (self.draw_mode >> 7) & 3 != self.texmode_filter as u32
            {
                return;
            }
        }
        let opts = TriOpts {
            textured,
            raw: cmd & 0x01 != 0,
            semi: cmd & 0x02 != 0,
            gouraud,
            clut,
            abr: (self.draw_mode >> 5) & 3,
        };
        let vtx = |k: usize| Vtx {
            x: pos[k].0,
            y: pos[k].1,
            c: [
                (col[k] & 0xFF) as i64,
                ((col[k] >> 8) & 0xFF) as i64,
                ((col[k] >> 16) & 0xFF) as i64,
            ],
            u: uv[k].0,
            v: uv[k].1,
        };
        self.raster_tri(vtx(0), vtx(1), vtx(2), opts);
        if quad {
            // O hardware divide o quad em (v1,v2,v3) e (v2,v3,v4).
            self.raster_tri(vtx(1), vtx(2), vtx(3), opts);
        }
    }

    /// Rasteriza um triangulo (regra top-left, UV/cor afins, sem correcao de perspectiva).
    fn raster_tri(&mut self, a: Vtx, mut b: Vtx, mut c: Vtx, o: TriOpts) {
        let mut area = edge(&a, &b, c.x, c.y);
        if area == 0 {
            return;
        }
        if area < 0 {
            std::mem::swap(&mut b, &mut c);
            area = -area;
        }
        // Limite do hardware: poligonos maiores que 1023x511 nao sao desenhados.
        for (p, q) in [(&a, &b), (&b, &c), (&c, &a)] {
            if (p.x - q.x).abs() > 1023 || (p.y - q.y).abs() > 511 {
                return;
            }
        }
        let (ax0, ay0, ax1, ay1) = self.draw_area;
        let minx = a.x.min(b.x).min(c.x).max(ax0 as i32).max(0);
        let maxx = a.x.max(b.x).max(c.x).min(ax1 as i32).min(1023);
        let miny = a.y.min(b.y).min(c.y).max(ay0 as i32).max(0);
        let maxy = a.y.max(b.y).max(c.y).min(ay1 as i32).min(511);
        let tl0 = top_left(&b, &c);
        let tl1 = top_left(&c, &a);
        let tl2 = top_left(&a, &b);
        for y in miny..=maxy {
            for x in minx..=maxx {
                let w0 = edge(&b, &c, x, y);
                let w1 = edge(&c, &a, x, y);
                let w2 = edge(&a, &b, x, y);
                if !(w0 > 0 || (w0 == 0 && tl0))
                    || !(w1 > 0 || (w1 == 0 && tl1))
                    || !(w2 > 0 || (w2 == 0 && tl2))
                {
                    continue;
                }
                let (r, g, bl) = if o.gouraud {
                    (
                        (w0 * a.c[0] + w1 * b.c[0] + w2 * c.c[0]) / area,
                        (w0 * a.c[1] + w1 * b.c[1] + w2 * c.c[1]) / area,
                        (w0 * a.c[2] + w1 * b.c[2] + w2 * c.c[2]) / area,
                    )
                } else {
                    (a.c[0], a.c[1], a.c[2])
                };
                let rgb = (r as u32 & 0xFF) | ((g as u32 & 0xFF) << 8) | ((bl as u32 & 0xFF) << 16);
                let i = Self::idx(x as u32, y as u32);
                let out = if o.textured {
                    let u = ((w0 * a.u + w1 * b.u + w2 * c.u) / area) as i32;
                    let v = ((w0 * a.v + w1 * b.v + w2 * c.v) / area) as i32;
                    let t = match self.sample_texture(u, v, o.clut) {
                        Some(t) => t,
                        None => continue, // texel transparente
                    };
                    let t = if o.raw { t } else { modulate(t, rgb) };
                    if o.semi && t & 0x8000 != 0 {
                        blend(self.vram[i], t, o.abr)
                    } else {
                        t
                    }
                } else {
                    let f = rgb24_to_555(rgb);
                    if o.semi {
                        blend(self.vram[i], f, o.abr)
                    } else {
                        f
                    }
                };
                self.vram[i] = out;
                self.poly_px += 1;
            }
        }
    }

    /// Linhas GP0 40h-5Fh: simples, gouraud e polylines (terminam em 0x5xxx5xxx).
    fn draw_line(&mut self, cmd: u32) {
        let gouraud = cmd & 0x10 != 0;
        let poly = cmd & 0x08 != 0;
        let semi = cmd & 0x02 != 0;
        let abr = (self.draw_mode >> 5) & 3;
        let is_term = |w: u32| w & 0xF000_F000 == 0x5000_5000;
        let n = self.gp0.len();
        let mut col = self.gp0[0] & 0x00FF_FFFF;
        let mut pts: Vec<(i32, i32, u32)> = Vec::new();
        let mut i = 1usize;
        while i < n {
            let v = self.gp0[i];
            i += 1;
            pts.push((
                sext11(v) + self.draw_offset.0,
                sext11(v >> 16) + self.draw_offset.1,
                col,
            ));
            if !poly && pts.len() == 2 {
                break;
            }
            if i >= n || (poly && is_term(self.gp0[i])) {
                break;
            }
            if gouraud {
                col = self.gp0[i] & 0x00FF_FFFF;
                i += 1;
            }
        }
        for w in pts.windows(2) {
            let (x0, y0, c0) = w[0];
            let (x1, y1, c1) = w[1];
            let (dx, dy) = (x1 - x0, y1 - y0);
            if dx.abs() > 1023 || dy.abs() > 511 {
                continue;
            }
            let steps = dx.abs().max(dy.abs());
            let (ax0, ay0, ax1, ay1) = self.draw_area;
            for s in 0..=steps {
                let (x, y) = if steps == 0 {
                    (x0, y0)
                } else {
                    (
                        x0 + ((dx * s) as f64 / steps as f64).round() as i32,
                        y0 + ((dy * s) as f64 / steps as f64).round() as i32,
                    )
                };
                // cor interpolada por canal
                let mix = |k: u32| -> u32 {
                    let a = ((c0 >> (8 * k)) & 0xFF) as i32;
                    let b = ((c1 >> (8 * k)) & 0xFF) as i32;
                    if steps == 0 || !gouraud {
                        a as u32
                    } else {
                        (a + (b - a) * s / steps) as u32 & 0xFF
                    }
                };
                let rgb = mix(0) | (mix(1) << 8) | (mix(2) << 16);
                if x < 0
                    || y < 0
                    || x >= 1024
                    || y >= 512
                    || x < ax0 as i32
                    || y < ay0 as i32
                    || x > ax1 as i32
                    || y > ay1 as i32
                {
                    continue;
                }
                let idx = Self::idx(x as u32, y as u32);
                let f = rgb24_to_555(rgb);
                self.vram[idx] = if semi { blend(self.vram[idx], f, abr) } else { f };
            }
        }
    }

    fn draw_rect_command(&mut self, cmd: u32) {
        let textured = cmd & 0x04 != 0;
        if self.tpage_filter != 0xFFFF
            && (self.draw_mode & 0x3FF) != (self.tpage_filter & 0x3FF)
        {
            return;
        }
        if self.texmode_filter >= 0 && (self.draw_mode >> 7) & 3 != self.texmode_filter as u32 {
            return;
        }
        let rgb = self.gp0[0] & 0x00FF_FFFF;
        let raw = cmd & 0x01 != 0; // textura "crua", sem modular pela cor
        let semi = cmd & 0x02 != 0; // semitransparente (modo em draw_mode bits 5-6)
        let abr = (self.draw_mode >> 5) & 3;
        let xy = self.gp0[1];
        // Coordenadas: 11 bits com sinal (sprites parcialmente fora da tela a esquerda/topo).
        let x = sext11(xy) + self.draw_offset.0;
        let y = sext11(xy >> 16) + self.draw_offset.1;
        let mut next = 2usize;
        let uv = if textured {
            let v = self.gp0.get(next).copied().unwrap_or(0);
            next += 1;
            v
        } else {
            0
        };
        let (w, h) = match (cmd >> 3) & 3 {
            0 => {
                let wh = self.gp0.get(next).copied().unwrap_or(0);
                ((wh & 0x3FF) as i32, ((wh >> 16) & 0x1FF) as i32)
            }
            1 => (1, 1),
            2 => (8, 8),
            _ => (16, 16),
        };
        let u0 = (uv & 0xFF) as i32;
        let v0 = ((uv >> 8) & 0xFF) as i32;
        let flat = rgb24_to_555(rgb);
        if let Some((wx, wy)) = self.spr_at {
            if self.spr_prints < 200
                && w <= 400
                && h <= 300
                && self.cur_vsync >= self.spr_lo
                && self.cur_vsync <= self.spr_hi
                && wx >= x
                && wx < x + w
                && wy >= y
                && wy < y + h
            {
                self.spr_prints += 1;
                let t = self.sample_texture(u0 + (wx - x), v0 + (wy - y), uv >> 16);
                println!(
                    "[spr-at] RECT@({},{}) {}x{} cmd=0x{:02X} tex={} raw={} semi={} abr={} dmode=0x{:03X} clut=0x{:04X} uv=({},{}) cor=0x{:06X} texel={:?}",
                    x, y, w, h, cmd, textured, raw, semi, abr,
                    self.draw_mode & 0x3FF, (uv >> 16) & 0xFFFF, u0, v0, rgb, t
                );
            }
        }

        // A area de desenho (E3/E4) recorta todas as primitivas; sem isto, sprites
        // grandes "vazam" para fora do retangulo pretendido (listras/garbage).
        let (ax0, ay0, ax1, ay1) = self.draw_area;
        for dy in 0..h {
            for dx in 0..w {
                let dst_x = x + dx;
                let dst_y = y + dy;
                if dst_x < 0 || dst_y < 0 || dst_x >= 1024 || dst_y >= 512 {
                    continue;
                }
                if dst_x < ax0 as i32
                    || dst_y < ay0 as i32
                    || dst_x > ax1 as i32
                    || dst_y > ay1 as i32
                {
                    continue;
                }
                let i = Self::idx(dst_x as u32, dst_y as u32);
                let out = if textured {
                    let t = match self.sample_texture(u0 + dx, v0 + dy, uv >> 16) {
                        Some(t) => t,
                        None => continue, // texel transparente (indice 0 / bit 15)
                    };
                    let t = if raw { t } else { modulate(t, rgb) };
                    // So texels com o bit 15 ligado sao semitransparentes.
                    if semi && t & 0x8000 != 0 {
                        blend(self.vram[i], t, abr)
                    } else {
                        t
                    }
                } else if semi {
                    blend(self.vram[i], flat, abr)
                } else {
                    flat
                };
                self.vram[i] = out;
            }
        }
    }

    /// Amostra um texel. `None` = transparente. A regra do hardware que o jogo
    /// usa aqui e' "cor resultante == 0" (fontes/logos 16bpp usam cores sem o
    /// bit 15, entao testar o bit 15 apagava o texto).
    fn sample_texture(&self, u: i32, v: i32, palette: u32) -> Option<u16> {
        // base_x/base_y sao enderecos em WORDS de 16 bits na VRAM; u/v sao texels.
        let base_x = ((self.draw_mode & 0xF) * 64) as i32;
        let base_y = (((self.draw_mode >> 4) & 1) * 256) as i32;
        let tex_mode = (self.draw_mode >> 7) & 3;
        // UV sao de 8 bits e dao a volta dentro da pagina (256 texels).
        // base_x/base_y tambem podem passar do limite (ex.: pagina 8bpp em x=960
        // le 128 words e chega em 1087). O PS1 da a volta em 1024 words / 512 linhas.
        let u = (u as u32) & 0xFF;
        let v = (v as u32) & 0xFF;
        let vy = (base_y as u32).wrapping_add(v);
        let t = match tex_mode {
            0 => {
                // 4-bit + CLUT: 4 texels por word
                let wx = (base_x as u32).wrapping_add(u >> 2);
                let word = self.vram[Self::idx(wx, vy)];
                let index = (word >> (4 * (u & 3))) & 0xF;
                self.sample_clut(index as u32, palette)
            }
            1 => {
                // 8-bit + CLUT: 2 texels por word
                let wx = (base_x as u32).wrapping_add(u >> 1);
                let word = self.vram[Self::idx(wx, vy)];
                let index = (word >> (8 * (u & 1))) & 0xFF;
                self.sample_clut(index as u32, palette)
            }
            _ => {
                // 16-bit direto: 1 texel por word
                let wx = (base_x as u32).wrapping_add(u);
                self.vram[Self::idx(wx, vy)]
            }
        };
        if t == 0 {
            None
        } else {
            Some(t)
        }
    }

    fn sample_clut(&self, index: u32, palette: u32) -> u16 {
        // `palette` = word de CLUT (bits 0-5: x/16, bits 6-14: y).
        let palette = palette & 0xFFFF;
        let clut_x = (palette & 0x3F) * 16;
        let clut_y = (palette >> 6) & 0x1FF;
        let v = self.vram[Self::idx(clut_x + (index & 0xFF), clut_y)];
        // Correcao de paleta: a fonte do jogo pede a CLUT em (x,510), mas a
        // paleta foi carregada em (x,509). So vale para a CLUT legada (y=510);
        // a paleta da descricao fica em (960,252) e NAO deve usar fallback
        // (a linha 251 tem verdes e causava o contorno esverdeado).
        if v == 0 && index != 0 && clut_y == 510 && clut_y > 0 {
            let v2 = self.vram[Self::idx(clut_x + (index & 0xFF), clut_y - 1)];
            if v2 != 0 {
                return v2;
            }
        }
        v
    }

    pub fn upload_rect(&mut self, x: u32, y: u32, w: u32, h: u32, pixels: &[u16]) {
        self.uploads += 1;
        self.watch_hit("LoadImage/upload_rect", x, y, w, h);
        for dy in 0..h {
            for dx in 0..w {
                let si = (dy * w + dx) as usize;
                if si >= pixels.len() {
                    return;
                }
                let i = Self::idx(x.wrapping_add(dx), y.wrapping_add(dy));
                self.vram[i] = pixels[si];
            }
        }
    }

    /// Depois de carregar um save state: mantem as opcoes de diagnostico desta
    /// sessao (variaveis de ambiente), nao as de quem salvou.
    pub fn keep_runtime_options(&mut self, cur: &Gpu) {
        self.trace_area = cur.trace_area;
        self.sanitize_area = cur.sanitize_area;
        self.trace_dma = cur.trace_dma;
        self.spr_at = cur.spr_at;
        self.spr_lo = cur.spr_lo;
        self.spr_hi = cur.spr_hi;
        self.spr_prints = 0;
    }

    /// Tira a "foto" da area exibida no instante do VSync. A janela e os dumps
    /// usam esta copia: logo depois do VSync o jogo troca o display (GP1(05)) e
    /// comeca a redesenhar o buffer que estava na tela; copiar a VRAM mais tarde
    /// pegava esse buffer pela metade (so' o fundo, sem HUD/dialogo = piscada).
    pub fn snapshot_display(&mut self) {
        let (dx, dy, dw, dh) = self.display_latched;
        let (w, h) = (dw.clamp(1, 1024), dh.clamp(1, 512));
        self.present.resize((w * h) as usize, 0);
        for y in 0..h {
            let row = (((dy + y) & 0x1FF) as usize) * VRAM_W;
            for x in 0..w {
                self.present[(y * w + x) as usize] = self.vram[row + ((dx + x) & 0x3FF) as usize];
            }
        }
        self.present_wh = (w, h);
    }

    pub fn save_bmp(&self, path: &str) -> io::Result<()> {
        let (dx, dy, dw, dh) = self.display_latched;
        let (pw, ph) = self.present_wh;
        if pw > 0 && self.present.len() >= (pw * ph) as usize {
            return self.write_bmp_from(path, pw, ph, |x, y| self.present[(y * pw + x) as usize]);
        }
        self.write_bmp(path, dx, dy, dw.clamp(1, 1024), dh.clamp(1, 512))
    }

    pub fn save_vram_bmp(&self, path: &str) -> io::Result<()> {
        self.write_bmp(path, 0, 0, 1024, 512)
    }

    fn write_bmp(&self, path: &str, dx: u32, dy: u32, w: u32, h: u32) -> io::Result<()> {
        self.write_bmp_from(path, w, h, |x, y| self.vram[Self::idx(dx + x, dy + y)])
    }

    fn write_bmp_from(&self, path: &str, w: u32, h: u32, px: impl Fn(u32, u32) -> u16) -> io::Result<()> {
        let row_bytes = ((w * 3 + 3) / 4) * 4;
        let pixel_bytes = row_bytes * h;
        let file_size = 54 + pixel_bytes;
        let mut f = File::create(path)?;
        let mut header = [0u8; 54];
        header[0] = b'B';
        header[1] = b'M';
        header[2..6].copy_from_slice(&file_size.to_le_bytes());
        header[10..14].copy_from_slice(&54u32.to_le_bytes());
        header[14..18].copy_from_slice(&40u32.to_le_bytes());
        header[18..22].copy_from_slice(&w.to_le_bytes());
        header[22..26].copy_from_slice(&h.to_le_bytes());
        header[26..28].copy_from_slice(&1u16.to_le_bytes());
        header[28..30].copy_from_slice(&24u16.to_le_bytes());
        header[34..38].copy_from_slice(&pixel_bytes.to_le_bytes());
        f.write_all(&header)?;

        let mut row = vec![0u8; row_bytes as usize];
        for y in 0..h {
            row.fill(0);
            for x in 0..w {
                let c = px(x, h - 1 - y);
                let r = ((c & 0x1F) << 3) as u8;
                let g = (((c >> 5) & 0x1F) << 3) as u8;
                let b = (((c >> 10) & 0x1F) << 3) as u8;
                let o = (x * 3) as usize;
                row[o] = b;
                row[o + 1] = g;
                row[o + 2] = r;
            }
            f.write_all(&row)?;
        }
        Ok(())
    }
}

fn dump_ram(ram: &[u8], addr: usize, before: usize, after: usize) {
    let lo = addr.saturating_sub(before);
    let hi = (addr + after).min(ram.len());
    let mut line = String::new();
    let mut i = lo;
    while i + 4 <= hi {
        let w = u32::from_le_bytes([ram[i], ram[i + 1], ram[i + 2], ram[i + 3]]);
        line.push_str(&format!("{:08X} ", w));
        i += 4;
    }
    println!("[area-bad] ram[0x{:X}..0x{:X}] {}", lo, hi, line);
}

fn gp0_length(cmd: u32, first: u32) -> usize {
    match cmd {
        0x00 | 0x01 => 1,
        0x02 => 3,
        0x20..=0x3F => {
            // cmd+cor; por vertice: xy [+ uv]; gouraud acrescenta 1 word de cor por
            // vertice (exceto o primeiro, que vai junto do comando).
            // Ex.: 0x2C (quad texturizado liso) = 1 + 4*2 = 9 words (antes: 8 -> desync).
            let textured = cmd & 0x04 != 0;
            let n = if cmd & 0x08 != 0 { 4 } else { 3 };
            let gouraud = cmd & 0x10 != 0;
            1 + n * (1 + textured as usize) + if gouraud { n - 1 } else { 0 }
        }
        0x40..=0x5F => {
            // linha simples = 3 (liso) ou 4 (gouraud); polyline termina em 0x5xxx5xxx.
            if cmd & 0x08 != 0 {
                usize::MAX
            } else if cmd & 0x10 != 0 {
                4
            } else {
                3
            }
        }
        0x60..=0x7F => {
            // cmd+cor, xy, [uv+clut se texturizado], [wh so se tamanho variavel].
            // Tamanho fixo (bits 3-4 do comando): 1x1, 8x8 ou 16x16 -> sem word wh.
            let textured = cmd & 0x04 != 0;
            let variable = cmd & 0x18 == 0;
            2 + textured as usize + variable as usize
        }
        0x80..=0x9F => 4,
        0xA0 => {
            let _ = first;
            usize::MAX // o tamanho real é calculado na 3ª palavra (wh)
        }
        0xC0..=0xDF => 3,
        0xE0..=0xE7 => 1,
        _ => 1,
    }
}

#[derive(Clone, Copy)]
struct Vtx {
    x: i32,
    y: i32,
    c: [i64; 3],
    u: i64,
    v: i64,
}

#[derive(Clone, Copy)]
struct TriOpts {
    textured: bool,
    raw: bool,
    semi: bool,
    gouraud: bool,
    clut: u32,
    abr: u32,
}

fn edge(a: &Vtx, b: &Vtx, px: i32, py: i32) -> i64 {
    (b.x - a.x) as i64 * (py - a.y) as i64 - (b.y - a.y) as i64 * (px - a.x) as i64
}

/// Aresta "superior" ou "esquerda" (orientacao com area > 0): inclui os pixels sobre ela.
fn top_left(a: &Vtx, b: &Vtx) -> bool {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    (dy == 0 && dx > 0) || dy < 0
}

/// Cor 24 bits (R=bits 0-7, G=8-15, B=16-23) -> BGR555 da VRAM.
fn rgb24_to_555(c: u32) -> u16 {
    let r = (c & 0xFF) >> 3;
    let g = ((c >> 8) & 0xFF) >> 3;
    let b = ((c >> 16) & 0xFF) >> 3;
    (r | (g << 5) | (b << 10)) as u16
}

/// Estende o sinal de um campo de 11 bits (coordenadas de GP0).
fn sext11(v: u32) -> i32 {
    (((v & 0x7FF) as i32) << 21) >> 21
}

/// Modulacao da textura pela cor da primitiva (0x80 = neutro), por canal de 5 bits.
fn modulate(t: u16, rgb: u32) -> u16 {
    let ch = |v: u32, m: u32| ((v * m) >> 7).min(31);
    let r = ch((t & 31) as u32, rgb & 0xFF);
    let g = ch(((t >> 5) & 31) as u32, (rgb >> 8) & 0xFF);
    let b = ch(((t >> 10) & 31) as u32, (rgb >> 16) & 0xFF);
    (t & 0x8000) | (r | (g << 5) | (b << 10)) as u16
}

/// Semitransparencia: 0 = (B+F)/2, 1 = B+F, 2 = B-F, 3 = B+F/4 (por canal de 5 bits).
fn blend(dst: u16, src: u16, abr: u32) -> u16 {
    let mut out = 0u16;
    for k in 0..3 {
        let b = ((dst >> (5 * k)) & 31) as i32;
        let f = ((src >> (5 * k)) & 31) as i32;
        let v = match abr {
            0 => (b + f) / 2,
            1 => b + f,
            2 => b - f,
            _ => b + f / 4,
        }
        .clamp(0, 31);
        out |= (v as u16) << (5 * k);
    }
    out
}

#[cfg(test)]
#[path = "gpu_tests.rs"]
mod tests;
