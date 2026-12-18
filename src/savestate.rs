//! Save state: grava/carrega o estado completo da emulacao (CPU, RAM, GPU/VRAM,
//! SPU, XA, HLE) num arquivo. So' e' chamado no topo do laco principal, fora de
//! callbacks: ali o codigo recompilado ja' terminou (cada passo roda a funcao
//! inteira) e todo o estado esta' nas estruturas, nada na pilha do Rust.
//!
//! Uso: F1 salva, F2 carrega (`savestates/slot1.state`); `LOAD_STATE=arquivo`
//! carrega na inicializacao (inclusive no modo HEADLESS/automacao).

use crate::cpu::CpuContext;
use crate::hle::Hle;
use crate::memory::Memory;
use std::io::{Read, Write};

const MAGIC: &[u8; 8] = b"NRSTATE1";
pub const DEFAULT_PATH: &str = "savestates/slot1.state";

pub fn save(path: &str, cpu: &CpuContext, mem: &Memory, hle: &Hle) -> Result<usize, String> {
    let body = bincode::serialize(&(cpu, mem, hle)).map_err(|e| format!("serializar: {}", e))?;
    if let Some(dir) = std::path::Path::new(path).parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| format!("criar {}: {}", dir.display(), e))?;
        }
    }
    let tmp = format!("{}.tmp", path);
    {
        let mut f = std::fs::File::create(&tmp).map_err(|e| format!("criar {}: {}", tmp, e))?;
        f.write_all(MAGIC).map_err(|e| e.to_string())?;
        f.write_all(&body).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("renomear: {}", e))?;
    Ok(body.len() + MAGIC.len())
}

pub fn load(path: &str, cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) -> Result<(), String> {
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|mut f| f.read_to_end(&mut data))
        .map_err(|e| format!("abrir {}: {}", path, e))?;
    if data.len() < MAGIC.len() || &data[..MAGIC.len()] != MAGIC {
        return Err(format!("{} nao e' um save state deste recomp (versao?)", path));
    }
    let (ncpu, mut nmem, mut nhle): (CpuContext, Memory, Hle) =
        bincode::deserialize(&data[MAGIC.len()..]).map_err(|e| format!("ler save state: {}", e))?;

    // O que NAO vem do save: cache do disco e caminhos desta maquina, e as
    // opcoes de diagnostico/execucao lidas das variaveis de ambiente agora.
    nhle.files = std::mem::take(&mut hle.files);
    nhle.iso_files = std::mem::take(&mut hle.iso_files);
    nhle.disc_path = hle.disc_path.clone();
    nhle.verbose = hle.verbose;
    nhle.call_read_cb = hle.call_read_cb;
    nhle.use_lifted = hle.use_lifted;
    nhle.lift_skip = std::mem::take(&mut hle.lift_skip);
    nhle.cb_all = hle.cb_all;
    nmem.gpu.keep_runtime_options(&mem.gpu);
    nmem.spu.keep_runtime_options(&mem.spu);

    *cpu = ncpu;
    *mem = nmem;
    *hle = nhle;
    Ok(())
}
