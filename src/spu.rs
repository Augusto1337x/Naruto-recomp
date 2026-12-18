//! SPU (Sound Processing Unit) — modelo funcional.
//!
//! - RAM de 512 KiB, registradores de 24 vozes, DMA (canal 4) e escrita manual.
//! - Decodificação SPU-ADPCM (BRR), envelope ADSR simplificado e mistura estéreo
//!   a 44100 Hz, com reverb (formula do psx-spx, processado a 22050 Hz).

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

/// Tabela gaussiana do SPU (ROM do hardware, 512 entradas; fonte: no$psx /
/// PCSX-Redux `src/spu/gauss.h`). Taps para a fase i (0..255), do mais antigo
/// ao mais novo: G[0xFF-i], G[0x1FF-i], G[0x100+i], G[i], cada produto >> 15.
#[rustfmt::skip]
const GAUSS: [i32; 512] = [
    -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
    0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 3, 3,
    3, 4, 4, 5, 5, 6, 7, 7, 8, 9, 9, 10, 11, 12, 13, 14,
    15, 16, 17, 18, 19, 21, 22, 24, 25, 27, 28, 30, 32, 33, 35, 37,
    39, 41, 44, 46, 48, 51, 53, 56, 58, 61, 64, 67, 70, 73, 77, 80,
    84, 87, 91, 95, 99, 103, 107, 111, 116, 120, 125, 130, 135, 140, 145, 150,
    156, 161, 167, 173, 179, 186, 192, 199, 205, 212, 219, 227, 234, 242, 250, 257,
    266, 274, 283, 291, 300, 309, 319, 328, 338, 348, 358, 369, 379, 390, 401, 412,
    424, 436, 448, 460, 473, 485, 498, 512, 525, 539, 553, 567, 582, 597, 612, 627,
    643, 659, 675, 692, 708, 726, 743, 761, 779, 797, 816, 835, 854, 874, 894, 914,
    935, 956, 977, 999, 1020, 1043, 1066, 1089, 1112, 1136, 1160, 1184, 1209, 1234, 1260, 1286,
    1312, 1339, 1366, 1394, 1422, 1450, 1479, 1508, 1537, 1567, 1598, 1628, 1660, 1691, 1723, 1756,
    1789, 1822, 1856, 1890, 1924, 1959, 1995, 2031, 2067, 2104, 2141, 2179, 2217, 2256, 2295, 2334,
    2374, 2415, 2456, 2497, 2539, 2582, 2624, 2668, 2712, 2756, 2801, 2846, 2892, 2938, 2985, 3032,
    3079, 3128, 3176, 3225, 3275, 3325, 3376, 3427, 3479, 3531, 3584, 3637, 3691, 3745, 3799, 3855,
    3910, 3967, 4023, 4081, 4138, 4197, 4255, 4315, 4374, 4435, 4495, 4557, 4619, 4681, 4744, 4807,
    4871, 4935, 5000, 5065, 5131, 5197, 5264, 5332, 5399, 5468, 5536, 5606, 5676, 5746, 5817, 5888,
    5959, 6032, 6104, 6177, 6251, 6325, 6400, 6475, 6550, 6626, 6702, 6779, 6856, 6934, 7012, 7091,
    7170, 7249, 7329, 7409, 7490, 7571, 7653, 7735, 7817, 7900, 7983, 8066, 8150, 8234, 8319, 8404,
    8489, 8575, 8661, 8748, 8834, 8922, 9009, 9097, 9185, 9273, 9362, 9451, 9541, 9630, 9720, 9811,
    9901, 9992, 10083, 10174, 10266, 10358, 10450, 10542, 10635, 10727, 10820, 10913, 11007, 11100, 11194, 11288,
    11382, 11476, 11571, 11665, 11760, 11855, 11950, 12045, 12140, 12236, 12331, 12427, 12522, 12618, 12714, 12809,
    12905, 13001, 13097, 13193, 13289, 13385, 13481, 13577, 13673, 13769, 13865, 13961, 14056, 14152, 14248, 14343,
    14439, 14534, 14630, 14725, 14820, 14915, 15010, 15104, 15199, 15293, 15387, 15481, 15575, 15669, 15762, 15855,
    15948, 16041, 16133, 16226, 16317, 16409, 16500, 16592, 16682, 16773, 16863, 16953, 17042, 17131, 17220, 17308,
    17396, 17484, 17571, 17658, 17744, 17830, 17916, 18001, 18086, 18170, 18254, 18337, 18420, 18502, 18584, 18665,
    18746, 18826, 18905, 18985, 19063, 19141, 19219, 19295, 19372, 19447, 19522, 19597, 19671, 19744, 19816, 19888,
    19959, 20030, 20100, 20169, 20238, 20306, 20373, 20439, 20505, 20570, 20634, 20698, 20760, 20822, 20884, 20944,
    21004, 21063, 21121, 21178, 21235, 21290, 21345, 21399, 21452, 21505, 21556, 21607, 21657, 21706, 21754, 21801,
    21848, 21893, 21938, 21982, 22025, 22066, 22107, 22148, 22187, 22225, 22262, 22299, 22334, 22369, 22402, 22435,
    22467, 22498, 22527, 22556, 22584, 22611, 22637, 22662, 22686, 22709, 22731, 22752, 22772, 22791, 22809, 22826,
    22842, 22857, 22872, 22885, 22897, 22908, 22918, 22927, 22935, 22942, 22948, 22953, 22957, 22960, 22962, 22963,
];

