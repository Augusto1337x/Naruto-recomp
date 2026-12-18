mod cdxa;
mod cpu;
mod generated;
#[cfg(test)]
mod lifter_diff;
#[cfg(test)]
mod generated_synth;
#[cfg(test)]
mod lifter_synth;
mod gpu;
mod savestate;
mod gte;
mod hle;
mod iso;
mod memcard;
mod memory;
mod spu;

use byteorder::{ByteOrder, LittleEndian};
use cpu::CpuContext;
use hle::Hle;
use memory::Memory;
use std::fs;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// Estado compartilhado entre o thread do jogo e a janela (macroquad).
struct Shared {
    /// Framebuffer RGBA 640x480.
    fb: Mutex<Vec<u8>>,
    /// Botoes do pad (word que o jogo le em PadRead+0x0C).
    pad: AtomicU32,
    /// Estado atual do jogo (0=TITLE, 2=MENU, ...; 0xFFFF_FFFF = boot).
    state: AtomicU32,
    /// VSync emulado atual (para automatizar START sem depender do relógio real).
    vsync: AtomicU32,
    /// Amostras estéreo entrelaçadas (i16) aguardando a placa de som.
    audio: Mutex<std::collections::VecDeque<i16>>,
    /// Pedidos de save state vindos da janela (F1 salva, F2 carrega).
    save_req: AtomicU32,
    load_req: AtomicU32,
    /// Aviso na tela: 1 salvo, 2 carregado, 3 erro ao salvar, 4 erro ao carregar.
    toast: AtomicU32,
    toast_vsync: AtomicU32,
}

const EXE_PATH: &str = "assets/SLPS_035.53";
const DISC_PATH: &str = "assets/game/Naruto - Shinobi no Sato no Jintori Gassen (Japan).bin";
const EXE_LOAD_BASE: u32 = 0x8001_0000;
const EXE_TEXT_END: u32 = 0x8006_D800;

fn load_psx_exe(path: &str, mem: &mut Memory) -> Result<CpuContext, String> {
    let data = fs::read(path).map_err(|e| format!("Erro ao abrir {}: {}", path, e))?;
    if data.len() < 0x800 || &data[0..8] != b"PS-X EXE" {
        return Err("Arquivo inválido: assinatura PS-X EXE não encontrada.".into());
    }
    let u32_at = |off: usize| LittleEndian::read_u32(&data[off..off + 4]);
    let initial_pc = u32_at(0x10);
    let initial_gp = u32_at(0x14);
    let load_addr = u32_at(0x18);
    let text_size = u32_at(0x1C) as usize;
    let memfill_addr = u32_at(0x28);
    let memfill_size = u32_at(0x2C) as usize;
    let initial_sp = u32_at(0x30);

    let payload = &data[0x800..0x800 + text_size];
    mem.load_bytes(load_addr, payload)?;
    if memfill_size > 0 {
        // A BSS já está zerada; apenas registramos.
        println!(
            "BSS: 0x{:08X}..0x{:08X} ({} bytes)",
            memfill_addr,
            memfill_addr.wrapping_add(memfill_size as u32),
            memfill_size
        );
    }

    let mut cpu = CpuContext::new(initial_pc, initial_sp);
    cpu.regs[28] = initial_gp;
    println!("PS-X EXE carregado:");
    println!("  entry        = 0x{:08X}", initial_pc);
    println!("  load address = 0x{:08X}", load_addr);
    println!("  text size    = {} bytes", text_size);
    println!("  stack        = 0x{:08X}", initial_sp);
    Ok(cpu)
}

