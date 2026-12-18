//! GTE (Geometry Transformation Engine, COP2) - implementacao suficiente para o
//! jogo (RTPS/RTPT, NCLIP, AVSZ, MVMVA e comandos de cor). Baseado nas formulas
//! do psx-spx e na implementacao do DuckStation.
//!
//! O CPU antes tratava COP2 como no-op. Isso quebrava qualquer sprite escalado do
//! libgs (GsSortSprite usa o GTE para projetar os 4 cantos), o que impedia os
//! cartoes vizinhos do carrossel de aparecerem.

#[derive(Debug, Clone)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Gte {
    pub dr: [u32; 32],
    pub cr: [u32; 32],
}

#[inline]
fn s16(v: u32) -> i32 {
    (v as u16) as i16 as i32
}
#[inline]
fn hi16(v: u32) -> i32 {
    (v >> 16) as u16 as i16 as i32
}
#[inline]
fn z16(v: u32) -> i32 {
    (v & 0xFFFF) as i32
}

impl Gte {
    pub fn new() -> Self {
        Self {
            dr: [0; 32],
            cr: [0; 32],
        }
    }

    pub fn reset(&mut self) {
        self.dr = [0; 32];
        self.cr = [0; 32];
    }

    // ---- vetores / matrizes -------------------------------------------------

    fn vx(&self, n: usize) -> i32 {
        s16(self.dr[n * 2])
    }
    fn vy(&self, n: usize) -> i32 {
        hi16(self.dr[n * 2])
    }
    fn vz(&self, n: usize) -> i32 {
        s16(self.dr[n * 2 + 1])
    }
    fn ir(&self, n: usize) -> i32 {
        self.dr[8 + n] as i32
    }
    fn mac(&self, n: usize) -> i64 {
        self.dr[24 + n] as i32 as i64
    }
    fn set_mac_ir(&mut self, n: usize, value: i64, shift: u32, lm: bool) {
        let v = value >> shift;
        self.dr[24 + n] = v as i32 as u32;
        let lo = if lm { 0 } else { -0x8000 };
        let ir = v.clamp(lo, 0x7FFF) as i32;
        self.dr[8 + n] = ir as u32;
    }
    fn set_ir(&mut self, n: usize, value: i32, lm: bool) {
        let lo = if lm { 0 } else { -0x8000 };
        self.dr[8 + n] = value.clamp(lo, 0x7FFF) as u32;
    }

    /// Matriz 3x3 do par de palavras em cr[base..base+5].
    fn matrix(&self, base: usize) -> [[i32; 3]; 3] {
        let w0 = self.cr[base];
        let w1 = self.cr[base + 1];
        let w2 = self.cr[base + 2];
        let w3 = self.cr[base + 3];
        let w4 = self.cr[base + 4];
        [
            [s16(w0), hi16(w0), s16(w1)],
            [hi16(w1), s16(w2), hi16(w2)],
            [s16(w3), hi16(w3), s16(w4)],
        ]
    }

    fn tr(&self) -> [i32; 3] {
        [self.cr[5] as i32, self.cr[6] as i32, self.cr[7] as i32]
    }
    fn bk(&self) -> [i32; 3] {
        [self.cr[13] as i32, self.cr[14] as i32, self.cr[15] as i32]
    }
    fn fc(&self) -> [i32; 3] {
        [self.cr[21] as i32, self.cr[22] as i32, self.cr[23] as i32]
    }
    fn ofx(&self) -> i64 {
        self.cr[24] as i32 as i64
    }
    fn ofy(&self) -> i64 {
        self.cr[25] as i32 as i64
    }
    fn h(&self) -> i64 {
        (self.cr[26] & 0xFFFF) as i64
    }
    fn dqa(&self) -> i64 {
        self.cr[27] as u16 as i16 as i64
    }
    fn dqb(&self) -> i64 {
        self.cr[28] as i32 as i64
    }
    fn zsf3(&self) -> i64 {
        self.cr[29] as u16 as i16 as i64
    }
    fn zsf4(&self) -> i64 {
        self.cr[30] as u16 as i16 as i64
    }
    fn h_unused(&self) {}

