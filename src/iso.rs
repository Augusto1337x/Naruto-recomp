use byteorder::{ByteOrder, LittleEndian};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const SECTOR: u64 = 2352;
const DATA_OFF: u64 = 24;

#[derive(Clone)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct DiscFile {
    pub name: String,
    pub lba: u32,
    pub size: u32,
}

pub fn list_files(path: &str) -> Result<Vec<DiscFile>, String> {
    let mut f = File::open(path).map_err(|e| format!("abrir {}: {}", path, e))?;
    let pvd = read_sector(&mut f, 16, 2048)?;
    if pvd[0] != 1 || &pvd[1..6] != b"CD001" {
        return Err("PVD ISO9660 não encontrado".into());
    }
    let root_lba = LittleEndian::read_u32(&pvd[158..]);
    let root_size = LittleEndian::read_u32(&pvd[166..]);
    let data = read_sectors(&mut f, root_lba, root_size)?;
    let mut out = Vec::new();
    let mut off = 0usize;
    while off < data.len() {
        let rec_len = data[off] as usize;
        if rec_len == 0 {
            off = (off / 2048 + 1) * 2048;
            continue;
        }
        if off + rec_len > data.len() {
            break;
        }
        let rec = &data[off..off + rec_len];
        let lba = LittleEndian::read_u32(&rec[2..]);
        let size = LittleEndian::read_u32(&rec[10..]);
        let flags = rec[25];
        let name_len = rec[32] as usize;
        let name = String::from_utf8_lossy(&rec[33..33 + name_len]).to_string();
        if name != "\u{0}" && name != "\u{1}" && flags & 2 == 0 {
            out.push(DiscFile { name, lba, size });
        }
        off += rec_len;
    }
    Ok(out)
}

pub fn read_file(path: &str, file: &DiscFile) -> Result<Vec<u8>, String> {
    let mut f = File::open(path).map_err(|e| format!("abrir {}: {}", path, e))?;
    read_sectors(&mut f, file.lba, file.size)
}

pub fn read_lba(path: &str, lba: u32, size: u32) -> Result<Vec<u8>, String> {
    let mut f = File::open(path).map_err(|e| format!("abrir {}: {}", path, e))?;
    read_sectors(&mut f, lba, size)
}

fn read_sector(f: &mut File, lba: u32, size: usize) -> Result<Vec<u8>, String> {
    f.seek(SeekFrom::Start(lba as u64 * SECTOR + DATA_OFF))
        .map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; size];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

fn read_sectors(f: &mut File, lba: u32, size: u32) -> Result<Vec<u8>, String> {
    let sectors = (size as usize + 2047) / 2048;
    let mut out = Vec::with_capacity(sectors * 2048);
    for i in 0..sectors {
        out.extend_from_slice(&read_sector(f, lba + i as u32, 2048)?);
    }
    out.truncate(size as usize);
    Ok(out)
}

/// Carrega os arquivos pequenos do disco (SYSTEM.CNF, XASECT.BIN, etc.).
/// Os arquivos grandes (DATA.BIN/DATA2.BIN) ficam de fora para não gastar RAM.
pub fn load_small_files(path: &str, max_size: u32) -> Result<Vec<(String, Vec<u8>)>, String> {
    let files = list_files(path)?;
    let mut out = Vec::new();
    for f in files {
        if f.size <= max_size {
            let data = read_file(path, &f)?;
            let name = f.name.split(';').next().unwrap_or(&f.name).to_string();
            out.push((name, data));
        }
    }
    Ok(out)
}
