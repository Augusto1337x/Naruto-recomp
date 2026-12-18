//! CD-XA (ADPCM) — decodificação e player.
//!
//! O jogo usa XA para música/voz: ele comanda o drive via Setloc/Setfilter/
//! Setmode/SeekL/ReadS e consulta a posição via GetlocP. O hardware do PS1
//! decodifica os setores XA e manda o PCM direto pro SPU.
//!
//! Aqui reproduzimos isso: lemos os setores crus (2352 bytes) do disco,
//! decodificamos o ADPCM XA (18 chunks de 128 bytes) e reamostramos
//! 37800->44100 Hz (ou 18900->44100) para tocar junto com o SPU.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const SECTOR: u64 = 2352;
const OUT_RATE: usize = 44100;

const FILTER_POS: [i32; 16] = [0, 60, 115, 98, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const FILTER_NEG: [i32; 16] = [0, 0, -52, -55, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

#[inline]
fn bcd_to_bin(v: u8) -> u8 {
    (v >> 4) * 10 + (v & 0x0F)
}

#[inline]
fn bin_to_bcd(v: u8) -> u8 {
    ((v / 10) << 4) | (v % 10)
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct CdXa {
    pub mode: u8,
    pub filter_file: u8,
    pub filter_channel: u8,
    pub setloc_lba: i32,
    pub current_lba: i32,
    pub reading: bool,
    pub muted: bool,
    pub adpcm_muted: bool,

    /// Fracao de setor acumulada (0..1) para avancar em 1/60 s por frame.
    pos: f64,
    /// PCM estéreo entrelaçado já reamostrado para 44100 Hz.
    pcm: VecDeque<i16>,
    last: [i32; 4],
    ring: [[i16; 32]; 2],
    ring_p: usize,
    sixstep: u32,
    cur_file: u8,
    cur_chan: u8,
    cur_set: bool,
    #[serde(skip)]
    file: Option<File>,

    pub sectors_read: u64,
    pub xa_decode: u64,
    pub log: u32,
    pub underflows: u64,
    hold_frames: usize,
}

/// Folga do XA antes de comecar a tocar (quadros a 44,1 kHz, ~33 ms).
const XA_MARGIN_FRAMES: usize = 1470;

impl CdXa {
    pub fn new() -> Self {
        Self {
            mode: 0,
            filter_file: 0,
            filter_channel: 0,
            setloc_lba: 0,
            current_lba: 0,
            reading: false,
            muted: false,
            adpcm_muted: false,
            pos: 0.0,
            pcm: VecDeque::with_capacity(OUT_RATE * 2),
            last: [0; 4],
            ring: [[0; 32]; 2],
            ring_p: 0,
            sixstep: 6,
            cur_file: 0,
            cur_chan: 0,
            cur_set: false,
            file: None,
            sectors_read: 0,
            xa_decode: 0,
            log: 0,
            underflows: 0,
            hold_frames: XA_MARGIN_FRAMES,
        }
    }

    pub fn reset(&mut self) {
        self.mode = 0;
        self.filter_file = 0;
        self.filter_channel = 0;
        self.setloc_lba = 0;
        self.current_lba = 0;
        self.reading = false;
        self.muted = false;
        self.adpcm_muted = false;
        self.pos = 0.0;
        self.pcm.clear();
        self.last = [0; 4];
        self.ring = [[0; 32]; 2];
        self.ring_p = 0;
        self.sixstep = 6;
        self.cur_set = false;
    }

    #[inline]
    fn sectors_per_sec(&self) -> f64 {
        if self.mode & 0x40 != 0 {
            150.0
        } else {
            75.0
        }
    }

    /// Setloc: MM,SS,FF em BCD. LBA = ((m*60+s)*75+f) - 150.
    pub fn setloc(&mut self, m: u8, s: u8, f: u8) {
        let m = bcd_to_bin(m) as i32;
        let s = bcd_to_bin(s) as i32;
        let f = bcd_to_bin(f) as i32;
        self.setloc_lba = ((m * 60 + s) * 75 + f) - 150;
    }

    pub fn seek(&mut self) {
        self.current_lba = self.setloc_lba;
        self.pos = 0.0;
    }

    pub fn start_read(&mut self) {
        self.current_lba = self.setloc_lba;
        self.pos = 0.0;
        self.reading = true;
        self.cur_set = false;
    }

    pub fn pause(&mut self) {
        self.reading = false;
    }

    /// MSF absoluto (BCD) da posição atual do drive.
    pub fn position_msf(&self) -> [u8; 3] {
        let msf = (self.current_lba + 150).max(0) as u32;
        let m = (msf / (75 * 60)) as u8 % 100;
        let s = ((msf / 75) % 60) as u8;
        let f = (msf % 75) as u8;
        [bin_to_bcd(m), bin_to_bcd(s), bin_to_bcd(f)]
    }

    /// Preenche o resultado do GetlocP (8 bytes): track, index, rel M/S/F,
    /// abs M/S/F. O jogo lê os 3 últimos como posição absoluta.
    pub fn write_getlocp(&self, out: &mut [u8]) {
        let [am, as_, af] = self.position_msf();
        out[0] = 0x01; // track
        out[1] = 0x01; // index
        out[2] = am; // rel (aproximado)
        out[3] = as_;
        out[4] = af;
        out[5] = am;
        out[6] = as_;
        out[7] = af;
    }

    /// Preenche o resultado do GetlocL (8 bytes): header (M,S,F,mode) + subheader.
    pub fn write_getlocl(&self, out: &mut [u8]) {
        let [m, s, f] = self.position_msf();
        out[0] = m;
        out[1] = s;
        out[2] = f;
        out[3] = 0x02; // mode 2
        out[4] = self.cur_file;
        out[5] = self.cur_chan;
        out[6] = 0x64; // submode audio/realtime/form2
        out[7] = 0;
    }

    pub fn status(&self) -> u8 {
        // bit1 motor on; bit5 reading; bit7 playing CDDA.
        let mut st = 0x02;
        if self.reading {
            st |= 0x20;
            if self.mode & 0x01 != 0 {
                st |= 0x80;
            }
        }
        st
    }

    /// Avança o drive pelo tempo de `frames` amostras a 44100 Hz e decodifica
    /// os setores XA lidos. Antes avançava fixo 1/60 s por chamada, mas a
    /// chamada acontece 1x por bloco de mistura (que pode ser maior que 1/60 s):
    /// o drive ficava para tras, o PCM do XA esvaziava e a voz cortava.
    pub fn tick(&mut self, disc_path: &str, frames: usize) {
        if !self.reading {
            return;
        }
        if self.file.is_none() {
            self.file = File::open(disc_path).ok();
        }
        self.pos += self.sectors_per_sec() * frames as f64 / OUT_RATE as f64;
        let mut n = 0;
        while self.pos >= 1.0 && n < 64 {
            self.pos -= 1.0;
            let lba = self.current_lba;
            if lba < 0 {
                self.reading = false;
                break;
            }
            let mut sec = [0u8; SECTOR as usize];
            let ok = self.read_raw(lba, &mut sec);
            if !ok {
                self.reading = false;
                break;
            }
            self.current_lba += 1;
            self.sectors_read += 1;
            self.process_sector(&sec);
            n += 1;
        }
    }

    fn read_raw(&mut self, lba: i32, buf: &mut [u8]) -> bool {
        let Some(f) = self.file.as_mut() else {
            return false;
        };
        let off = lba as u64 * SECTOR;
        if f.seek(SeekFrom::Start(off)).is_err() {
            return false;
        }
        f.read_exact(buf).is_ok()
    }

    fn process_sector(&mut self, sec: &[u8]) {
        // 12 sync + 4 header + 8 subheader = 24
        let sh = &sec[16..24];
        let file = sh[0];
        let chan = sh[1];
        let submode = sh[2];
        let coding = sh[3];
        if submode & 0x04 == 0 {
            return; // não é áudio
        }
        if self.mode & 0x08 != 0 && (file != self.filter_file || chan != self.filter_channel) {
            return;
        }
        if !self.cur_set {
            if chan == 255 && (self.mode & 0x08 == 0 || self.filter_channel != 255) {
                return;
            }
            self.cur_file = file;
            self.cur_chan = chan;
            self.cur_set = true;
        } else if file != self.cur_file || chan != self.cur_chan {
            return;
        }
        if submode & 0x80 != 0 {
            // EOF: volta a aceitar o próximo arquivo depois deste setor.
            self.cur_set = false;
        }
        if self.muted || self.adpcm_muted {
            return;
        }
        // Mantém no máximo ~0.5 s de PCM (o drive pode ler mais rápido que o
        // consumo; no hardware o FIFO também descarta o excesso).
        if self.pcm.len() > OUT_RATE {
            return;
        }

        let stereo = coding & 0x01 != 0;
        let half = coding & 0x04 != 0;
        let eight = coding & 0x10 != 0;
        let samples_per_sector = if eight { 2016 } else { 4032 };
        let frames = samples_per_sector >> if stereo { 1 } else { 0 };

        let mut out = vec![0i16; samples_per_sector.max(4032)];
        decode_xa(&sec[24..], &mut out, &mut self.last, stereo, eight);
        if stereo {
            if half {
                self.resample18900(&out[..frames * 2], frames, true);
            } else {
                self.resample37800(&out[..frames * 2], frames, true);
            }
        } else {
            if half {
                self.resample18900(&out[..frames], frames, false);
            } else {
                self.resample37800(&out[..frames], frames, false);
            }
        }
        self.xa_decode += 1;
        if self.log < 20 {
            self.log += 1;
            eprintln!(
                "[xa] lba={} file={} ch={} sub=0x{:02X} cod=0x{:02X} stereo={} half={} 8bit={}",
                self.current_lba - 1,
                file,
                chan,
                submode,
                coding,
                stereo,
                half,
                eight
            );
        }
    }

    fn push_frame(&mut self, l: i16, r: i16) {
        self.pcm.push_back(l);
        self.pcm.push_back(r);
    }

    fn resample37800(&mut self, input: &[i16], frames: usize, stereo: bool) {
        let mut p = self.ring_p;
        let mut sixstep = self.sixstep;
        for i in 0..frames {
            self.ring[0][p] = input[i * (if stereo { 2 } else { 1 })];
            let r = if stereo {
                input[i * 2 + 1]
            } else {
                self.ring[0][p]
            };
            self.ring[1][p] = r;
            p = (p + 1) & 31;
            sixstep -= 1;
            if sixstep == 0 {
                sixstep = 6;
                for j in 0..7 {
                    let l = xa_zigzag(&self.ring[0], j, p);
                    let rr = xa_zigzag(&self.ring[1], j, p);
                    self.push_frame(l, rr);
                }
            }
        }
        self.ring_p = p;
        self.sixstep = sixstep;
    }

    fn resample18900(&mut self, input: &[i16], frames: usize, stereo: bool) {
        let mut p = self.ring_p;
        let mut sixstep = self.sixstep;
        let mut i = 0usize;
        while i < frames {
            if sixstep >= 7 {
                sixstep -= 7;
                p = (p + 1) & 31;
                self.ring[0][p] = input[i * (if stereo { 2 } else { 1 })];
                self.ring[1][p] = if stereo {
                    input[i * 2 + 1]
                } else {
                    self.ring[0][p]
                };
                i += 1;
            }
            let l = xa_interp18900(&self.ring[0], sixstep as usize, p);
            let rr = xa_interp18900(&self.ring[1], sixstep as usize, p);
            self.push_frame(l, rr);
            sixstep += 3;
        }
        self.ring_p = p;
        self.sixstep = sixstep;
    }

    /// Soma o áudio XA (se houver) nas amostras do SPU (frame = 2 i16).
    pub fn mix_into(&mut self, out: &mut [i16]) {
        // Margem de ~33 ms: quando uma fala comeca (ou depois de esvaziar), segura
        // a saida por 2 blocos enquanto o drive continua lendo. Os setores XA
        // chegam em rajadas (~107 ms de voz por setor) e so' sao lidos no inicio
        // de cada bloco de mistura; sem folga o PCM zerava logo antes do proximo
        // setor e a voz picotava.
        if self.pcm.is_empty() {
            self.hold_frames = XA_MARGIN_FRAMES;
            return;
        }
        if self.hold_frames > 0 {
            self.hold_frames = self.hold_frames.saturating_sub(out.len() / 2);
            if self.reading {
                return;
            }
        }
        let had = !self.pcm.is_empty();
        let mut i = 0;
        while i + 1 < out.len() {
            if let (Some(l), Some(r)) = (self.pcm.pop_front(), self.pcm.pop_front()) {
                out[i] = out[i].saturating_add(l);
                out[i + 1] = out[i + 1].saturating_add(r);
            } else {
                break;
            }
            i += 2;
        }
        // Diagnostico: o PCM acabou no meio do bloco com o drive ainda lendo
        // = buraco audivel na voz.
        if had && i + 1 < out.len() && self.reading && self.cur_set {
            self.underflows += 1;
            if std::env::var_os("LOG_XA").is_some() {
                eprintln!("[xa] esvaziou no meio do bloco ({} de {} amostras) lba={} total={}",
                    i, out.len(), self.current_lba, self.underflows);
            }
        }
    }
}

fn decode_xa(data: &[u8], out: &mut [i16], last: &mut [i32; 4], stereo: bool, eight: bool) {
    let num_blocks = if eight { 4 } else { 8 };
    let samples_per_chunk: usize = if eight { 112 } else { 224 };
    let mut base = 0usize; // índice em `out`
    let mut chunk = 0usize;
    while chunk < 18 {
        let c = chunk * 128;
        if c + 128 > data.len() {
            break;
        }
        let headers = &data[c + 4..c + 16];
        let words = &data[c + 16..c + 128];
        for block in 0..num_blocks {
            let h = headers[block];
            let mut shift = (h & 0x0F) as u32;
            if shift > 12 {
                shift = 9;
            }
            let filter = (h >> 4) as usize & 0x0F;
            let fp = FILTER_POS[filter];
            let fn_ = FILTER_NEG[filter];
            let pi = if stereo { (block & 1) * 2 } else { 0 };
            let out_base = if stereo {
                (block / 2) * 56 + (block & 1)
            } else {
                block * 28
            };
            let inc = if stereo { 2 } else { 1 };
            for word in 0..28 {
                let w = u32::from_le_bytes([
                    words[word * 4],
                    words[word * 4 + 1],
                    words[word * 4 + 2],
                    words[word * 4 + 3],
                ]);
                let nib = if eight {
                    (w >> (block * 8)) & 0xFF
                } else {
                    (w >> (block * 4)) & 0x0F
                };
                let shifted = if eight {
                    ((nib << 8) as u16) as i16
                } else {
                    ((nib << 12) as u16) as i16
                };
                let sample = (shifted as i32) >> shift;
                let p0 = last[pi];
                let p1 = last[pi + 1];
                let interp =
                    (sample + ((p0 * fp) >> 6) + ((p1 * fn_) >> 6)).clamp(-32768, 32767);
                last[pi + 1] = p0;
                last[pi] = interp;
                let idx = base + out_base + word * inc;
                if idx < out.len() {
                    out[idx] = interp as i16;
                }
            }
        }
        base += samples_per_chunk;
        chunk += 1;
    }
}

#[inline]
fn xa_zigzag(ring: &[i16; 32], table: usize, p: usize) -> i16 {
    const TAPS: [[i16; 29]; 7] = [
        [
            0, 0x0, 0x0, 0x0, 0x0, -0x0002, 0x000A, -0x0022, 0x0041, -0x0054, 0x0034, 0x0009,
            -0x010A, 0x0400, -0x0A78, 0x234C, 0x6794, -0x1780, 0x0BCD, -0x0623, 0x0350, -0x016D,
            0x006B, 0x000A, -0x0010, 0x0011, -0x0008, 0x0003, -0x0001,
        ],
        [
            0, 0x0, 0x0, -0x0002, 0x0, 0x0003, -0x0013, 0x003C, -0x004B, 0x00A2, -0x00E3,
            0x0132, -0x0043, -0x0267, 0x0C9D, 0x74BB, -0x11B4, 0x09B8, -0x05BF, 0x0372, -0x01A8,
            0x00A6, -0x001B, 0x0005, 0x0006, -0x0008, 0x0003, -0x0001, 0x0,
        ],
        [
            0, 0x0, -0x0001, 0x0003, -0x0002, -0x0005, 0x001F, -0x004A, 0x00B3, -0x0192,
            0x02B1, -0x039E, 0x04F8, -0x05A6, 0x7939, -0x05A6, 0x04F8, -0x039E, 0x02B1, -0x0192,
            0x00B3, -0x004A, 0x001F, -0x0005, -0x0002, 0x0003, -0x0001, 0x0, 0x0,
        ],
        [
            0, -0x0001, 0x0003, -0x0008, 0x0006, 0x0005, -0x001B, 0x00A6, -0x01A8, 0x0372,
            -0x05BF, 0x09B8, -0x11B4, 0x74BB, 0x0C9D, -0x0267, -0x0043, 0x0132, -0x00E3, 0x00A2,
            -0x004B, 0x003C, -0x0013, 0x0003, 0x0, -0x0002, 0x0, 0x0, 0x0,
        ],
        [
            -0x0001, 0x0003, -0x0008, 0x0011, -0x0010, 0x000A, 0x006B, -0x016D, 0x0350, -0x0623,
            0x0BCD, -0x1780, 0x6794, 0x234C, -0x0A78, 0x0400, -0x010A, 0x0009, 0x0034, -0x0054,
            0x0041, -0x0022, 0x000A, -0x0001, 0x0, 0x0001, 0x0, 0x0, 0x0,
        ],
        [
            0x0002, -0x0008, 0x0010, -0x0023, 0x002B, 0x001A, -0x00EB, 0x027B, -0x0548, 0x0AFA,
            -0x16FA, 0x53E0, 0x3C07, -0x1249, 0x080E, -0x0347, 0x015B, -0x0044, -0x0017, 0x0046,
            -0x0023, 0x0011, -0x0005, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
        ],
        [
            -0x0005, 0x0011, -0x0023, 0x0046, -0x0017, -0x0044, 0x015B, -0x0347, 0x080E, -0x1249,
            0x3C07, 0x53E0, -0x16FA, 0x0AFA, -0x0548, 0x027B, -0x00EB, 0x001A, 0x002B, -0x0023,
            0x0010, -0x0008, 0x0002, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
        ],
    ];
    let table = &TAPS[table];
    let mut sum = 0i32;
    for i in 0..29 {
        sum += (ring[(p.wrapping_sub(i)) & 31] as i32) * (table[i] as i32) >> 15;
    }
    sum.clamp(-32768, 32767) as i16
}

#[inline]
fn xa_interp18900(ring: &[i16; 32], table: usize, p: usize) -> i16 {
    const TAPS: [[i16; 25]; 7] = [
        [
            0x0, -0x5, 0x11, -0x23, 0x46, -0x17, -0x44, 0x15b, -0x347, 0x80e, -0x1249, 0x3c07,
            0x53e0, -0x16fa, 0xafa, -0x548, 0x27b, -0xeb, 0x1a, 0x2b, -0x23, 0x10, -0x8, 0x2, 0x0,
        ],
        [
            0x0, -0x2, 0xa, -0x22, 0x41, -0x54, 0x34, 0x9, -0x10a, 0x400, -0xa78, 0x234c, 0x6794,
            -0x1780, 0xbcd, -0x623, 0x350, -0x16d, 0x6b, 0xa, -0x10, 0x11, -0x8, 0x3, -0x1,
        ],
        [
            -0x2, 0x0, 0x3, -0x13, 0x3c, -0x4b, 0xa2, -0xe3, 0x132, -0x43, -0x267, 0xc9d, 0x74bb,
            -0x11b4, 0x9b8, -0x5bf, 0x372, -0x1a8, 0xa6, -0x1b, 0x5, 0x6, -0x8, 0x3, -0x1,
        ],
        [
            -0x1, 0x3, -0x2, -0x5, 0x1f, -0x4a, 0xb3, -0x192, 0x2b1, -0x39e, 0x4f8, -0x5a6, 0x7939,
            -0x5a6, 0x4f8, -0x39e, 0x2b1, -0x192, 0xb3, -0x4a, 0x1f, -0x5, -0x2, 0x3, -0x1,
        ],
        [
            -0x1, 0x3, -0x8, 0x6, 0x5, -0x1b, 0xa6, -0x1a8, 0x372, -0x5bf, 0x9b8, -0x11b4,
            0x74bb, 0xc9d, -0x267, -0x43, 0x132, -0xe3, 0xa2, -0x4b, 0x3c, -0x13, 0x3, 0x0, -0x2,
        ],
        [
            -0x1, 0x3, -0x8, 0x11, -0x10, 0xa, 0x6b, -0x16d, 0x350, -0x623, 0xbcd, -0x1780, 0x6794,
            0x234c, -0xa78, 0x400, -0x10a, 0x9, 0x34, -0x54, 0x41, -0x22, 0xa, -0x2, 0x0,
        ],
        [
            0x0, 0x2, -0x8, 0x10, -0x23, 0x2b, 0x1a, -0xeb, 0x27b, -0x548, 0xafa, -0x16fa, 0x53e0,
            0x3c07, -0x1249, 0x80e, -0x347, 0x15b, -0x44, -0x17, 0x46, -0x23, 0x11, -0x5, 0x0,
        ],
    ];
    let table = &TAPS[table];
    let mut sum = 0i32;
    for i in 0..25 {
        sum += (ring[p.wrapping_add(i).wrapping_sub(25) & 31] as i32) * (table[i] as i32);
    }
    (sum >> 15).clamp(-32768, 32767) as i16
}