    // ---- registradores -------------------------------------------------------

    pub fn read_data(&self, index: u32) -> u32 {
        match index {
            15 => self.dr[14], // SXYP -> SXY2
            28 | 29 => {
                let r = (self.ir(1) >> 7).clamp(0, 0x1F) as u32;
                let g = (self.ir(2) >> 7).clamp(0, 0x1F) as u32;
                let b = (self.ir(3) >> 7).clamp(0, 0x1F) as u32;
                r | (g << 5) | (b << 10)
            }
            _ => self.dr[(index & 31) as usize],
        }
    }

    pub fn write_data(&mut self, index: u32, value: u32) {
        let i = (index & 31) as usize;
        match i {
            1 | 3 | 5 | 8 | 9 | 10 | 11 => self.dr[i] = z16(value) as i16 as i32 as u32,
            7 | 16 | 17 | 18 | 19 => self.dr[i] = z16(value) as u32,
            15 => {
                self.dr[12] = self.dr[13];
                self.dr[13] = self.dr[14];
                self.dr[14] = value;
            }
            28 => {
                let v = value & 0x7FFF;
                self.dr[9] = (((v & 0x1F) * 0x80) as u16 as i16 as i32) as u32;
                self.dr[10] = ((((v >> 5) & 0x1F) * 0x80) as u16 as i16 as i32) as u32;
                self.dr[11] = ((((v >> 10) & 0x1F) * 0x80) as u16 as i16 as i32) as u32;
            }
            30 => {
                let x = value;
                let lz = if x & 0x8000_0000 != 0 {
                    (!x).leading_zeros()
                } else {
                    x.leading_zeros()
                };
                self.dr[31] = lz;
            }
            29 | 31 => {}
            _ => self.dr[i] = value,
        }
    }

    pub fn read_ctrl(&self, index: u32) -> u32 {
        self.cr[(index & 31) as usize]
    }

    pub fn write_ctrl(&mut self, index: u32, value: u32) {
        let i = (index & 31) as usize;
        match i {
            4 | 12 | 20 | 26 | 27 | 29 | 30 => self.cr[i] = z16(value) as i16 as i32 as u32,
            31 => self.cr[31] = value & 0x7FFF_F000,
            _ => self.cr[i] = value,
        }
    }

    // ---- helpers de saida ----------------------------------------------------

    fn push_sz(&mut self, value: i32) {
        let v = value.clamp(0, 0xFFFF) as u32;
        self.dr[16] = self.dr[17];
        self.dr[17] = self.dr[18];
        self.dr[18] = self.dr[19];
        self.dr[19] = v;
    }

    fn push_sxy(&mut self, x: i32, y: i32) {
        let x = x.clamp(-1024, 1023) as u32;
        let y = y.clamp(-1024, 1023) as u32;
        self.dr[12] = self.dr[13];
        self.dr[13] = self.dr[14];
        self.dr[14] = (x & 0xFFFF) | (y << 16);
    }

    fn push_rgb_from_mac(&mut self) {
        let r = ((self.mac(1) >> 4).clamp(0, 0xFF)) as u32;
        let g = ((self.mac(2) >> 4).clamp(0, 0xFF)) as u32;
        let b = ((self.mac(3) >> 4).clamp(0, 0xFF)) as u32;
        let code = self.dr[6] >> 24;
        self.dr[20] = self.dr[21];
        self.dr[21] = self.dr[22];
        self.dr[22] = r | (g << 8) | (b << 16) | (code << 24);
    }

    fn set_otz(&mut self, value: i32) {
        self.dr[7] = value.clamp(0, 0xFFFF) as u32;
    }

    // ---- comandos ------------------------------------------------------------

