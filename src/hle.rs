use crate::cpu::CpuContext;
use crate::iso::{self, DiscFile};
use crate::memory::Memory;
use std::collections::VecDeque;

/// (endereço do stub, vetor, função)
pub const BIOS_STUBS: &[(u32, u8, u8)] = &[
    (0x8003_5708, 0xA0, 0x39), // InitHeap
    (0x8003_5718, 0xA0, 0x70), // _bu_init
    (0x8003_5728, 0xB0, 0x08), // OpenEvent
    (0x8003_5738, 0xB0, 0x09), // CloseEvent
    (0x8003_5748, 0xB0, 0x0B), // TestEvent
    (0x8003_5758, 0xB0, 0x0C), // EnableEvent
    (0x8003_5798, 0xB0, 0x32), // open
    (0x8003_57A8, 0xB0, 0x33), // lseek
    (0x8003_57B8, 0xB0, 0x34), // read
    (0x8003_57C8, 0xB0, 0x35), // write
    (0x8003_57D8, 0xB0, 0x36), // close
    (0x8003_57E8, 0xB0, 0x43), // nextfile
    (0x8003_5A98, 0xB0, 0x42), // firstfile2
    (0x8003_7348, 0xB0, 0x5B), // ChangeClearPAD
    (0x8003_7358, 0xC0, 0x0A), // ChangeClearRCnt
    (0x8003_7A90, 0xA0, 0x72), // _96_remove
    (0x8003_7AA8, 0xB0, 0x17), // ReturnFromException
    (0x8003_7AB8, 0xB0, 0x18), // ResetEntryInt
    (0x8003_7AC8, 0xB0, 0x19), // HookEntryInt
    (0x8003_E518, 0xA0, 0x44), // FlushCache
    (0x8004_1EA8, 0xA0, 0x49), // GPU_cw
    (0x8004_65A8, 0xC0, 0x02), // SysEnqIntRP
    (0x8004_65B8, 0xC0, 0x03), // SysDeqIntRP
    (0x8005_4C88, 0xA0, 0xAB), // _card_info
    (0x8005_4C98, 0xA0, 0xAC), // _card_load
    (0x8005_4CA8, 0xB0, 0x5D), // _card_wait
    (0x8005_4CF8, 0xB0, 0x4E), // _card_write
    (0x8005_4D08, 0xB0, 0x50), // _new_card
    (0x8005_50A8, 0xB0, 0x12), // InitPAD2
    (0x8005_50B8, 0xB0, 0x13), // StartPAD2
    (0x8005_50C8, 0xB0, 0x15), // PAD_init2
    (0x8005_51E8, 0xB0, 0x4A), // InitCARD2
    (0x8005_51F8, 0xB0, 0x4B), // StartCARD2
    (0x8005_5208, 0xB0, 0x4C), // StopCARD2
    (0x8005_5878, 0xB0, 0x4F), // _card_read
    (0x8005_5888, 0xB0, 0x5C), // _card_status
    (0x8003_9718, 0xB0, 0x07), // DeliverEvent
    (0x8004_A868, 0xB0, 0x0A), // WaitEvent
];

pub fn stub_for(pc: u32) -> Option<(u8, u8)> {
    BIOS_STUBS.iter().find(|(a, _, _)| *a == pc).map(|(_, v, f)| (*v, *f))
}

/// Funções PsyQ que dependem de hardware e podem ser substituídas por stubs
/// enquanto o runtime não implementa CD/GPU/timers de verdade.
pub const PSYQ_HOOKS: &[(u32, &str)] = &[
    (0x8003_BF6C, "CD_sync"),
    (0x8003_C1EC, "CD_ready"),
    (0x8003_C4B4, "CD_cw"),
    (0x8003_CB58, "CD_init"),
    (0x8003_CD38, "CD_datasync"),
    (0x8003_9E78, "CdInit"),
    (0x8003_D1C8, "CdControl"),
    (0x8003_D304, "CdControlF"),
    (0x8003_D438, "CdControlB"),
    (0x8003_DCD8, "CdRead"),
    (0x8003_AA38, "CdRead2"),
    (0x8003_DE74, "CdReadSync"),
    (0x8003_A048, "CdSearchFile"),
    (0x8002_D070, "ReadFileByName"),
    (0x8002_D7F8, "ReadFileById"),
    (0x8002_D160, "ReadById"),
    (0x8002_D118, "WaitRead"),
    (0x8001_796C, "CdBusy"),
    (0x8003_5AA8, "InitHeap3"),
    (0x8003_5B08, "malloc3"),
    (0x8003_5BB8, "free3"),
    (0x8003_F324, "DrawSync"),
    (0x8003_7138, "VSync"),
    (0x8003_7458, "VSyncCallback"),
    (0x8003_73F8, "InterruptCallback"),
    (0x8004_61E8, "PadGetState"),
    (0x8002_DF30, "PoolAlloc"),
    (0x8002_DFE4, "PoolFree"),
    (0x8003_F810, "ClearOt"),
    (0x8004_5A68, "GsDrawOt"),
    (0x8003_F5D0, "LoadImage"),
    (0x8002_EB70, "PadRead"),
];

pub fn psyq_hook_for(pc: u32) -> Option<&'static str> {
    PSYQ_HOOKS.iter().find(|(a, _)| *a == pc).map(|(_, n)| *n)
}