fn run_game(max_steps: u64, shared: Option<Arc<Shared>>) {
    env_logger::init();
    let mut mem = Memory::new();
    mem.spu.debug_events = std::env::var("LOG_SPU").is_ok();
    // Filtro opcional de tpage para teste: GPU_TPAGE=20D desenha so essa pagina.
    mem.gpu.tpage_filter = std::env::var("GPU_TPAGE")
        .ok()
        .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
        .unwrap_or(0xFFFF);
    // Filtro por profundidade: GPU_TEXMODE=0 (4bpp), 1 (8bpp), 2 (16bpp).
    mem.gpu.texmode_filter = std::env::var("GPU_TEXMODE")
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(-1);

    let mut cpu = match load_psx_exe(EXE_PATH, &mut mem) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}", e);
            return;
        }
    };

    let files = match iso::load_small_files(DISC_PATH, 2 * 1024 * 1024) {
        Ok(f) => {
            println!("Arquivos do disco carregados: {}", f.len());
            for (name, data) in &f {
                println!("  {:16} {:8} bytes", name, data.len());
            }
            f
        }
        Err(e) => {
            eprintln!("Aviso: não consegui ler o disco: {}", e);
            Vec::new()
        }
    };
    let iso_files = iso::list_files(DISC_PATH).unwrap_or_else(|e| {
        eprintln!("Aviso: não consegui listar o ISO: {}", e);
        Vec::new()
    });
    // Pré-carrega o primeiro módulo de DATA.BIN (tabela de arquivos) em 0x800AD450.
    if let Ok(module) = iso::read_lba(DISC_PATH, 212, 0x2F44) {
        let _ = mem.load_bytes(0x800A_D450, &module);
        println!("Módulo bootstrap carregado em 0x800AD450 ({} bytes)", module.len());
    }
    let mut hle = Hle::new(files, iso_files, DISC_PATH.to_string());

    println!("\nExecutando até {} instruções...\n", max_steps);
    let t_start = std::time::Instant::now();
    // --- modo janela: framebuffer compartilhado + pad do teclado ---
    let mut fb_buf = vec![0u8; 640 * 480 * 4];
    let mut last_vsync = hle.vsync;
    let mut vb_steps_left: u32 = 0;
    let log_keys = std::env::var("LOG_KEYS").is_ok();
    let mut last_keys = [0u32; 4];
    let has_window = shared.is_some();
    // LUT 5-bit -> RGBA (evita a conta por pixel a cada frame).
    let mut lut = vec![[0u8; 4]; 65536];
    let mut next_tick = std::time::Instant::now();
    let mut last_audio = std::time::Instant::now();
    let mut audio_acc: f64 = 0.0;
    // Diagnostico de FPS (Fase 1.1): LOG_FPS=1 imprime a cada 60 vsyncs.
    let log_fps = std::env::var("LOG_FPS").is_ok();
    let mut fps_vsync = 0u32;
    let mut fps_t = std::time::Instant::now();
    // Diagnostico de audio do SPU (BGM/SE): LOG_SPU=1.
    let log_spu = std::env::var("LOG_SPU").is_ok();
    let mut spu_peak_max = 0i32;
    let mut spu_active_max = 0usize;
    // DUMP_WAV=1: grava PCM cru (i16 LE, estéreo 44100) do SPU puro e do mix
    // final em analysis/audio_spu.pcm e analysis/audio_mix.pcm.
    let dump_wav = std::env::var("DUMP_WAV").is_ok();
    let mut wav_spu_file: Option<std::fs::File> = if dump_wav {
        std::fs::File::create("analysis/audio_spu.pcm").ok()
    } else {
        None
    };
    let mut wav_mix_file: Option<std::fs::File> = if dump_wav {
        std::fs::File::create("analysis/audio_mix.pcm").ok()
    } else {
        None
    };
    let wav_limit: usize = std::env::var("DUMP_WAV_SECS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(45)
        * 44100
        * 2;
    let mut wav_samples: usize = 0;
    let log_disp = std::env::var("LOG_DISP").is_ok();
    let log_flicker = std::env::var("LOG_FLICKER").is_ok();
    let mut flick_hist: Vec<(u32, f64, (u32, u32, u32, u32))> = Vec::new();
    let mut flick_fbs: Vec<Vec<u8>> = Vec::new();
    let mut flick_saved = 0u32;
    let dump_state3 = std::env::var("DUMP_STATE3").is_ok();
    let log_heap = std::env::var("LOG_HEAP").is_ok();
    let log_area = std::env::var("LOG_DRAWAREA").is_ok();
    // LOG_VBHIST=1: histograma de callbacks de VBlank por frame.
    let log_vbhist = std::env::var("LOG_VBHIST").is_ok();
    let log_vozes = std::env::var("LOG_VOZES").is_ok();
    let mut vb_last0: u64 = 0;
    let mut vb_last1: u64 = 0;
    let mut vb_hist0 = [0u64; 9];
    let mut vb_hist1 = [0u64; 9];
    let mut vb_frames: u64 = 0;
    let mut last_area = mem.gpu.draw_area;
    let mut last_addr_off = mem.gpu.draw_offset;
    let log_pad = std::env::var("LOG_PAD").is_ok();
    let mut pad_ret_pending = 0u32;
    let mut pad_ret_armed = false;
    let mut pad_ret_name = "";
    let force_state: u32 = std::env::var("FORCE_STATE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut last_disp_vs = 0u32;
    // Diagnostico de som (Fase 1.2): LOG_SND=1 conta execucoes de 0x80047920,
    // observa escritas em 0x8007CBA4 e mudancas na tabela 0x80066E5C.
    let log_snd = std::env::var("LOG_SND").is_ok();
    let mut snd_cb_hits: u64 = 0;
    let mut snd_tick_hits: u64 = 0;   // 0x8002E458 (update de VBlank do jogo)
    let mut snd_flag_rd: u64 = 0;     // 0x800465C8 (le/limpa 0x8006CBA4)
    let mut snd_disp_hits: u64 = 0;   // 0x800461E8 (PadGetState)
    let mut snd_vt_hits: u64 = 0;     // 0x80046DBC (PDTAPRES: pad, nao som)
    let mut snd_upd_hits: u64 = 0;    // 0x8002E458 viu o flag setado
    // APIs reais de som/SEQ (simbolos do PsyQ em analysis/ghidra_out).
    let mut seq_ssinit: u64 = 0;      // _SsInit 0x800498F8
    let mut seq_start: u64 = 0;       // SsStart 0x8004D6E8
    let mut seq_open: u64 = 0;        // SsSeqOpen 0x8004AA18
    let mut seq_play: u64 = 0;        // SsSeqPlay 0x8004CE78
    let mut seq_tick: u64 = 0;        // SsSeqCalledTbyT 0x8004D938
    let mut seq_tickmode: u64 = 0;    // SsSetTickMode 0x8004EAD8
    let mut seq_vab: u64 = 0;         // SsVabOpenHeadSticky 0x80054598
    let mut seq_stop: u64 = 0;        // SsSeqStop 0x8004E858
    let mut intr_cb_calls: u64 = 0;   // InterruptCallback 0x800373F8
    let mut seq_log_budget: u32 = 40;
    let mut last_snd_vt_init = mem.read_u32(0x8006_CB48);
    let mut last_sndflag = mem.read_u32(0x8006_CBA4);
    let mut snd_tbl = [0u32; 64];
    if log_snd {
        for (k, w) in snd_tbl.iter_mut().enumerate() {
            *w = mem.read_u32(0x8006_6E5C + (k as u32) * 4);
        }
    }
    // Diagnostico do sub 51 (Fase 1.3): LOG_P51=1.
    let log_p51 = std::env::var("LOG_P51").is_ok();
    let mut p51_last_vs = 0u32;
    let mut p51_ret_pending = 0u32;
    let mut p51_1078_last = 0u32;
    let mut p51_1078_init = false;
    let mut p51_dump_vs = 0u32;
    let mut p51_upd_af18c: u64 = 0;
    let mut p51_upd_c030: u64 = 0;
    let mut p51_upd_c19c: u64 = 0;
    // Armado so para ra != 0 (callbacks usam 0xDEAD0000).
    let mut p51_ret_armed = false;
    if has_window {
        for v in 0..65536usize {
            let r5 = (v as u32) & 31;
            let g5 = ((v as u32) >> 5) & 31;
            let b5 = ((v as u32) >> 10) & 31;
            lut[v] = [
                ((r5 << 3) | (r5 >> 2)) as u8,
                ((g5 << 3) | (g5 >> 2)) as u8,
                ((b5 << 3) | (b5 >> 2)) as u8,
                255,
            ];
        }
    }
    let mut stopped = false;
    let mut last_pc = cpu.pc;
    let mut last_state = u32::MAX;
    let mut saw_main_loop = false;
    let mut seeded_vram = false;
    // Linha de base para o teste diferencial: transicoes de estado + hash da VRAM
    // em frames fixos. Tudo deterministico (sem relogio real, pad zerado).
    let mut state_transitions: Vec<(u32, u64)> = Vec::new();
    // Opcodes enviados desde a entrada no estado 2 (MENU), para diagnostico.
    let mut op_base = [0u64; 256];
    let mut state2_base_set = false;
    let mut last_menu_log_vsync = 0u32;
    let mut desc_flag_log = 0u32;
    let mut desc_cb_log = 0u32;
    let mut desc_sel_log = 0u32;
    let mut carousel_log = 0u32;
    let mut item_draw_log = 0u32;
    let mut card_sort_log = 0u32;
    let mut card_spr_log = 0u32;
    let mut link_log = 0u32;
    let mut ot_log = 0u32;
    let mut font_call_log = 0u32;
    let mut font_set_log = 0u32;
    let mut glyph_log = 0u32;
    let mut f306_log = 0u32;
    let mut glyph2_log = 0u32;
    let mut st21_log = 0u32;
    let mut mainloop_log = 0u32;
    let mut adv_log = 0u32;
    let menu_log_interval: u32 = if std::env::var("PAD_SWEEP").is_ok()
        || std::env::var("LOG_KEYS").is_ok()
    {
        30
    } else {
        120
    };
    let golden_frames: Vec<u32> = std::env::var("GOLDEN_FRAMES")
        .ok()
        .map(|s| {
            s.split(',')
                .filter_map(|x| x.trim().parse().ok())
                .collect::<Vec<u32>>()
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec![600, 1200, 1256]);
    let mut golden_next = 0usize;
    let mut golden_hashes: Vec<(u32, u64, u64)> = Vec::new(); // (frame, instr, hash)
    // DUMP_FRAMES=n1,n2,... salva a area de display nesses frames (BMP).
    let dump_frames: Vec<u32> = std::env::var("DUMP_FRAMES")
        .ok()
        .map(|s| {
            s.split(',')
                .filter_map(|x| x.trim().parse().ok())
                .collect::<Vec<u32>>()
        })
        .unwrap_or_default();
    let mut dump_next = 0usize;
    // O driver de GPU do PsyQ guarda os endereços dos registradores de DMA em
    // globais que, no nosso runtime, ficaram zerados. Sem eles, o jogo escreve
    // "DMA" no endereço 0 e os uploads/texturas nunca chegam à VRAM.
    const DMA_GLOBALS: &[(u32, u32)] = &[
        (0x8007_88F0, 0x1F80_1810), // GP0 (comandos/dados de render e upload)
        (0x8007_88F4, 0x1F80_1814), // escrita GP1
        (0x8007_88F8, 0x1F80_10A0), // DMA GPU MADR
        (0x8007_88FC, 0x1F80_10A4), // DMA GPU BCR
        (0x8007_8900, 0x1F80_10A8), // DMA GPU CHCR
        (0x8007_8904, 0x1F80_10E0), // OTC MADR
        (0x8007_8908, 0x1F80_10E4), // OTC BCR
        (0x8007_890C, 0x1F80_10E8), // OTC CHCR
        (0x8007_8910, 0x1F80_10F0), // DPCR
    ];
    for &(addr, val) in DMA_GLOBALS {
        mem.write_u32(addr, val);
    }
    let mut pc_hist: std::collections::VecDeque<u32> = std::collections::VecDeque::new();
    let mut last_dest = mem.read_u32(0x8001_0498);
    let mut last_pool = mem.read_u32(0x800A_2918);
    let mut title_build: u64 = 0;
    let mut title_sort: u64 = 0;
    // Contadores das rotinas reais do libgs (endereços identificados no Ghidra).
    let mut gs_sort_bg: u64 = 0;       // 0x80042408
    let mut gs_sort_fastbg: u64 = 0;   // 0x80042C58
    let mut gs_sort_poly: u64 = 0;     // 0x80043D48
    let mut gs_sort_sprite: u64 = 0;   // 0x80043F18
    let mut gs_sort_fastspr: u64 = 0;  // 0x800448F8
    let mut gs_sort_clear: u64 = 0;    // 0x80044E90
    let mut gs_clear_ot: u64 = 0;      // 0x80045A98
    let mut gs_loadimg2: u64 = 0;      // 0x80041A40
    let mut gs_moveimg2: u64 = 0;      // 0x80041C18
    let mut gs_moveimg: u64 = 0;       // 0x8003F690
    let mut gs_gpucw: u64 = 0;         // 0x80041EA8
    let mut save_pending_since: Option<u64> = None;
    let auto_save_on = std::env::var("AUTO_SAVE").map_or(true, |v| v != "0");
    let mut auto_save_next: u32 = 1200;
    let mut auto_save_slot: u32 = 0;
    let trace_pcs: Vec<u32> = std::env::var("TRACE_PC").map(|v| v.split(',').filter_map(|t| u32::from_str_radix(t.trim().trim_start_matches("0x"), 16).ok()).collect()).unwrap_or_default();
    let trace_from: u32 = std::env::var("TRACE_FROM").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let trace_to: u32 = std::env::var("TRACE_TO").ok().and_then(|v| v.parse().ok()).unwrap_or(u32::MAX);
    let mut trace_n = 0u32;
    let watch_on = memory::ram_watch_range().is_some();
    let pc_sample_from: Option<u32> = std::env::var("PC_SAMPLE_FROM").ok().and_then(|v| v.parse().ok());
    let mut save_at: Option<(u32, String)> = std::env::var("SAVE_STATE_AT").ok().and_then(|v| {
        let mut it = v.splitn(2, ':');
        let vs: u32 = it.next()?.trim().parse().ok()?;
        Some((vs, it.next().unwrap_or(savestate::DEFAULT_PATH).to_string()))
    });
    if let Ok(p) = std::env::var("LOAD_STATE") {
        match savestate::load(&p, &mut cpu, &mut mem, &mut hle) {
            Ok(()) => {
                last_vsync = hle.vsync;
                println!("[savestate] carregado {} (vsync={} pc=0x{:08X})", p, hle.vsync, cpu.pc);
            }
            Err(e) => println!("[savestate] ERRO ao carregar: {}", e),
        }
    }
    for i in 0..max_steps {
        // SAVE_STATE_AT=vsync[:arquivo]: salva automaticamente (automacao).
        if save_at.as_ref().map_or(false, |(v, _)| hle.vsync >= *v) && hle.cb_depth == 0 && hle.vblank_queue.is_empty() {
            let (_, p) = save_at.take().unwrap();
            match savestate::save(&p, &cpu, &mem, &hle) {
                Ok(n) => println!("[savestate] salvo em {} ({} KB, vsync={})", p, n / 1024, hle.vsync),
                Err(e) => println!("[savestate] ERRO ao salvar: {}", e),
            }
        }
        // Save state no topo do laco (o codigo recompilado ja' terminou o passo).
        // Prefere fora de callback; se o jogo estiver preso dentro de um, salva
        // assim mesmo depois de ~20M instrucoes (arquivo marcado "_travado").
        if let Some(sh) = &shared {
            let idle = hle.cb_depth == 0 && hle.vblank_queue.is_empty();
            if sh.save_req.load(Ordering::Relaxed) != 0 {
                let since = *save_pending_since.get_or_insert(i);
                let forced = !idle && i - since > 20_000_000;
                if idle || forced {
                    sh.save_req.store(0, Ordering::Relaxed);
                    save_pending_since = None;
                    let path = format!(
                        "savestates/estado_{:06}{}.state",
                        hle.vsync,
                        if forced { "_travado" } else { "" }
                    );
                    let res = savestate::save(&path, &cpu, &mem, &hle)
                        .and_then(|n| savestate::save(savestate::DEFAULT_PATH, &cpu, &mem, &hle).map(|_| n));
                    match res {
                        Ok(n) => {
                            println!("[savestate] salvo em {} ({} KB, vsync={}, pc=0x{:08X}, cb_depth={})", path, n / 1024, hle.vsync, cpu.pc, hle.cb_depth);
                            sh.toast.store(1, Ordering::Relaxed);
                            sh.toast_vsync.store(hle.vsync, Ordering::Relaxed);
                        }
                        Err(e) => {
                            println!("[savestate] ERRO ao salvar: {}", e);
                            sh.toast.store(3, Ordering::Relaxed);
                        }
                    }
                }
            }
            // Save automatico em rodizio: a cada 1200 vsyncs (~20 s) grava
            // savestates/auto_N.state (N = 0..5), para sempre haver um estado
            // recente quando um bug aparece. AUTO_SAVE=0 desliga.
            if idle && auto_save_on && (hle.vsync >= auto_save_next || auto_save_next > hle.vsync + 1200) {
                auto_save_next = hle.vsync + 1200;
                let path = format!("savestates/auto_{}.state", auto_save_slot % 6);
                auto_save_slot += 1;
                if let Err(e) = savestate::save(&path, &cpu, &mem, &hle) {
                    println!("[savestate] ERRO no save automatico: {}", e);
                }
            }
            if idle && sh.load_req.swap(0, Ordering::Relaxed) != 0 {
                match savestate::load(savestate::DEFAULT_PATH, &mut cpu, &mut mem, &mut hle) {
                    Ok(()) => {
                        last_vsync = hle.vsync;
                        println!("[savestate] carregado {} (vsync={})", savestate::DEFAULT_PATH, hle.vsync);
                        sh.toast.store(2, Ordering::Relaxed);
                        sh.toast_vsync.store(hle.vsync, Ordering::Relaxed);
                    }
                    Err(e) => {
                        println!("[savestate] ERRO ao carregar: {}", e);
                        sh.toast.store(4, Ordering::Relaxed);
                    }
                }
            }
        }
        // TRACE_PC=hex,hex TRACE_FROM/TRACE_TO=vsync: loga argumentos e 8 words
        // em a0 a cada vez que o PC passa por um desses enderecos.
        if !trace_pcs.is_empty() && hle.vsync >= trace_from && hle.vsync <= trace_to && trace_pcs.contains(&cpu.pc) && trace_n < 400 {
            trace_n += 1;
            let a0 = cpu.regs[4];
            let words: Vec<String> = (0..8).map(|k| format!("{:08X}", mem.read_u32(a0.wrapping_add(4 * k)))).collect();
            println!(
                "[tpc] vs={} pc=0x{:08X} ra=0x{:08X} a0=0x{:08X} a1=0x{:08X} a2=0x{:08X} a3=0x{:08X} [a0]: {}",
                hle.vsync, cpu.pc, cpu.regs[31], a0, cpu.regs[5], cpu.regs[6], cpu.regs[7], words.join(" ")
            );
        }
        // PC_SAMPLE_FROM=vsync: amostra o PC a cada 997 instrucoes (onde o jogo
        // passa o tempo quando "trava" sem crashar).
        if pc_sample_from.map_or(false, |v| hle.vsync >= v) && i % 997 == 0 {
            println!("[pcs] {:08X} {:08X}", cpu.pc, cpu.read_reg(31));
        }
        if watch_on {
            memory::CUR_PC.store(cpu.pc, Ordering::Relaxed);
        }
        last_pc = cpu.pc;
        if pc_hist.len() >= 48 {
            pc_hist.pop_front();
        }
        pc_hist.push_back(cpu.pc);
        if i > 0 && i % 100_000 == 0 {
            // Reafirma os ponteiros do driver caso o boot os tenha zerado.
            for &(addr, val) in DMA_GLOBALS {
                mem.write_u32(addr, val);
            }
        }
        {
            let p = mem.read_u32(0x800A_2918);
            if p != last_pool {
                println!(
                    "[pool] 0x800A2918: 0x{:08X} -> 0x{:08X} @ instr {} pc=0x{:08X}",
                    last_pool, p, i, cpu.pc
                );
                last_pool = p;
            }
        }
        if i > 1_000_000 {
            let d = mem.read_u32(0x8001_0498);
            if d != last_dest {
                println!(
                    "[dest] 0x80010498: 0x{:08X} -> 0x{:08X} @ instr {} pc=0x{:08X}",
                    last_dest, d, i, cpu.pc
                );
                last_dest = d;
            }
        }
        if cpu.pc == 0x8001_17A4 {
            if !saw_main_loop {
                saw_main_loop = true;
                println!("[runtime] main loop 0x800117A4 atingido em {} instruções", i);
            }
            let cur = mem.read_u32(0x8006_D760);
            if cur != last_state {
                last_state = cur;
                state_transitions.push((cur, i));
                println!(
                    "[runtime] estado atual -> {} (instrução {}, {:.2}s)",
                    cur, i, t_start.elapsed().as_secs_f64()
                );
                if let Some(sh) = &shared {
                    sh.state.store(cur, Ordering::Relaxed);
                }
                if cur == 2 && !state2_base_set {
                    state2_base_set = true;
                    op_base = mem.gpu.op_count;
                    mem.gpu.debug_rect = 0;
                    mem.gpu.debug_flat = 0;
                    mem.gpu.debug_box = 0;
                    mem.gpu.debug_top = 0;
                    mem.gpu.trace_dma = true;
                    println!("[opcount2] base resetada no estado 2 (trace de sprites ligado)");
                }
                if cur == 0 && !seeded_vram {
                    seeded_vram = true;
                    // O jogo agora sobe atlas/paleta sozinho (callback de leitura do CD
                    // + SWL/SWR corretos), entao o seed do PCSX nao e' mais necessario e
                    // na verdade ATRAPALHA: ele sobrescreve a VRAM que o jogo acabou de
                    // carregar. Use SEED_VRAM=1 para restaurar o seed.
                    if std::env::var("SEED_VRAM").is_ok() {
                        if let Ok(bytes) =
                            std::fs::read("analysis/runtime_dumps/pcsx_vram_title16.bin")
                        {
                            if bytes.len() >= 1024 * 512 * 2 {
                                for k in 0..1024 * 512 {
                                    mem.gpu.vram[k] =
                                        u16::from_le_bytes([bytes[k * 2], bytes[k * 2 + 1]]);
                                }
                                println!("[runtime] VRAM semeada com dump do PCSX (1024x512)");
                            }
                        }
                    } else {
                        println!("[runtime] VRAM mantida como o jogo carregou (sem seed)");
                    }
                    // Escreve a paleta (256 cores, TIM2 row1 do file 59) nas CLUTs do titulo.
                    // DESATIVADO por padrao: o seed do PCSX ja tem as CLUTs reais; sobrescrever
                    // com a row1 pode corromper as paletas. Use USE_ROW1_PALETTE=1 para ativar.
                    if std::env::var("USE_ROW1_PALETTE").is_ok() {
                    if let Ok(pal) = std::fs::read("analysis/runtime_dumps/palette_row1.bin") {
                        if pal.len() >= 512 {
                            let locs = [(0u32, 510u32), (0, 508), (0, 509), (16, 510), (0, 240)];
                            for (x0, y0) in locs {
                                for k in 0..256u32 {
                                    let off = (k * 2) as usize;
                                    let v = u16::from_le_bytes([pal[off], pal[off + 1]]);
                                    let idx = ((y0 & 0x1FF) as usize) * 1024
                                        + ((x0 + k) & 0x3FF) as usize;
                                    mem.gpu.vram[idx] = v;
                                }
                            }
                            println!("[runtime] paleta row1 escrita nas 5 CLUTs");
                        }
                    }
                    } // fim USE_ROW1_PALETTE
                    // CLUTs do titulo: os TIMs 256x4 do TPK0 (4 linhas = 4 paletas).
                    // TIM2 -> (0,508) cobre y=508..511 (0x7F00/0x7F40/0x7F80/0x7F81).
                    // TIM3 -> (0,240). Por padrao quem sobe e' o jogo; MANUAL_UPLOAD=1
                    // reativa o upload manual (fallback).
                    if std::env::var("MANUAL_UPLOAD").is_ok() {
                    for (path, x0, y0, label) in [
                        ("analysis/runtime_dumps/tim2.bin", 0u32, 508u32, "TIM2"),
                        ("analysis/runtime_dumps/tim3.bin", 0u32, 240u32, "TIM3"),
                    ] {
                        if let Ok(d) = std::fs::read(path) {
                            if d.len() >= 2048 {
                                let mut px = Vec::with_capacity(256 * 4);
                                for k in 0..(256 * 4) {
                                    px.push(u16::from_le_bytes([d[k * 2], d[k * 2 + 1]]));
                                }
                                mem.gpu.upload_rect(x0, y0, 256, 4, &px);
                                println!("[runtime] {} 256x4 -> ({},{})", label, x0, y0);
                            }
                        }
                    }
                    } // fim MANUAL_UPLOAD (CLUTs)
                    // Atlas do titulo: TIM1 do TPK0 (ovl_59, LBA 483). O cabecalho TIM
                    // traz o RECT (ix,iy,iw,ih) e os dados logo depois. O TIM declara
                    // 16bpp (flag=2), mas o conteudo e um atlas 8bpp empacotado
                    // (2 pixels por word): 384 words x 508 linhas = 768x508 texels.
                    // Destino: usa o RECT do cabecalho; ATLAS_X/ATLAS_Y permitem
                    // reposicionar (o seed do PCSX mostra o atlas em x=640).
                    if std::env::var("MANUAL_UPLOAD").is_ok() {
                        if let Ok(d) = std::fs::read("analysis/overlays/ovl_59_lba_483.bin") {
                            let tim = 0x24usize;
                            let magic = u32::from_le_bytes([d[tim], d[tim + 1], d[tim + 2], d[tim + 3]]);
                            let flag = u32::from_le_bytes([d[tim + 4], d[tim + 5], d[tim + 6], d[tim + 7]]);
                            if magic == 0x10 {
                                let mut p = tim + 8;
                                if (flag >> 3) & 1 != 0 {
                                    let bs = u32::from_le_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]]) as usize;
                                    p += bs;
                                }
                                let r = |o: usize| u16::from_le_bytes([d[o], d[o + 1]]) as u32;
                                let ix = r(p + 4);
                                let iy = r(p + 6);
                                let iw = r(p + 8);
                                let ih = r(p + 10);
                                let data = p + 12;
                                let n = (iw * ih) as usize;
                                let mut words = Vec::with_capacity(n);
                                for k in 0..n {
                                    let o = data + k * 2;
                                    if o + 1 >= d.len() {
                                        break;
                                    }
                                    words.push(u16::from_le_bytes([d[o], d[o + 1]]));
                                }
                                // O cabecalho de TODOS os TIMs empacotados do jogo traz
                                // ix=iy=0 (o destino e escolhido pelo codigo). Para o atlas
                                // 8bpp o unico destino coerente com o layout e x=640:
                                // 640 + 384 words = 1024 (fim exato da VRAM), e foi o que
                                // fez a pagina 0x28C/0x28F amostrar o atlas certo.
                                let dx = std::env::var("ATLAS_X")
                                    .ok()
                                    .and_then(|v| v.parse::<u32>().ok())
                                    .unwrap_or(if ix == 0 { 640 } else { ix });
                                let dy = std::env::var("ATLAS_Y")
                                    .ok()
                                    .and_then(|v| v.parse::<u32>().ok())
                                    .unwrap_or(iy);
                                mem.gpu.upload_rect(dx, dy, iw, ih, &words);
                                println!(
                                    "[runtime] atlas TIM1 RECT=({},{},{}x{}) -> ({},{}) ({} words)",
                                    ix, iy, iw, ih, dx, dy, words.len()
                                );
                            }
                        }
                    }
                    // Limpa o framebuffer semeado (0,0)-(511,239) para ver o que o
                    // renderizador do jogo desenha de fato, sem a imagem do PCSX por baixo.
                    if std::env::var("CLEAR_FB").is_ok() {
                        for y in 0..240u32 {
                            for x in 0..512u32 {
                                let i = ((y & 0x1FF) as usize) * 1024 + (x & 0x3FF) as usize;
                                mem.gpu.vram[i] = 0;
                            }
                        }
                        println!("[runtime] framebuffer (0,0)-(512,240) limpo");
                    }
                    let env_words: Vec<u32> =
                        (0..6).map(|k| mem.read_u32(0x800A_B2C8 + k * 4)).collect();
                    println!("[runtime] env global: {:08X?}", env_words);
                    let disp = mem.gpu.display;
                    println!(
                        "[runtime] display = {:?} draw_area={:?}",
                        disp, mem.gpu.draw_area
                    );
                    let _ = mem.gpu.save_bmp("analysis/runtime_dumps/vram_seeded.bmp");
                    let _ = mem.gpu.save_vram_bmp("analysis/runtime_dumps/vram_seeded_full.bmp");
                    mem.gpu.trace_dma = true;
                }
            }
        }
        match cpu.pc {
            0x8001_1A60 => println!(
                "[trace] FUN_80011A60(next state) a0={} instr={} vsync={}",
                cpu.regs[4], i, hle.vsync
            ),
            0x8001_1FB4 => println!(
                "[trace] FUN_80011FB4(ovl-loader) a0={} instr={} vsync={}",
                cpu.regs[4], i, hle.vsync
            ),
            0x8002_DC90 => println!(
                "[trace] FUN_8002DC90(core-loader) a0={} instr={} vsync={}",
                cpu.regs[4], i, hle.vsync
            ),
            0x800B_1A78 if desc_flag_log < 10 => {
                desc_flag_log += 1;
                println!("[desc] flag +0x140 setado (vsync={})", hle.vsync);
            }
            0x800B_5AEC if desc_cb_log < 20 => {
                desc_cb_log += 1;
                println!("[desc] callback 0x800B5AEC a0=0x{:08X}", cpu.regs[4]);
            }
            0x800B_100C if desc_sel_log < 20 => {
                desc_sel_log += 1;
                println!("[desc] select key={} a1=0x{:08X}", cpu.regs[4], cpu.regs[5]);
            }
            0x800B_4084 if carousel_log < 8 => {
                carousel_log += 1;
                let a0 = cpu.regs[4];
                let cnt = mem.read_u32(a0.wrapping_add(8));
                let cmds: Vec<u32> = (0..8)
                    .map(|k| mem.read_u32(a0.wrapping_add(0xC + k * 4)))
                    .collect();
                let cx = mem.read_u16(a0.wrapping_add(0x38)) as i16;
                let cy = mem.read_u16(a0.wrapping_add(0x3A)) as i16;
                println!(
                    "[carousel] 0x800B4084 a0=0x{:08X} count={} cmds={:?} x={} y={} vsync={}",
                    a0, cnt, cmds, cx, cy, hle.vsync
                );
            }
            0x800B_4894 if hle.vsync >= 1850 && hle.vsync <= 1920 && link_log < 40 => {
                link_log += 1;
                let sp = cpu.regs[29];
                let s = sp + 0x60;
                println!(
                    "[card] build vsync={} tag=0x{:08X} xy=({},{}) wh=({},{}) pool=0x{:08X} fp=0x{:08X}",
                    hle.vsync,
                    mem.read_u32(s),
                    mem.read_u16(s.wrapping_add(4)) as i16,
                    mem.read_u16(s.wrapping_add(6)) as i16,
                    mem.read_u16(s.wrapping_add(8)),
                    mem.read_u16(s.wrapping_add(0xA)),
                    mem.read_u32(0x800A_B3E0),
                    cpu.regs[30]
                );
            }
            0x8004_3F18 if mem.read_u16(cpu.regs[4].wrapping_add(8)) == 12 && glyph_log < 8 => {
                glyph_log += 1;
                let s = cpu.regs[4];
                let ws: Vec<u32> = (0..8).map(|k| mem.read_u32(s + k * 4)).collect();
                println!(
                    "[glyph] ra=0x{:08X} spr=0x{:08X} {:08X?}",
                    cpu.regs[31], s, ws
                );
            }
            0x8004_3F18 if hle.vsync >= 1850 && hle.vsync <= 1920 && mem.read_u16(cpu.regs[4].wrapping_add(8)) == 120 && link_log < 80 => {
                link_log += 1;
                let s = cpu.regs[4];
                println!(
                    "[card] sort vsync={} sprite=0x{:08X} xy=({},{}) wh=({},{})",
                    hle.vsync, s,
                    mem.read_u16(s.wrapping_add(4)) as i16,
                    mem.read_u16(s.wrapping_add(6)) as i16,
                    mem.read_u16(s.wrapping_add(8)),
                    mem.read_u16(s.wrapping_add(0xA))
                );
            }
            0x8004_43E4 if hle.vsync >= 1850 && hle.vsync <= 1920 && link_log < 120 => {
                link_log += 1;
                println!("[card] linked vsync={} packet=0x{:08X} newpool=0x{:08X}", hle.vsync, cpu.regs[2], mem.read_u32(0x800A_B3E0));
            }
            0x8004_5A68 if hle.vsync >= 1850 && hle.vsync <= 1860 && ot_log < 8 => {
                ot_log += 1;
                let ot = cpu.regs[4];
                let head = mem.read_u32(ot.wrapping_add(0x10));
                let mut p = head;
                let mut n = 0u32;
                let mut cards = 0u32;
                let mut cmds = String::new();
                while p != 0 && (p & 0x00FF_FFFF) != 0x00FF_FFFF && n < 600 {
                    let a = 0x8000_0000 | (p & 0x1FFF_FFFF);
                    let tag = mem.read_u32(a);
                    let cmd = mem.read_u8(a.wrapping_add(7));
                    if (0x60..=0x7F).contains(&cmd)
                        && mem.read_u32(a.wrapping_add(0xC)) == 0x0050_0078
                    {
                        cards += 1;
                    }
                    if n < 16 {
                        cmds.push_str(&format!(" {:02X}", cmd));
                    }
                    n += 1;
                    p = tag & 0x00FF_FFFF;
                }
                println!(
                    "[ot] vsync={} ot=0x{:08X} head=0x{:08X} nodes={} cards={} cmds:{}",
                    hle.vsync, ot, head, n, cards, cmds
                );
                let on = mem.read_u32(ot);
                let org = mem.read_u32(ot.wrapping_add(4));
                let omin = mem.read_u32(ot.wrapping_add(8));
                let omax = mem.read_u32(ot.wrapping_add(0xC));
                let last = mem.read_u32(ot.wrapping_add(0x10));
                println!(
                    "[ot] fields n={} org=0x{:08X} min={} max={} last=0x{:08X}",
                    on, org, omin, omax, last
                );
                let z = 12i64;
                let idx = z - (omin as i64);
                if idx >= 0 && idx < (1i64 << (on & 31)) {
                    let bucket = mem.read_u32(org.wrapping_add((idx as u32) * 4));
                    let bcmd = mem.read_u8((0x8000_0000 | (bucket & 0x1FFF_FFFF)).wrapping_add(7));
                    let bwh = mem.read_u32((0x8000_0000 | (bucket & 0x1FFF_FFFF)).wrapping_add(0xC));
                    println!(
                        "[ot] bucket[{}]=0x{:08X} cmd=0x{:02X} wh=0x{:08X}",
                        idx, bucket, bcmd, bwh
                    );
                } else {
                    println!("[ot] z=12 OUT OF RANGE (n={} min={} max={})", on, omin, omax);
                }
            }
            0x800B_3288 if f306_log < 8 => {
                f306_log += 1;
                println!(
                    "[f306] DBB8(0x306) -> s0=0x{:08X} v0=0x{:08X}",
                    cpu.regs[16], cpu.regs[2]
                );
            }
            0x800B_3294 if f306_log < 16 => {
                f306_log += 1;
                println!(
                    "[f306] DF30(0x{:08X}) -> s1=0x{:08X} v0=0x{:08X}",
                    cpu.regs[16], cpu.regs[17], cpu.regs[2]
                );
            }
            0x800B_32CC if f306_log < 24 => {
                f306_log += 1;
                println!(
                    "[f306] E50C parts: s3=0x{:08X} s2=0x{:08X}",
                    cpu.regs[19], cpu.regs[18]
                );
            }
            0x800B_32D4 if f306_log < 40 => {
                f306_log += 1;
                println!(
                    "[f306] s3=0x{:08X} s2=0x{:08X} v0=0x{:08X}",
                    cpu.regs[19], cpu.regs[18], cpu.regs[2]
                );
            }
            0x800B_32E8 if f306_log < 48 => {
                f306_log += 1;
                println!(
                    "[f306] size s0=0x{:08X} v0=0x{:08X}",
                    cpu.regs[16], cpu.regs[2]
                );
            }
            0x800B_3308 if f306_log < 32 => {
                f306_log += 1;
                println!(
                    "[f306] store f78 a0=0x{:08X} s0=0x{:08X}",
                    cpu.regs[4], cpu.regs[16]
                );
            }
            0x8004_48F8 if glyph2_log < 14 && mem.read_u16(cpu.regs[4].wrapping_add(8)) == 12 => {
                glyph2_log += 1;
                let s = cpu.regs[4];
                let ws: Vec<u32> = (0..8).map(|k| mem.read_u32(s + k * 4)).collect();
                println!(
                    "[glyph2] ra=0x{:08X} spr=0x{:08X} {:08X?}",
                    cpu.regs[31], s, ws
                );
            }
            // HACK antigo (opt-in via SND_OVERRIDE=1): forca SsIsEos() a 0 nos
            // estados de jogo. Foi criado quando a BGM estava muda e o PRESTG
            // esperava o fim de sequencias que nunca terminavam. Com o SEQ
            // funcionando (2026-12-12) ele pode prender o stream (sub 21/51),
            // entao fica desligado por padrao.
            0x8004_A9D8 if std::env::var("SND_OVERRIDE").is_ok() => {
                let state = mem.read_u32(0x8006_D760);
                if matches!(state, 2 | 3 | 4 | 7 | 8 | 9) {
                    let idx = cpu.regs[4] as i32;
                    if (0..8).contains(&idx) {
                        let h = mem.read_u32(
                            0x800A_BEA0u32.wrapping_add((idx as u32).wrapping_mul(4)),
                        );
                        if h != 0 && mem.read_u8(h.wrapping_add(0x14)) == 1 {
                            cpu.regs[2] = 0;
                            cpu.pc = cpu.regs[31];
                        }
                    }
                }
            }
            0x8001_205C if mainloop_log < 4 => {
                mainloop_log += 1;
                let gp = cpu.regs[28];
                println!(
                    "[mainloop] 0x8001205C gp=0x{:08X} gp+F4=0x{:08X}",
                    gp,
                    mem.read_u32(gp.wrapping_add(0xF4))
                );
            }
            0x8001_2094 if mainloop_log < 12 => {
                mainloop_log += 1;
                println!("[mainloop] jalr ready cb=0x{:08X}", cpu.regs[2]);
            }
            0x8001_7220 => eprintln!("[snd] 0x80017220 (SsInit wrapper) chamado instr={}", i),
            0x8002_8A48 => {
                let obj = mem.read_u32(0x800B_1E5C);
                let sub = if obj != 0 { mem.read_u16(obj.wrapping_add(0x1064)) } else { 0xFFFF };
                if sub == 21 && st21_log < 200 {
                    st21_log += 1;
                    println!("[st21] 8A48(+0x10C) a0={} ra=0x{:08X}", cpu.regs[4], cpu.regs[31]);
                    if st21_log == 1 {
                        let gp = cpu.regs[28];
                        let p = mem.read_u32(gp.wrapping_add(0x5C));
                        println!("[st21] gp=0x{:08X} chptr=0x{:08X}", gp, p);
                        println!("[st21] gp+0xF4 (ready cb) = 0x{:08X}", mem.read_u32(gp.wrapping_add(0xF4)));
                        if p != 0 {
                            let c10c = mem.read_u16(p.wrapping_add(0x10C)) as i16;
                            let c10e = mem.read_u16(p.wrapping_add(0x10E)) as i16;
                            let c110 = mem.read_u16(p.wrapping_add(0x110)) as i16;
                            let c174 = mem.read_u16(p.wrapping_add(0x174));
                            let c178 = mem.read_u8(p.wrapping_add(0x178));
                            println!(
                                "[st21] ch0: 10C={} 10E={} 110={} 174=0x{:04X} 178={}",
                                c10c, c10e, c110, c174, c178
                            );
                        }
                    }
                }
            }
            0x8002_8A60 => {
                let obj = mem.read_u32(0x800B_1E5C);
                let sub = if obj != 0 { mem.read_u16(obj.wrapping_add(0x1064)) } else { 0xFFFF };
                if sub == 21 && st21_log < 200 {
                    st21_log += 1;
                    println!("[st21] 8A48 ret v0={} (0x{:04X})", cpu.regs[2] as i16, cpu.regs[2] & 0xFFFF);
                }
            }
            0x8002_8A68 => {
                let obj = mem.read_u32(0x800B_1E5C);
                let sub = if obj != 0 { mem.read_u16(obj.wrapping_add(0x1064)) } else { 0xFFFF };
                if sub == 21 && st21_log < 200 {
                    st21_log += 1;
                    println!("[st21] 8A68(+0x110) a0={} ra=0x{:08X}", cpu.regs[4], cpu.regs[31]);
                }
            }
            0x8002_8A80 => {
                let obj = mem.read_u32(0x800B_1E5C);
                let sub = if obj != 0 { mem.read_u16(obj.wrapping_add(0x1064)) } else { 0xFFFF };
                if sub == 21 && st21_log < 200 {
                    st21_log += 1;
                    println!("[st21] 8A68 ret v0={} (0x{:04X})", cpu.regs[2] as i16, cpu.regs[2] & 0xFFFF);
                }
            }
            0x8002_7178 if adv_log < 16 => {
                adv_log += 1;
                let gp = cpu.regs[28];
                let p = mem.read_u32(gp.wrapping_add(0x5C));
                let (cur, tot, f) = if p != 0 {
                    (
                        mem.read_u16(p.wrapping_add(0x10C)),
                        mem.read_u16(p.wrapping_add(0x10E)),
                        mem.read_u16(p.wrapping_add(0x174)),
                    )
                } else { (0, 0, 0) };
                println!(
                    "[adv] 7178 a0={} a1={} cur={} tot={} 174=0x{:04X}",
                    cpu.regs[4], cpu.regs[5], cur, tot, f
                );
            }
            0x8002_89A4 if adv_log < 40 => {
                adv_log += 1;
                let gp = cpu.regs[28];
                let p = mem.read_u32(gp.wrapping_add(0x5C));
                let (cur, tot) = if p != 0 {
                    (
                        mem.read_u16(p.wrapping_add(0x10C)),
                        mem.read_u16(p.wrapping_add(0x10E)),
                    )
                } else { (0, 0) };
                println!(
                    "[adv] 89A4 ch={} cur={} tot={}",
                    cpu.regs[4], cur, tot
                );
            }
            0x800B_3DE4 if item_draw_log < 6 => {
                item_draw_log += 1;
                let a0 = cpu.regs[4];
                println!(
                    "[carousel] item0 draw a0=0x{:08X} state={} cnt={} x={} y={}",
                    a0,
                    mem.read_u32(a0),
                    mem.read_u32(a0.wrapping_add(8)),
                    mem.read_u16(a0.wrapping_add(0x38)) as i16,
                    mem.read_u16(a0.wrapping_add(0x3A)) as i16
                );
            }
            0x8001_1C60 => println!(
                "[trace] FUN_80011C60 a0={} instr={}",
                cpu.regs[4], i
            ),
            0x8001_A6F4 if font_call_log < 60 => {
                font_call_log += 1;
                println!(
                    "[fontcall] a0=0x{:08X} a1={} a2=0x{:08X} ra=0x{:08X} ovl={} vsync={}",
                    cpu.regs[4], cpu.regs[5], cpu.regs[6], cpu.regs[31], hle.overlay_id, hle.vsync
                );
            }
            0x8001_35BC if font_set_log < 40 => {
                font_set_log += 1;
                println!(
                    "[fontset] a0={} ra=0x{:08X} ovl={} vsync={}",
                    cpu.regs[4], cpu.regs[31], hle.overlay_id, hle.vsync
                );
            }
            0x8002_D8A0 if i > 1_000_000 => println!(
                "[trace] decomp-w (0x8002D8A0) a0=0x{:08X} a1=0x{:08X} a2=0x{:08X} instr={}",
                cpu.regs[4], cpu.regs[5], cpu.regs[6], i
            ),
            0x8002_D00C if i > 1_000_000 => println!(
                "[trace] decomp (0x8002D00C) a0=0x{:08X} a1=0x{:08X} a2=0x{:08X} a3=0x{:08X} instr={}",
                cpu.regs[4], cpu.regs[5], cpu.regs[6], cpu.regs[7], i
            ),
            0x8002_DCF8 if i > 1_000_000 => println!(
                "[trace] load-core (0x8002DCF8) a0=0x{:08X} a1=0x{:08X} instr={}",
                cpu.regs[4], cpu.regs[5], i
            ),
            0x8004_5A68 if i > 1_100_000 && title_sort < 8 => {
                let ot = cpu.regs[4];
                let head = mem.read_u32(ot.wrapping_add(0x10));
                println!(
                    "[trace] GsDrawOt a0=0x{:08X} *(a0+0x10)=0x{:08X} instr={}",
                    ot, head, i
                );
            }
            0x8003_F86C if i > 1_100_000 && title_sort <= 8 => println!(
                "[trace] ClearOt->jalr target=0x{:08X} a0=0x{:08X} a1={} instr={}",
                cpu.regs[2], cpu.regs[4], cpu.regs[5], i
            ),
            0x8003_F918 if i > 1_100_000 && title_sort < 8 => {
                let a = cpu.regs[4];
                let tag = mem.read_u32(a);
                let d0 = mem.read_u32(a.wrapping_add(4));
                let nxt = tag & 0x00FF_FFFF;
                println!(
                    "[trace] DrawOTag a0=0x{:08X} tag=0x{:08X} (cnt={} next=0x{:X}) d0=0x{:08X} instr={}",
                    a, tag, tag >> 24, nxt, d0, i
                );
            }
            0x8004_0B60 if title_sort <= 8 => {
                println!(
                    "[trace] VRAMupload@0B60 a0=0x{:08X} a1=0x{:08X} a2=0x{:08X} gp0=0x{:08X} instr={}",
                    cpu.regs[4], cpu.regs[5], cpu.regs[6], mem.read_u32(0x8007_88F0), i
                );
            }
            0x8004_0C28 if title_sort <= 8 => {
                println!(
                    "[trace] VRAMupload@0C28 a0=0x{:08X} gp0=0x{:08X} instr={}",
                    cpu.regs[4], mem.read_u32(0x8007_88F0), i
                );
            }
            0x8003_F5D0 if title_sort <= 8 => {
                let a0 = cpu.regs[4];
                let mut rect = String::new();
                for k in 0..4 {
                    rect.push_str(&format!(
                        " {:04X}",
                        mem.read_u16(a0.wrapping_add(k * 2))
                    ));
                }
                println!(
                    "[trace] LoadImage a0=0x{:08X} a1=0x{:08X} ra=0x{:08X} rect:{} instr={}",
                    a0, cpu.regs[5], cpu.regs[31], rect, i
                );
            }
            0x8004_3F18 if i > 1_100_000 && title_sort <= 8 => {
                let db = mem.read_u32(0x800A_B3E0);
                println!(
                    "[trace] GsSortSprite ot=0x{:08X} spr=0x{:08X} n={} drawbuf=0x{:08X} instr={}",
                    cpu.regs[4], cpu.regs[5], cpu.regs[6], db, i
                );
            }
            0x8004_48F8 if i > 1_100_000 && title_sort <= 8 => {
                let db = mem.read_u32(0x800A_B3E0);
                println!(
                    "[trace] GsSortFastSprite ot=0x{:08X} spr=0x{:08X} n={} drawbuf=0x{:08X} instr={}",
                    cpu.regs[4], cpu.regs[5], cpu.regs[6], db, i
                );
            }
            0x8003_F970 if i > 1_100_000 && title_sort < 8 => println!(
                "[trace] DrawOTag->jalr v0=0x{:08X} a0=0x{:08X} a1=0x{:08X} instr={}",
                cpu.regs[2], cpu.regs[4], cpu.regs[5], i
            ),
            0x8002_D838 if i > 1_000_000 => println!(
                "[trace] ReadById-wrap a0=0x{:08X} a1=0x{:08X} a2=0x{:08X} a3=0x{:08X} ra=0x{:08X} instr={}",
                cpu.regs[4], cpu.regs[5], cpu.regs[6], cpu.regs[7], cpu.regs[31], i
            ),
            // Fase 1.2: o jogo executa o tick de VBlank do som por conta propria?
            0x8004_7920 => {
                snd_cb_hits += 1;
                if log_snd && (snd_cb_hits <= 10 || snd_cb_hits % 100 == 0) {
                    println!(
                        "[sndcb] hit #{} vsync={} instr={} ra=0x{:08X}",
                        snd_cb_hits, hle.vsync, i, cpu.regs[31]
                    );
                }
            }
            0x8002_E458 => snd_tick_hits += 1,
            0x8004_65C8 => {
                snd_flag_rd += 1;
                if mem.read_u32(0x8006_CBA4) != 0 {
                    snd_upd_hits += 1;
                }
            }
            0x8004_61E8 => snd_disp_hits += 1,
            0x8004_6DBC => snd_vt_hits += 1,
            // APIs reais de som (libspu/libss). As primeiras chamadas sao logadas
            // com argumentos para saber se o jogo chega a pedir a BGM.
            0x8004_98F8 => {
                seq_ssinit += 1;
                if seq_log_budget > 0 {
                    seq_log_budget -= 1;
                    println!("[_SsInit] a0=0x{:08X} a1=0x{:08X} a2=0x{:08X} a3=0x{:08X} vsync={}",
                        cpu.regs[4], cpu.regs[5], cpu.regs[6], cpu.regs[7], hle.vsync);
                }
            }
            0x8004_D6E8 => {
                seq_start += 1;
                if seq_log_budget > 0 {
                    seq_log_budget -= 1;
                    println!("[SsStart] a0=0x{:08X} vsync={}", cpu.regs[4], hle.vsync);
                }
            }
            0x8004_AA18 => {
                seq_open += 1;
                if seq_log_budget > 0 {
                    seq_log_budget -= 1;
                    println!("[SsSeqOpen] a0=0x{:08X} a1=0x{:08X} vsync={}",
                        cpu.regs[4], cpu.regs[5], hle.vsync);
                }
            }
            0x8004_CE78 => {
                seq_play += 1;
                if seq_log_budget > 0 {
                    seq_log_budget -= 1;
                    println!("[SsSeqPlay] a0={} a1={} a2={} vsync={}",
                        cpu.regs[4], cpu.regs[5], cpu.regs[6], hle.vsync);
                }
            }
            0x8004_D938 => seq_tick += 1,
            0x8004_EAD8 => {
                seq_tickmode += 1;
                if seq_log_budget > 0 {
                    seq_log_budget -= 1;
                    println!("[SsSetTickMode] a0={} vsync={}", cpu.regs[4], hle.vsync);
                }
            }
            0x8005_4598 => {
                seq_vab += 1;
                if seq_log_budget > 0 {
                    seq_log_budget -= 1;
                    println!("[SsVabOpenHeadSticky] a0=0x{:08X} a1=0x{:08X} a2=0x{:08X} vsync={}",
                        cpu.regs[4], cpu.regs[5], cpu.regs[6], hle.vsync);
                }
            }
            0x8004_E858 => seq_stop += 1,
            0x8004_61E8 if log_pad => {
                println!(
                    "[pad] PadGetState port={} state={} vsync={} ra=0x{:08X}",
                    cpu.regs[4], mem.read_u32(0x8006_D760), hle.vsync, cpu.regs[31]
                );
                pad_ret_pending = cpu.regs[31];
                pad_ret_armed = pad_ret_pending != 0;
                pad_ret_name = "PadGetState";
            }
            0x8004_62B8 if log_pad => {
                println!(
                    "[pad] PadInfoMode port={} a1={} a2={} state={} vsync={} ra=0x{:08X}",
                    cpu.regs[4], cpu.regs[5], cpu.regs[6], mem.read_u32(0x8006_D760),
                    hle.vsync, cpu.regs[31]
                );
                pad_ret_pending = cpu.regs[31];
                pad_ret_armed = pad_ret_pending != 0;
                pad_ret_name = "PadInfoMode";
            }
            0x8002_DE60 if log_heap => {
                println!(
                    "[heap] set_from_end a0=0x{:08X} vsync={} instr={}",
                    cpu.regs[4], hle.vsync, i
                );
            }
            0x8002_DE94 if log_heap => {
                let base = mem.read_u32(0x800A_2918);
                let size = mem.read_u32(0x800A_291C);
                println!(
                    "[heap] reset_from_stored base=0x{:08X} size=0x{:08X} vsync={} instr={}",
                    base, size, hle.vsync, i
                );
            }
            0x800A_F18C => p51_upd_af18c += 1,
            0x8002_C030 => p51_upd_c030 += 1,
            0x8002_C19C => p51_upd_c19c += 1,
            0x8003_73F8 => {
                intr_cb_calls += 1;                if seq_log_budget > 0 {
                    seq_log_budget -= 1;
                    println!(
                        "[InterruptCallback] irq={} func=0x{:08X} vsync={}",
                        cpu.regs[4], cpu.regs[5], hle.vsync
                    );
                }
            }
            // Fase 1.3: registra chamada/retorno de 0x8002C12C (testa *a0 != 0).
            0x8002_C12C if log_p51 => {
                let obj = mem.read_u32(0x800B_1E5C);
                let sub = if obj != 0 {
                    mem.read_u16(obj.wrapping_add(0x1064))
                } else {
                    0xFFFF
                };
                if sub == 51 {
                    p51_ret_pending = cpu.regs[31];
                    p51_ret_armed = p51_ret_pending != 0;
                    println!(
                        "[p51] call 2C12C a0=0x{:08X} a1=0x{:08X} ra=0x{:08X} vsync={} obj=0x{:08X} +1078=0x{:08X}",
                        cpu.regs[4],
                        cpu.regs[5],
                        cpu.regs[31],
                        hle.vsync,
                        obj,
                        if obj != 0 { mem.read_u32(obj.wrapping_add(0x1078)) } else { 0 }
                    );
                }
            }
            _ => {}
        }
        let in_exe = (EXE_LOAD_BASE..EXE_TEXT_END).contains(&cpu.pc);
        let in_overlay = cpu.pc >= 0x800A_D450 && cpu.pc < hle.loaded_overlay_end;
        let is_stub = hle::stub_for(cpu.pc).is_some();
        let is_cb_ret = cpu.pc == 0xDEAD_0000;
        if !in_exe && !in_overlay && !is_stub && !is_cb_ret {
            println!(
                "\n[RUNTIME] PC saiu do EXE: 0x{:08X} após {} instruções.",
                cpu.pc, i
            );
            println!("           (overlay/RAM ainda não carregado pelo runtime)");
            stopped = true;
            break;
        }
        if cpu.pc == 0x800A_F218 && i > 1_000_000 && std::env::var("TRACE_ASSET").is_ok() {
            println!(
                "[trace] AF218: dst_table 0x800C6B08={:08X} {:08X} / 0x800C6B10={:08X} {:08X}",
                mem.read_u32(0x800C_6B08),
                mem.read_u32(0x800C_6B0C),
                mem.read_u32(0x800C_6B10),
                mem.read_u32(0x800C_6B14)
            );
        }
        if cpu.pc == 0x8001_EA0C && i > 1_000_000 && std::env::var("TRACE_ASSET").is_ok() {
            let s3 = cpu.regs[19];
            println!(
                "[trace] E9A0 copy: s3=0x{:08X} *s3=0x{:08X} v1=0x{:08X} s1=0x{:08X} job+4(antes)=0x{:08X}",
                s3,
                mem.read_u32(s3),
                cpu.regs[3],
                cpu.regs[17],
                mem.read_u32(0x800A_15EC)
            );
        }
        if cpu.pc == 0x8001_EA14 && i > 1_000_000 && std::env::var("TRACE_ASSET").is_ok() {
            println!(
                "[trace] E9A0 apos store: job+4=0x{:08X} job+8=0x{:08X}",
                mem.read_u32(0x800A_15EC),
                mem.read_u32(0x800A_15F0)
            );
        }
        if cpu.pc == 0x800A_DA3C {
            title_build += 1;
        }
        if cpu.pc == 0x800A_DE7C {
            title_sort += 1;
        }
        match cpu.pc {
            0x8004_2408 => gs_sort_bg += 1,
            0x8004_2C58 => gs_sort_fastbg += 1,
            0x8004_3D48 => gs_sort_poly += 1,
            0x8004_3F18 => gs_sort_sprite += 1,
            0x8004_48F8 => gs_sort_fastspr += 1,
            0x8004_4E90 => gs_sort_clear += 1,
            0x8004_5A98 => gs_clear_ot += 1,
            0x8004_1A40 => gs_loadimg2 += 1,
            0x8004_1C18 => gs_moveimg2 += 1,
            0x8003_F690 => gs_moveimg += 1,
            0x8004_1EA8 => gs_gpucw += 1,
            _ => {}
        }
        if i > 0 && i % 500_000 == 0 {
            let sp = mem.read_u32(0x800A_F714);
            let logo = if sp != 0 && sp < 0x8020_0000 {
                let st = mem.read_u16(sp + 0x1048);
                let idx = mem.read_u16(sp + 0x104A);
                let cnt = mem.read_u32(sp + 0x104C);
                format!("logo(st={},idx={},cnt={})", st, idx, cnt)
            } else {
                format!("logo(ptr=0x{:08X})", sp)
            };
            let cur_state = mem.read_u32(0x8006_D760);
            let pool_base = mem.read_u32(0x800A_2918);
            let tdata = mem.read_u32(0x800C_6794);
            let anim = if tdata != 0 { mem.read_u32(tdata + 0x4068) } else { 0 };
            let wait = if tdata != 0 { mem.read_u32(tdata + 0x4080) } else { 0 };
            let flag4784 = if tdata != 0 { mem.read_u32(tdata + 0x4784) } else { 0 };
            let dbuf = mem.read_u16(0x800A_B32C) as i16 as i32;
            let ot_head = if tdata != 0 {
                let ot = tdata.wrapping_add((dbuf as u32) * 0x14);
                mem.read_u32(ot.wrapping_add(0x10))
            } else {
                0
            };
            let drawbuf = mem.read_u32(0x800A_B3E0);
            let mut chain = String::new();
            if tdata != 0 {
                // Segue a cadeia a partir da ÚLTIMA entrada (o que a DMA usa) e também
                // a partir da PRIMEIRA entrada da OT, para comparar.
                let tag_base = mem.read_u32(tdata + 0x04);
                let first = mem.read_u32(tag_base); // valor da entrada 0 da OT
                for (label, start) in [("last", ot_head), ("first", first)] {
                    if start == 0 || start == 0x00FF_FFFF {
                        chain.push_str(&format!(" {}:0x0", label));
                        continue;
                    }
                    let mut a = 0x8000_0000u32 | (start & 0x1FFF_FFFF);
                    chain.push_str(&format!(" {}:", label));
                    for _ in 0..6 {
                        let h = mem.read_u32(a);
                        let cnt = h >> 24;
                        let nxt = h & 0x00FF_FFFF;
                        chain.push_str(&format!(" [0x{:X}:c{}/n0x{:X}]", a & 0x1FFF_FFFF, cnt, nxt));
                        if nxt == 0x00FF_FFFF || nxt == 0 {
                            break;
                        }
                        a = 0x8000_0000u32 | (nxt & 0x1FFF_FFFF);
                    }
                }
            }
            let gpu_cmds = mem.gpu.commands;
            let gpu_polys = mem.gpu.poly_count;
            let gpu_rects = mem.gpu.rect_count;
            println!(
                "[progresso] {} instr, pc=0x{:08X}, estado={}, vsync={}, gpu={} (rect={}, poly={}), {}, pool=0x{:08X}, tdata=0x{:08X}, build={}, sort={}, dbuf={}, ot.head=0x{:08X}, drawbuf=0x{:08X}",
                i, cpu.pc, cur_state, hle.vsync, gpu_cmds, gpu_rects, gpu_polys, logo, pool_base, tdata, title_build, title_sort, dbuf, ot_head, drawbuf
            );
            let snd_vt = mem.read_u32(0x8006_CB48);
            eprintln!(
                "[p] instr={} pc=0x{:08X} st={} vs={} xa_lba={} xa_on={} xa_dec={} snd=0x{:08X}",
                i,
                cpu.pc,
                cur_state,
                hle.vsync,
                mem.cdxa.current_lba,
                mem.cdxa.reading,
                mem.cdxa.xa_decode,
                snd_vt
            );
            println!(
                "[spu-stat] dma_words={} key_on={} key_off={} last_mask=0x{:06X} transfer=0x{:05X} mainL={} mainR={}",
                mem.spu.dma_words,
                mem.spu.key_on_count,
                mem.spu.key_off_count,
                mem.spu.last_key_mask,
                mem.spu.transfer_addr,
                mem.spu.regs[0xC0],
                mem.spu.regs[0xC1]
            );
            if cur_state == 7 {
                let b = mem.read_u32(0x800B_1E5C);
                if b != 0 {
                    println!(
                        "[prestg] sub={} f6a=0x{:02X} f68=0x{:02X} xa={}",
                        mem.read_u16(b.wrapping_add(0x1064)),
                        mem.read_u8(b.wrapping_add(0x106A)),
                        mem.read_u8(b.wrapping_add(0x1068)),
                        mem.read_u32(0x8007_1890)
                    );
                }
            }
            if cur_state == 2 {
                let mut s = String::new();
                for op in 0..256usize {
                    let d = mem.gpu.op_count[op].saturating_sub(op_base[op]);
                    if d > 0 {
                        s.push_str(&format!(" {:02X}={}", op, d));
                    }
                }
                println!("[opcount2]{}", s);
                if hle.vsync.saturating_sub(last_menu_log_vsync) >= menu_log_interval {
                    last_menu_log_vsync = hle.vsync;
                    let base = mem.read_u32(0x800C_6B18);
                    if base != 0 {
                        let ctl = base.wrapping_add(0x10000);
                        let c128 = mem.read_u32(ctl + 0x128);
                        let c12c = mem.read_u32(ctl + 0x12c);
                        let c130 = mem.read_u32(ctl + 0x130);
                        let c134 = mem.read_u32(ctl + 0x134);
                        let c13c = mem.read_u32(ctl + 0x13c);
                        let c244 = mem.read_u32(ctl + 0x244);
                        let c248 = mem.read_u32(ctl + 0x248);
                        let c24c = mem.read_u32(ctl + 0x24c);
                        let cdb4 = mem.read_u32(ctl + 0xdb4);
                        println!(
                            "[menuctl] vsync={} 128={} 12c={} 130={} 134={} 13c={} 244=0x{:08X} 248={} 24c={} db4={}",
                            hle.vsync, c128, c12c, c130, c134, c13c, c244, c248, c24c, cdb4
                        );
                        println!(
                            "[menu-desc] 140={} 144=0x{:08X} 18c=0x{:08X}",
                            mem.read_u32(ctl + 0x140),
                            mem.read_u32(ctl + 0x144),
                            mem.read_u32(ctl + 0x18C)
                        );
                        println!(
                            "[strtab] {:08X} {:08X} {:08X} {:08X}",
                            mem.read_u32(0x8008_9DB8),
                            mem.read_u32(0x8008_9DBC),
                            mem.read_u32(0x8008_9DC0),
                            mem.read_u32(0x8008_9DC4)
                        );
                        let gp = cpu.regs[28];
                        let e0 = base.wrapping_add(0x10250);
                        let arg0 = mem.read_u32(e0 + 0x58);
                        let argv: Vec<u32> = (0..8)
                            .map(|k| mem.read_u32(arg0.wrapping_add(k * 4)))
                            .collect();
                        println!(
                            "[font] gp=0x{:08X} abs_total={} abs_loaded={} abs_list={:?} gp44={} arg0=0x{:08X} {:08X?}",
                            gp,
                            mem.read_u8(0x8007_0EA0),
                            mem.read_u8(0x8007_0EA1),
                            (0..8u32)
                                .map(|k| mem.read_u8(0x8007_0F88 + k))
                                .collect::<Vec<_>>(),
                            mem.read_u8(gp.wrapping_add(0x44)),
                            arg0,
                            argv
                        );
                        println!(
                            "[pal] 144x509=0x{:04X} 144x510=0x{:04X} 0x508=0x{:04X} 0x509=0x{:04X}",
                            mem.gpu.vram[509 * 1024 + 144],
                            mem.gpu.vram[510 * 1024 + 144],
                            mem.gpu.vram[508 * 1024 + 0],
                            mem.gpu.vram[509 * 1024 + 0]
                        );
                        let mut q = format!("[menuitems] vsync={} base=0x{:08X}", hle.vsync, base);
                        for i in 0..27u32 {
                            let e = base
                                .wrapping_add(0x10000)
                                .wrapping_add(0x250)
                                .wrapping_add(i * 0x6C);
                            let x = mem.read_u16(e + 0xC) as i16;
                            let y = mem.read_u16(e + 0xE) as i16;
                            let w = mem.read_u16(e + 0x10) as i16;
                            let h = mem.read_u16(e + 0x12) as i16;
                            let cb = mem.read_u32(e + 0x5C);
                            if x != 0x1E0 || y != 0 || cb != 0 {
                                q.push_str(&format!(
                                    " [{} x={} y={} {}x{} cb=0x{:08X}]",
                                    i, x, y, w, h, cb
                                ));
                            }
                        }
                        println!("{}", q);
                    }
                }
            }
            if cur_state == 0 {
                let t406c = if tdata != 0 {
                    mem.read_u32(tdata + 0x406C)
                } else {
                    0
                };
                let f4078 = if tdata != 0 {
                    mem.read_u32(tdata + 0x4078)
                } else {
                    0
                };
                println!(
                    "[title] sub=0x{:X} wait=0x{:X} flag4784=0x{:X} timer=0x{:X} f4078=0x{:X}",
                    anim, wait, flag4784, t406c, f4078
                );
                let g904 = mem.read_u32(0x8007_8904);
                let g908 = mem.read_u32(0x8007_8908);
                let g90c = mem.read_u32(0x8007_890C);
                let g910 = mem.read_u32(0x8007_8910);
                println!(
                    "[regs] 0x80078904=0x{:08X} 0x80078908=0x{:08X} 0x8007890C=0x{:08X} 0x80078910=0x{:08X}",
                    g904, g908, g90c, g910
                );
            }
            if cur_state == 0 && tdata != 0 {
                let mut fields = String::new();
                for k in (0..0x30).step_by(4) {
                    fields.push_str(&format!(" +{:02X}=0x{:08X}", k, mem.read_u32(tdata + k)));
                }
                println!("[otstruct]{}", fields);
            }
            if cur_state == 0 {
                println!(
                    "[ot] anim={} wait={} flag4784=0x{:08X} buf={} head=0x{:08X} chain:{}",
                    anim, wait, flag4784, dbuf, ot_head, chain
                );
                println!(
                    "[gs] sortBg={} fastBg={} poly={} sprite={} fastSpr={} clear={} clearOt={} loadImg2={} moveImg2={} moveImg={} gpucw={}",
                    gs_sort_bg, gs_sort_fastbg, gs_sort_poly, gs_sort_sprite,
                    gs_sort_fastspr, gs_sort_clear, gs_clear_ot,
                    gs_loadimg2, gs_moveimg2, gs_moveimg, gs_gpucw
                );
            }
        }
        if let Err(e) = cpu.step(&mut mem, &mut hle) {
            println!("\n[RUNTIME] erro: {}", e);
            let fault = cpu.last_pc;
            println!(
                "  word em 0x{:08X} = 0x{:08X}",
                fault,
                mem.read_u32(fault)
            );
            println!(
                "  overlay_id={} cb_depth={} cb_queue={:?}",
                hle.overlay_id,
                hle.cb_depth,
                hle.cb_queue.iter().copied().collect::<Vec<_>>()
            );
            println!("  ultimos ReadById (id,dest,size,cb):");
            for r in hle.last_reads.iter() {
                println!("    id={} dest=0x{:08X} size={} cb=0x{:08X}", r.0, r.1, r.2, r.3);
            }
            println!("  saltos nao sequenciais (de -> para):");
            let n = cpu.jump_i;
            for k in n.saturating_sub(16)..n {
                let (f, t) = cpu.jump_trace[(k & 31) as usize];
                println!("    0x{:08X} -> 0x{:08X}  (word=0x{:08X})", f, t, mem.read_u32(t));
            }
            print!("  últimos PCs:");
            for pc in pc_hist.iter().rev().take(24) {
                print!(" 0x{:08X}", pc);
            }
            println!();
            stopped = true;
            break;
        }
        // Diagnostico pos-instrucao (Fase 1.2/1.3).
        if log_snd {
            let v = mem.read_u32(0x8006_CBA4);
            if v != last_sndflag {
                println!(
                    "[sndflag] 0x8007CBA4: 0x{:08X} -> 0x{:08X} @pc=0x{:08X} vsync={} instr={}",
                    last_sndflag, v, cpu.last_pc, hle.vsync, i
                );
                last_sndflag = v;
            }
            let vt = mem.read_u32(0x8006_CB48);
            if vt != last_snd_vt_init {
                println!(
                    "[sndvt] 0x8006CB48: 0x{:08X} -> 0x{:08X} @pc=0x{:08X} vsync={} instr={}",
                    last_snd_vt_init, vt, cpu.last_pc, hle.vsync, i
                );
                last_snd_vt_init = vt;
            }
            for (k, w) in snd_tbl.iter_mut().enumerate() {
                let a = 0x8006_6E5C + (k as u32) * 4;
                let nv = mem.read_u32(a);
                if nv != *w {
                    println!(
                        "[sndtbl] 0x{:08X}: 0x{:08X} -> 0x{:08X} @pc=0x{:08X} vsync={} instr={}",
                        a, *w, nv, cpu.last_pc, hle.vsync, i
                    );
                    *w = nv;
                }
            }
        }
        if log_area {
            let a = mem.gpu.draw_area;
            let o = mem.gpu.draw_offset;
            if a != last_area || o != last_addr_off {
                let bad = if a.2 < a.0 || a.3 < a.1 { " BAD" } else { "" };
                let src = match mem.gpu.cur_src {
                    1 => "dma",
                    2 => "bloco",
                    _ => "mmio",
                };
                println!(
                    "[area]{} area={:?} off={:?} E3=0x{:08X} E4=0x{:08X} E5=0x{:08X} src={} pc=0x{:08X} vsync={} instr={}",
                    bad,
                    a, o, mem.gpu.last_e3, mem.gpu.last_e4, mem.gpu.last_e5,
                    src, cpu.last_pc, hle.vsync, i
                );
                last_area = a;
                last_addr_off = o;
            }
        }
        if log_p51 {
            let obj = mem.read_u32(0x800B_1E5C);
            if obj != 0 {
                let a = obj.wrapping_add(0x1078);
                let v = mem.read_u32(a);
                if !p51_1078_init {
                    p51_1078_init = true;
                    p51_1078_last = v;
                }
                if v != p51_1078_last {
                    println!(
                        "[p51] +1078: 0x{:08X} -> 0x{:08X} @pc=0x{:08X} vsync={} instr={}",
                        p51_1078_last, v, cpu.last_pc, hle.vsync, i
                    );
                    p51_1078_last = v;
                }
            }
        }
        if log_pad && pad_ret_armed && cpu.pc == pad_ret_pending {
            println!(
                "[pad] {} ret v0={} (0x{:08X}) vsync={}",
                pad_ret_name, cpu.regs[2] as i32, cpu.regs[2], hle.vsync
            );
            pad_ret_armed = false;
        }
        if log_p51 && p51_ret_armed && cpu.pc == p51_ret_pending {
            println!(
                "[p51] ret 2C12C v0={} (0x{:08X}) vsync={} instr={}",
                cpu.regs[2] as i32, cpu.regs[2], hle.vsync, i
            );
            p51_ret_armed = false;
        }
        // Linha de base: hash da VRAM nos frames-alvo (deterministico).
        while golden_next < golden_frames.len() && hle.vsync >= golden_frames[golden_next] {
            let f = golden_frames[golden_next];
            let h = vram_hash(&mem.gpu.vram);
            golden_hashes.push((f, i, h));
            println!(
                "[golden] frame={} instr={} vram={:016X} t={:.2}s",
                f, i, h, t_start.elapsed().as_secs_f64()
            );
            golden_next += 1;
        }
        while dump_next < dump_frames.len() && hle.vsync >= dump_frames[dump_next] {
            let n = dump_frames[dump_next];
            let _ = std::fs::write(format!("analysis/runtime_dumps/frame_{}_spuram.bin", n), &mem.spu.ram);
            let path = format!("analysis/runtime_dumps/frame_{}.bmp", n);
            let _ = mem.gpu.save_bmp(&path);
            let _ = mem.gpu.save_vram_bmp(&format!(
                "analysis/runtime_dumps/frame_{}_vram.bmp",
                n
            ));
            {
                let mut raw = Vec::with_capacity(mem.gpu.vram.len() * 2);
                for w in &mem.gpu.vram {
                    raw.extend_from_slice(&w.to_le_bytes());
                }
                let _ = std::fs::write(
                    format!("analysis/runtime_dumps/frame_{}_vram.raw", n),
                    &raw,
                );
                let _ = std::fs::write(
                    format!("analysis/runtime_dumps/frame_{}_ram.bin", n),
                    &mem.ram,
                );
            }
            println!(
                "[dump] frame={} display={:?} -> {}",
                n, mem.gpu.display, path
            );
            dump_next += 1;
        }
        // --- modo janela: publica o framebuffer e le o pad do teclado ---
        if let Some(sh) = &shared {
            if hle.vsync != last_vsync {
                // VSync(2) avanca 2 vblanks de uma vez: o pacing precisa esperar
                // o tempo de todos eles (30 fps no Story Mode).
                let vb_elapsed = hle.vsync.wrapping_sub(last_vsync).clamp(1, 8);
                last_vsync = hle.vsync;
                mem.gpu.cur_vsync = hle.vsync;
                // LOG_VBHIST=1: histograma de chamadas de callback por frame.
                // LOG_VOZES=1: key-ons por voz + volumes da BGM.
                if log_vbhist || log_vozes {
                    let h0 = *hle.cb_hits.get(&0x8004_D728).unwrap_or(&0);
                    let h1 = *hle.cb_hits.get(&0x8001_205C).unwrap_or(&0);
                    let d0 = (h0 - vb_last0).min(8) as usize;
                    let d1 = (h1 - vb_last1).min(8) as usize;
                    vb_last0 = h0;
                    vb_last1 = h1;
                    vb_hist0[d0] += 1;
                    vb_hist1[d1] += 1;
                    vb_frames += 1;
                    if vb_frames % 300 == 0 {
                        if log_vbhist {
                            println!(
                                "[vbhist] frames={} intr0(0x8004D728)={:?} vbcb(0x8001205C)={:?} ptr[0x8006D134]=0x{:08X} ptr[0x8006D138]=0x{:08X}",
                                vb_frames,
                                vb_hist0,
                                vb_hist1,
                                mem.read_u32(0x8006_D134),
                                mem.read_u32(0x8006_D138)
                            );
                        }
                        if log_vozes {
                            println!("[vozes] kon por voz: {:?}", mem.spu.kon_by_voice);
                            let vr: Vec<String> = (0..4)
                                .map(|v| {
                                    let b = v * 8;
                                    format!(
                                        "v{}:vol=0x{:04X}/0x{:04X} pitch=0x{:04X} a1=0x{:04X} a2=0x{:04X}",
                                        v,
                                        mem.spu.regs[b],
                                        mem.spu.regs[b + 1],
                                        mem.spu.regs[b + 2],
                                        mem.spu.regs[b + 4],
                                        mem.spu.regs[b + 5]
                                    )
                                })
                                .collect();
                            println!(
                                "[vols] main=0x{:04X}/0x{:04X} eon=0x{:06X} ctrl=0x{:04X} rvb=0x{:04X}/0x{:04X} {}",
                                mem.spu.regs[0xC0],
                                mem.spu.regs[0xC1],
                                mem.spu.regs[0xC8] as u32,
                                mem.spu.regs[0xD5],
                                mem.spu.regs[0xE0],
                                mem.spu.regs[0xE1],
                                vr.join(" ")
                            );
                        }
                    }
                }
                hle.pad_tick(sh.pad.load(Ordering::Relaxed));
                sh.vsync.store(hle.vsync, Ordering::Relaxed);
                // FORCE_STATE=N: forca o alvo de estado (diagnostico do BOARD,
                // como o force_board.lua do PCSX). Mantem 2 jogadores.
                if force_state != 0
                    && hle.vsync > 2500
                    && mem.read_u32(0x8006_D760) != force_state
                {
                    mem.write_u32(0x8006_D75C, force_state);
                    mem.write_u8(0x8007_0EA0, 2);
                }
                // Limita cada frame do jogo a ~60 Hz. Sem isso o jogo chama
                // VSync(0) em loop e roda em 2x+. NO_PACE=1 desliga o limite
                // (diagnostico: rodar o mais rapido possivel).
                // O sleep agora e' feito por vblank no laco abaixo.
                vb_steps_left = vb_elapsed;
            }
            // Um passo por vblank: espera 16,67 ms, mistura o audio ate' ali e,
            // nos vblanks intermediarios de um VSync(n), roda os callbacks de
            // VBlank daquele instante (como a IRQ real, com o jogo bloqueado no
            // VSync). O ultimo vblank ja' foi enfileirado pelo HLE.
            loop {
                if vb_steps_left > 0 && std::env::var("NO_PACE").is_err() {
                    next_tick += std::time::Duration::from_nanos(16_666_667);
                    let now_t = std::time::Instant::now();
                    if next_tick > now_t {
                        std::thread::sleep(next_tick - now_t);
                    } else if now_t.duration_since(next_tick)
                        > std::time::Duration::from_millis(200)
                    {
                        next_tick = now_t;
                    }
                }
            // Audio por relogio real (~60 Hz), independente de quantas vezes o
            // jogo chama VSync(0) (em loops de espera ele chama muitas vezes e
            // enchia a fila de audio, tocando tudo errado).
            let now_a = std::time::Instant::now();
            audio_acc += now_a.duration_since(last_audio).as_secs_f64() * 44100.0;
            last_audio = now_a;
            if audio_acc >= 735.0 {
                let frames = (audio_acc as usize).min(7350);
                audio_acc -= frames as f64;
                // CD-XA: avança o drive e decodifica os setores XA do disco.
                mem.cdxa.tick(&hle.disc_path, frames);
                mem.spu.mix(frames);
                let mut samples = mem.spu.take_output();
                if wav_samples < wav_limit {
                    if let Some(f) = wav_spu_file.as_mut() {
                        let bytes: Vec<u8> =
                            samples.iter().flat_map(|s| s.to_le_bytes()).collect();
                        let _ = f.write_all(&bytes);
                    }
                }
                if log_spu {
                    let spu_peak = samples
                        .iter()
                        .map(|s| (*s as i32).abs())
                        .max()
                        .unwrap_or(0);
                    let (nactive, maxenv, first) = mem.spu.active_stats();
                    spu_peak_max = spu_peak_max.max(spu_peak);
                    spu_active_max = spu_active_max.max(nactive);
                    if hle.vsync % 60 == 0 {
                        let vr = mem.spu.voice_regs(first);
                        let env = mem.spu.voice_env(first);
                        let bpeak = mem.spu.voice_block_peak(first);
                        let start = (vr[3] as u32) * 8;
                        let off = (start as usize) & 0x7_FFF0;
                        let hex: Vec<String> = mem.spu.ram[off..off + 64]
                            .iter()
                            .map(|b| format!("{:02X}", b))
                            .collect();
                        let hdr = &mem.ram[0x744A8..0x744A8 + 16];
                        let hdr_hex: Vec<String> =
                            hdr.iter().map(|b| format!("{:02X}", b)).collect();
                        let seq = &mem.ram[0x82CC4..0x82CC4 + 16];
                        let seq_hex: Vec<String> =
                            seq.iter().map(|b| format!("{:02X}", b)).collect();
                        let t1: Vec<u32> = (0..8)
                            .map(|k| mem.read_u32(0x800A_CFB8 + k * 4))
                            .collect();
                        let t2: Vec<u32> = (0..8)
                            .map(|k| mem.read_u32(0x800A_D000 + k * 4))
                            .collect();
                        let st: Vec<u8> = (0..8)
                            .map(|k| mem.read_u8(0x800A_CFA0 + k))
                            .collect();
                        let vst = mem.spu.voice_state(first);
                        eprintln!(
                            "[spuout] vsync={} peakmax={} activemax={} envmax={} rawpeak={} nz2={} v{} regs={:04X?} env={} bpeak={} vstate={:?} start=0x{:05X} ram={} hdr={} seq={} main={}/{} dma=0x{:X}..0x{:X} src=0x{:X}..0x{:X} nz={} wr=0x{:X}..0x{:X} xfers={} kon={} konnz={} masknz=0x{:06X} t1={:08X?} t2={:08X?} st={:?}",
                            hle.vsync, spu_peak_max, spu_active_max, maxenv, mem.spu.mix_raw_peak,
                            mem.spu.mix_nonzero, first, vr, env, bpeak, vst, start,
                            hex.join(""), hdr_hex.join(""), seq_hex.join(""),
                            mem.spu.regs[0xC0], mem.spu.regs[0xC1],
                            mem.spu.dma_dst_min, mem.spu.dma_dst_max,
                            mem.spu.dma_src_min, mem.spu.dma_src_max, mem.spu.dma_nonzero,
                            mem.spu.wr_min, mem.spu.wr_max, mem.spu.xfer_writes,
                            mem.spu.key_on_count, mem.spu.key_on_nonzero,
                            mem.spu.last_nonzero_mask,
                            t1, t2, st
                        );
                        spu_peak_max = 0;
                        spu_active_max = 0;
                        mem.spu.mix_raw_peak = 0;
                        mem.spu.mix_nonzero = 0;
                    }
                }
                mem.cdxa.mix_into(&mut samples);
                if wav_samples < wav_limit {
                    if let Some(f) = wav_mix_file.as_mut() {
                        let bytes: Vec<u8> =
                            samples.iter().flat_map(|s| s.to_le_bytes()).collect();
                        let _ = f.write_all(&bytes);
                    }
                }
                wav_samples += samples.len();
                if !samples.is_empty() {
                    let peak = samples.iter().map(|s| (*s as i32).abs()).max().unwrap_or(0);
                    if peak > 200 && hle.vsync % 60 == 0 {
                        eprintln!("[audio] pico={} (vsync={})", peak, hle.vsync);
                    }
                    if let Ok(mut q) = sh.audio.lock() {
                        q.extend(samples);
                        let max = 44100; // ~0.5 s estéreo
                        while q.len() > max {
                            q.pop_front();
                        }
                    }
                }
                if log_keys {
                    let k0 = mem.read_u32(0x8007_7738);
                    let k1 = mem.read_u32(0x8007_773C);
                    let k2 = mem.read_u32(0x8007_774C);
                    let k3 = mem.read_u32(0x8007_7750);
                    let cur = [k0, k1, k2, k3];
                    if cur != last_keys {
                        last_keys = cur;
                        println!(
                            "[keys] vsync={} estado={} pad=0x{:04X} btn=0x{:08X} {:08X} {:08X} {:08X}",
                            hle.vsync,
                            mem.read_u32(0x8006_D760),
                            hle.pad_buttons,
                            k0,
                            k1,
                            k2,
                            k3
                        );
                    }
                }
                // Usa a area de display real do jogo, esticando 240 linhas para 4:3
                // (320x240, 640x240 e 640x480 caem todos em 640x480 na janela).
                let (dx, dy, dw, dh) = mem.gpu.display_latched;
                if log_disp && hle.vsync != last_disp_vs && mem.read_u32(0x8006_D760) == 3 {
                    last_disp_vs = hle.vsync;
                    let (a0, a1, a2, a3) = mem.gpu.draw_area;
                    let (ox, oy) = mem.gpu.draw_offset;
                    let (sx, sy, sw, sh) = mem.gpu.display;
                    println!(
                        "[disp] vsync={} gp1_05=({},{}) gp1_08=0x{:08X} mode={}x{} E3=({},{}) E4=({},{}) E5=({},{}) latched=({},{},{}x{}) live=({},{},{}x{})",
                        hle.vsync,
                        mem.gpu.gp1_05.0, mem.gpu.gp1_05.1,
                        mem.gpu.gp1_08,
                        sw, sh,
                        a0, a1, a2, a3,
                        ox, oy,
                        dx, dy, dw, dh,
                        sx, sy, sw, sh
                    );
                    if dump_state3 && hle.vsync % 120 == 0 {
                        let p = format!("analysis/runtime_dumps/board_{}.bmp", hle.vsync);
                        let _ = mem.gpu.save_bmp(&p);
                        println!("[dump] board vsync={} -> {}", hle.vsync, p);
                    }
                }
                let _ = (dx, dy);
                // Usa a foto tirada no VSync (Gpu::snapshot_display), nao a VRAM
                // ao vivo: o jogo ja' pode estar redesenhando o buffer exibido.
                let (pw, ph) = mem.gpu.present_wh;
                let (dw, dh) = if pw > 0 { (pw, ph) } else { (dw.max(1), dh.max(1)) };
                let have_present = pw > 0 && mem.gpu.present.len() >= (pw * ph) as usize;
                for y in 0..480usize {
                    let sy = (y as u32 * dh / 480).min(dh - 1);
                    let orow = y * 640 * 4;
                    for x in 0..640usize {
                        let sx = (x as u32 * dw / 640).min(dw - 1);
                        let px = if have_present {
                            mem.gpu.present[(sy * dw + sx) as usize]
                        } else {
                            let (ldx, ldy, _, _) = mem.gpu.display_latched;
                            mem.gpu.vram[(((ldy + sy) & 0x1FF) as usize) * 1024 + (((ldx + sx) & 0x3FF) as usize)]
                        };
                        let c = lut[px as usize];
                        let o = orow + x * 4;
                        fb_buf[o] = c[0];
                        fb_buf[o + 1] = c[1];
                        fb_buf[o + 2] = c[2];
                        fb_buf[o + 3] = 255;
                    }
                }
                // LOG_FLICKER=1: aponta quadros publicados cujo brilho medio muda
                // muito e volta logo depois (piscada de 1 quadro).
                if log_flicker {
                    let mut sum: u64 = 0;
                    for px in fb_buf.chunks_exact(16) {
                        sum += px[0] as u64 + px[1] as u64 + px[2] as u64;
                    }
                    let mean = sum as f64 / (640.0 * 480.0 / 4.0 * 3.0);
                    flick_hist.push((hle.vsync, mean, mem.gpu.display_latched));
                    flick_fbs.push(fb_buf.clone());
                    if flick_hist.len() > 3 {
                        flick_hist.remove(0);
                        flick_fbs.remove(0);
                    }
                    if flick_hist.len() == 3 {
                        let (va, a, _) = flick_hist[0];
                        let (vb, b, db) = flick_hist[1];
                        let (_, c, _) = flick_hist[2];
                        if (b - a).abs() > 12.0 && (b - c).abs() > 12.0 && (a - c).abs() < 6.0 {
                            println!(
                                "[flicker] vsync={} (ant={}) estado={} brilho {:.1} -> {:.1} -> {:.1} disp={:?}",
                                vb, va, mem.read_u32(0x8006_D760), a, b, c, db
                            );
                            if flick_saved < 8 {
                                flick_saved += 1;
                                for (k, f) in flick_fbs.iter().enumerate() {
                                    let path = format!("analysis/runtime_dumps/flicker_{}_{}.ppm", vb, k);
                                    if let Ok(mut file) = std::fs::File::create(&path) {
                                        let _ = file.write_all(b"P6 640 480 255\n");
                                        let rgb: Vec<u8> = f.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
                                        let _ = file.write_all(&rgb);
                                    }
                                }
                            }
                        }
                    }
                }
                if let Ok(mut g) = sh.fb.lock() {
                    g.copy_from_slice(&fb_buf);
                }
                if log_p51 {
                    let obj = mem.read_u32(0x800B_1E5C);                    if obj != 0
                        && mem.read_u16(obj.wrapping_add(0x1064)) == 51
                        && hle.vsync.wrapping_sub(p51_last_vs) >= 60
                    {
                        p51_last_vs = hle.vsync;
                        let f1078 = mem.read_u32(obj.wrapping_add(0x1078));
                        println!(
                            "[p51] stall vsync={} xa_lba={} xa_on={} xa_dec={} obj=0x{:08X} +1078=0x{:08X} busy(2c12c)={} instr={} upd(af18c={},c030={},c19c={})",
                            hle.vsync,
                            mem.cdxa.current_lba,
                            mem.cdxa.reading,
                            mem.cdxa.xa_decode,
                            obj,
                            f1078,
                            if f1078 != 0 { 1 } else { 0 },
                            i,
                            p51_upd_af18c,
                            p51_upd_c030,
                            p51_upd_c19c
                        );
                        if hle.vsync.wrapping_sub(p51_dump_vs) >= 240 {
                            p51_dump_vs = hle.vsync;
                            let st = obj.wrapping_add(0x1078);
                            let w4 = mem.read_u32(st.wrapping_add(4));
                            let h8 = mem.read_u16(st.wrapping_add(8));
                            let cur = (
                                mem.read_u16(st.wrapping_add(0xA)),
                                mem.read_u16(st.wrapping_add(0xC)),
                                mem.read_u16(st.wrapping_add(0xE)),
                            );
                            let tgt = (
                                mem.read_u16(st.wrapping_add(0x10)),
                                mem.read_u16(st.wrapping_add(0x12)),
                                mem.read_u16(st.wrapping_add(0x14)),
                            );
                            let step = (
                                mem.read_u16(st.wrapping_add(0x16)),
                                mem.read_u16(st.wrapping_add(0x18)),
                                mem.read_u16(st.wrapping_add(0x1A)),
                            );
                            let flags = mem.read_u8(st.wrapping_add(0x1C));
                            println!(
                                "[p51] fade: state=0x{:08X} w4=0x{:08X} h8={} cur={:?} tgt={:?} step={:?} flags=0x{:02X}",
                                f1078, w4, h8, cur, tgt, step, flags
                            );
                        }
                    }
                }
                if log_snd {
                    let snd_vt = mem.read_u32(0x8006_CB48);
                    let has_cb = mem.read_u32(0x8006_CB98) == 0x8004_7920;
                    println!(
                        "[sndsum] vsync={} padvt=0x{:08X} padflag=0x{:08X} cb47920={} tick={} flagrd={} upd={} disp={} vt={} | seq: ssinit={} start={} open={} play={} tick={} tickmode={} vab={} stop={} icb={} key_on={} tbl_has={}",
                        hle.vsync,
                        snd_vt,
                        mem.read_u32(0x8006_CBA4),
                        snd_cb_hits,
                        snd_tick_hits,
                        snd_flag_rd,
                        snd_upd_hits,
                        snd_disp_hits,
                        snd_vt_hits,
                        seq_ssinit,
                        seq_start,
                        seq_open,
                        seq_play,
                        seq_tick,
                        seq_tickmode,
                        seq_vab,
                        seq_stop,
                        intr_cb_calls,
                        mem.spu.key_on_count,
                        has_cb
                    );
                }
                if log_fps {
                    let dv = hle.vsync.wrapping_sub(fps_vsync);
                    if dv >= 60 {
                        let dt = fps_t.elapsed().as_secs_f64();
                        println!(
                            "[fps] vsync={} dt={:.3}s fps={:.2} estado={}",
                            hle.vsync,
                            dt,
                            dv as f64 / dt,
                            mem.read_u32(0x8006_D760)
                        );
                        fps_vsync = hle.vsync;
                        fps_t = std::time::Instant::now();
                    }
                }
            }
                if vb_steps_left > 1 && hle.vblank_debt > 0 {
                    // Vblank intermediario do VSync(n): dispara e executa os
                    // callbacks agora (os registradores do jogo sao salvos).
                    hle.vblank_debt -= 1;
                    vb_steps_left -= 1;
                    let st = mem.read_u32(0x8006_D760);
                    let queued = hle.vblank_queue.len();
                    // O ultimo vblank (ja' na fila) roda depois: insere este antes.
                    let last: Vec<(u32, u32)> = hle.vblank_queue.drain(..).collect();
                    hle.queue_vblank(st);
                    let mid = hle.vblank_queue.len();
                    let mut guard: u64 = 0;
                    while (hle.vblank_queue.len() > 0 || hle.cb_depth > 0) && guard < 2_000_000 {
                        if cpu.step(&mut mem, &mut hle).is_err() {
                            break;
                        }
                        guard += 1;
                    }
                    let _ = (queued, mid);
                    hle.vblank_queue.extend(last);
                    continue;
                }
                vb_steps_left = 0;
                hle.vblank_debt = 0;
                break;
            }
        }
    }

    println!("\n=== Resultado ===");
    println!("instruções executadas: {}", cpu.instructions);
    println!("tempo total:           {:.2}s", t_start.elapsed().as_secs_f64());
    println!("último PC:             0x{:08X}", last_pc);
    println!("heap:                  start=0x{:08X} size={}", hle.heap_start, hle.heap_size);
    println!(
        "*(0x800688F4) [reg GPU] = 0x{:08X}",
        mem.read_u32(0x8006_88F4)
    );
    println!("chamadas BIOS:         {}", hle.calls.len());
    println!("chamadas lifted:       {}", hle.lifted_calls);
    println!("funcoes lifted dist.:  {}", hle.lifted_addrs.len());
    println!("lift_skip:             {}", hle.lift_skip.len());
    {
        let mut s = String::new();
        for a in &hle.lifted_addrs {
            s.push_str(&format!("0x{:08X}\n", a));
        }
        let _ = std::fs::write("analysis/lifted_addrs.txt", s);
    }
    if !stopped {
        println!("(limite de instruções atingido)");
    }
    // Linha de base golden (referencia para o teste diferencial do lifter).
    println!("\n=== Golden (interpretador) ===");
    let golden_mode = if hle.use_lifted { "hibrido (lifted)" } else { "interpretador" };
    let mut golden_txt = format!("# naruto_recomp - golden do {golden_mode}\n");
    golden_txt.push_str("# formato: state <id> <instrucao>\n");
    golden_txt.push_str("#          frame <frame> <instrucao> <hash_vram_fnv1a64>\n");
    for (st, instr) in &state_transitions {
        println!("[golden] state={} instr={}", st, instr);
        golden_txt.push_str(&format!("state {} {}\n", st, instr));
    }
    for (f, instr, h) in &golden_hashes {
        println!("[golden] frame={} instr={} vram={:016X}", f, instr, h);
        golden_txt.push_str(&format!("frame {} {} {:016X}\n", f, instr, h));
    }
    println!("[golden] vsync_final={}", hle.vsync);
    golden_txt.push_str(&format!("vsync_final {}\n", hle.vsync));
    let golden_path = if hle.use_lifted {
        "analysis/golden_lifted.txt"
    } else {
        "analysis/golden_interpreter.txt"
    };
    if shared.is_none() {
        // Nao sobrescrever o golden em modo janela (o pad muda o estado).
        let _ = std::fs::write(golden_path, golden_txt);
    }
    println!("\nPrimeiras chamadas BIOS:");
    for c in hle.calls.iter().take(60) {
        println!("  {}", c);
    }
    println!("\nRegistradores:");
    for (i, r) in cpu.regs.iter().enumerate() {
        if i % 4 == 0 {
            print!("\n  ");
        }
        print!("r{:<2}=0x{:08X} ", i, r);
    }
    println!();

    println!(
        "GPU commands: {} (fill={}, rect={}, upload={}, poly={}, copy={}), LoadImage={}",
        mem.gpu.commands,
        mem.gpu.fill_count,
        mem.gpu.rect_count,
        mem.gpu.upload_count,
        mem.gpu.poly_count,
        mem.gpu.copy_count,
        mem.gpu.uploads
    );
    println!(
        "libgs: loadImg2={} moveImg2={} moveImg={} gpucw={} clearOt={} fastSpr={}",
        gs_loadimg2, gs_moveimg2, gs_moveimg, gs_gpucw, gs_clear_ot, gs_sort_fastspr
    );
    match mem.gpu.save_bmp("analysis/runtime_dumps/vram.bmp") {
        Ok(()) => println!("VRAM (display) salva em analysis/runtime_dumps/vram.bmp"),
        Err(e) => eprintln!("Falha ao salvar VRAM: {}", e),
    }
    match mem.gpu.save_vram_bmp("analysis/runtime_dumps/vram_full.bmp") {
        Ok(()) => println!("VRAM completa salva em analysis/runtime_dumps/vram_full.bmp"),
        Err(e) => eprintln!("Falha ao salvar VRAM completa: {}", e),
    }
    let mut ops: Vec<(usize, u64)> = mem
        .gpu
        .op_count
        .iter()
        .enumerate()
        .filter(|&(_, &c)| c > 0)
        .map(|(i, &c)| (i, c))
        .collect();
    ops.sort_by(|a, b| b.1.cmp(&a.1));
    println!(
        "GP0 palavras: direct={} dma={} block={}",
        mem.gpu.words_direct, mem.gpu.words_dma, mem.gpu.words_block
    );
    println!(
        "DMA linked-list: calls={} nodes={} stop(end={} zero={} ram={} guard={})",
        mem.gpu.dma_calls,
        mem.gpu.dma_nodes,
        mem.gpu.dma_stop_end,
        mem.gpu.dma_stop_zero,
        mem.gpu.dma_stop_ram,
        mem.gpu.dma_stop_guard
    );
    println!("GP0 opcodes mais frequentes:");
    for (op, count) in ops.iter().take(24) {
        println!("  0x{:02X}: {}", op, count);
    }
    println!(
        "Texture depth: 4bit={} 8bit={} 16bit={} res={}",
        mem.gpu.depth_hist[0], mem.gpu.depth_hist[1], mem.gpu.depth_hist[2], mem.gpu.depth_hist[3]
    );
    let mut combos: Vec<(u32, u64)> = mem.gpu.combos.iter().map(|(&k, &v)| (k, v)).collect();
    combos.sort_by(|a, b| b.1.cmp(&a.1));
    println!("Draw modes mais usados:");
    for (k, c) in combos.iter().take(16) {
        println!(
            "  dmode=0x{:03X} count={} tpageX={} tpageY={} depth={}",
            k,
            c,
            (k & 0xF) * 64,
            ((k >> 4) & 1) * 256,
            (k >> 7) & 3
        );
    }
    let mut clut: Vec<(u16, u64)> = mem.gpu.clut_hist.iter().map(|(&k, &v)| (k, v)).collect();
    clut.sort_by(|a, b| b.1.cmp(&a.1));
    println!("CLUTs mais usados (raw, x=(v&0x3F)*16, y=(v>>6)&0x1FF):");
    for (c, n) in clut.iter().take(12) {
        println!(
            "  clut=0x{:04X} x={} y={} count={}",
            c,
            (c & 0x3F) * 16,
            (c >> 6) & 0x1FF,
            n
        );
    }
    let mut dz: Vec<(usize, u64)> = mem
        .gpu
        .desync_after
        .iter()
        .enumerate()
        .filter(|&(_, &c)| c > 0)
        .map(|(i, &c)| (i, c))
        .collect();
    dz.sort_by(|a, b| b.1.cmp(&a.1));
    println!("Zeros de desync atribuidos ao comando anterior:");
    for (op, count) in dz.iter().take(12) {
        println!("  0x{:02X}: {}", op, count);
    }
}