    pub fn execute(&mut self, ins: u32) {
        let command = ins & 0x3F;
        let shift = if ins & 0x8_0000 != 0 { 12 } else { 0 };
        let lm = ins & 0x4_0000 != 0;
        self.cr[31] = 0;
        match command {
            0x00 | 0x01 => {
                self.rtps(0, shift, lm, true);
            }
            0x30 => {
                self.rtps(0, shift, lm, false);
                self.rtps(1, shift, lm, false);
                self.rtps(2, shift, lm, true);
            }
            0x06 => self.nclip(),
            0x2D => self.avsz3(),
            0x2E => self.avsz4(),
            0x12 => self.mvmva(ins, shift, lm),
            0x28 => self.sqr(shift, lm),
            0x0C => self.op(shift, lm),
            0x1E => self.ncs(0, shift, lm),
            0x20 => {
                self.ncs(0, shift, lm);
                self.ncs(1, shift, lm);
                self.ncs(2, shift, lm);
            }
            0x1B => self.nccs(0, shift, lm),
            0x3F => {
                self.nccs(0, shift, lm);
                self.nccs(1, shift, lm);
                self.nccs(2, shift, lm);
            }
            0x13 => self.ncds(0, shift, lm),
            0x16 => {
                self.ncds(0, shift, lm);
                self.ncds(1, shift, lm);
                self.ncds(2, shift, lm);
            }
            0x1C => self.cc(shift, lm),
            0x14 => self.cdp(shift, lm),
            0x10 => self.dpcs(shift, lm),
            0x2A => {
                self.dpcs_from(self.dr[20], shift, lm);
                self.dpcs_from(self.dr[21], shift, lm);
                self.dpcs_from(self.dr[22], shift, lm);
            }
            0x29 | 0x1A => self.dcpl(shift, lm),
            0x11 => self.intpl(shift, lm),
            0x3E => self.gpl(shift, lm),
            0x3D => self.gpf(shift, lm),
            _ => {}
        }
    }

    fn rtps(&mut self, n: usize, shift: u32, lm: bool, last: bool) {
        let m = self.matrix(0);
        let t = self.tr();
        let vx = self.vx(n);
        let vy = self.vy(n);
        let vz = self.vz(n);
        let x = (t[0] as i64) * 4096 + (m[0][0] as i64) * vx as i64 + (m[0][1] as i64) * vy as i64 + (m[0][2] as i64) * vz as i64;
        let y = (t[1] as i64) * 4096 + (m[1][0] as i64) * vx as i64 + (m[1][1] as i64) * vy as i64 + (m[1][2] as i64) * vz as i64;
        let z = (t[2] as i64) * 4096 + (m[2][0] as i64) * vx as i64 + (m[2][1] as i64) * vy as i64 + (m[2][2] as i64) * vz as i64;

        self.dr[25] = (x >> shift) as i32 as u32;
        self.dr[26] = (y >> shift) as i32 as u32;
        self.dr[27] = (z >> shift) as i32 as u32;
        self.set_ir(1, (x >> shift) as i32, lm);
        self.set_ir(2, (y >> shift) as i32, lm);
        // IR3 e saturado sempre como lm=0.
        self.set_ir(3, (z >> 12) as i32, false);
        self.dr[11] = ((z >> shift) as i32).clamp(-0x8000, 0x7FFF) as u32;

        let sz3 = (z >> 12).clamp(0, 0xFFFF) as i32;
        self.push_sz(sz3);

        let h = self.h();
        let result = if sz3 > 0 {
            (((h * 0x20000) / sz3 as i64) + 1) / 2
        } else {
            0x1FFFF
        }
        .min(0x1FFFF);
        let sx = result * self.ir(1) as i64 + self.ofx();
        let sy = result * self.ir(2) as i64 + self.ofy();
        self.push_sxy((sx >> 16) as i32, (sy >> 16) as i32);

        if last {
            let sz = result * self.dqa() + self.dqb();
            self.dr[24] = (sz >> 0) as i32 as u32;
            self.dr[8] = ((sz >> 12).clamp(0, 0x1000)) as u32;
        }
    }

