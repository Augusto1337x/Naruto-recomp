//! Memory card do PS1 em arquivo `.mcd` (imagem crua de 128 KB, o mesmo
//! formato do PCSX/ePSXe/DuckStation: da' para trocar o arquivo entre eles).
//!
//! O jogo acessa o cartao pela BIOS: `_card_info`/`_card_load` (A0:AB/AC),
//! `_card_read`/`_card_write` (B0:4F/4E) e o sistema de arquivos `bu00:`
//! (open/read/write/close/firstfile/nextfile). O resultado das operacoes chega
//! por eventos (SwCARD 0xF4000001 e HwCARD 0xF0000011) - ver `hle.rs`.
//!
//! Layout do cartao (psx-spx): 16 blocos de 8 KB, 64 frames de 128 bytes por
//! bloco. Bloco 0 = diretorio: frame 0 "MC", frames 1..15 = uma entrada por
//! bloco de dados (estado 0x51 primeiro, 0x52 meio, 0x53 ultimo, 0xA0 livre;
//! tamanho, proximo bloco, nome), frames 16..35 = setores ruins, 63 = teste.

use std::path::PathBuf;

pub const TAMANHO: usize = 128 * 1024;
const FRAME: usize = 128;
const BLOCO: usize = 8192;

pub struct Cartao {
    pub caminho: PathBuf,
    pub dados: Vec<u8>,
}

/// Arquivo aberto em `bu00:`/`bu10:`.
pub struct Aberto {
    pub slot: usize,
    pub blocos: Vec<usize>,
    pub tamanho: usize,
    pub pos: usize,
}

fn checksum(frame: &[u8]) -> u8 {
    frame[..FRAME - 1].iter().fold(0u8, |a, &b| a ^ b)
}

impl Cartao {
    /// Cartao novo ja' formatado (igual ao "formatar" da BIOS).
    pub fn formatado(caminho: PathBuf) -> Self {
        let mut d = vec![0u8; TAMANHO];
        d[0] = b'M';
        d[1] = b'C';
        d[FRAME - 1] = checksum(&d[..FRAME]);
        for i in 1..16 {
            let f = &mut d[i * FRAME..(i + 1) * FRAME];
            f[0] = 0xA0;
            f[8] = 0xFF;
            f[9] = 0xFF;
            f[FRAME - 1] = checksum(f);
        }
        for i in 16..36 {
            let f = &mut d[i * FRAME..(i + 1) * FRAME];
            f[0..4].copy_from_slice(&[0xFF; 4]);
            f[8] = 0xFF;
            f[9] = 0xFF;
            f[FRAME - 1] = checksum(f);
        }
        let f0: Vec<u8> = d[..FRAME].to_vec();
        d[63 * FRAME..64 * FRAME].copy_from_slice(&f0);
        Cartao { caminho, dados: d }
    }

    /// Le o `.mcd` do disco; se nao existir, cria um formatado.
    /// Aceita tambem imagens com cabecalho de 64 bytes (formato .gme/.vgs
    /// nao; so' o ".mcd/.mcr" cru e o do DexDrive com 3904 bytes de cabecalho).
    pub fn abrir(caminho: PathBuf) -> Self {
        match std::fs::read(&caminho) {
            Ok(b) if b.len() == TAMANHO => Cartao { caminho, dados: b },
            Ok(b) if b.len() == TAMANHO + 3904 => Cartao {
                caminho,
                dados: b[3904..].to_vec(),
            },
            Ok(b) => {
                eprintln!(
                    "[memcard] {} tem {} bytes (esperado {}): usando cartao novo",
                    caminho.display(),
                    b.len(),
                    TAMANHO
                );
                Self::formatado(caminho)
            }
            Err(_) => {
                let c = Self::formatado(caminho);
                c.salvar();
                c
            }
        }
    }

    pub fn salvar(&self) {
        if let Some(dir) = self.caminho.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Grava num temporario e renomeia: nunca deixa o cartao pela metade.
        let tmp = self.caminho.with_extension("mcd.tmp");
        if std::fs::write(&tmp, &self.dados).is_ok() {
            let _ = std::fs::rename(&tmp, &self.caminho);
        } else {
            eprintln!("[memcard] falha ao gravar {}", self.caminho.display());
        }
    }

    pub fn ler_frame(&self, n: u32) -> Option<&[u8]> {
        let n = n as usize;
        if n >= TAMANHO / FRAME {
            return None;
        }
        Some(&self.dados[n * FRAME..(n + 1) * FRAME])
    }

    pub fn gravar_frame(&mut self, n: u32, f: &[u8]) -> bool {
        let n = n as usize;
        if n >= TAMANHO / FRAME || f.len() != FRAME {
            return false;
        }
        self.dados[n * FRAME..(n + 1) * FRAME].copy_from_slice(f);
        true
    }