/// Hash FNV-1a de 64 bits sobre a VRAM (u16 LE). Estavel entre execucoes.
fn vram_hash(vram: &[u16]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &w in vram {
        for b in w.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

// ---------------------------------------------------------------------------
// Janela (macroquad): o jogo roda num thread e publica o framebuffer 640x480.
// Teclado -> pad do PS1 (word lida em PadRead+0x0C; 0x0800 = START).
// Use HEADLESS=1 para o modo antigo (benchmark/golden, sem janela).
// ---------------------------------------------------------------------------

fn window_conf() -> macroquad::prelude::Conf {
    macroquad::prelude::Conf {
        window_title: "Naruto - Shinobi no Sato no Jintori Kassen (recomp)".to_owned(),
        window_width: 960,
        window_height: 720,
        high_dpi: true,
        ..Default::default()
    }
}

/// Reamostrador linear 44100 -> taxa do dispositivo para a fila de audio.
/// - `pos`/amostras anteriores persistem entre callbacks do cpal.
/// - Pre-buffer de `TARGET` quadros antes de tocar (e de novo apos esvaziar).
/// - No esvaziamento mantem a ultima amostra (sem degrau ate' zero = sem estalo).
/// - Controle de taxa de +-0,5% puxa a fila para o alvo (sem descartar amostras).
struct Resampler {
    ratio: f64,
    pos: f64,
    prev: (f32, f32),
    cur: (f32, f32),
    primed: bool,
    calls: u64,
    underruns: u64,
}

impl Resampler {
    /// Alvo da fila em quadros estereo (~46 ms a 44,1 kHz).
    const TARGET: usize = 2048;

    fn new(ratio: f64) -> Self {
        Self { ratio, pos: 0.0, prev: (0.0, 0.0), cur: (0.0, 0.0), primed: false, calls: 0, underruns: 0 }
    }

    fn next(&mut self, q: &mut std::collections::VecDeque<i16>) -> (f32, f32) {
        let frames = q.len() / 2;
        if !self.primed {
            if frames >= Self::TARGET {
                self.primed = true;
            } else {
                // Enquanto enche o buffer, segura o ultimo valor (sem estalo).
                return self.cur;
            }
        }
        // Fila acima do alvo -> consome um pouco mais rapido; abaixo -> mais devagar.
        let err = (frames as f64 - Self::TARGET as f64) / Self::TARGET as f64;
        let step = self.ratio * (1.0 + (err * 0.005).clamp(-0.005, 0.005));
        self.pos += step;
        while self.pos >= 1.0 {
            if q.len() < 2 {
                // Esvaziou: segura a amostra e volta a pre-encher.
                self.primed = false;
                self.underruns += 1;
                self.pos = 0.0;
                return self.cur;
            }
            self.prev = self.cur;
            let l = q.pop_front().unwrap_or(0) as f32 / 32768.0;
            let r = q.pop_front().unwrap_or(0) as f32 / 32768.0;
            self.cur = (l, r);
            self.pos -= 1.0;
        }
        self.calls += 1;
        if self.calls % 48000 == 0 && std::env::var("LOG_AUDIO_OUT").is_ok() {
            eprintln!("[out] fila={} quadros esvaziamentos={}", q.len() / 2, self.underruns);
        }
        let f = self.pos as f32;
        (
            self.prev.0 + (self.cur.0 - self.prev.0) * f,
            self.prev.1 + (self.cur.1 - self.prev.1) * f,
        )
    }
}

fn setup_audio(shared: Arc<Shared>) -> Option<cpal::Stream> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    // NO_AUDIO=1: nao abre o dispositivo. Serve so' para os meus runs de
    // diagnostico nao disputarem o audio com o jogo do usuario. Sem a variavel,
    // nada muda.
    if std::env::var("NO_AUDIO").is_ok() {
        eprintln!("[audio] desligado por NO_AUDIO=1");
        return None;
    }
    let host = cpal::default_host();
    let device = host.default_output_device()?;
    let supported = device.default_output_config().ok()?;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = config.channels as usize;
    eprintln!(
        "[audio] dispositivo: {:?}, {} Hz, {} canais, {:?}",
        device.name().ok(),
        config.sample_rate.0,
        channels,
        sample_format
    );
    let err_fn = |e| eprintln!("[audio] erro: {}", e);
    // Reamostra 44100 (nosso mixer) -> taxa do dispositivo, com estado que
    // PERSISTE entre callbacks (antes zerava a cada bloco: estalo a cada ~10 ms e
    // fase perdida), pre-buffer, "hold" no esvaziamento e controle de taxa.
    let ratio = 44100.0f64 / config.sample_rate.0 as f64;
    let mut rs = Resampler::new(ratio);
    let stream = match sample_format {
        cpal::SampleFormat::F32 => {
            let sh = shared.clone();
            device
                .build_output_stream(
                    &config,
                    move |data: &mut [f32], _| {
                        let mut q = sh.audio.lock().unwrap();
                        for frame in data.chunks_mut(channels) {
                            let (l, r) = rs.next(&mut q);
                            if channels >= 2 {
                                frame[0] = l;
                                frame[1] = r;
                                for x in &mut frame[2..] {
                                    *x = 0.0;
                                }
                            } else {
                                frame[0] = (l + r) * 0.5;
                            }
                        }
                    },
                    err_fn,
                    None,
                )
                .ok()?
        }
        cpal::SampleFormat::I16 => {
            let sh = shared.clone();
            device
                .build_output_stream(
                    &config,
                    move |data: &mut [i16], _| {
                        let mut q = sh.audio.lock().unwrap();
                        for frame in data.chunks_mut(channels) {
                            let (l, r) = rs.next(&mut q);
                            let (l, r) = ((l * 32767.0) as i16, (r * 32767.0) as i16);
                            if channels >= 2 {
                                frame[0] = l;
                                frame[1] = r;
                                for x in &mut frame[2..] {
                                    *x = 0;
                                }
                            } else {
                                frame[0] = ((l as i32 + r as i32) / 2) as i16;
                            }
                        }
                    },
                    err_fn,
                    None,
                )
                .ok()?
        }
        _ => return None,
    };
    let _ = stream.play();
    Some(stream)
}

async fn window_loop() {
    use macroquad::prelude::*;
    let shared = Arc::new(Shared {
        fb: Mutex::new(vec![0u8; 640 * 480 * 4]),
        pad: AtomicU32::new(0),
        state: AtomicU32::new(0xFFFF_FFFF),
        vsync: AtomicU32::new(0),
        audio: Mutex::new(std::collections::VecDeque::new()),
        save_req: AtomicU32::new(0),
        load_req: AtomicU32::new(0),
        toast: AtomicU32::new(0),
        toast_vsync: AtomicU32::new(0),
    });
    let mut toast_shown: (u32, f64) = (0, 0.0);
    let _audio = setup_audio(shared.clone());
    let sh = shared.clone();
    std::thread::spawn(move || run_game(u64::MAX, Some(sh)));

    let no_render = std::env::var("NO_RENDER").is_ok();
    let force_pad: Option<u32> = std::env::var("PAD_FORCE").ok().and_then(|s| {
        u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()
    });
    let force_delay: u64 = std::env::var("PAD_DELAY")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let t_win = std::time::Instant::now();
    let mut image = Image::gen_image_color(640, 480, BLACK);
    let mut tex = Texture2D::from_image(&image);
    tex.set_filter(FilterMode::Nearest);

    let auto_start_offset: u32 = std::env::var("AUTO_START_OFFSET")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(270);
    let mut auto_title_vs: u32 = 0;
    let mut auto_pressed_at: Option<u32> = None;
    let auto_nav = std::env::var("AUTO_NAV").ok();
    let mut auto_menu_vs: u32 = 0;
    let mut auto_nav_at: Option<u32> = None;
    let pad_sweep = std::env::var("PAD_SWEEP").is_ok();
    let mut sweep_vs: u32 = 0;
    let mut last_sweep_idx: usize = usize::MAX;
    let auto_seq = std::env::var("AUTO_SEQ").is_ok();
    let mut seq_vs: u32 = 0;
    let auto_confirm = std::env::var("AUTO_CONFIRM").is_ok();
    let auto_confirm2 = std::env::var("AUTO_CONFIRM2").is_ok();
    let confirm_len: u32 = std::env::var("AUTO_CONFIRM_LEN")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    let mut confirm_menu_vs: u32 = 0;
    let mut confirm_at: Option<u32> = None;
    let mut controles = Controles::novo();

    loop {
        // Save state: F1 salva, F2 carrega (savestates/slot1.state).
        if is_key_pressed(KeyCode::F1) {
            shared.save_req.store(1, Ordering::Relaxed);
        }
        if is_key_pressed(KeyCode::F2) {
            shared.load_req.store(1, Ordering::Relaxed);
        }
        if is_quit_requested() || is_key_pressed(KeyCode::Escape) {
            break;
        }
        let mut pad = 0u32;
        if let Some(fp) = force_pad {
            let el = t_win.elapsed().as_secs();
            if el >= force_delay && el < force_delay + 2 {
                pad = fp;
            }
        } else {
            // Layout PsyQ padrao (bits ja em "ativo-alto"):
            //   D-pad: Up 0x1000, Right 0x2000, Down 0x4000, Left 0x8000
            //   Faces: Triangulo 0x0010, Circulo 0x0020, X 0x0040, Quadrado 0x0080
            //   Select 0x0100, L3 0x0200, R3 0x0400, Start 0x0800
            //   L2 0x0001, R2 0x0002, L1 0x0004, R1 0x0008
            // Teclado = estado SEGURADO; bordas/repeticao sao feitas no HLE (pad_tick).
            let map: [(KeyCode, u32); 16] = [
                (KeyCode::Up, 0x1000),
                (KeyCode::Right, 0x2000),
                (KeyCode::Down, 0x4000),
                (KeyCode::Left, 0x8000),
                (KeyCode::Z, 0x0020),      // Circulo = confirmar
                (KeyCode::X, 0x0040),      // X = cancelar/voltar
                (KeyCode::S, 0x0010),      // Triangulo
                (KeyCode::A, 0x0080),      // Quadrado
                (KeyCode::Enter, 0x0800),  // Start
                (KeyCode::Space, 0x0800),  // Start
                (KeyCode::Backspace, 0x0100), // Select
                (KeyCode::Q, 0x0004),      // L1
                (KeyCode::W, 0x0008),      // R1
                (KeyCode::D, 0x0001),      // L2
                (KeyCode::E, 0x0002),      // R2
                (KeyCode::RightShift, 0x0100), // Select
            ];
            for (k, bit) in map {
                if is_key_down(k) {
                    pad |= bit;
                }
            }
            pad |= controles.ler();
        }
        // AUTO_START: dispara UM START curto no VSync EMULADO.
        // +270 vsync apos entrar no TITLE (~4.5 s a 60 Hz), independente da
        // velocidade do emulador. Pressoes repetidas corrompem a transicao.
        if std::env::var("AUTO_START").is_ok() && force_pad.is_none() {
            let st = shared.state.load(Ordering::Relaxed);
            let vs = shared.vsync.load(Ordering::Relaxed);
            if st == 0 && vs > 0 {
                if auto_title_vs == 0 {
                    auto_title_vs = vs;
                }
                let base = auto_title_vs.saturating_add(auto_start_offset);
                if vs >= base && (vs - base) % 180 < 3 {
                    pad |= 0x0800;
                }
            }
        }
        // AUTO_ADVANCE: pressiona START periodicamente no pre-estagio/board,
        // para reproduzir o "apertar start" do jogador apos a cena aparecer.
        if std::env::var("AUTO_ADVANCE").is_ok() && force_pad.is_none() {
            let adv_rate: u32 = std::env::var("AUTO_ADV_RATE")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(120);
            let st = shared.state.load(Ordering::Relaxed);
            let vs = shared.vsync.load(Ordering::Relaxed);
            // AUTO_ADV_KEY=800: usa START (como o jogador que pula a cena).
            let adv_key: u32 = std::env::var("AUTO_ADV_KEY")
                .ok()
                .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
                .unwrap_or(0x0020);
            if st == 7 && vs > 3000 && (vs % adv_rate) < 3 {
                pad |= adv_key; // ○: avanca o dialogo automaticamente
            }
            // AUTO_BOARD_KEY=20: no board aperta ○ (confirma o dialogo de missao
            // e as escolhas) em vez de START. AUTO_BOARD_RATE = intervalo.
            // Aceita uma lista "20,2000,20,4000": um botao por aperto, em ciclo
            // (para andar no tabuleiro: confirmar, direcao, confirmar...).
            let board_keys: Vec<u32> = std::env::var("AUTO_BOARD_KEY")
                .ok()
                .map(|s| {
                    s.split(',')
                        .filter_map(|t| u32::from_str_radix(t.trim().trim_start_matches("0x"), 16).ok())
                        .collect()
                })
                .unwrap_or_default();
            let board_rate: u32 = std::env::var("AUTO_BOARD_RATE")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(300);
            if st == 3 && vs > 3000 && (vs % board_rate) < 3 {
                let board_key = if board_keys.is_empty() {
                    0x0800
                } else {
                    board_keys[((vs / board_rate) as usize) % board_keys.len()]
                };
                pad |= board_key; // START (padrao) ou AUTO_BOARD_KEY no board
            }
        }
        // AUTO_NAV=right|left|up|down: apos entrar no MENU, pulsa uma direcao
        // uma vez (VSync emulado) para testar o carrossel.
        if let Some(dir) = &auto_nav {
            let st = shared.state.load(Ordering::Relaxed);
            let vs = shared.vsync.load(Ordering::Relaxed);
            if st == 2 && vs > 0 {
                if auto_menu_vs == 0 {
                    auto_menu_vs = vs;
                }
                if auto_nav_at.is_none() && vs >= auto_menu_vs.saturating_add(120) {
                    auto_nav_at = Some(vs);
                }
                if let Some(p) = auto_nav_at {
                    // AUTO_NAV_LEN=N: segura a direcao por N vsyncs (padrao 20).
                    // Com N grande testa a repeticao do carrossel (som da catraca).
                    let nav_len: u32 = std::env::var("AUTO_NAV_LEN")
                        .ok()
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(20);
                    if vs < p.saturating_add(nav_len) {
                        pad |= match dir.as_str() {
                            "right" => 0x2000,
                            "left" => 0x8000,
                            "down" => 0x4000,
                            "up" => 0x1000,
                            "circle" => 0x0100,
                            "cross" => 0x4000,
                            _ => 0,
                        };
                    }
                }
            }
        }
        // PAD_SWEEP: no MENU, pressiona um bit do pad por vez (VSync emulado)
        // para descobrir o mapeamento bruto -> tecla virtual (0x8007770).
        if pad_sweep && force_pad.is_none() {
            let st = shared.state.load(Ordering::Relaxed);
            let vs = shared.vsync.load(Ordering::Relaxed);
            if st == 2 && vs > 0 {
                if sweep_vs == 0 {
                    sweep_vs = vs;
                }
                let el = vs.saturating_sub(sweep_vs);
                if el >= 60 {
                    // Direcoes primeiro; confirmar/START por ultimo.
                    const BITS: [u32; 16] = [
                        0x1000, 0x2000, 0x4000, 0x8000, 0x0400, 0x0800, 0x0010, 0x0020,
                        0x0040, 0x0080, 0x0100, 0x0200, 0x0001, 0x0002, 0x0004, 0x0008,
                    ];
                    let idx = ((el - 60) / 90) as usize;
                    if idx < BITS.len() {
                        if idx != last_sweep_idx {
                            last_sweep_idx = idx;
                            println!("[sweep] vsync={} bit=0x{:04X}", vs, BITS[idx]);
                        }
                        pad |= BITS[idx];
                    }
                }
            }
        }
        // AUTO_SEQ: no MENU, proximo, proximo, anterior, anterior (VSync emulado).
        if auto_seq && force_pad.is_none() {
            let st = shared.state.load(Ordering::Relaxed);
            let vs = shared.vsync.load(Ordering::Relaxed);
            if st == 2 && vs > 0 {
                if seq_vs == 0 {
                    seq_vs = vs;
                }
                let el = vs.saturating_sub(seq_vs);
                if (60..100).contains(&el) {
                    pad |= 0x4000; // Baixo
                }
                if (160..200).contains(&el) {
                    pad |= 0x2000; // Direita
                }
                if (260..300).contains(&el) {
                    pad |= 0x1000; // Cima
                }
                if (360..400).contains(&el) {
                    pad |= 0x8000; // Esquerda
                }
            }
        }
        // AUTO_CONFIRM: no MENU, pulsa ○ (0x0020) uma vez para confirmar o item.
        if auto_confirm && force_pad.is_none() {
            let st = shared.state.load(Ordering::Relaxed);
            let vs = shared.vsync.load(Ordering::Relaxed);
            if st == 2 && vs > 0 {
                if confirm_menu_vs == 0 {
                    confirm_menu_vs = vs;
                }
                if confirm_at.is_none() && vs >= confirm_menu_vs.saturating_add(120) {
                    confirm_at = Some(vs);
                }
                if let Some(p) = confirm_at {
                    if vs < p.saturating_add(confirm_len) {
                        pad |= 0x0020;
                    }
                    // AUTO_CONFIRM2: novo O 3s depois, para a tela de
                    // configuracao de controles que aparece apos o menu.
                    if auto_confirm2
                        && vs >= p.saturating_add(180)
                        && vs < p.saturating_add(180 + confirm_len)
                    {
                        pad |= 0x0020;
                    }
                }
            }
        }
        // INPUT_SCRIPT="vsync:botao_hex:duracao,...": aperta botoes em vsyncs
        // exatos (reproduzir bugs a partir de um save state).
        if let Ok(script) = std::env::var("INPUT_SCRIPT") {
            let vs = shared.vsync.load(Ordering::Relaxed);
            for item in script.split(',') {
                let f: Vec<&str> = item.split(':').collect();
                if f.len() == 3 {
                    if let (Ok(v), Ok(m), Ok(d)) = (
                        f[0].trim().parse::<u32>(),
                        u32::from_str_radix(f[1].trim().trim_start_matches("0x"), 16),
                        f[2].trim().parse::<u32>(),
                    ) {
                        if vs >= v && vs < v + d {
                            pad |= m;
                        }
                    }
                }
            }
        }
        shared.pad.store(pad, Ordering::Relaxed);

        if !no_render {
            if let Ok(fb) = shared.fb.lock() {
                image.bytes.copy_from_slice(&fb);
            }
            tex.update(&image);
            clear_background(BLACK);
            draw_texture_ex(
                &tex,
                0.0,
                0.0,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(screen_width(), screen_height())),
                    ..Default::default()
                },
            );
            draw_text(
                "Setas = D-pad   Z = O   X = X   S = Tri   A = Qua   Enter = START   Esc = sair",
                10.0,
                22.0,
                18.0,
                WHITE,
            );
            draw_text("F1 = salvar estado   F2 = carregar estado", 10.0, 42.0, 18.0, WHITE);
            // Aviso de save state por ~2,5 s.
            let t = shared.toast.swap(0, Ordering::Relaxed);
            if t != 0 {
                toast_shown = (t, get_time());
            }
            if toast_shown.0 != 0 && get_time() - toast_shown.1 < 2.5 {
                let vs = shared.toast_vsync.load(Ordering::Relaxed);
                let msg = match toast_shown.0 {
                    1 => format!("Estado salvo (savestates/estado_{:06}...)", vs),
                    2 => format!("Estado carregado (vsync {})", vs),
                    3 => "ERRO ao salvar estado (veja o console)".to_string(),
                    _ => "ERRO ao carregar estado (savestates/slot1.state existe?)".to_string(),
                };
                draw_rectangle(6.0, 50.0, 10.0 + msg.len() as f32 * 9.0, 26.0, Color::new(0.0, 0.0, 0.0, 0.7));
                draw_text(&msg, 12.0, 69.0, 20.0, YELLOW);
            }
        }
        next_frame().await;
        // Cede CPU ao thread do jogo (a janela nao pode monopolizar um core).
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    std::process::exit(0);
}