    fn nclip(&mut self) {
        let x0 = s16(self.dr[12]);
        let y0 = hi16(self.dr[12]);
        let x1 = s16(self.dr[13]);
        let y1 = hi16(self.dr[13]);
        let x2 = s16(self.dr[14]);
        let y2 = hi16(self.dr[14]);
        let mac0 = x0 as i64 * (y1 - y2) as i64 + x1 as i64 * (y2 - y0) as i64 + x2 as i64 * (y0 - y1) as i64;
        self.dr[24] = mac0 as i32 as u32;
    }

    fn avsz3(&mut self) {
        let sum = z16(self.dr[17]) + z16(self.dr[18]) + z16(self.dr[19]);
        let mac0 = self.zsf3() * sum as i64;
        self.dr[24] = mac0 as i32 as u32;
        self.set_otz((mac0 >> 12) as i32);
    }

    fn avsz4(&mut self) {
        let sum = z16(self.dr[16]) + z16(self.dr[17]) + z16(self.dr[18]) + z16(self.dr[19]);
        let mac0 = self.zsf4() * sum as i64;
        self.dr[24] = mac0 as i32 as u32;
        self.set_otz((mac0 >> 12) as i32);
    }

    fn mvmva(&mut self, ins: u32, shift: u32, lm: bool) {
        let mx = ((ins >> 17) & 3) as usize; // 0=RT 1=LLM 2=LCM 3=buggy
        let vsel = ((ins >> 15) & 3) as usize;
        let cv = ((ins >> 13) & 3) as usize;

        let m = if mx == 3 {
            // matriz bugada
            let r = self.dr[6] & 0xFF;
            [
                [-(r as i32) << 4, (r as i32) << 4, self.ir(0)],
                [s16(self.cr[1]), s16(self.cr[1]), s16(self.cr[1])],
                [s16(self.cr[2]), s16(self.cr[2]), s16(self.cr[2])],
            ]
        } else {
            self.matrix(mx * 8) // RT=0, LLM=8, LCM=16
        };

        let v = match vsel {
            0 => [self.vx(0), self.vy(0), self.vz(0)],
            1 => [self.vx(1), self.vy(1), self.vz(1)],
            2 => [self.vx(2), self.vy(2), self.vz(2)],
            _ => [self.ir(1), self.ir(2), self.ir(3)],
        };
        let t = match cv {
            0 => self.tr(),
            1 => self.bk(),
            2 => self.fc(),
            _ => [0, 0, 0],
        };
        let buggy = cv == 2;
        for i in 0..3 {
            let mut acc = if i < 3 { (t[i] as i64) << 12 } else { 0 };
            if buggy {
                self.dr[24 + 1 + i] = ((acc + (m[i][0] as i64) * v[0] as i64) >> shift) as i32 as u32;
                self.set_ir(1 + i, ((acc + (m[i][0] as i64) * v[0] as i64) >> shift) as i32, false);
                acc = 0;
                acc += (m[i][1] as i64) * v[1] as i64 + (m[i][2] as i64) * v[2] as i64;
                self.set_mac_ir(1 + i, acc, shift, lm);
            } else {
                acc += (m[i][0] as i64) * v[0] as i64
                    + (m[i][1] as i64) * v[1] as i64
                    + (m[i][2] as i64) * v[2] as i64;
                self.set_mac_ir(1 + i, acc, shift, lm);
            }
        }
    }

    fn sqr(&mut self, shift: u32, lm: bool) {
        for i in 1..=3 {
            let v = self.ir(i) as i64;
            let m = (v * v) >> shift;
            self.dr[24 + i] = m as i32 as u32;
            self.set_ir(i, m as i32, lm);
        }
    }

    fn op(&mut self, shift: u32, lm: bool) {
        let d1 = s16(self.cr[0]);
        let d2 = s16(self.cr[2]);
        let d3 = s16(self.cr[4]);
        let ir1 = self.ir(1) as i64;
        let ir2 = self.ir(2) as i64;
        let ir3 = self.ir(3) as i64;
        self.set_mac_ir(1, ir3 * d2 as i64 - ir2 * d3 as i64, shift, lm);
        self.set_mac_ir(2, ir1 * d3 as i64 - ir3 * d1 as i64, shift, lm);
        self.set_mac_ir(3, ir2 * d1 as i64 - ir1 * d2 as i64, shift, lm);
    }