pub fn handle_psyq(name: &str, cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let a0 = cpu.read_reg(4);
    let a1 = cpu.read_reg(5);
    let a2 = cpu.read_reg(6);
    let a3 = cpu.read_reg(7);
    // Args 5..7 vem na pilha do chamador (sp+16, +20, +24).
    let sp = cpu.read_reg(29);
    let st5 = mem.read_u32(sp.wrapping_add(16));
    let st6 = mem.read_u32(sp.wrapping_add(20));
    let st7 = mem.read_u32(sp.wrapping_add(24));
    // LOG_HLE_FROM=vsync: loga toda chamada HLE a partir desse vsync (exceto VSync).
    if let Some(from) = std::env::var("LOG_HLE_FROM").ok().and_then(|v| v.parse::<u32>().ok()) {
        if hle.vsync >= from && name != "VSync" {
            eprintln!(
                "[hle] vs={} {} ra=0x{:08X} a0=0x{:08X} a1=0x{:08X} a2=0x{:08X} a3=0x{:08X} stk5=0x{:08X}",
                hle.vsync, name, cpu.read_reg(31), a0, a1, a2, a3, st5
            );
        }
    }
    if hle.verbose
        && hle.calls.len() < 800
        && (a3 != 0 || matches!(name, "ReadById" | "ReadFileByName" | "ReadFileById" | "CdRead"))
    {
        eprintln!(
            "[cb] {} a0=0x{:08X} a1=0x{:08X} a2=0x{:08X} a3=0x{:08X} stk=({:08X},{:08X},{:08X})",
            name, a0, a1, a2, a3, st5, st6, st7
        );
    }
    if hle.verbose && hle.calls.len() < 800 {
        hle.calls.push(format!("psyq:{}", name));
        eprintln!(
            "[psyq] {} a0=0x{:08X} a1=0x{:08X} a2=0x{:08X}",
            name, a0, a1, a2
        );
    }
    match name {
        "VSync" => {
            // PsyQ: VSync(0) espera o proximo vblank; VSync(-1) LE o contador de
            // frames (nao incrementa); VSync(1) devolve o contador de hblank.
            // Antes o contador subia a cada chamada, entao um poll de VSync(-1)
            // "passava" um frame por leitura e timers ficavam errados.
            let mode = a0 as i32;
            crate::gpu::FRAME_VS.store(hle.vsync, std::sync::atomic::Ordering::Relaxed);
            if crate::gpu::frame_order_on() {
                if mode >= 0 {
                    println!("[fo] vs={} VSync({}) ra=0x{:08X} estado={} gpu_cmds={} rect={} poly={} area={:?}", hle.vsync, mode, cpu.read_reg(31), mem.read_u32(0x8006_D760), mem.gpu.commands, mem.gpu.rect_count, mem.gpu.poly_count, mem.gpu.draw_area);
                }
            }
            if std::env::var("LOG_VSYNC_MODE").is_ok() {
                let st = mem.read_u32(0x8006_D760);
                static SEEN: std::sync::Mutex<Vec<(u32, i32)>> = std::sync::Mutex::new(Vec::new());
                let mut g = SEEN.lock().unwrap();
                if !g.contains(&(st, mode)) {
                    g.push((st, mode));
                    eprintln!("[vsync-mode] estado={} VSync({}) ra=0x{:08X} vsync={}", st, mode, cpu.read_reg(31), hle.vsync);
                }
            }
            match mode {
                m if m < 0 => cpu.write_reg(2, hle.vsync),
                1 => cpu.write_reg(2, hle.vsync.saturating_mul(2)),
                _ => {
                    // VSync(n>=2) espera n vblanks desde a ultima chamada: e' assim
                    // que o jogo roda a 30 fps no Story Mode (estado 7 chama
                    // VSync(2) de 0x80011DB0). Antes todo modo >=0 avancava so' 1
                    // vblank, entao o jogo rodava a 200%. Nossa CPU e' "instantanea"
                    // em relacao ao vblank, entao esperar n = avancar n vblanks.
                    // VSYNC_LEGACY=1: comportamento antigo (1 vblank por chamada), so' p/ comparar.
                    let n_vb: u32 = if mode >= 2 && std::env::var("VSYNC_LEGACY").is_err() {
                        (mode as u32).min(8)
                    } else {
                        1
                    };
                    hle.vsync = hle.vsync.wrapping_add(n_vb);
                    // GP1(05)/GP1(08) passam a valer na borda do VSync: o frame
                    // apresentado usa o display start latcheado, nao o "ao vivo"
                    // (o jogo troca o buffer logo apos desenhar o proximo frame).
                    mem.gpu.display_latched = mem.gpu.display;
                    mem.gpu.snapshot_display();
                    // O update de pad do jogo (0x8002E458) so' processa quando
                    // este flag e' setado. Ele era setado pelo handler de
                    // VBlank do pad (0x80047920), que trava no JOY_STAT. Setar
                    // o flag aqui faz o update rodar (PadGetState e' HLE).
                    if std::env::var("NO_PAD_FLAG").is_err() {
                        mem.write_u32(0x8006_CBA4, 1);
                    }
                    // Fiel ao libetc: todo vblank executa o callback registrado
                    // via VSyncCallback (no jogo, 0x8001205C). Esse callback roda
                    // a atualizacao por frame, os timers e o callback de stream
                    // do CD (gp+0xF4 = 0x80026E24). Era isso que faltava para o
                    // pre-estagio avancar sem nenhum atalho.
                    let cur_state = mem.read_u32(0x8006_D760);
                    // Callbacks do ULTIMO vblank desta espera. Os n-1 anteriores
                    // (VSync(2)) sao disparados pelo laco principal, espacados de
                    // 16,67 ms com o audio misturado entre eles (Hle::queue_vblank).
                    // Antes os dois ticks rodavam colados e as notas da musica
                    // saiam agrupadas a 30 Hz (ritmo "manco").
                    hle.vblank_debt = n_vb - 1;
                    let cur_state = mem.read_u32(0x8006_D760);
                    hle.queue_vblank(cur_state);
                    if hle.vsync == 1900 || hle.vsync == 2300 {
                        mem.gpu.order_dump = true;
                        mem.gpu.order_count = 0;
                        mem.gpu.order_poly = 0;
                    }
                    if hle.vsync == 1902 || hle.vsync == 2302 {
                        mem.gpu.order_dump = false;
                    }
                    if hle.vsync == 2200 {
                        mem.gpu.poly_watch = true;
                        mem.gpu.poly_watch_n = 0;
                    }
                    cpu.write_reg(2, 0)
                }
            }
        }
        "VSyncCallback" => {
            // PsyQ: registra o callback de VBlank. Guardamos para disparar 1x/frame.
            hle.vblank_cb = a0;
            if std::env::var("LOG_INTR").is_ok() {
                eprintln!("[vbreg] VSyncCallback a0=0x{:08X}", a0);
            }
            cpu.write_reg(2, 1);
        }
        "InterruptCallback" => {
            // libintr: registra callback por fonte de interrupcao (0 = VBlank).
            // O dispatcher da BIOS (0x80037BB0) chamaria isso no VBlank; aqui
            // guardamos e disparamos a IRQ 0 na fila de VBlank do HLE.
            let irq = a0 as usize;
            if irq < hle.intr_cbs.len() {
                hle.intr_cbs[irq] = a1;
            }
            if hle.verbose {
                if std::env::var("LOG_INTR").is_ok() {
                eprintln!("[intr] InterruptCallback irq={} func=0x{:08X}", irq, a1);
            }
            }
            cpu.write_reg(2, 0);
        }
        "PadGetState" => {
            // libpad depende do SIO (nao emulado). O update de pad do jogo
            // (0x8002E4E8) zera o estado do controle quando PadGetState < 2,
            // entao a tela de "numero de jogadores" ignora os botoes. Reporta
            // pad estavel (3) nos dois ports; PadRead continua fornecendo os
            // botoes.
            let port = a0;
            // 6 = PadStateStable (o jogo checa 2 e 6 em 0x8002E538).
            // Port 1 fica desconectado: na tela de numero de jogadores o
            // Player 2 e' COM.
            let st = if port == 0 { 6 } else { 0 };
            if std::env::var("LOG_PAD").is_ok() {
                eprintln!(
                    "[pad] PadGetState(port={}) -> {} vsync={}",
                    port, st, hle.vsync
                );
            }
            cpu.write_reg(2, st);
        }
        "CdSearchFile" => {
            let fname = mem.read_cstring(a1, 256);
            if let Some(f) = hle.find_iso(&fname) {
                hle.write_cdlfile(mem, a0, f.lba, f.size, &f.name);
                cpu.write_reg(2, a0);
                if hle.verbose {
                    eprintln!(
                        "[cd] CdSearchFile({}) -> LBA {} size {}",
                        fname, f.lba, f.size
                    );
                }
            } else {
                cpu.write_reg(2, 0);
            }
        }
        "ReadFileByName" => {
            let fname = mem.read_cstring(a0, 256);
            if let Some(f) = hle.find_iso(&fname) {
                let data = hle.read_lba(f.lba, f.size);
                hle.copy_to_ram(mem, a1, &data, a2);
                cpu.write_reg(2, 1);
                if hle.verbose {
                    eprintln!(
                        "[cd] ReadFileByName({}) -> 0x{:08X} ({} bytes)",
                        fname,
                        a1,
                        (a2 as usize).min(data.len())
                    );
                }
            } else {
                cpu.write_reg(2, 0);
            }
        }
        "ReadFileById" => {
            let id = a0;
            let table = mem.read_u32(0x8006_D718);
            let table = if table == 0 { 0x8005_5898 } else { table };
            let lba = mem.read_u32(table.wrapping_add(id.wrapping_mul(8)));
            let fsize = mem.read_u32(table.wrapping_add(id.wrapping_mul(8)).wrapping_add(4));
            if id == 0x306 || id == 44 {
                eprintln!(
                    "[readfile] id={} dest=0x{:08X} size={} table=0x{:08X} lba={} fsize={}",
                    id, a1, a2, table, lba, fsize
                );
            }
            if lba > 0 && lba < 0x10000 && fsize > 0 && fsize < 0x20_0000 {
                hle.drain_reads(mem);
                let data = hle.read_lba(lba, fsize);
                hle.copy_to_ram(mem, a1, &data, a2);
                if a1 == 0x800A_D450 {
                    hle.detect_overlay(lba);
                }
                // A funcao real devolve o numero de bytes lidos (>0 = sucesso).
                // Vários callers (ex.: 0x8001A500) fazem `beqz v0` e pulam o
                // memcpy/copia da fonte se devolvermos 0. Era a causa da tabela
                // de strings/fonte ausente em 0x80089DB8.
                cpu.write_reg(2, fsize);
            } else {
                cpu.write_reg(2, 0);
            }
        }
        "ReadById" => {
            // Fun_8002D160(id, dest, size): lê a entrada `id` da tabela de arquivos.
            let id = a0;
            hle.last_reads.push_back((id, a1, a2, a3));
            while hle.last_reads.len() > 16 {
                hle.last_reads.pop_front();
            }
            if std::env::var("LOG_CDORDER").is_ok() {
                eprintln!(
                    "[cd-order] ReadById id={} dest=0x{:08X} size={} cb=0x{:08X} ra=0x{:08X} fila={} cb_queue={}",
                    id, a1, a2, a3, cpu.read_reg(31), hle.read_queue.len(), hle.cb_queue.len()
                );
            }
            let table = mem.read_u32(0x8006_D718);
            let table = if table == 0 { 0x8005_5898 } else { table };
            let lba = mem.read_u32(table.wrapping_add(id.wrapping_mul(8)));
            let fsize = mem.read_u32(table.wrapping_add(id.wrapping_mul(8)).wrapping_add(4));
            if lba > 0 && lba < 0x10000 && fsize > 0 && fsize < 0x20_0000 {
                let sp = cpu.read_reg(29);
                // O ReadById original (0x8002D160) SEMPRE repassa o 5o argumento
                // (pilha, sp+0x10) para o callback como a0 -- para qualquer
                // callback, nao so' os de overlay. Exemplos:
                //  - overlay loader (0x8002DD80): a0 = ID do modulo (fim do heap).
                //  - pecas do board (0x8001A770, via 0x8002D838): a0 = slot do
                //    jogador -> imagem em x=320+slot*128 e CLUT na linha 245+slot.
                //    Com a0=0 fixo, a peca do 2o jogador sobrescrevia a do 1o
                //    (Naruto com a paleta/sprite do Mizuki, "cores invertidas") e a
                //    do 2o jogador era desenhada de VRAM vazia (quadrado escuro).
                let cb_arg = mem.read_u32(sp.wrapping_add(0x10));
                let is_overlay = a1 == 0x800A_D450;
                let has_cb = hle.call_read_cb && (0x8000_0000..0x8020_0000).contains(&a3);
                if is_overlay || !has_cb {
                    // Overlay: o jogo salta para 0x800AD450 logo apos a chamada,
                    // entao a copia TEM de ser sincrona. Sem callback idem.
                    hle.drain_reads(mem);
                    let data = hle.read_lba(lba, a2);
                    hle.copy_to_ram(mem, a1, &data, a2);
                    if is_overlay {
                        hle.detect_overlay(lba);
                    }
                    if has_cb {
                        hle.cb_queue.push_back((a3, cb_arg));
                        hle.cb_fired += 1;
                        // Overlay ja' foi copiado de forma sincrona: o callback
                        // (que atualiza gp+0x168, o fim do modulo/heap) roda ja'
                        // na proxima instrucao. Antes eram +5000 instrucoes, e o
                        // jogo chamava set_from_end com o heap velho.
                        hle.cb_at = cpu.instructions;
                        eprintln!(
                            "[cb-queue] overlay id={} dest=0x{:08X} size={} cb=0x{:08X}",
                            id, a1, a2, a3
                        );
                    }
                } else if std::env::var("CD_SYNC").is_ok() {
                    // Diagnostico: copia sincrona (como antes da FIFO) para testar
                    // se o loader le o pack antes da copia.
                    hle.drain_reads(mem);
                    let data = hle.read_lba(lba, a2);
                    hle.copy_to_ram(mem, a1, &data, a2);
                    if has_cb {
                        hle.cb_queue.push_back((a3, cb_arg));
                        hle.cb_fired += 1;
                        hle.cb_at = cpu.instructions.saturating_add(5000);
                    }
                    eprintln!(
                        "[cd-sync] ReadById id={} lba={} dest=0x{:08X} size={} cb=0x{:08X} arg={}",
                        id, lba, a1, a2, a3, cb_arg
                    );
                } else {
                    // Dados (heap): enfileira; a copia acontece no disparo (FIFO).
                    hle.read_queue.push_back(ReadReq {
                        lba,
                        dest: a1,
                        size: a2,
                        cb: a3,
                        arg: cb_arg,
                    });
                    hle.cb_fired += 1;
                    hle.cb_at = cpu.instructions.saturating_add(5000);
                    eprintln!(
                        "[cd-queue] ReadById id={} lba={} dest=0x{:08X} size={} cb=0x{:08X} arg={} pc=0x{:08X}",
                        id, lba, a1, a2, a3, cb_arg, cpu.last_pc
                    );
                }
                if a1 >= 0x800A_D450 {
                    hle.loaded_overlay_end = hle.loaded_overlay_end.max(a1.saturating_add(a2));
                }
                if hle.verbose && hle.calls.len() < 800 {
                    eprintln!(
                        "[cd] ReadById({}) -> LBA {} size {} -> 0x{:08X}",
                        id, lba, fsize, a1
                    );
                }
            } else {
                // Antes isso era silencioso: o callback nunca disparava e o dado
                // nunca chegava (candidato a "fonte/texto ausente").
                eprintln!(
                    "[cd] ReadById id={} IGNORADO (tabela: lba={} size={}) dest=0x{:08X} size_arg={} cb=0x{:08X} ra=0x{:08X}",
                    id, lba, fsize, a1, a2, a3, cpu.read_reg(31)
                );
            }
            cpu.write_reg(2, 1);
        }
        "WaitRead" => {
            // WaitRead(a0=cb): no original, chama o cb a cada VSync ate' acabar.
            if hle.call_read_cb && (0x8000_0000..0x8020_0000).contains(&a0) {
                hle.cb_queue.push_back((a0, 0));
                hle.cb_fired += 1;
                hle.cb_at = cpu.instructions.saturating_add(5000);
                if std::env::var("LOG_CD").is_ok() {
                    eprintln!("[cb-fire] WaitRead cb=0x{:08X}", a0);
                }
            }
            cpu.write_reg(2, 0)
        }
        "CdBusy" => {
            // 0x8001796C original: return carregador(0x800891E8) != 0. O estado
            // 2 ("dados lidos, falta subir para a SPU") so' volta a 0 no
            // VSyncCallback, que faz o PoolFree do buffer. Antes o HLE so'
            // olhava as filas: o jogo seguia com o buffer ainda preso e o
            // proximo PoolAlloc (fiel ao original) falhava.
            let estado = mem.read_u32(0x8008_91E8);
            let ocupado = !hle.read_queue.is_empty() || !hle.cb_queue.is_empty() || estado != 0;
            cpu.write_reg(2, ocupado as u32);
        }
        "InitHeap3" => {
            if std::env::var("LOG_HEAP").is_ok() {
                eprintln!(
                    "[heap] InitHeap3 a0=0x{:08X} a1=0x{:08X} ra=0x{:08X} pc=0x{:08X}",
                    a0,
                    a1,
                    cpu.read_reg(31),
                    cpu.pc
                );
            }
            // PsyQ InitHeap3 retorna imediatamente se addr==0 ou size==0 (no-op).
            if a0 != 0 && a1 != 0 {
                hle.heap_start = a0;
                hle.heap_size = a1;
                hle.heap_ptr = a0;
                hle.heap_end = a0.saturating_add(a1);
                hle.heap_free.clear();
                heap3::init(mem, a0, a1);
            }
            cpu.write_reg(2, 0);
        }
        "malloc3" if heap3::ativo(mem) => {
            let r = heap3::malloc(mem, a0);
            if std::env::var("LOG_HEAP").is_ok() {
                eprintln!("[heap] malloc3(0x{:X}) -> 0x{:08X} ra=0x{:08X}", a0, r, cpu.read_reg(31));
            }
            cpu.write_reg(2, r);
        }
        "free3" if heap3::ativo(mem) => {
            if std::env::var("LOG_HEAP").is_ok() {
                eprintln!("[heap] free3(0x{:08X}) ra=0x{:08X}", a0, cpu.read_reg(31));
            }
            heap3::free(mem, a0);
            cpu.write_reg(2, 0);
        }
        "PoolAlloc" if heap3::ativo(mem) => {
            let r = heap3::pool_alloc(mem, cpu.read_reg(28), a0);
            if r == 0 {
                eprintln!("[heap] PoolAlloc(0x{:X}) FALHOU ra=0x{:08X} (vsync={})", a0, cpu.read_reg(31), hle.vsync);
            }
            cpu.write_reg(2, r);
        }
        "PoolFree" if heap3::ativo(mem) => {
            heap3::pool_free(mem, cpu.read_reg(28), a0);
            cpu.write_reg(2, 0);
        }
        "malloc3" => {
            let size8 = (a0 + 7) & !7;
            let total = size8.saturating_add(8);
            let mut block = 0u32;
            if let Some(i) = (0..hle.heap_free.len()).find(|&i| hle.heap_free[i].1 >= total) {
                let (ba, bs) = hle.heap_free[i];
                if bs >= total.saturating_add(16) {
                    hle.heap_free[i] = (ba + total, bs - total);
                } else {
                    hle.heap_free.remove(i);
                }
                block = ba;
            } else {
                let p = hle.heap_ptr;
                if p != 0 && p.saturating_add(total) <= hle.heap_end {
                    hle.heap_ptr = p + total;
                    block = p;
                }
            }
            let ret = if block != 0 {
                // Header em ret-4, no formato que 0x8002DEC4 espera: (words-1) unidades de 8.
                mem.write_u32(block.wrapping_add(4), size8 / 8 + 1);
                block.wrapping_add(8)
            } else {
                0
            };
            if hle.verbose && hle.calls.len() < 900 {
                eprintln!(
                    "[heap] malloc3(0x{:X}) -> 0x{:08X} (ptr=0x{:08X} end=0x{:08X})",
                    size8, ret, hle.heap_ptr, hle.heap_end
                );
            }
            cpu.write_reg(2, ret);
        }
        "free3" => {
            let p = a0;
            if p >= 8 {
                let hdr = mem.read_u32(p.wrapping_sub(4));
                if hdr > 1 {
                    let size8 = (hdr - 1) & 0x1FFF_FFFF;
                    let size8 = size8.wrapping_mul(8);
                    // Mesma protecao do PoolFree: liberacao dupla e' ignorada
                    // (senao o bloco ia para a lista 2x e era entregue a 2 donos).
                    hle.heap_release(p.wrapping_sub(8), size8.saturating_add(8));
                }
            }
            cpu.write_reg(2, 0);
        }
        "PoolAlloc" => {
            // Junta blocos livres vizinhos antes de procurar (tambem conserta
            // listas ja' fragmentadas vindas de um save state antigo).
            hle.heap_coalesce();
            let size8 = (a0 + 7) & !7;
            let total = size8.saturating_add(8);
            let mut block = 0u32;
            if let Some(i) = (0..hle.heap_free.len()).find(|&i| hle.heap_free[i].1 >= total) {
                let (ba, bs) = hle.heap_free[i];
                if bs >= total.saturating_add(16) {
                    hle.heap_free[i] = (ba + total, bs - total);
                } else {
                    hle.heap_free.remove(i);
                }
                block = ba;
            } else {
                let p = hle.heap_ptr;
                if p != 0 && p.saturating_add(total) <= hle.heap_end {
                    hle.heap_ptr = p + total;
                    block = p;
                }
            }
            let ret = if block != 0 {
                mem.write_u32(block.wrapping_add(4), size8 / 8 + 1);
                block.wrapping_add(8)
            } else {
                let maior = hle.heap_free.iter().map(|b| b.1).max().unwrap_or(0);
                let livre: u32 = hle.heap_free.iter().map(|b| b.1).sum();
                eprintln!(
                    "[heap] PoolAlloc(0x{:X}) FALHOU ra=0x{:08X}: ptr=0x{:08X} fim=0x{:08X} (resta 0x{:X}), {} blocos livres somando 0x{:X}, maior 0x{:X}",
                    a0, cpu.read_reg(31), hle.heap_ptr, hle.heap_end,
                    hle.heap_end.saturating_sub(hle.heap_ptr), hle.heap_free.len(), livre, maior
                );
                0
            };
            hle.pool_saved_heap = ret;
            cpu.write_reg(2, ret);
        }
        "PoolFree" => {
            let p = if a0 < 8 && hle.pool_saved_heap >= 8 {
                // Alguns callers nao passam o ponteiro; usa o ultimo pool.
                hle.pool_saved_heap
            } else {
                a0
            };
            if p >= 8 {
                let hdr = mem.read_u32(p.wrapping_sub(4));
                if hdr > 1 {
                    let size8 = (hdr - 1).wrapping_mul(8);
                    hle.heap_release(p.wrapping_sub(8), size8.saturating_add(8));
                }
            }
            hle.pool_saved_heap = 0;
            cpu.write_reg(2, 0);
        }
        "LoadImage" => {
            // LoadImage(RECT *rect, u_long *src): sobe a imagem para a VRAM.
            // Lê o RECT da RAM, converte os words (2 pixels de 16 bits por word)
            // e escreve direto na VRAM emulada.
            let x = mem.read_u16(a0) as u32;
            let y = mem.read_u16(a0.wrapping_add(2)) as u32;
            let w = mem.read_u16(a0.wrapping_add(4)) as u32;
            let h = mem.read_u16(a0.wrapping_add(6)) as u32;
            // Ha um TIM do pack do titulo (o 3o, duplicata das paletas) cujo RECT
            // sai com lixo (w=0x15E8) por ler uma entrada de merge nao inicializada.
            // Nao deixa isso escrever um retangulo gigante e corromper a VRAM.
            if w == 0 || h == 0 || w > 1024 || h > 512 || x > 1023 || y > 511 {
                eprintln!(
                    "[gpu] LoadImage invalido {}x{} -> ({},{}) ignorado (ra=0x{:08X} a0=0x{:08X} src=0x{:08X} d0={:08X} d1={:08X} d2={:08X} d3={:08X})",
                    w, h, x, y, cpu.read_reg(31), a0, a1,
                    mem.read_u32(a1),
                    mem.read_u32(a1.wrapping_add(4)),
                    mem.read_u32(a1.wrapping_add(8)),
                    mem.read_u32(a1.wrapping_add(12))
                );
                cpu.write_reg(2, 0);
                return;
            }
            // LOG_LOADIMAGE=y0,y1: loga LoadImage que toca as linhas [y0,y1].
            if let Ok(r) = std::env::var("LOG_LOADIMAGE") {
                let v: Vec<u32> = r.split(',').filter_map(|t| t.trim().parse().ok()).collect();
                if v.len() == 2 && y <= v[1] && y + h > v[0] {
                    let words: Vec<String> = (0..8)
                        .map(|k| format!("{:08X}", mem.read_u32(a1.wrapping_add(4 * k))))
                        .collect();
                    eprintln!(
                        "[loadimage] ({},{}) {}x{} ra=0x{:08X} rect@0x{:08X} src=0x{:08X} vsync={} [{}]",
                        x, y, w, h, cpu.read_reg(31), a0, a1, hle.vsync, words.join(" ")
                    );
                    // Dentro de 0x8001ECA4 (LoadTim com override): s0/s1 = RECTs
                    // de override da imagem/CLUT; o chamador fica em sp+0x38.
                    let ra = cpu.read_reg(31);
                    if ra == 0x8001_EDFC || ra == 0x8001_EF20 {
                        let rd = |m: &mut Memory, p: u32| -> String {
                            if p == 0 { return "nulo".into(); }
                            format!("({},{},{},{})", m.read_u16(p) as i16, m.read_u16(p + 2) as i16,
                                    m.read_u16(p + 4) as i16, m.read_u16(p + 6) as i16)
                        };
                        let s0 = cpu.read_reg(16);
                        let s1 = cpu.read_reg(17);
                        let caller = mem.read_u32(sp.wrapping_add(0x38));
                        let (r0, r1) = (rd(mem, s0), rd(mem, s1));
                        eprintln!(
                            "[loadimage]   caller=0x{:08X} override_img@0x{:08X}={} override_clut@0x{:08X}={}",
                            caller, s0, r0, s1, r1
                        );
                    }
                }
            }
            if crate::gpu::frame_order_on() {
                println!("[fo] vs={} LoadImage ({},{}) {}x{} ra=0x{:08X}", hle.vsync, x, y, w, h, cpu.read_reg(31));
            }
            let total = w.saturating_mul(h);
            let mut pixels = Vec::with_capacity(total as usize);
            let mut p = a1;
            let mut left = total;
            while left >= 1 {
                let word = mem.read_u32(p);
                pixels.push(word as u16);
                left -= 1;
                if left >= 1 {
                    pixels.push((word >> 16) as u16);
                    left -= 1;
                }
                p = p.wrapping_add(4);
            }
            mem.gpu.upload_rect(x, y, w, h, &pixels);
            if hle.verbose {
                eprintln!("[gpu] LoadImage {}x{} -> ({},{}) ra=0x{:08X}", w, h, x, y, cpu.read_reg(31));
            }
            cpu.write_reg(2, 0);
        }
        "PadRead" => {
            // FUN_8002EB70(port, out): o jogo le os botoes em out+0x0C.
            // (Bit 0x0800 = START, conforme o update do TITLE em 0x800ADA8C.)
            // O jogo acumula tres campos distintos: +0x08 (pressed/borda),
            // +0x0C (held) e +0x10 (released). Preencher so o +0x0C fazia o
            // confirmar funcionar mas a navegacao (borda) nao.
            let out = a1;
            for k in 0..0x14u32 {
                mem.write_u8(out.wrapping_add(k), 0);
            }
            // Porta 0 e' o controle do jogador 1; as demais ficam
            // desconectadas (0). Antes o mesmo pad era devolvido para TODAS as
            // portas (0-3 e 16-19) e a tela de "numero de jogadores", que varre
            // os controles para ver em qual voce apertou O, nao conseguia
            // atribuir o Player 1.
            let (held, pressed, repeat) = if a0 == 0 {
                (hle.pad_buttons, hle.pad_pressed, hle.pad_repeat)
            } else {
                (0, 0, 0)
            };
            if std::env::var("LOG_PAD").is_ok() {
                eprintln!(
                    "[pad] PadRead a0={} held=0x{:04X} pressed=0x{:04X} repeat=0x{:04X} state={} vsync={}",
                    a0, held, pressed, repeat,
                    mem.read_u32(0x8006_D760), hle.vsync
                );
            }
            // Evidencia no codigo recompilado (0x800B5080/0x800B53xx, 0x800AEC3C):
            //   +0x0C & 0x20 = confirmar (Circulo), +0x0C & 0x40 = voltar (X)
            //   +0x10 bits 12/14 = Up/Down da navegacao (D-pad, com repeticao)
            // Borda/repeticao sao calculadas 1x por VSync (pad_tick), nao por
            // chamada: PadRead e chamado em varios pontos no mesmo frame.
            mem.write_u32(out.wrapping_add(8), held);
            mem.write_u32(out.wrapping_add(12), pressed);
            mem.write_u32(out.wrapping_add(16), repeat);
            cpu.write_reg(2, 1);
        }
        "GsDrawOt" => {
            // Contorna o caminho de DMA/fila do driver (que ainda não está fiel):
            // envia o "env" global (E1..E6) e depois todos os pacotes da OT passada
            // diretamente para a GPU emulada.
            let env = 0x800A_B2C4u32;
            let h = mem.read_u32(env);
            let cnt = (h >> 24) & 0xFF;
            let mut p = env.wrapping_add(4);
            for _ in 0..cnt {
                let w = mem.read_u32(p);
                mem.gpu.write_gp0(w);
                p = p.wrapping_add(4);
            }
            let mut addr = mem.read_u32(a0.wrapping_add(0x10)) & 0x1FFF_FFFF;
            let mut guard = 0u32;
            while guard < 200_000 {
                if addr == 0 || addr == 0x00FF_FFFF {
                    break;
                }
                let header = mem.read_u32(0x8000_0000 | addr);
                let count = (header >> 24) & 0xFF;
                let next = header & 0x00FF_FFFF;
                let mut q = addr.wrapping_add(4);
                if count > 0 && hle.ot_dump < 16 {
                    hle.ot_dump += 1;
                    let mut s = String::new();
                    let mut r = q;
                    for _ in 0..count {
                        s.push_str(&format!(" {:08X}", mem.read_u32(0x8000_0000 | (r & 0x1FFF_FFFF))));
                        r = r.wrapping_add(4);
                    }
                    println!("[otpkt] tag=0x{:08X} cnt={} next=0x{:X} words:{}", header, count, next, s);
                }
                for _ in 0..count {
                    let w = mem.read_u32(0x8000_0000 | q);
                    mem.gpu.write_gp0(w);
                    q = q.wrapping_add(4);
                }
                if next == 0x00FF_FFFF || next == 0 {
                    break;
                }
                addr = next & 0x1FFF_FFFF;
                guard += 1;
            }
            cpu.write_reg(2, 1);
        }
        "ClearOt" => {
            // FUN_8003F810(base, n): limpeza/encadeamento da ordering table.
            // No hardware real quem faz isso é o DMA OTC (canal 6). Como o driver do
            // jogo não inicializou os ponteiros dos registradores DMA, fazemos aqui:
            //   ot[0] = 0xFFFFFF
            //   ot[i] = (endereço de ot[i-1]) & 0xFFFFFF   (i >= 1)
            // Assim o DrawOTag, que começa na ÚLTIMA entrada, percorre todas até ot[0].
            let base = if a0 >= 0x8000_0000 { a0 } else { 0x8000_0000 | (a0 & 0x1FFF_FFFF) };
            let n = (a1 & 0xFFFF) as u32;
            for i in 0..n {
                let entry = base.wrapping_add(i.wrapping_mul(4));
                let word = if i == 0 {
                    0x00FF_FFFF
                } else {
                    base.wrapping_add((i - 1).wrapping_mul(4)) & 0x00FF_FFFF
                };
                mem.write_u32(entry, word);
            }
            cpu.write_reg(2, 1);
        }
        "CdInit" => cpu.write_reg(2, 1),
        "CD_ready" => cpu.write_reg(2, 1),
        // CD_sync devolve o status do comando de CD. Como as leituras sao
        // sincronas no HLE, o comando ja terminou: 2 = "complete/data ready"
        // (INT2). O libcd do jogo espera exatamente esse valor; devolver 0
        // deixava o loader de overlay travado no estado 2 para sempre.
        "CD_sync" => cpu.write_reg(2, 2),
        "CdControl" | "CdControlF" | "CdControlB" => {
            let com = a0 & 0xFF;
            let mut p = [0u8; 8];
            if a1 != 0 {
                for (i, b) in p.iter_mut().enumerate() {
                    *b = mem.read_u8(a1.wrapping_add(i as u32));
                }
            }
            if std::env::var("LOG_CD").is_ok() {
                eprintln!("[cd] {} com=0x{:02X} param={:02X?}", name, com, p);
            }
            let in_ram = |x: u32| (0x8000_0000..0x8020_0000).contains(&x);
            let write_buf = |mem: &mut Memory, addr: u32, data: &[u8]| {
                if in_ram(addr) {
                    for (i, b) in data.iter().enumerate() {
                        mem.write_u8(addr.wrapping_add(i as u32), *b);
                    }
                }
            };
            match com {
                0x02 => mem.cdxa.setloc(p[0], p[1], p[2]),
                0x0D => {
                    mem.cdxa.filter_file = p[0];
                    mem.cdxa.filter_channel = p[1];
                }
                0x0E => mem.cdxa.mode = p[0],
                0x15 | 0x16 => mem.cdxa.seek(),
                0x06 | 0x1B => mem.cdxa.start_read(),
                0x09 | 0x08 | 0x0A => mem.cdxa.pause(),
                0x0B => mem.cdxa.muted = true,
                0x0C => mem.cdxa.muted = false,
                0x01 => {
                    let st = mem.cdxa.status();
                    write_buf(mem, a1, &[st]);
                    write_buf(mem, a2, &[st]);
                }
                0x0F => {
                    let m = mem.cdxa.mode;
                    write_buf(mem, a1, &[m]);
                    write_buf(mem, a2, &[m]);
                }
                0x10 => {
                    let mut b = [0u8; 8];
                    mem.cdxa.write_getlocl(&mut b);
                    write_buf(mem, a1, &b);
                    write_buf(mem, a2, &b);
                }
                0x11 => {
                    let mut b = [0u8; 8];
                    mem.cdxa.write_getlocp(&mut b);
                    write_buf(mem, a1, &b);
                    write_buf(mem, a2, &b);
                }
                _ => {}
            }
            cpu.write_reg(2, 1);
        }
        "CdRead" | "CdRead2" => {
            eprintln!(
                "[cd] {} a0={} a1=0x{:08X} a2=0x{:08X} a3=0x{:08X}",
                name, a0, a1, a2, a3
            );
            cpu.write_reg(2, 1);
        }
        "CdReadSync" => cpu.write_reg(2, 0),
        "CdSearchFile" => cpu.write_reg(2, 1),
        _ => cpu.write_reg(2, 0),
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FileHandle {
    data: Vec<u8>,
    pos: usize,
}

/// Pedido de leitura de CD enfileirado. A copia para a RAM so acontece no
/// momento de disparar o callback (FIFO), como no hardware real.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ReadReq {
    pub lba: u32,
    pub dest: u32,
    pub size: u32,
    pub cb: u32,
    pub arg: u32,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Hle {
    /// Arquivos do disco (cache do boot): fora do save state, reaproveitados.
    #[serde(skip)]
    pub files: Vec<(String, Vec<u8>)>,    pub iso_files: Vec<DiscFile>,
    pub disc_path: String,
    fds: Vec<Option<FileHandle>>,
    pub next_event: i32,
    /// Memory cards (arquivos .mcd): fora do save state, como um cartao real.
    #[serde(skip)]
    pub cartoes: crate::memcard::Slots,
    /// Eventos do cartao abertos pelo jogo: (handle, classe, spec).
    #[serde(skip)]
    pub eventos_cartao: Vec<(u32, u32, u32)>,
    /// Handles de eventos do cartao ja' disparados e ainda nao testados.
    #[serde(skip)]
    pub eventos_pendentes: Vec<u32>,
    pub heap_start: u32,
    pub heap_size: u32,
    pub heap_ptr: u32,
    pub heap_end: u32,
    pub loaded_overlay_end: u32,
    pub pool_saved_heap: u32,
    /// Blocos livres do heap: (inicio, tamanho). Usado por free3/PoolFree para
    /// NAO reutilizar memoria que ainda esta alocada (ex.: a fonte carregada
    /// logo apos um PoolAlloc). Sem isso, um PoolFree resetava o bump pointer e
    /// a proxima alocacao passava por cima do buffer da fonte.
    pub heap_free: Vec<(u32, u32)>,
    pub ot_dump: u32,
    pub vsync: u32,
    /// Callback de VBlank registrado pelo jogo (VSyncCallback / InterruptCallback).
    pub vblank_cb: u32,
    /// Contador de chamadas por endereco de callback de VBlank (diagnostico).
    pub cb_hits: std::collections::HashMap<u32, u64>,
    /// (indice 0 = VBlank). Disparados pela fila `vblank_queue`.
    pub intr_cbs: [u32; 16],
    /// Callbacks de VBlank a executar no proximo passo da CPU, com contexto
    /// salvo (nao usam o atraso de 5000 instrucoes da fila de CD).
    pub vblank_queue: VecDeque<(u32, u32)>,
    /// Vblanks ainda devidos pelo VSync(n) atual (disparados pelo laco principal).
    pub vblank_debt: u32,
    pub calls: Vec<String>,
    pub verbose: bool,
    pub call_read_cb: bool,
    pub use_lifted: bool,
    pub lifted_calls: u64,
    /// Estado atual do controle (word que o jogo le em PadRead+0x0C).
    pub pad_buttons: u32,
    /// Estado do pad no frame anterior (para bordas pressed/released).
    pub prev_pad: u32,
    /// Bordas de subida do frame atual (calculadas em pad_tick).
    pub pad_pressed: u32,
    /// Bordas + auto-repeat (usado pela navegacao de menu).
    pub pad_repeat: u32,
    /// Frames que cada bit esta segurado.
    pub pad_hold: [u16; 16],
    /// Enderecos distintos de funcoes geradas efetivamente chamadas.
    pub lifted_addrs: std::collections::BTreeSet<u32>,
    /// Enderecos forcados a cair no interpretador (diagnostico/bisect).
    pub lift_skip: std::collections::HashSet<u32>,
    /// Overlay carregado em 0x800AD450 (0xFFFF = desconhecido/EXE).
    pub overlay_id: u32,
    pub cb_all: bool,
    /// Callbacks de leitura de CD pendentes. No jogo real eles rodam na
    /// interrupcao do CD (depois do ReadById retornar); aqui disparamos no
    /// proximo VSync / consulta de CdReadSync / CdBusy.
    pub cb_queue: VecDeque<(u32, u32)>,
    /// Fila FIFO de leituras de CD pendentes (copia+overlay no disparo).
    pub read_queue: VecDeque<ReadReq>,
    /// Ultimos ReadById (id, dest, size, cb) para diagnostico de crash.
    pub last_reads: VecDeque<(u32, u32, u32, u32)>,
    pub cb_frames: Vec<([u32; 32], u32)>,
    pub cb_depth: u32,
    pub cb_fired: u64,
    /// Instante (cpu.instructions) em que o proximo callback pode rodar.
    pub cb_at: u64,
}

impl Hle {
    /// Devolve um bloco ao heap: ignora liberacao dupla (sobreposicao com um
    /// bloco ja' livre), junta com os vizinhos e recua o ponteiro do heap se o
    /// bloco encosta nele. Antes so' empilhava o bloco: com o tempo o heap
    /// ficava picado (ex.: 192 KB livres em 22 pedacos, maior 39 KB) e o
    /// PoolAlloc de 46 KB do efeito de cristal/barreira falhava -> o tabuleiro
    /// ficava esperando um callback que nunca vinha (jogo "congelado").
    pub fn heap_release(&mut self, start: u32, size: u32) {
        if size == 0 {
            return;
        }
        let end = start.saturating_add(size);
        if self.heap_free.iter().any(|&(a, s)| start < a.saturating_add(s) && a < end) {
            eprintln!("[heap] liberacao dupla/sobreposta ignorada: 0x{:08X}+0x{:X} (vsync={})", start, size, self.vsync);
            return;
        }
        self.heap_free.push((start, size));
        self.heap_coalesce();
    }

    /// Ordena a lista de livres, junta blocos contiguos e devolve ao ponteiro
    /// do heap o bloco que terminar exatamente nele.
    pub fn heap_coalesce(&mut self) {
        if self.heap_free.is_empty() {
            return;
        }
        self.heap_free.sort_unstable_by_key(|b| b.0);
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(self.heap_free.len());
        for &(a, s) in &self.heap_free {
            if let Some(last) = merged.last_mut() {
                if last.0.saturating_add(last.1) == a {
                    last.1 += s;
                    continue;
                }
            }
            merged.push((a, s));
        }
        while let Some(&(a, s)) = merged.last() {
            if a.saturating_add(s) == self.heap_ptr && a >= self.heap_start {
                self.heap_ptr = a;
                merged.pop();
            } else {
                break;
            }
        }
        self.heap_free = merged;
    }

    /// Chamar 1x por VSync com o estado segurado atual do pad.
    pub fn pad_tick(&mut self, now: u32) {
        const DELAY: u16 = 20; // frames ate comecar a repetir
        const RATE: u16 = 6; // intervalo da repeticao
        self.prev_pad = self.pad_buttons;
        self.pad_buttons = now;
        self.pad_pressed = now & !self.prev_pad;
        let mut rep = self.pad_pressed;
        for b in 0..16 {
            if now & (1 << b) != 0 {
                self.pad_hold[b] = self.pad_hold[b].saturating_add(1);
                let h = self.pad_hold[b];
                if h > DELAY && (h - DELAY) % RATE == 0 {
                    rep |= 1 << b;
                }
            } else {
                self.pad_hold[b] = 0;
            }
        }
        self.pad_repeat = rep;
    }

    pub fn new(files: Vec<(String, Vec<u8>)>, iso_files: Vec<DiscFile>, disc_path: String) -> Self {
        Self {
            files,
            iso_files,
            disc_path,
            fds: vec![None, None, None],
            next_event: 1,
            cartoes: Default::default(),
            eventos_cartao: Vec::new(),
            eventos_pendentes: Vec::new(),
            heap_start: 0,
            heap_size: 0,
            heap_ptr: 0,
            heap_end: 0,
            loaded_overlay_end: 0x800A_D450,
            pool_saved_heap: 0,
        heap_free: Vec::new(),
            ot_dump: 0,
            vsync: 0,
            vblank_cb: 0,
            cb_hits: std::collections::HashMap::new(),
            intr_cbs: [0; 16],
            vblank_queue: VecDeque::new(),
            vblank_debt: 0,
            calls: Vec::new(),
            verbose: true,
            call_read_cb: std::env::var("NO_READ_CB").is_err(),
            use_lifted: std::env::var("USE_LIFTED").is_ok(),
            lifted_calls: 0,
            pad_buttons: std::env::var("PAD_BUTTONS")
                .ok()
                .and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok())
                .unwrap_or(0),
            prev_pad: 0,
            pad_pressed: 0,
            pad_repeat: 0,
            pad_hold: [0; 16],
            lifted_addrs: std::collections::BTreeSet::new(),
            lift_skip: std::env::var("LIFT_SKIP")
                .ok()
                .map(|s| {
                    s.split(',')
                        .filter_map(|x| {
                            u32::from_str_radix(x.trim().trim_start_matches("0x"), 16).ok()
                        })
                        .collect()
                })
                .unwrap_or_default(),
            overlay_id: 0xFFFF,
            cb_all: std::env::var("CB_ALL").is_ok(),
            cb_queue: VecDeque::new(),
            read_queue: VecDeque::new(),
            last_reads: VecDeque::new(),
            cb_frames: Vec::new(),
            cb_depth: 0,
            cb_fired: 0,
            cb_at: 0,
        }
    }

    /// Detecta qual overlay o loader acabou de colocar em 0x800AD450 pelo LBA.
    pub fn detect_overlay(&mut self, lba: u32) {
        self.overlay_id = crate::generated::OVERLAYS
            .iter()
            .find(|&&(_, l, _, _)| l == lba)
            .map(|&(id, _, _, _)| id)
            .unwrap_or(0xFFFF);
        if self.verbose {
            eprintln!("[ovl] LBA {} -> overlay {}", lba, self.overlay_id);
        }
    }

    fn find_iso(&self, name: &str) -> Option<DiscFile> {
        let norm = Self::normalize(name);
        self.iso_files
            .iter()
            .find(|f| Self::normalize(&f.name) == norm)
            .cloned()
    }

    fn read_lba(&self, lba: u32, size: u32) -> Vec<u8> {
        match iso::read_lba(&self.disc_path, lba, size) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("[cd] erro lendo LBA {} ({}): {}", lba, size, e);
                vec![0; size as usize]
            }
        }
    }

    fn write_cdlfile(&self, mem: &mut Memory, addr: u32, lba: u32, size: u32, name: &str) {
        let l = lba + 150;
        let m = l / (75 * 60);
        let s = (l / 75) % 60;
        let f = l % 75;
        let bcd = |v: u32| (((v / 10) << 4) | (v % 10)) as u8;
        mem.write_u8(addr, bcd(m));
        mem.write_u8(addr + 1, bcd(s));
        mem.write_u8(addr + 2, bcd(f));
        mem.write_u8(addr + 3, 0);
        mem.write_u32(addr + 4, size);
        let mut name_buf = [0u8; 16];
        for (i, b) in name.bytes().take(15).enumerate() {
            name_buf[i] = b;
        }
        for i in 0..16 {
            mem.write_u8(addr + 8 + i as u32, name_buf[i]);
        }
    }

    fn copy_to_ram(&self, mem: &mut Memory, dest: u32, data: &[u8], size: u32) {
        let n = (size as usize).min(data.len());
        for i in 0..n {
            mem.write_u8(dest.wrapping_add(i as u32), data[i]);
        }
    }

    /// Completa, em ordem FIFO, todas as leituras ainda pendentes e deixa os
    /// callbacks delas na cb_queue. Chamado antes de qualquer copia sincrona
    /// (overlay, ReadFileById, ReadById sem callback): sem isso uma leitura
    /// antiga enfileirada caia DEPOIS da sincrona e sobrescrevia o destino
    /// (ex.: "NARUTOVRAM" id 300 por cima do modulo PK02 id 1248 em 0x800FCD20).
    pub fn drain_reads(&mut self, mem: &mut Memory) {
        while let Some(cbarg) = self.service_read(mem) {
            if self.call_read_cb && (0x8000_0000..0x8020_0000).contains(&cbarg.0) {
                self.cb_queue.push_back(cbarg);
            }
        }
    }

    /// Completa UM pedido de leitura da fila: copia os dados agora e devolve
    /// (callback, arg) para ser disparado. Chamado nos fire points de CD.
    pub fn service_read(&mut self, mem: &mut Memory) -> Option<(u32, u32)> {
        let req = self.read_queue.pop_front()?;
        let data = self.read_lba(req.lba, req.size);
        self.copy_to_ram(mem, req.dest, &data, req.size);
        if req.dest == 0x800A_D450 {
            self.detect_overlay(req.lba);
        }
        eprintln!(
            "[cb-fire] ReadById dest=0x{:08X} size={} cb=0x{:08X} arg={} (fila={})",
            req.dest,
            req.size,
            req.cb,
            req.arg,
            self.read_queue.len()
        );
        Some((req.cb, req.arg))
    }

    /// Proximo callback pendente: primeiro os callbacks ja prontos, depois
    /// completa uma leitura FIFO (copiando na hora) e devolve o callback dela.
    /// Enfileira os callbacks de UM vblank (IRQ 0 do libss + VSyncCallback do
    /// jogo), com as mesmas restricoes de estado de antes.
    pub fn queue_vblank(&mut self, cur_state: u32) {
        if self.cb_depth != 0 {
            return;
        }
        // IRQ 0 = VBlank: tick do sequenciador (libss). Fora do boot (39) e do
        // logo (1), onde o motor ainda nao terminou de inicializar.
        if self.intr_cbs[0] != 0 && !matches!(cur_state, 1 | 39) {
            self.vblank_queue.push_back((self.intr_cbs[0], 0));
        }
        // Callback principal do jogo (VSyncCallback 0x8001205C): no hardware
        // roda em todo vblank, em TODOS os estados. Ja' ficou de fora da
        // batalha (5: fade de 0x80071868 parado) e do boot/logo/titulo
        // (39, 1, 0): e' ele (0x8001777C) que termina o envio do VAB para a
        // SPU e faz o PoolFree do buffer (carregador 0x800891E8: 2 -> 0).
        // Sem isso as vozes do titulo (nome do jogo, "dattebayo") so'
        // tocavam depois de ir ao menu e voltar, e o CdBusy fiel travava o boot.
        if self.vblank_cb != 0 && cur_state < 64 {
            self.vblank_queue.push_back((self.vblank_cb, 0));
        }
    }

    pub fn next_pending(&mut self, mem: &mut Memory) -> Option<(u32, u32)> {
        if let Some(x) = self.cb_queue.pop_front() {
            return Some(x);
        }
        self.service_read(mem)
    }

    fn normalize(path: &str) -> String {
        let mut s = path.trim().to_ascii_uppercase();
        if let Some(p) = s.strip_prefix("CDROM:") {
            s = p.to_string();
        }
        s = s.replace('/', "\\");
        if let Some(p) = s.strip_prefix('\\') {
            s = p.to_string();
        }
        if let Some(p) = s.strip_suffix(";1") {
            s = p.to_string();
        }
        s
    }

    fn open(&mut self, path: &str) -> u32 {
        let norm = Self::normalize(path);
        let found = self
            .files
            .iter()
            .find(|(name, _)| Self::normalize(name) == norm)
            .map(|(_, data)| data.clone());
        match found {
            Some(data) => {
                let fd = if let Some(i) = self.fds.iter().position(|f| f.is_none()) {
                    i
                } else {
                    self.fds.push(None);
                    self.fds.len() - 1
                };
                self.fds[fd] = Some(FileHandle { data, pos: 0 });
                (fd + 3) as u32
            }
            None => 0xFFFF_FFFF,
        }
    }

    fn read(&mut self, fd: u32, dst: u32, len: u32, mem: &mut Memory) -> u32 {
        let idx = fd as usize;
        if idx < 3 || idx >= self.fds.len() + 3 {
            return 0xFFFF_FFFF;
        }
        let idx = idx - 3;
        if let Some(Some(h)) = self.fds.get_mut(idx) {
            let avail = h.data.len().saturating_sub(h.pos);
            let n = (len as usize).min(avail);
            for i in 0..n {
                mem.write_u8(dst.wrapping_add(i as u32), h.data[h.pos + i]);
            }
            h.pos += n;
            n as u32
        } else {
            0xFFFF_FFFF
        }
    }

    fn lseek(&mut self, fd: u32, offset: i32, whence: u32) -> u32 {
        let idx = fd as usize;
        if idx < 3 || idx >= self.fds.len() + 3 {
            return 0xFFFF_FFFF;
        }
        let idx = idx - 3;
        if let Some(Some(h)) = self.fds.get_mut(idx) {
            let base = match whence {
                0 => 0i64,
                1 => h.pos as i64,
                2 => h.data.len() as i64,
                _ => 0,
            };
            let np = (base + offset as i64).max(0) as usize;
            h.pos = np.min(h.data.len());
            h.pos as u32
        } else {
            0xFFFF_FFFF
        }
    }

    /// Dispara `spec` nos eventos do cartao (SwCARD e HwCARD). Uma operacao
    /// nova apaga o resultado antigo que o jogo nao chegou a testar.
    pub fn sinalizar_cartao(&mut self, spec: u32) {
        self.eventos_pendentes.clear();
        for &(h, _, s) in &self.eventos_cartao {
            if s == spec {
                self.eventos_pendentes.push(h);
            }
        }
        if std::env::var("LOG_MEMCARD").is_ok() {
            eprintln!("[memcard] evento 0x{:X} (vsync={})", spec, self.vsync);
        }
    }

    /// open("bu00:NOME", flags). Bit 0x200 = criar, flags>>16 = blocos.
    fn cartao_open(&mut self, path: &str, flags: u32) -> u32 {
        let Some((slot, nome)) = crate::memcard::caminho_cartao(path) else {
            return 0xFFFF_FFFF;
        };
        let log = std::env::var("LOG_MEMCARD").is_ok();
        let Some(c) = self.cartoes.cartao(slot) else {
            self.sinalizar_cartao(EV_TIMEOUT);
            return 0xFFFF_FFFF;
        };
        let bloco = if flags & 0x200 != 0 {
            let n = ((flags >> 16) as usize).max(1);
            let b = c.criar(&nome, n);
            if b.is_some() {
                c.salvar();
            }
            b
        } else {
            c.achar(&nome)
        };
        let Some(b) = bloco else {
            if log {
                eprintln!("[memcard] open({}, 0x{:X}) -> falhou", path, flags);
            }
            self.sinalizar_cartao(EV_ERROR);
            return 0xFFFF_FFFF;
        };
        let a = c.abrir_arquivo(slot, b);
        let i = match self.cartoes.abertos.iter().position(|x| x.is_none()) {
            Some(i) => i,
            None => {
                self.cartoes.abertos.push(None);
                self.cartoes.abertos.len() - 1
            }
        };
        self.cartoes.abertos[i] = Some(a);
        if log {
            eprintln!("[memcard] open({}, 0x{:X}) -> fd {}", path, flags, FD_CARTAO + i as u32);
        }
        self.sinalizar_cartao(EV_IOE);
        FD_CARTAO + i as u32
    }

    fn cartao_lseek(&mut self, fd: u32, off: u32, whence: u32) -> u32 {
        let i = (fd - FD_CARTAO) as usize;
        let Some(Some(a)) = self.cartoes.abertos.get_mut(i) else {
            return 0xFFFF_FFFF;
        };
        let novo = match whence {
            1 => a.pos as i64 + off as i32 as i64,
            _ => off as i32 as i64,
        };
        a.pos = novo.clamp(0, a.tamanho as i64) as usize;
        a.pos as u32
    }

    fn cartao_rw(&mut self, fd: u32, buf: u32, len: u32, mem: &mut Memory, escrever: bool) -> u32 {
        let i = (fd - FD_CARTAO) as usize;
        let Some(Some(a)) = self.cartoes.abertos.get_mut(i) else {
            return 0xFFFF_FFFF;
        };
        let slot = a.slot;
        let Some(c) = self.cartoes.cartoes[slot].as_mut() else {
            return 0xFFFF_FFFF;
        };
        let n = if escrever {
            let dados: Vec<u8> = (0..len).map(|k| mem.read_u8(buf.wrapping_add(k))).collect();
            let n = c.escrever(a, &dados);
            c.salvar();
            n
        } else {
            let d = c.ler(a, len as usize);
            for (k, b) in d.iter().enumerate() {
                mem.write_u8(buf.wrapping_add(k as u32), *b);
            }
            d.len()
        };
        if std::env::var("LOG_MEMCARD").is_ok() {
            eprintln!(
                "[memcard] {}(fd {}, 0x{:08X}, {}) -> {}",
                if escrever { "write" } else { "read" },
                fd, buf, len, n
            );
        }
        self.sinalizar_cartao(EV_IOE);
        n as u32
    }

    /// Preenche a DIRENTRY da BIOS: nome[20], attr, size, next, head, system[4].
    fn cartao_direntry(&mut self, dst: u32, mem: &mut Memory) -> u32 {
        let (slot, ref lista, idx) = self.cartoes.busca;
        let Some(&b) = lista.get(idx) else { return 0 };
        self.cartoes.busca.2 += 1;
        let Some(c) = self.cartoes.cartoes[slot].as_ref() else { return 0 };
        let (nome, tam) = c.info(b);
        for k in 0..20u32 {
            let ch = nome.as_bytes().get(k as usize).copied().unwrap_or(0);
            mem.write_u8(dst + k, ch);
        }
        mem.write_u32(dst + 0x14, 0x50);
        mem.write_u32(dst + 0x18, tam as u32);
        mem.write_u32(dst + 0x1C, 0);
        mem.write_u32(dst + 0x20, b as u32);
        mem.write_u32(dst + 0x24, 0);
        dst
    }

    fn cartao_firstfile(&mut self, path: &str, dst: u32, mem: &mut Memory) -> u32 {
        let Some((slot, padrao)) = crate::memcard::caminho_cartao(path) else {
            return 0;
        };
        let lista = match self.cartoes.cartao(slot) {
            Some(c) => c.listar(if padrao.is_empty() { "*" } else { &padrao }),
            None => Vec::new(),
        };
        if std::env::var("LOG_MEMCARD").is_ok() {
            eprintln!("[memcard] firstfile({}) -> {} arquivo(s)", path, lista.len());
        }
        self.cartoes.busca = (slot, lista, 0);
        self.cartao_direntry(dst, mem)
    }

    fn cartao_nextfile(&mut self, dst: u32, mem: &mut Memory) -> u32 {
        self.cartao_direntry(dst, mem)
    }

    fn close(&mut self, fd: u32) -> u32 {
        let idx = fd as usize;
        if idx >= 3 && idx < self.fds.len() + 3 {
            self.fds[idx - 3] = None;
            0
        } else {
            0xFFFF_FFFF
        }
    }
}