fn main() {
    let headless = std::env::var("HEADLESS").is_ok();
    let max_arg: Option<u64> = std::env::args().nth(1).and_then(|s| s.parse().ok());
    if headless {
        run_game(max_arg.unwrap_or(2_000_000), None);
        return;
    }
    macroquad::Window::from_config(window_conf(), window_loop());
}

#[cfg(test)]
mod audio_out_tests {
    use super::Resampler;
    use std::collections::VecDeque;

    /// Produtor irregular (blocos de 16,7 ms e 33,3 ms com jitter) e consumidor
    /// cpal a 48 kHz em blocos de 10 ms: depois do pre-buffer nao pode haver
    /// esvaziamento nem degrau (estalo) numa senoide de 440 Hz.
    #[test]
    fn audio_out_sem_estalo_com_jitter() {
        let mut q: VecDeque<i16> = VecDeque::new();
        let mut rs = Resampler::new(44100.0 / 48000.0);
        let mut phase = 0.0f64;
        let mut produced = 0.0f64; // amostras devidas a 44,1 kHz
        let mut out: Vec<f32> = Vec::new();
        let mut t = 0.0f64;
        let mut next_prod = 0.0f64;
        let mut k = 0u32;
        while t < 10.0 {
            // produtor: acorda em 16,7 ms ou 33,3 ms (+-3 ms de jitter)
            if t >= next_prod {
                let target = t * 44100.0;
                while produced < target {
                    let v = (phase.sin() * 12000.0) as i16;
                    q.push_back(v);
                    q.push_back(v);
                    phase += 2.0 * std::f64::consts::PI * 440.0 / 44100.0;
                    produced += 1.0;
                }
                k += 1;
                let base = if k % 3 == 0 { 0.0333 } else { 0.0167 };
                next_prod = t + base + ((k * 7919) % 7) as f64 * 0.001 - 0.003;
            }
            // consumidor: bloco de 480 quadros a cada 10 ms
            for _ in 0..480 {
                let (l, _) = rs.next(&mut q);
                out.push(l);
            }
            t += 0.010;
        }
        let start = 48000; // ignora o primeiro segundo (pre-buffer)
        let max_jump = out[start..]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        // senoide 440 Hz amp 12000/32768 a 48 kHz: passo maximo ~0,021
        assert!(max_jump < 0.03, "degrau {} (estalo)", max_jump);
        assert_eq!(rs.underruns, 0, "fila esvaziou depois do pre-buffer");
    }
}