    fn mul_mat_vec(&mut self, base: usize, t: [i32; 3], v: [i32; 3], shift: u32, lm: bool) {
        let m = self.matrix(base);
        for i in 0..3 {
            let acc = (t[i] as i64) * 4096
                + (m[i][0] as i64) * v[0] as i64
                + (m[i][1] as i64) * v[1] as i64
                + (m[i][2] as i64) * v[2] as i64;
            self.set_mac_ir(1 + i, acc, shift, lm);
        }
    }

    fn ncs(&mut self, n: usize, shift: u32, lm: bool) {
        let v = [self.vx(n), self.vy(n), self.vz(n)];
        self.mul_mat_vec(8, [0, 0, 0], v, shift, lm);
        let ir = [self.ir(1), self.ir(2), self.ir(3)];
        self.mul_mat_vec(16, self.bk(), ir, shift, lm);
        self.push_rgb_from_mac();
    }

    fn nccs(&mut self, n: usize, shift: u32, lm: bool) {
        let v = [self.vx(n), self.vy(n), self.vz(n)];
        self.mul_mat_vec(8, [0, 0, 0], v, shift, lm);
        let ir = [self.ir(1), self.ir(2), self.ir(3)];
        self.mul_mat_vec(16, self.bk(), ir, shift, lm);
        let r = (self.dr[6] & 0xFF) as i64;
        let g = ((self.dr[6] >> 8) & 0xFF) as i64;
        let b = ((self.dr[6] >> 16) & 0xFF) as i64;
        self.set_mac_ir(1, (r * self.ir(1) as i64) << 4, shift, lm);
        self.set_mac_ir(2, (g * self.ir(2) as i64) << 4, shift, lm);
        self.set_mac_ir(3, (b * self.ir(3) as i64) << 4, shift, lm);
        self.push_rgb_from_mac();
    }

    fn ncds(&mut self, n: usize, shift: u32, lm: bool) {
        let v = [self.vx(n), self.vy(n), self.vz(n)];
        self.mul_mat_vec(8, [0, 0, 0], v, shift, lm);
        let ir = [self.ir(1), self.ir(2), self.ir(3)];
        self.mul_mat_vec(16, self.bk(), ir, shift, lm);
        let r = (self.dr[6] & 0xFF) as i64;
        let g = ((self.dr[6] >> 8) & 0xFF) as i64;
        let b = ((self.dr[6] >> 16) & 0xFF) as i64;
        let in1 = (r * self.ir(1) as i64) << 4;
        let in2 = (g * self.ir(2) as i64) << 4;
        let in3 = (b * self.ir(3) as i64) << 4;
        self.interpolate(in1, in2, in3, shift, lm);
        self.push_rgb_from_mac();
    }

    fn cc(&mut self, shift: u32, lm: bool) {
        let ir = [self.ir(1), self.ir(2), self.ir(3)];
        self.mul_mat_vec(16, self.bk(), ir, shift, lm);
        let r = (self.dr[6] & 0xFF) as i64;
        let g = ((self.dr[6] >> 8) & 0xFF) as i64;
        let b = ((self.dr[6] >> 16) & 0xFF) as i64;
        self.set_mac_ir(1, (r * self.ir(1) as i64) << 4, shift, lm);
        self.set_mac_ir(2, (g * self.ir(2) as i64) << 4, shift, lm);
        self.set_mac_ir(3, (b * self.ir(3) as i64) << 4, shift, lm);
        self.push_rgb_from_mac();
    }