    fn entrada(&self, b: usize) -> &[u8] {
        &self.dados[b * FRAME..(b + 1) * FRAME]
    }

    fn entrada_mut(&mut self, b: usize) -> &mut [u8] {
        &mut self.dados[b * FRAME..(b + 1) * FRAME]
    }

    fn nome(&self, b: usize) -> String {
        let e = self.entrada(b);
        let n = &e[0x0A..0x0A + 21];
        let fim = n.iter().position(|&c| c == 0).unwrap_or(n.len());
        String::from_utf8_lossy(&n[..fim]).into_owned()
    }

    fn estado(&self, b: usize) -> u8 {
        self.entrada(b)[0]
    }

    fn tamanho(&self, b: usize) -> usize {
        let e = self.entrada(b);
        u32::from_le_bytes([e[4], e[5], e[6], e[7]]) as usize
    }

    fn proximo(&self, b: usize) -> u16 {
        let e = self.entrada(b);
        u16::from_le_bytes([e[8], e[9]])
    }

    /// Blocos (1..15) do arquivo que comeca em `b`.
    fn cadeia(&self, b: usize) -> Vec<usize> {
        let mut v = vec![b];
        let mut cur = b;
        for _ in 0..15 {
            let nx = self.proximo(cur);
            if nx == 0xFFFF || nx as usize >= 15 {
                break;
            }
            cur = nx as usize + 1;
            v.push(cur);
        }
        v
    }

    /// Primeiro bloco (1..15) do arquivo `nome`, se existir.
    pub fn achar(&self, nome: &str) -> Option<usize> {
        (1..16).find(|&b| self.estado(b) == 0x51 && self.nome(b) == nome)
    }

    /// Arquivos (bloco inicial) cujo nome casa com o padrao (`?` e `*`).
    pub fn listar(&self, padrao: &str) -> Vec<usize> {
        (1..16)
            .filter(|&b| self.estado(b) == 0x51 && casa(padrao.as_bytes(), self.nome(b).as_bytes()))
            .collect()
    }

    pub fn info(&self, b: usize) -> (String, usize) {
        (self.nome(b), self.tamanho(b))
    }

    pub fn livres(&self) -> usize {
        (1..16).filter(|&b| self.estado(b) & 0xF0 == 0xA0).count()
    }

    /// Cria `nome` com `nblocos` blocos (como open com O_CREAT da BIOS).
    pub fn criar(&mut self, nome: &str, nblocos: usize) -> Option<usize> {
        if self.achar(nome).is_some() || nblocos == 0 {
            return None;
        }
        let livres: Vec<usize> = (1..16).filter(|&b| self.estado(b) & 0xF0 == 0xA0).collect();
        if livres.len() < nblocos {
            return None;
        }
        let usar = &livres[..nblocos];
        for (i, &b) in usar.iter().enumerate() {
            let estado = if i == 0 {
                0x51
            } else if i + 1 == nblocos {
                0x53
            } else {
                0x52
            };
            let prox: u16 = if i + 1 < nblocos { (usar[i + 1] - 1) as u16 } else { 0xFFFF };
            let tam = if i == 0 { (nblocos * BLOCO) as u32 } else { 0 };
            let e = self.entrada_mut(b);
            e.fill(0);
            e[0] = estado;
            e[4..8].copy_from_slice(&tam.to_le_bytes());
            e[8..10].copy_from_slice(&prox.to_le_bytes());
            if i == 0 {
                let n = nome.as_bytes();
                let k = n.len().min(20);
                e[0x0A..0x0A + k].copy_from_slice(&n[..k]);
            }
            e[FRAME - 1] = checksum(e);
            // Bloco de dados novo comeca zerado.
            self.dados[b * BLOCO..(b + 1) * BLOCO].fill(0);
        }
        Some(usar[0])
    }

    /// Apaga o arquivo (estado 0x51..0x53 -> 0xA1..0xA3, como a BIOS).
    pub fn apagar(&mut self, nome: &str) -> bool {
        let Some(b) = self.achar(nome) else { return false };
        for x in self.cadeia(b) {
            let e = self.entrada_mut(x);
            e[0] = (e[0] & 0x0F) | 0xA0;
            e[FRAME - 1] = checksum(e);
        }
        true
    }

    pub fn abrir_arquivo(&self, slot: usize, b: usize) -> Aberto {
        Aberto {
            slot,
            blocos: self.cadeia(b),
            tamanho: self.tamanho(b),
            pos: 0,
        }
    }

    fn endereco(a: &Aberto, pos: usize) -> Option<usize> {
        let blk = *a.blocos.get(pos / BLOCO)?;
        Some(blk * BLOCO + pos % BLOCO)
    }