/// Controles (Xbox, DualSense, DualShock 4...) via gilrs. Mapeamento pela
/// POSICAO dos botoes, igual ao controle do PS1: direita = Circulo (confirma
/// no jogo japones), baixo = X (volta), esquerda = Quadrado, cima = Triangulo.
/// No Xbox: B = Circulo, A = X, X = Quadrado, Y = Triangulo.
/// `PAD_A_CONFIRMA=1` troca A/B (A do Xbox passa a confirmar).
/// D-pad e analogico esquerdo viram o direcional. Varios controles somam.
struct Controles {
    gilrs: Option<gilrs::Gilrs>,
    a_confirma: bool,
}

impl Controles {
    fn novo() -> Self {
        let gilrs = match gilrs::Gilrs::new() {
            Ok(g) => {
                for (_, gp) in g.gamepads() {
                    println!("[controle] conectado: {}", gp.name());
                }
                Some(g)
            }
            Err(e) => {
                eprintln!("[controle] sem suporte a controle: {}", e);
                None
            }
        };
        Controles {
            gilrs,
            a_confirma: std::env::var("PAD_A_CONFIRMA").map_or(false, |v| v != "0"),
        }
    }

    /// Bits do pad do PS1 (ativo-alto) dos controles conectados.
    fn ler(&mut self) -> u32 {
        use gilrs::{Axis, Button, EventType};
        let Some(g) = self.gilrs.as_mut() else { return 0 };
        while let Some(ev) = g.next_event() {
            match ev.event {
                EventType::Connected => {
                    println!("[controle] conectado: {}", g.gamepad(ev.id).name());
                }
                EventType::Disconnected => println!("[controle] desconectado"),
                _ => {}
            }
        }
        let (ok, volta) = if self.a_confirma {
            (Button::South, Button::East)
        } else {
            (Button::East, Button::South)
        };
        let map: [(Button, u32); 16] = [
            (Button::DPadUp, 0x1000),
            (Button::DPadRight, 0x2000),
            (Button::DPadDown, 0x4000),
            (Button::DPadLeft, 0x8000),
            (ok, 0x0020),                    // Circulo
            (volta, 0x0040),                 // X
            (Button::North, 0x0010),         // Triangulo
            (Button::West, 0x0080),          // Quadrado
            (Button::Start, 0x0800),
            (Button::Select, 0x0100),
            (Button::LeftTrigger, 0x0004),   // L1 (LB)
            (Button::RightTrigger, 0x0008),  // R1 (RB)
            (Button::LeftTrigger2, 0x0001),  // L2 (LT)
            (Button::RightTrigger2, 0x0002), // R2 (RT)
            (Button::LeftThumb, 0x0200),     // L3
            (Button::RightThumb, 0x0400),    // R3
        ];
        let mut pad = 0u32;
        for (_, gp) in g.gamepads() {
            for (b, bit) in map {
                if gp.is_pressed(b) {
                    pad |= bit;
                }
            }
            // Gatilhos analogicos (alguns drivers so' mandam o eixo).
            if gp.value(Axis::LeftZ) > 0.5 {
                pad |= 0x0001;
            }
            if gp.value(Axis::RightZ) > 0.5 {
                pad |= 0x0002;
            }
            let x = gp.value(Axis::LeftStickX);
            let y = gp.value(Axis::LeftStickY);
            const ZONA: f32 = 0.5;
            if y > ZONA {
                pad |= 0x1000;
            }
            if y < -ZONA {
                pad |= 0x4000;
            }
            if x > ZONA {
                pad |= 0x2000;
            }
            if x < -ZONA {
                pad |= 0x8000;
            }
        }
        pad
    }
}