/// Converte um registrador de volume do SPU (voz 0x1C00/0x1C02 ou main
/// 0x1D80/0x1D82) no ganho efetivo em Q15.
///
/// Modo fixo (bit 15 = 0): bits 0-14 guardam **volume/2** com sinal de 15 bits
/// (-0x4000..+0x3FFF), ou seja, o ganho real e' o valor * 2 (-0x8000..+0x7FFE).
/// Antes usavamos o valor cru como Q15: 0x3FFF virava 50% em vez de 100%, e isso
/// acontecia duas vezes (voz e main) -> -12 dB no mix (medido: -11 dB vs PCSX).
///
/// Modo sweep (bit 15 = 1): o envelope de sweep ainda nao e' emulado; mantemos o
/// ultimo ganho fixo (`last`) em vez de interpretar o registrador como negativo.
#[inline]
fn vol_gain(reg: u16, last: i32) -> i32 {
    if reg & 0x8000 == 0 {
        ((reg << 1) as i16) as i32
    } else {
        last
    }
}

/// Diagnostico: quantas vezes o jogo leu ENVX (voz +0xC).
pub static ENVX_READS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Spu {
    pub ram: Vec<u8>,
    /// 0x1F801C00..0x1F801DFF em palavras de 16 bits.
    #[serde(with = "serde_big_array::BigArray")]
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
    /// [0..3] = 3 ultimas amostras do bloco anterior (historico da
    /// interpolacao gaussiana); [3..31] = as 28 amostras do bloco atual.
    buf: [[i16; 31]; VOICES],
    /// Ciclos restantes ate' o proximo passo do envelope ADSR.
    adsr_wait: [u32; VOICES],
    old: [i16; VOICES],
    older: [i16; VOICES],
    keyed: [bool; VOICES],
    /// Diagnostico: frame (aprox.) em que a voz nasceu / recebeu key-off.
    on_frame: [u32; VOICES],
    off_frame: [u32; VOICES],
    note_logs: u32,
    endx: u32,
    /// Reverb: posicao atual (bytes, relativa a mBASE) na area de trabalho.
    rv_pos: u32,
    /// Entrada acumulada (2 amostras de 44,1 kHz -> 1 de 22,05 kHz).
    rv_acc: (i32, i32),
    rv_odd: bool,
    /// Saida do reverb (anterior e atual, a 22,05 kHz).
    rv_prev: (i32, i32),
    rv_cur: (i32, i32),
    /// NO_REVERB=1: desliga o reverb (comparacao A/B).
    no_reverb: bool,
    rv_dumped: bool,
    /// Ultimo ganho efetivo (Q15) por voz [L, R] e do main, para o modo sweep.
    voice_gain: [[i32; 2]; VOICES],
    main_gain: [i32; 2],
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
            buf: [[0; 31]; VOICES],
            adsr_wait: [0; VOICES],
            old: [0; VOICES],
            older: [0; VOICES],
            keyed: [false; VOICES],
            on_frame: [0; VOICES],
            off_frame: [0; VOICES],
            note_logs: 0,
            endx: 0,
            rv_pos: 0,
            rv_acc: (0, 0),
            rv_odd: false,
            rv_prev: (0, 0),
            rv_cur: (0, 0),
            no_reverb: std::env::var_os("NO_REVERB").is_some(),
            rv_dumped: false,
            voice_gain: [[0x7FFE; 2]; VOICES],
            main_gain: [0x7FFE; 2],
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
                        "[kon] f={} v={} start=0x{:05X} pitch=0x{:04X} vol=0x{:04X}/0x{:04X} a1=0x{:04X} a2=0x{:04X}",
                        (self.samples_total / 735) as u32,
                        v,
                        self.addr[v],
                        self.regs[b + 2],
                        self.regs[b],
                        self.regs[b + 1],
                        self.regs[b + 4],
                        self.regs[b + 5]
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
                // O release comeca no proximo passo. Sem zerar, ele herdava a
                // espera do sustain (shift 28 = 1 passo a cada ~3 s) e a nota
                // ficava soando segundos depois do key-off: notas empilhadas,
                // "uma faixa da musica duplicada".
                self.adsr_wait[v] = 0;
                self.off_frame[v] = (self.samples_total / 735) as u32;
                if std::env::var("LOG_KON").is_ok() {
                    eprintln!(
                        "[koff] f={} v={} start=0x{:05X}",
                        self.off_frame[v],
                        v,
                        self.addr[v]
                    );
                }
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
        // Fiel ao hardware: a voz comeca no endereco pedido, inclusive no bloco
        // inicial zerado das amostras. (O antigo "pular o bloco zerado" era um
        // contorno do bug da mascara 0x7FFE0 em load_block, ja' corrigido.)
        let start = (self.regs[b + 3] as u32 & 0xFFFF) * 8;
        self.addr[v] = start & 0x7_FFFF;
        // Endereco de repeticao: o do registrador voz+0xE (o libspu o programa
        // com o ponto de loop da amostra); um bloco com o flag "loop start"
        // sobrescreve depois. Registrador zerado = comeco da amostra.
        let rep_reg = (self.regs[b + 7] as u32) * 8;
        self.loop_addr[v] = if rep_reg != 0 { rep_reg & 0x7_FFFF } else { self.addr[v] };
        self.counter[v] = 0;
        self.env[v] = 0;
        self.phase[v] = PHASE_ATTACK;
        self.adsr_wait[v] = 0;
        self.buf[v] = [0; 31];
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
        // Guarda as 3 ultimas amostras do bloco anterior para a interpolacao.
        let tail = [self.buf[v][28], self.buf[v][29], self.buf[v][30]];
        self.buf[v][0..3].copy_from_slice(&tail);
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
            self.buf[v][3 + i] = sample as i16;
            older = old;
            old = sample;
        }
        self.old[v] = old as i16;
        self.older[v] = older as i16;

        // Loop start (bit 2): este bloco passa a ser o endereco de repeticao
        // (e o registrador voz+0xE reflete isso).
        if flags & 0x04 != 0 {
            self.loop_addr[v] = addr as u32;
            self.regs[Self::voice_start(v) + 7] = (addr / 8) as u16;
        }
        let next = ((addr + 16) & 0x7_FFFF) as u32;
        self.addr[v] = next;
        if flags & 0x01 != 0 {
            // Loop end (bit 0): seta ENDX e pula para o endereco de repeticao.
            // Bit 1 (repeat): 1 = continua tocando em loop; 0 = forca release
            // com o envelope zerado (amostra de tocar uma vez acaba aqui).
            // Antes estava invertido: sons "one-shot" ficavam em loop ate' o
            // key-off e instrumentos com loop eram cortados na 1a passada.
            self.endx |= 1 << v;
            self.sync_endx();
            self.addr[v] = self.loop_addr[v];
            if flags & 0x02 == 0 {
                self.env[v] = 0;
                self.phase[v] = PHASE_RELEASE;
                self.adsr_wait[v] = 0;
            }
        }
    }

    /// Envelope ADSR fiel ao hardware (psx-spx "SPU Volume and ADSR Generator"):
    ///   ciclos = 1 << max(0, shift-11); passo = step << max(0, 11-shift)
    ///   exponencial+subindo com nivel > 0x6000: ciclos *= 4
    ///   exponencial+descendo: passo = passo * nivel / 0x8000
    /// Antes o shift era limitado a 11 (envelopes lentos viravam ~93 ms), decay e
    /// release eram sempre lineares e o sustain nao fazia nada.
    fn adsr_tick(&mut self, v: usize) {
        let b = Self::voice_start(v);
        let a1 = self.regs[b + 4] as u32;
        let a2 = self.regs[b + 5] as u32;
        // (exponencial, decrescente, shift, step)
        let (exp, dec, shift, step): (bool, bool, u32, i32) = match self.phase[v] {
            PHASE_ATTACK => (a1 & 0x8000 != 0, false, (a1 >> 10) & 0x1F, 7 - ((a1 >> 8) & 3) as i32),
            PHASE_DECAY => (true, true, (a1 >> 4) & 0x0F, -8),
            PHASE_SUSTAIN => {
                let d = a2 & 0x4000 != 0;
                let st = ((a2 >> 6) & 3) as i32;
                (a2 & 0x8000 != 0, d, (a2 >> 8) & 0x1F, if d { -8 + st } else { 7 - st })
            }
            PHASE_RELEASE => (a2 & 0x0020 != 0, true, a2 & 0x1F, -8),
            _ => return,
        };
        if self.adsr_wait[v] > 1 {
            self.adsr_wait[v] -= 1;
        } else {
            let level = self.env[v];
            let mut cycles: u32 = 1 << shift.saturating_sub(11);
            let mut delta: i32 = step << 11u32.saturating_sub(shift);
            if exp && !dec && level > 0x6000 {
                cycles *= 4;
            }
            if exp && dec {
                delta = (delta * level) >> 15;
            }
            self.adsr_wait[v] = cycles;
            self.env[v] = (level + delta).clamp(0, 0x7FFF);
        }
        match self.phase[v] {
            PHASE_ATTACK => {
                if self.env[v] >= 0x7FFF {
                    self.phase[v] = PHASE_DECAY;
                    self.adsr_wait[v] = 0;
                }
            }
            PHASE_DECAY => {
                let sustain = (((a1 & 0x0F) + 1) * 0x800) as i32;
                if self.env[v] <= sustain {
                    self.phase[v] = PHASE_SUSTAIN;
                    self.adsr_wait[v] = 0;
                }
            }
            PHASE_RELEASE => {
                if self.env[v] <= 0 {
                    self.env[v] = 0;
                    self.phase[v] = PHASE_OFF;
                    self.keyed[v] = false;
                    self.regs[Self::voice_start(v) + 6] = 0; // ENVX = 0: voz livre
                    if std::env::var("LOG_NOTE").is_ok() && self.note_logs < 100000 {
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

    /// Depois de carregar um save state: mantem as opcoes desta sessao.
    pub fn keep_runtime_options(&mut self, cur: &Spu) {
        self.solo = cur.solo;
        self.no_reverb = cur.no_reverb;
        self.debug_events = cur.debug_events;
    }

    // ---------------- Reverb (psx-spx "SPU Reverb Formula") ----------------
    // Registradores (offset a partir de 0x1F801C00): mBASE 0x1A2, vLOUT/vROUT
    // 0x184/0x186, e o bloco 0x1C0..0x1FE (dAPF1..vRIN). Enderecos m*/d* sao em
    // unidades de 8 bytes, relativos a posicao atual, com volta dentro de
    // [mBASE, 0x7FFFF]. Multiplicacoes em Q15 com saturacao de 16 bits.

    #[inline]
    fn rr(&self, off: usize) -> u16 {
        self.regs[off / 2]
    }

    #[inline]
    fn rv_vol(&self, off: usize) -> i32 {
        self.rr(off) as i16 as i32
    }

    /// Endereco (bytes) de `m*8 - d*8 - minus` relativo a posicao atual.
    fn rv_addr(&self, m: u16, d: u16, minus: i64) -> usize {
        let base = (self.regs[0xD1] as i64) * 8;
        let size = 0x80000 - base;
        if size <= 0 {
            return 0;
        }
        let rel = (self.rv_pos as i64 + m as i64 * 8 - d as i64 * 8 - minus).rem_euclid(size);
        ((base + rel) as usize) & 0x7FFFE
    }

    #[inline]
    fn rv_rd(&self, a: usize) -> i32 {
        i16::from_le_bytes([self.ram[a], self.ram[a + 1]]) as i32
    }

    #[inline]
    fn rv_wr(&mut self, a: usize, v: i32) {
        // Com o reverb desligado (SPUCNT bit 7 = 0) o buffer nao e' escrito.
        if self.regs[0xD5] & 0x80 != 0 {
            let b = (v.clamp(-32768, 32767) as i16).to_le_bytes();
            self.ram[a] = b[0];
            self.ram[a + 1] = b[1];
        }
    }

    /// Uma amostra de reverb a 22,05 kHz. Entradas = soma das vozes com EON.
    fn reverb_step(&mut self, lin_raw: i32, rin_raw: i32) -> (i32, i32) {
        #[inline]
        fn m(a: i32, b: i32) -> i32 {
            (a * b) >> 15
        }
        #[inline]
        fn sat(v: i32) -> i32 {
            v.clamp(-32768, 32767)
        }
        let lin = sat(m(sat(lin_raw), self.rv_vol(0x1FC)));
        let rin = sat(m(sat(rin_raw), self.rv_vol(0x1FE)));
        let viir = self.rv_vol(0x1C4);
        let vwall = self.rv_vol(0x1CE);
        // Reflexoes "same side" e "different side".
        for (inp, mo, dofs) in [
            (lin, 0x1D4, 0x1E0), // mLSAME <- dLSAME
            (rin, 0x1D6, 0x1E2), // mRSAME <- dRSAME
            (lin, 0x1E4, 0x1F2), // mLDIFF <- dRDIFF
            (rin, 0x1E6, 0x1F0), // mRDIFF <- dLDIFF
        ] {
            let mreg = self.rr(mo);
            let dreg = self.rr(dofs);
            let prev = self.rv_rd(self.rv_addr(mreg, 0, 2));
            let d = self.rv_rd(self.rv_addr(dreg, 0, 0));
            let v = sat(m(sat(inp + m(d, vwall) - prev), viir) + prev);
            let a = self.rv_addr(mreg, 0, 0);
            self.rv_wr(a, v);
        }
        // Filtros comb.
        let comb = |sp: &Spu, regs: [usize; 4]| -> i32 {
            let vs = [0x1C6, 0x1C8, 0x1CA, 0x1CC];
            let mut acc = 0i32;
            for k in 0..4 {
                acc += m(sp.rv_vol(vs[k]), sp.rv_rd(sp.rv_addr(sp.rr(regs[k]), 0, 0)));
            }
            acc
        };
        let mut lout = sat(comb(self, [0x1D8, 0x1DC, 0x1E8, 0x1EC]));
        let mut rout = sat(comb(self, [0x1DA, 0x1DE, 0x1EA, 0x1EE]));
        // Dois all-pass em serie.
        for (dap, vap, ml, mr) in [(0x1C0, 0x1D0, 0x1F4, 0x1F6), (0x1C2, 0x1D2, 0x1F8, 0x1FA)] {
            let d = self.rr(dap);
            let v = self.rv_vol(vap);
            for (out, mo) in [(&mut lout, ml), (&mut rout, mr)] {
                let mreg = self.rr(mo);
                let t = self.rv_rd(self.rv_addr(mreg, d, 0));
                let x = sat(*out - m(v, t));
                let a = self.rv_addr(mreg, 0, 0);
                self.rv_wr(a, x);
                *out = sat(m(x, v) + t);
            }
        }
        let base = (self.regs[0xD1] as u32) * 8;
        let size = 0x80000u32.saturating_sub(base).max(2);
        self.rv_pos = (self.rv_pos + 2) % size;
        (m(lout, self.rv_vol(0x184)), m(rout, self.rv_vol(0x186)))
    }

    /// Gera `frames` amostras estéreo entrelaçadas (L,R) a 44100 Hz.
    pub fn mix(&mut self, frames: usize) {
        if std::env::var_os("LOG_VOICES").is_some()
            && self.samples_total / 22050 != (self.samples_total + frames as u64) / 22050
        {
            let mut v_s = Vec::new();
            for v in 0..VOICES {
                if self.keyed[v] && self.phase[v] != PHASE_OFF {
                    let b = Self::voice_start(v);
                    v_s.push(format!("v{}:{}:{:04X}:st{:05X}:p{:04X}:on{}", v,
                        ["off","A","D","S","R"][self.phase[v] as usize], self.env[v],
                        (self.regs[b + 3] as u32) * 8, self.regs[b + 2], self.on_frame[v]));
                }
            }
            eprintln!("[voices] f={} {}", (self.samples_total / 735) as u32, v_s.join(" "));
        }
        self.samples_total += frames as u64;
        self.main_gain[0] = vol_gain(self.regs[0xC0], self.main_gain[0]);
        self.main_gain[1] = vol_gain(self.regs[0xC1], self.main_gain[1]);
        let main_l = self.main_gain[0];
        let main_r = self.main_gain[1];
        self.out.reserve(frames * 2);
        for _ in 0..frames {
            let mut l: i64 = 0;
            let mut r: i64 = 0;
            let mut rvl: i64 = 0;
            let mut rvr: i64 = 0;
            let eon = (self.regs[0xCC] as u32) | ((self.regs[0xCD] as u32 & 0xFF) << 16);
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
                let b = Self::voice_start(v);
                // ENVX (voz+0xC): nivel atual do envelope. O libspu/libss le isso
                // para saber quais vozes estao livres; sem refletir o envelope o
                // alocador roubava vozes que ainda tocavam (sons cortados).
                self.regs[b + 6] = self.env[v].clamp(0, 0x7FFF) as u16;
                // Pitch acima de 0x4000 e' tratado como 0x4000 pelo hardware.
                let pitch = (self.regs[b + 2] as u32).min(0x4000);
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
                // Interpolacao gaussiana de 4 taps (como o hardware). Sem ela, uma
                // amostra de ~8 kHz (pitch 0x2E7, a catraca do menu) era repetida
                // em degraus de ~5 amostras -> chiado/aliasing metalico.
                let phase = ((self.counter[v] >> 4) & 0xFF) as usize;
                let h = &self.buf[v];
                let s = ((GAUSS[0x0FF - phase] * h[idx] as i32) >> 15)
                    + ((GAUSS[0x1FF - phase] * h[idx + 1] as i32) >> 15)
                    + ((GAUSS[0x100 + phase] * h[idx + 2] as i32) >> 15)
                    + ((GAUSS[phase] * h[idx + 3] as i32) >> 15);
                let s = s as i64;
                if s != 0 {
                    self.mix_nonzero += 1;
                }
                self.mix_raw_peak = self.mix_raw_peak.max((s as i32).abs());
                let env = self.env[v].max(0) as i64;
                self.voice_gain[v][0] = vol_gain(self.regs[b], self.voice_gain[v][0]);
                self.voice_gain[v][1] = vol_gain(self.regs[b + 1], self.voice_gain[v][1]);
                let vl = self.voice_gain[v][0] as i64;
                let vr = self.voice_gain[v][1] as i64;
                let samp = (s * env) >> 15;
                let (ol, or) = ((samp * vl) >> 15, (samp * vr) >> 15);
                l += ol;
                r += or;
                if eon & (1 << v) != 0 {
                    rvl += ol;
                    rvr += or;
                }
            }
            // Reverb a 22,05 kHz: media de 2 entradas, saida interpolada.
            self.rv_acc.0 += rvl.clamp(-32768, 32767) as i32;
            self.rv_acc.1 += rvr.clamp(-32768, 32767) as i32;
            if self.rv_odd {
                let (il, ir) = (self.rv_acc.0 / 2, self.rv_acc.1 / 2);
                self.rv_acc = (0, 0);
                self.rv_prev = self.rv_cur;
                if self.samples_total > 44100 * 30 && !self.rv_dumped && std::env::var_os("LOG_REVERB").is_some() {
                    self.rv_dumped = true;
                    let r: Vec<String> = (0x1C0..0x200).step_by(2).map(|o| format!("{:04X}", self.rr(o))).collect();
                    eprintln!("[reverb] mBASE=0x{:04X} vLOUT={:04X} vROUT={:04X} SPUCNT={:04X} EON={:04X}{:04X} regs1C0..1FE=[{}]",
                        self.regs[0xD1], self.rr(0x184), self.rr(0x186), self.regs[0xD5], self.regs[0xCD], self.regs[0xCC], r.join(" "));
                }
                self.rv_cur = if !self.no_reverb {
                    self.reverb_step(il, ir)
                } else {
                    (0, 0)
                };
            }
            let (wl, wr) = if self.rv_odd {
                self.rv_cur
            } else {
                ((self.rv_prev.0 + self.rv_cur.0) / 2, (self.rv_prev.1 + self.rv_cur.1) / 2)
            };
            self.rv_odd = !self.rv_odd;
            // Como no hardware: soma seca + reverb, satura em 16 bits, e so'
            // entao aplica o volume principal.
            let l = (l + wl as i64).clamp(-32768, 32767);
            let r = (r + wr as i64).clamp(-32768, 32767);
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
        b4.copy_from_slice(&self.buf[v][3..7]);
        (self.addr[v], self.counter[v], self.regs[b + 2], self.phase[v], b4)
    }

    /// Pico do bloco ADPCM apontado pelo endereco de inicio da voz.
    pub fn voice_block_peak(&self, v: usize) -> i32 {
        let addr = (self.addr[v] as usize) & 0x7_FFE0;
        let mut peak = 0i32;
        for &s in &self.buf[v][3..] {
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
        // LOG_SPU_FX=1: avisa quando o jogo liga PMON/ruido/reverb (nao emulados).
        if std::env::var("LOG_SPU_FX").is_ok() {
            let r = reg & !1;
            let v = self.regs[idx];
            if (matches!(r, 0x190 | 0x192 | 0x194 | 0x196 | 0x198 | 0x19A) && v != 0)
                || (r == 0x1AA && v & 0x00B0 != 0)
                || (matches!(r, 0x184 | 0x186) && v != 0)
            {
                eprintln!("[spu-fx] reg=0x1F801{:03X} <- 0x{:04X}", 0xC00 + r, v);
            }
        }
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
        if std::env::var_os("LOG_SPU_VREG").is_some() && reg < 0x180 {
            let v = (reg / 0x10) as usize;
            let r = reg % 0x10;
            let val16 = self.regs[idx];
            if r == 0xE {
                eprintln!("[vreg] f={} v={} REPEAT <- 0x{:05X} (voz tocando={})", (self.samples_total / 735) as u32, v, (val16 as u32) * 8, self.keyed[v]);
            } else if (r == 0 || r == 2) && val16 & 0x8000 != 0 {
                eprintln!("[vreg] f={} v={} VOL{} SWEEP <- 0x{:04X}", (self.samples_total / 735) as u32, v, if r == 0 { "L" } else { "R" }, val16);
            }
        }
        // Escrita no endereco de repeticao (voz+0xE) vale imediatamente.
        if reg < 0x180 && reg % 0x10 == 0xE {
            let v = (reg / 0x10) as usize;
            self.loop_addr[v] = ((self.regs[idx] as u32) * 8) & 0x7_FFFF;
        }
        if reg < 0x180 && reg % 0x10 == 4 {
            let p = self.regs[idx];
            if p != 0 && p != self.last_pitch {
                self.last_pitch = p;
                if std::env::var("LOG_KON").is_ok() {
                    eprintln!(
                        "[pitch] f={} v={} p=0x{:04X}",
                        (self.samples_total / 735) as u32,
                        idx / 8,
                        p
                    );
                }
            }
        }
    }

    pub fn read(&self, phys: u32) -> u32 {
        if let Some(idx) = Self::reg_index(phys) {
            if idx < 0xC0 && idx % 8 == 6 {
                let n = ENVX_READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if n % 20000 == 0 && std::env::var_os("LOG_ENVX").is_some() {
                    eprintln!("[envx] leituras={} (voz {})", n + 1, idx / 8);
                }
            }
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

#[cfg(test)]
mod reverb_tests {
    use super::Spu;

    /// Preset "Studio Small" (o que o jogo usa): um impulso tem de gerar uma
    /// cauda audivel que decai, sem saturar nem explodir.
    #[test]
    fn reverb_studio_small_decai() {
        let mut spu = Spu::new();
        let preset: [u16; 32] = [
            0x0033, 0x0025, 0x70F0, 0x4FA8, 0xBCE0, 0x4410, 0xC0F0, 0x9C00, 0x5280, 0x4EC0,
            0x03E4, 0x031B, 0x03A4, 0x02AF, 0x0372, 0x0266, 0x031C, 0x025D, 0x025C, 0x018E,
            0x022F, 0x0135, 0x01D2, 0x00B7, 0x018F, 0x00B5, 0x00B4, 0x0080, 0x004C, 0x0026,
            0x8000, 0x8000,
        ];
        for (k, v) in preset.iter().enumerate() {
            spu.regs[(0x1C0 / 2) + k] = *v;
        }
        spu.regs[0xD1] = 0xFC18; // mBASE
        spu.regs[0x184 / 2] = 0x2040; // vLOUT
        spu.regs[0x186 / 2] = 0x2040; // vROUT
        spu.regs[0xD5] = 0xC080; // SPUCNT: reverb master ligado
        let mut out = Vec::new();
        for i in 0..22050 {
            let x = if i < 4 { 20000 } else { 0 };
            out.push(spu.reverb_step(x, x).0);
        }
        let energy = |a: usize, b: usize| out[a..b].iter().map(|v| (*v as i64).pow(2)).sum::<i64>();
        let early = energy(0, 2205); // 0-100 ms
        let late = energy(19845, 22050); // 900-1000 ms
        assert!(early > 0, "reverb nao respondeu ao impulso");
        assert!(late * 100 < early, "cauda nao decaiu: early={} late={}", early, late);
        assert!(out.iter().all(|v| v.abs() < 32767), "saturou");
    }
}

#[cfg(test)]
mod adsr_tests {
    use super::*;

    /// Instrumento do menu (a1=0x8CEE, a2=0xDCEB: sustain com shift 28, release
    /// exponencial shift 11). Depois do key-off o release tem de comecar ja':
    /// antes herdava a espera do sustain (~3 s) e a nota ficava soando.
    #[test]
    fn adsr_release_comeca_logo_apos_keyoff() {
        let mut spu = Spu::new();
        // amostra em loop simples: 1 bloco com loop start + end + repeat
        spu.ram[0x1000] = 0x00;
        spu.ram[0x1001] = 0x07;
        for i in 2..16 {
            spu.ram[0x1000 + i] = 0x77;
        }
        let v = 0usize;
        let base = SPU_BASE + (v as u32) * 0x10;
        spu.write(base, 0x3FFF, 2); // vol L
        spu.write(base + 2, 0x3FFF, 2); // vol R
        spu.write(base + 4, 0x1000, 2); // pitch
        spu.write(base + 6, 0x1000 / 8, 2); // start
        spu.write(base + 8, 0x8CEE, 2); // ADSR1
        spu.write(base + 0xA, 0xDCEB, 2); // ADSR2
        spu.write(SPU_BASE + 0x188, 1, 2); // key on
        spu.mix(44100); // 1 s: chega no sustain
        assert!(spu.env[v] > 0x7000, "sustain deveria estar alto: {:04X}", spu.env[v]);
        spu.write(SPU_BASE + 0x18C, 1, 2); // key off
        spu.mix(22050); // 0,5 s de release
        assert!(spu.env[v] < 0x0800, "release nao caiu: {:04X}", spu.env[v]);
    }
}