const CLASSE_SWCARD: u32 = 0xF400_0001;
const CLASSE_HWCARD: u32 = 0xF000_0011;
const EV_IOE: u32 = 0x0004;
const EV_ERROR: u32 = 0x8000;
const EV_TIMEOUT: u32 = 0x0100;
/// fds do cartao ficam longe dos fds de arquivo do CD (3, 4, ...).
const FD_CARTAO: u32 = 0x40;

pub fn handle_bios(vec: u8, func: u8, cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {
    let a0 = cpu.read_reg(4);
    let a1 = cpu.read_reg(5);
    let a2 = cpu.read_reg(6);
    let name = format!("{:02X}:{:02X}", vec, func);
    if hle.verbose && hle.calls.len() < 500 {
        hle.calls.push(name.clone());
        eprintln!(
            "[bios] {} a0=0x{:08X} a1=0x{:08X} a2=0x{:08X} pc=0x{:08X}",
            name, a0, a1, a2, cpu.pc
        );
    }

    let log_bios = std::env::var("LOG_BIOS")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .map_or(false, |from| hle.vsync >= from);
    if log_bios {
        eprintln!(
            "[bios] vs={} {} a0=0x{:08X} a1=0x{:08X} a2=0x{:08X} a3=0x{:08X} ra=0x{:08X}",
            hle.vsync, name, a0, a1, a2, cpu.read_reg(7), cpu.read_reg(31)
        );
    }
    bios_dispatch(vec, func, &name, a0, a1, a2, cpu, mem, hle);
    if log_bios {
        eprintln!("[bios]   -> 0x{:08X}", cpu.read_reg(2));
    }
}

fn bios_dispatch(
    vec: u8,
    func: u8,
    name: &str,
    a0: u32,
    a1: u32,
    a2: u32,
    cpu: &mut CpuContext,
    mem: &mut Memory,
    hle: &mut Hle,
) {
    match (vec, func) {
        (0xA0, 0x39) => {
            if std::env::var("LOG_HEAP").is_ok() {
                eprintln!(
                    "[heap] BIOS A0:39 a0=0x{:08X} a1=0x{:08X} ra=0x{:08X} pc=0x{:08X}",
                    a0,
                    a1,
                    cpu.read_reg(31),
                    cpu.pc
                );
            }
            hle.heap_start = a0;
            hle.heap_size = a1;
            hle.heap_ptr = a0;
            hle.heap_end = a0.saturating_add(a1);
            cpu.write_reg(2, 0);
        }
        (0xA0, 0x70) | (0xA0, 0x72) => cpu.write_reg(2, 0),
        (0xA0, 0x44) => cpu.write_reg(2, 0), // FlushCache
        (0xA0, 0x49) => {
            if hle.verbose {
                eprintln!("[gpu] GPU_cw(0x{:08X})", a0);
            }
            cpu.write_reg(2, 0);
        }
        // _card_info / _card_load (porta 0x00 = slot 1, 0x10 = slot 2): o
        // resultado vem por evento: IOE (0x4) = cartao ok, TIMEOUT (0x100) =
        // sem cartao. Antes devolvia 0 e o jogo dizia "sem memory card".
        (0xA0, 0xAB) | (0xA0, 0xAC) => {
            let slot = crate::memcard::Slots::slot_da_porta(a0);
            let ok = hle.cartoes.cartao(slot).is_some();
            hle.sinalizar_cartao(if ok { EV_IOE } else { EV_TIMEOUT });
            cpu.write_reg(2, 1);
        }
        (0xB0, 0x08) => {
            let id = hle.next_event;
            hle.next_event += 1;
            if a0 == CLASSE_SWCARD || a0 == CLASSE_HWCARD {
                hle.eventos_cartao.push((id as u32, a0, a1));
            }
            cpu.write_reg(2, id as u32);
        }
        (0xB0, 0x09) => {
            hle.eventos_cartao.retain(|e| e.0 != a0);
            hle.eventos_pendentes.retain(|&h| h != a0);
            cpu.write_reg(2, 1);
        }
        // TestEvent / WaitEvent: eventos do cartao so' "disparam" depois de
        // uma operacao; os demais continuam sempre prontos (como antes).
        (0xB0, 0x0B) | (0xB0, 0x0A) => {
            if hle.eventos_cartao.iter().any(|e| e.0 == a0) {
                let tinha = hle.eventos_pendentes.contains(&a0);
                hle.eventos_pendentes.retain(|&h| h != a0);
                cpu.write_reg(2, tinha as u32);
            } else if func == 0x0B {
                cpu.write_reg(2, 1);
            } else {
                cpu.write_reg(2, a0);
            }
        }
        (0xB0, 0x0C) => cpu.write_reg(2, 1), // EnableEvent
        (0xB0, 0x07) => cpu.write_reg(2, 0), // DeliverEvent
        (0xB0, 0x32) if crate::memcard::caminho_cartao(&mem.read_cstring(a0, 64)).is_some() => {
            let path = mem.read_cstring(a0, 64);
            let r = hle.cartao_open(&path, a1);
            cpu.write_reg(2, r);
        }
        (0xB0, 0x33) if a0 >= FD_CARTAO => {
            let r = hle.cartao_lseek(a0, a1, a2);
            cpu.write_reg(2, r);
        }
        (0xB0, 0x34) if a0 >= FD_CARTAO => {
            let r = hle.cartao_rw(a0, a1, a2, mem, false);
            cpu.write_reg(2, r);
        }
        (0xB0, 0x35) if a0 >= FD_CARTAO => {
            let r = hle.cartao_rw(a0, a1, a2, mem, true);
            cpu.write_reg(2, r);
        }
        (0xB0, 0x36) if a0 >= FD_CARTAO => {
            let i = (a0 - FD_CARTAO) as usize;
            let ok = hle.cartoes.abertos.get_mut(i).map(|x| x.take().is_some()).unwrap_or(false);
            cpu.write_reg(2, if ok { a0 } else { 0xFFFF_FFFF });
        }
        (0xB0, 0x42) => {
            let path = mem.read_cstring(a0, 64);
            let r = hle.cartao_firstfile(&path, a1, mem);
            cpu.write_reg(2, r);
        }
        (0xB0, 0x43) => {
            let r = hle.cartao_nextfile(a0, mem);
            cpu.write_reg(2, r);
        }
        // _card_read(porta, setor, buf) / _card_write(porta, setor, buf):
        // 128 bytes por setor (frame), resultado por evento.
        (0xB0, 0x4F) | (0xB0, 0x4E) => {
            let slot = crate::memcard::Slots::slot_da_porta(a0);
            let escrever = func == 0x4E;
            let ok = match hle.cartoes.cartao(slot) {
                Some(c) => {
                    if escrever {
                        let mut f = [0u8; 128];
                        for (i, b) in f.iter_mut().enumerate() {
                            *b = mem.read_u8(a2.wrapping_add(i as u32));
                        }
                        let ok = c.gravar_frame(a1, &f);
                        if ok {
                            c.salvar();
                        }
                        ok
                    } else if let Some(f) = c.ler_frame(a1).map(|f| f.to_vec()) {
                        for (i, b) in f.iter().enumerate() {
                            mem.write_u8(a2.wrapping_add(i as u32), *b);
                        }
                        true
                    } else {
                        false
                    }
                }
                None => false,
            };
            hle.sinalizar_cartao(if ok { EV_IOE } else { EV_TIMEOUT });
            cpu.write_reg(2, 1);
        }
        (0xB0, 0x32) => {
            let path = mem.read_cstring(a0, 256);
            let fd = hle.open(&path);
            if hle.verbose {
                eprintln!("[bios] open({}) -> fd 0x{:08X}", path, fd);
            }
            cpu.write_reg(2, fd);
        }
        (0xB0, 0x33) => {
            let r = hle.lseek(a0, a1 as i32, a2);
            cpu.write_reg(2, r);
        }
        (0xB0, 0x34) => {
            let r = hle.read(a0, a1, a2, mem);
            cpu.write_reg(2, r);
        }
        (0xB0, 0x35) => cpu.write_reg(2, a2), // write fake
        (0xB0, 0x36) => {
            let r = hle.close(a0);
            cpu.write_reg(2, r);
        }
        (0xB0, 0x5B) | (0xC0, 0x0A) => cpu.write_reg(2, 0),
        (0xB0, 0x17) | (0xB0, 0x18) | (0xB0, 0x19) => cpu.write_reg(2, 0),
        (0xC0, 0x02) | (0xC0, 0x03) => cpu.write_reg(2, 0),
        (0xB0, 0x12) | (0xB0, 0x13) | (0xB0, 0x15) => cpu.write_reg(2, 1),
        (0xB0, 0x4A) | (0xB0, 0x4B) | (0xB0, 0x4C) => {
            hle.cartoes.garantir();
            cpu.write_reg(2, 1)
        }
        (0xB0, 0x50) => cpu.write_reg(2, 0), // _new_card
        (0xB0, 0x5C) | (0xB0, 0x5D) => cpu.write_reg(2, 1), // _card_status / _card_wait: pronto
        _ => {
            if hle.verbose {
                eprintln!("[bios] desconhecido {} -> 0", name);
            }
            cpu.write_reg(2, 0);
        }
    }
}


/// malloc3/free3/InitHeap3 e PoolAlloc/PoolFree identicos aos do executavel
/// (0x80035AA8.., 0x8002DF30..): lista livre circular estilo K&R, unidades de
/// 8 bytes, header {next, units} 8 bytes antes do bloco, e malloc3 CORTA DO
/// FIM do bloco livre (o heap cresce de cima para baixo). O layout da memoria
/// precisa ser igual ao do PS1: o jogo tem escritas fora dos limites (ex.: o
/// evento do "封印の書" escreve em jogadores[0xFF].campo_22, 0x8F92 bytes
/// depois do bloco dos jogadores) que no console caem em memoria inofensiva e
/// no alocador antigo (de baixo para cima) corrompiam a tabela de animacao do
/// personagem -> 1600 sprites num quadro -> buffer de pacotes estourava por
/// cima dos jogadores -> "1回休み" em loop com o fundo preto.
pub mod heap3 {
    use crate::memory::Memory;

    /// Variavel `freep` do malloc3 original.
    const FREEP: u32 = 0x8006_5C6C;
    /// Estrutura do pool (0x8002DDEC grava {base, tamanho, usado, contagem}).
    const POOL: u32 = 0x800A_2918;

    /// Save states antigos nao tem a lista do malloc3 na RAM (freep == 0):
    /// eles continuam no alocador antigo ate' o jogo chamar InitHeap3 de novo.
    pub fn ativo(mem: &mut Memory) -> bool {
        mem.read_u32(FREEP) != 0
    }

    pub fn init(mem: &mut Memory, base: u32, size: u32) {
        let size = size & !7;
        let fim = base.wrapping_add(size).wrapping_sub(8);
        mem.write_u32(fim, base);
        mem.write_u32(fim.wrapping_add(4), 0);
        mem.write_u32(base, fim);
        mem.write_u32(FREEP, base);
        mem.write_u32(base.wrapping_add(4), ((size + 7) >> 3).wrapping_sub(1));
    }

    pub fn malloc(mem: &mut Memory, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let nunits = ((n + 7) & !7) / 8 + 1;
        let freep = mem.read_u32(FREEP);
        let mut prevp = freep;
        let mut p = mem.read_u32(prevp);
        // Limite de seguranca contra lista corrompida (o original travaria).
        for _ in 0..100_000 {
            let units = mem.read_u32(p.wrapping_add(4));
            if (units as i32) >= nunits as i32 {
                let mut q = p;
                if units == nunits {
                    let next = mem.read_u32(p);
                    mem.write_u32(prevp, next);
                } else {
                    let resto = units - nunits;
                    mem.write_u32(p.wrapping_add(4), resto);
                    q = p.wrapping_add(resto.wrapping_mul(8));
                    mem.write_u32(q.wrapping_add(4), nunits);
                }
                mem.write_u32(FREEP, prevp);
                return q.wrapping_add(8);
            }
            if p == mem.read_u32(FREEP) {
                return 0;
            }
            prevp = p;
            p = mem.read_u32(p);
        }
        eprintln!("[heap] malloc3: lista livre corrompida");
        0
    }

    pub fn free(mem: &mut Memory, ap: u32) {
        if ap == 0 {
            return;
        }
        let bp = ap.wrapping_sub(8);
        let mut p = mem.read_u32(FREEP);
        let mut achou = false;
        for _ in 0..100_000 {
            let next = mem.read_u32(p);
            if p < bp && bp < next {
                achou = true;
                break;
            }
            if p >= next && (p < bp || bp < next) {
                achou = true;
                break;
            }
            p = next;
        }
        if !achou {
            eprintln!("[heap] free3(0x{:08X}): lista livre corrompida", ap);
            return;
        }
        // Copias de depuracao que o free3 original grava (0x800A30F8..).
        let bsize = mem.read_u32(bp.wrapping_add(4));
        let pnext = mem.read_u32(p);
        mem.write_u32(0x800A_30F8, bp);
        mem.write_u32(0x800A_3100, bsize);
        { let v = mem.read_u32(bp); mem.write_u32(0x800A_30FC, v); }
        mem.write_u32(0x800A_3108, p);
        { let v = mem.read_u32(p.wrapping_add(4)); mem.write_u32(0x800A_3110, v); }
        mem.write_u32(0x800A_310C, pnext);
        { let v = mem.read_u32(FREEP); mem.write_u32(0x800A_3104, v); }
        let fim_b = bp.wrapping_add(bsize.wrapping_mul(8));
        let nsize = if fim_b == pnext { mem.read_u32(pnext.wrapping_add(4)) } else { 0 };
        if fim_b == pnext && nsize != 0 {
            mem.write_u32(bp.wrapping_add(4), bsize.wrapping_add(nsize));
            { let v = mem.read_u32(pnext); mem.write_u32(bp, v); }
        } else {
            mem.write_u32(bp, pnext);
        }
        let psize = mem.read_u32(p.wrapping_add(4));
        if p.wrapping_add(psize.wrapping_mul(8)) == bp {
            { let v = psize.wrapping_add(mem.read_u32(bp.wrapping_add(4))); mem.write_u32(p.wrapping_add(4), v); }
            { let v = mem.read_u32(bp); mem.write_u32(p, v); }
        } else {
            mem.write_u32(p, bp);
        }
        mem.write_u32(FREEP, p);
    }

    /// 0x8002DEC4: malloc3 + contabilidade do pool.
    fn pool_malloc(mem: &mut Memory, n: u32) -> u32 {
        let p = malloc(mem, n);
        if p != 0 {
            let c = mem.read_u32(POOL + 0xC);
            mem.write_u32(POOL + 0xC, c.wrapping_add(1));
            let units = mem.read_u32(p.wrapping_sub(4));
            let u = mem.read_u32(POOL + 8);
            mem.write_u32(POOL + 8, units.wrapping_sub(1).wrapping_mul(8).wrapping_add(u));
        }
        p
    }

    /// 0x8002DF30 PoolAlloc: so' testa se cabe (malloc3+free3) e entrega o
    /// fundo do heap (base+0xC), que o malloc3 so' usa por ultimo.
    pub fn pool_alloc(mem: &mut Memory, gp: u32, n: u32) -> u32 {
        let s = (n + 7) & !7;
        if mem.read_u32(gp.wrapping_add(0xA8)) != 0 {
            return 0;
        }
        let t = pool_malloc(mem, s + 0x40);
        if t == 0 {
            return 0;
        }
        pool_free(mem, gp, t);
        let base = mem.read_u32(POOL);
        let r = base.wrapping_add(0xC);
        mem.write_u32(gp.wrapping_add(0xA8), r);
        mem.write_u32(base.wrapping_add(8), s / 8 + 1);
        let c = mem.read_u32(POOL + 0xC);
        mem.write_u32(POOL + 0xC, c.wrapping_add(1));
        let u = mem.read_u32(POOL + 8);
        mem.write_u32(POOL + 8, s.wrapping_add(u));
        r
    }

    /// 0x8002DFE4 PoolFree.
    pub fn pool_free(mem: &mut Memory, gp: u32, p: u32) {
        let c = mem.read_u32(POOL + 0xC);
        if c == 0 {
            return;
        }
        let units = mem.read_u32(p.wrapping_sub(4));
        let u = mem.read_u32(POOL + 8);
        mem.write_u32(POOL + 8, u.wrapping_sub(units.wrapping_sub(1).wrapping_mul(8)));
        if p == mem.read_u32(gp.wrapping_add(0xA8)) {
            mem.write_u32(gp.wrapping_add(0xA8), 0);
        } else {
            free(mem, p);
        }
        let c = mem.read_u32(POOL + 0xC);
        mem.write_u32(POOL + 0xC, c.wrapping_sub(1));
    }
}

#[cfg(test)]
mod heap3_tests {
    use super::heap3;
    use crate::memory::Memory;

    #[test]
    fn heap3_fiel_ao_malloc3_do_jogo() {
        let mut m = Memory::new();
        let base = 0x8013_F450;
        heap3::init(&mut m, base, 0xB_8BB0);
        assert!(heap3::ativo(&mut m));
        // Mesmos enderecos que o malloc3 original deu no tabuleiro:
        // corta do FIM do bloco livre (heap de cima para baixo).
        let a = heap3::malloc(&mut m, 0x90);
        let b = heap3::malloc(&mut m, 0x1000);
        let c = heap3::malloc(&mut m, 0x7028);
        assert_eq!((a, b, c), (0x801F_7F68, 0x801F_6F60, 0x801E_FF30));
        // free3 junta com os vizinhos: depois de liberar tudo, um bloco do
        // tamanho do heap inteiro volta a caber.
        heap3::free(&mut m, b);
        heap3::free(&mut m, a);
        heap3::free(&mut m, c);
        let g = heap3::malloc(&mut m, 0xB_8000);
        assert_ne!(g, 0);
        heap3::free(&mut m, g);
        // PoolAlloc entrega o fundo do heap (base+0xC) e so' um por vez.
        m.write_u32(0x800A_2918, base);
        let gp = 0x8007_0000;
        let p = heap3::pool_alloc(&mut m, gp, 0x7800);
        assert_eq!(p, base + 0xC);
        assert_eq!(heap3::pool_alloc(&mut m, gp, 0x800), 0);
        heap3::pool_free(&mut m, gp, p);
        assert_eq!(heap3::pool_alloc(&mut m, gp, 0x800), base + 0xC);
    }
}