    fn cdp(&mut self, shift: u32, lm: bool) {
        let ir = [self.ir(1), self.ir(2), self.ir(3)];
        self.mul_mat_vec(16, self.bk(), ir, shift, lm);
        let r = (self.dr[6] & 0xFF) as i64;
        let g = ((self.dr[6] >> 8) & 0xFF) as i64;
        let b = ((self.dr[6] >> 16) & 0xFF) as i64;
        let in1 = (r * self.ir(1) as i64) << 4;
        let in2 = (g * self.ir(2) as i64) << 4;
        let in3 = (b * self.ir(3) as i64) << 4;
        self.interpolate(in1, in2, in3, shift, lm);
        self.push_rgb_from_mac();
    }

    fn interpolate(&mut self, in1: i64, in2: i64, in3: i64, shift: u32, lm: bool) {
        let fc = self.fc();
        let ir0 = self.ir(0) as i64;
        self.set_mac_ir(1, ((fc[0] as i64) << 12) - in1, shift, false);
        self.set_mac_ir(2, ((fc[1] as i64) << 12) - in2, shift, false);
        self.set_mac_ir(3, ((fc[2] as i64) << 12) - in3, shift, false);
        self.set_mac_ir(1, (self.ir(1) as i64) * ir0 + in1, shift, lm);
        self.set_mac_ir(2, (self.ir(2) as i64) * ir0 + in2, shift, lm);
        self.set_mac_ir(3, (self.ir(3) as i64) * ir0 + in3, shift, lm);
    }

    fn dpcs(&mut self, shift: u32, lm: bool) {
        let c = self.dr[6];
        self.dpcs_from(c, shift, lm);
    }

    fn dpcs_from(&mut self, c: u32, shift: u32, lm: bool) {
        self.set_mac_ir(1, ((c & 0xFF) as i64) << 16, 0, false);
        self.set_mac_ir(2, (((c >> 8) & 0xFF) as i64) << 16, 0, false);
        self.set_mac_ir(3, (((c >> 16) & 0xFF) as i64) << 16, 0, false);
        let (m1, m2, m3) = (self.mac(1), self.mac(2), self.mac(3));
        self.interpolate(m1, m2, m3, shift, lm);
        self.push_rgb_from_mac();
    }

    fn dcpl(&mut self, shift: u32, lm: bool) {
        let r = (self.dr[6] & 0xFF) as i64;
        let g = ((self.dr[6] >> 8) & 0xFF) as i64;
        let b = ((self.dr[6] >> 16) & 0xFF) as i64;
        let in1 = (r * self.ir(1) as i64) << 4;
        let in2 = (g * self.ir(2) as i64) << 4;
        let in3 = (b * self.ir(3) as i64) << 4;
        self.interpolate(in1, in2, in3, shift, lm);
        self.push_rgb_from_mac();
    }

    fn intpl(&mut self, shift: u32, lm: bool) {
        let in1 = (self.ir(1) as i64) << 12;
        let in2 = (self.ir(2) as i64) << 12;
        let in3 = (self.ir(3) as i64) << 12;
        self.interpolate(in1, in2, in3, shift, lm);
        self.push_rgb_from_mac();
    }

    fn gpl(&mut self, shift: u32, lm: bool) {
        let ir0 = self.ir(0) as i64;
        let (m1, m2, m3) = (self.mac(1), self.mac(2), self.mac(3));
        self.set_mac_ir(1, (self.ir(1) as i64) * ir0 + (m1 << shift), shift, lm);
        self.set_mac_ir(2, (self.ir(2) as i64) * ir0 + (m2 << shift), shift, lm);
        self.set_mac_ir(3, (self.ir(3) as i64) * ir0 + (m3 << shift), shift, lm);
        self.push_rgb_from_mac();
    }

    fn gpf(&mut self, shift: u32, lm: bool) {
        let ir0 = self.ir(0) as i64;
        self.set_mac_ir(1, (self.ir(1) as i64) * ir0, shift, lm);
        self.set_mac_ir(2, (self.ir(2) as i64) * ir0, shift, lm);
        self.set_mac_ir(3, (self.ir(3) as i64) * ir0, shift, lm);
        self.push_rgb_from_mac();
    }
}