    pub fn ler(&self, a: &mut Aberto, n: usize) -> Vec<u8> {
        let n = n.min(a.tamanho.saturating_sub(a.pos));
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            match Self::endereco(a, a.pos + i) {
                Some(x) => out.push(self.dados[x]),
                None => break,
            }
        }
        a.pos += out.len();
        out
    }

    pub fn escrever(&mut self, a: &mut Aberto, buf: &[u8]) -> usize {
        let n = buf.len().min(a.tamanho.saturating_sub(a.pos));
        for (i, &v) in buf[..n].iter().enumerate() {
            if let Some(x) = Self::endereco(a, a.pos + i) {
                self.dados[x] = v;
            }
        }
        a.pos += n;
        n
    }
}

/// Casamento de nome estilo BIOS: `?` = um caractere, `*` = o resto.
fn casa(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => true,
        (Some(b'?'), Some(_)) => casa(&p[1..], &s[1..]),
        (Some(a), Some(b)) if a == b => casa(&p[1..], &s[1..]),
        _ => false,
    }
}

/// Os dois slots. Slot 1 = `memcards/cartao1.mcd` (ou `MEMCARD1`), slot 2 so'
/// existe se `MEMCARD2` apontar para um arquivo. `MEMCARD1=nenhum` tira o
/// cartao do slot 1.
#[derive(Default)]
pub struct Slots {
    pub cartoes: [Option<Cartao>; 2],
    carregado: bool,
    pub abertos: Vec<Option<Aberto>>,
    /// Estado do firstfile/nextfile: (slot, blocos encontrados, proximo indice).
    pub busca: (usize, Vec<usize>, usize),
}

impl Slots {
    pub fn garantir(&mut self) {
        if self.carregado {
            return;
        }
        self.carregado = true;
        let c1 = std::env::var("MEMCARD1").unwrap_or_else(|_| "memcards/cartao1.mcd".into());
        if c1 != "nenhum" {
            let c = Cartao::abrir(PathBuf::from(&c1));
            eprintln!("[memcard] slot 1: {} ({} blocos livres)", c1, c.livres());
            self.cartoes[0] = Some(c);
        }
        if let Ok(c2) = std::env::var("MEMCARD2") {
            if c2 != "nenhum" {
                self.cartoes[1] = Some(Cartao::abrir(PathBuf::from(&c2)));
            }
        }
    }

    /// Porta da BIOS (0x00 = slot 1, 0x10 = slot 2) -> indice.
    pub fn slot_da_porta(porta: u32) -> usize {
        if porta & 0x10 != 0 {
            1
        } else {
            0
        }
    }

    pub fn cartao(&mut self, slot: usize) -> Option<&mut Cartao> {
        self.garantir();
        self.cartoes.get_mut(slot)?.as_mut()
    }
}

/// "bu00:NOME" -> (slot, "NOME").
pub fn caminho_cartao(path: &str) -> Option<(usize, String)> {
    let p = path.trim();
    let low = p.to_ascii_lowercase();
    let resto = low.strip_prefix("bu")?;
    let (porta, _) = resto.split_once(':')?;
    let slot = if porta.starts_with('1') { 1 } else { 0 };
    let nome = &p[p.find(':')? + 1..];
    Some((slot, nome.to_string()))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn memcard_cria_grava_e_le_arquivo() {
        let mut c = Cartao::formatado(PathBuf::from("/nao/usado.mcd"));
        assert_eq!(c.livres(), 15);
        let b = c.criar("BISLPS-03553NARUTO0", 1).unwrap();
        assert_eq!(c.livres(), 14);
        assert!(c.criar("BISLPS-03553NARUTO0", 1).is_none());
        let mut a = c.abrir_arquivo(0, b);
        let dados: Vec<u8> = (0..256).map(|i| i as u8).collect();
        assert_eq!(c.escrever(&mut a, &dados), 256);
        let mut a = c.abrir_arquivo(0, b);
        assert_eq!(c.ler(&mut a, 256), dados);
        assert_eq!(c.listar("BISLPS-03553*"), vec![b]);
        assert!(c.listar("BASLUS*").is_empty());
        // Arquivo de 3 blocos encadeados.
        let b3 = c.criar("BISLPS-03553NARUTO1", 3).unwrap();
        let mut a = c.abrir_arquivo(0, b3);
        assert_eq!(a.blocos.len(), 3);
        let grande = vec![0x5A; 3 * BLOCO];
        assert_eq!(c.escrever(&mut a, &grande), 3 * BLOCO);
        assert!(c.apagar("BISLPS-03553NARUTO1"));
        assert_eq!(c.livres(), 14);
        assert_eq!(caminho_cartao("bu00:BISLPS-03553X"), Some((0, "BISLPS-03553X".into())));
        assert_eq!(caminho_cartao("bu10:*").map(|x| x.0), Some(1));
    }
}
