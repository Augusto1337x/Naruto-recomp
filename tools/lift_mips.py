#!/usr/bin/env python3
"""
Lifter MIPS -> Rust (prototipo, marco 1).

Le assets/SLPS_035.53 (PS-X EXE), descobre funcoes a partir do entry point e
dos alvos de `jal`, e gera src/generated.rs com:
  - uma fn Rust por funcao "folha" (sem jal/jalr) suportada;
  - `lookup(pc)` para o despacho hibrido (None -> interpretador).

Estrutura gerada (por funcao):
    let mut r = cpu.regs; ... loop { match pc { 0xADDR => { ... } } }
Registradores ficam em locais dentro da funcao e sao sincronizados com o
struct nas fronteiras (entrada/saida).
"""
import struct, sys, os

DISPATCH_SRC = r'''
const DISPATCH_MAX_STEPS: u64 = 2_000_000;

/// Fallback interpretado de uma chamada: roda a partir de `target` ate' voltar
/// ao `ra_expected` (ou detectar retorno nao-padrao/tail call).
fn interp_call(
    cpu: &mut CpuContext,
    mem: &mut Memory,
    hle: &mut Hle,
    target: u32,
    ra_expected: u32,
) -> bool {
    cpu.pc = target;
    let mut steps: u64 = 0;
    let mut done = true;
    while cpu.pc != ra_expected {
        if steps >= DISPATCH_MAX_STEPS {
            done = false;
            break;
        }
        let ins = mem.read_u32(cpu.pc);
        let is_jr = (ins >> 26) == 0 && (ins & 0x3F) == 0x08;
        if cpu.step(mem, hle).is_err() {
            done = false;
            break;
        }
        steps += 1;
        if is_jr && cpu.pc != ra_expected {
            done = false;
            break;
        }
    }
    done
}

/// Despacho de chamada (jal/jalr/tail call). Ordem: HLE (PsyQ/BIOS) -> funcao
/// gerada -> interpretador ate' voltar ao `ra_expected`. Devolve false quando a
/// chamada nao retorna ao RA esperado (tail call/longjmp/ra reescrito): o
/// chamador deve devolver ao loop principal, que segue no interpretador.
pub fn dispatch(
    cpu: &mut CpuContext,
    mem: &mut Memory,
    hle: &mut Hle,
    target: u32,
    ra_expected: u32,
) -> bool {
    if hle_call(target, cpu, mem, hle) {
        cpu.pc = cpu.regs[31];
        // Mesmo comportamento do Cpu::step: em VSync/CdReadSync/CdBusy pode
        // haver um callback de leitura do CD pendente para rodar agora.
        if cpu.pc == ra_expected && hle_fire_point(target) && hle.cb_depth == 0 {
            if let Some((cb, arg)) = hle.cb_queue.pop_front() {
                let saved = cpu.regs;
                hle.cb_frames.push((saved, cpu.pc));
                hle.cb_depth += 1;
                cpu.regs[4] = arg;
                cpu.regs[31] = crate::cpu::CB_TRAMPOLINE;
                cpu.pc = cb;
                let mut steps: u64 = 0;
                while cpu.pc != ra_expected && steps < DISPATCH_MAX_STEPS {
                    if cpu.step(mem, hle).is_err() {
                        break;
                    }
                    steps += 1;
                }
                return cpu.pc == ra_expected;
            }
        }
        return cpu.pc == ra_expected;
    }
    if !hle.lift_skip.contains(&target) {
        if let Some(f) = lookup(hle.overlay_id, target) {
            f(cpu, mem, hle);
            return cpu.pc == ra_expected;
        }
    }
    interp_call(cpu, mem, hle, target, ra_expected)
}
'''

EXE = os.path.join(os.path.dirname(__file__), "..", "assets", "SLPS_035.53")
OUT = os.path.join(os.path.dirname(__file__), "..", "src", "generated.rs")
MAX_FUNCS = int(os.environ.get("LIFT_MAX", "800"))
MAX_INSNS = 4000

# Modo sintetico: LIFT_SYNTH=1 lifta tools/lift_synth.py (funcoes escritas a mao)
# para src/generated_synth.rs, sem precisar do EXE. Usado pelos testes do lifter.
SYNTH = os.environ.get("LIFT_SYNTH") == "1"
if SYNTH:
    sys.path.insert(0, os.path.dirname(__file__))
    from lift_synth import SYNTH_BASE, SYNTH_WORDS, SYNTH_ENTRIES
    OUT = os.path.join(os.path.dirname(__file__), "..", "src", "generated_synth.rs")
    MAX_FUNCS = 1000

regs = ["zero","at","v0","v1","a0","a1","a2","a3",
        "t0","t1","t2","t3","t4","t5","t6","t7",
        "s0","s1","s2","s3","s4","s5","s6","s7",
        "t8","t9","k0","k1","gp","sp","fp","ra"]

def sx(v, bits):
    return v - (1 << bits) if v & (1 << (bits - 1)) else v

# ---------- carga do EXE ----------
if SYNTH:
    text = b"".join(struct.pack("<I", w) for w in SYNTH_WORDS)
    entry = SYNTH_BASE
    load_addr = SYNTH_BASE
    text_size = len(text)
    base = SYNTH_BASE
else:
    raw = open(EXE, "rb").read()
    assert raw[:8] == b"PS-X EXE", "nao e um PS-X EXE"
    entry = struct.unpack_from("<I", raw, 0x10)[0]
    text_size = struct.unpack_from("<I", raw, 0x1C)[0]
    load_addr = struct.unpack_from("<I", raw, 0x18)[0]
    text_off = 0x800
    base = load_addr
    text = raw[text_off:text_off + text_size]
n_words = len(text) // 4

def word(i):
    return struct.unpack_from("<I", text, i * 4)[0]

def va_of(i):
    return base + i * 4

def idx_of(va):
    return (va - base) // 4

# ---------- decodificacao (classificacao) ----------
# Ops suportados pelo gerador. Tudo o que nao estiver aqui faz a funcao
# cair no interpretador (fallback), para nao gerar codigo errado.
SPECIAL_OK = {0x00,0x02,0x03,0x04,0x06,0x07,0x08,0x09,0x0C,0x0D,
              0x10,0x11,0x12,0x13,0x18,0x19,0x1A,0x1B,
              0x20,0x21,0x22,0x23,0x24,0x25,0x26,0x27,0x2A,0x2B}
OP_OK = {0x01,0x02,0x03,0x04,0x05,0x06,0x07,0x09,0x0C,0x0D,0x0F,
         0x20,0x21,0x22,0x23,0x24,0x25,0x26,0x28,0x29,0x2A,0x2B,0x2E}

def supported(w):
    op = w >> 26
    if op == 0:
        fn = w & 0x3F
        return fn in SPECIAL_OK
    if op == 0x01:  # regimm: bltz/bgez/bltzal/bgezal
        return ((w >> 16) & 0x1F) in (0x00, 0x01)  # sem link
    return op in OP_OK

def has_call(w):
    op = w >> 26
    if op == 0x03:  # jal
        return True
    if op == 0 and (w & 0x3F) == 0x09:  # jalr
        return True
    return False

def is_jr_ra(w):
    op = w >> 26
    return op == 0 and (w & 0x3F) == 0x08 and ((w >> 21) & 0x1F) == 31

def is_jump(w):
    op = w >> 26
    return op in (0x02, 0x03) or (op == 0 and (w & 0x3F) in (0x08, 0x09))

def _delay_slot(visited, i):
    """Adiciona o delay slot ao conjunto visitado (ou None se invalido)."""
    if i + 1 >= n_words:
        return None
    w2 = word(i + 1)
    if not supported(w2):
        return None
    visited[va_of(i + 1)] = w2
    return w2


def scan_function(start):
    """Percorre o CFG a partir de `start` e devolve [(va,w)] ou None.

    Nao para no primeiro `jr ra`: a funcao pode ter retorno antecipado e mais
    codigo depois (branch que pula o jr ra). Por isso usa worklist de alvos.
    Tambem suporta nao-folhas: `jal`/`jalr` continuam depois do delay slot;
    `j`/`jr rs` (rs != ra) sao tail calls e terminam a funcao.
    """
    visited = {}
    work = [start]
    i0 = idx_of(start)
    if i0 < 0 or i0 >= n_words:
        return None
    while work:
        va = work.pop()
        while True:
            if va in visited:
                break
            if len(visited) >= MAX_INSNS:
                return None
            i = idx_of(va)
            if i < 0 or i >= n_words:
                return None
            w = word(i)
            if not supported(w):
                return None
            op = w >> 26
            fn = w & 0x3F
            visited[va] = w

            # jal / jalr: chamada; continua em va+8
            if op == 0x03 or (op == 0 and fn == 0x09):
                if op == 0 and ((w >> 11) & 31) != 31:
                    return None  # so suportamos link em $ra
                if _delay_slot(visited, i) is None:
                    return None
                va = va + 8
                continue

            # jr ra: retorno
            if is_jr_ra(w):
                if _delay_slot(visited, i) is None:
                    return None
                break

            # j / jr rs (rs != ra): tail call, termina
            if op == 0x02 or (op == 0 and fn == 0x08):
                if _delay_slot(visited, i) is None:
                    return None
                break

            # branch condicional: segue alvo e fallthrough (depois do slot)
            if op in (0x04, 0x05, 0x06, 0x07) or op == 0x01:
                if _delay_slot(visited, i) is None:
                    return None
                imm = w & 0xFFFF
                tgt = va + 4 + (sx(imm, 16) << 2)
                work.append(tgt)
                va = va + 8
                continue
            va += 4
    insns = sorted(visited.items())
    return (insns, True)

# ---------- descoberta/emissao (ver final do arquivo) ----------

# ---------- emissao de Rust ----------
def R(i):
    return f"r[{i}]"

def rd(i):
    return "0u32" if i == 0 else f"r[{i}]"

def wr(d, expr):
    if d == 0:
        return ""  # escrita em $zero e ignorada
    return f"r[{d}] = {expr};"

def addr_str(rs, imm):
    return f"({rd(rs)}.wrapping_add({imm}i32 as u32))"

def emit_alu(w, pc, out):
    op = w >> 26
    rs = (w >> 21) & 31; rt = (w >> 16) & 31; rd_ = (w >> 11) & 31
    sa = (w >> 6) & 31; fn = w & 63; imm = w & 0xFFFF; simm = sx(imm, 16)

    if op == 0:
        if fn in (0x00, 0x04):  # sll / sllv (sllv: rs = shift)
            if fn == 0x00:
                out.append(wr(rd_, f"{rd(rt)} << {sa}"))
            else:
                out.append(wr(rd_, f"{rd(rt)} << ({rd(rs)} & 31)"))
        elif fn in (0x02, 0x06):  # srl / srlv
            if fn == 0x02:
                out.append(wr(rd_, f"{rd(rt)} >> {sa}"))
            else:
                out.append(wr(rd_, f"{rd(rt)} >> ({rd(rs)} & 31)"))
        elif fn in (0x03, 0x07):  # sra / srav
            if fn == 0x03:
                out.append(wr(rd_, f"(({rd(rt)} as i32) >> {sa}) as u32"))
            else:
                out.append(wr(rd_, f"(({rd(rt)} as i32) >> ({rd(rs)} & 31)) as u32"))
        elif fn == 0x08:  # jr
            out.append("BAD_JR")
        elif fn == 0x09:  # jalr
            out.append("BAD_JALR")
        elif fn == 0x0C:  # syscall
            out.append("BAD_SYSCALL")
        elif fn == 0x0D:  # break
            out.append("BAD_BREAK")
        elif fn == 0x10:  # mfhi
            out.append(wr(rd_, "hi"))
        elif fn == 0x11:  # mthi
            out.append(f"hi = {rd(rs)};")
        elif fn == 0x12:  # mflo
            out.append(wr(rd_, "lo"))
        elif fn == 0x13:  # mtlo
            out.append(f"lo = {rd(rs)};")
        elif fn in (0x18, 0x19):  # mult / multu
            if fn == 0x18:
                out.append(f"{{ let p = ({rd(rs)} as i32 as i64) * ({rd(rt)} as i32 as i64); hi = (p >> 32) as u32; lo = p as u32; }}")
            else:
                out.append(f"{{ let p = ({rd(rs)} as u64) * ({rd(rt)} as u64); hi = (p >> 32) as u32; lo = p as u32; }}")
        elif fn in (0x1A, 0x1B):  # div / divu
            if fn == 0x1A:
                out.append(f"{{ let a = {rd(rs)} as i32; let b = {rd(rt)} as i32; if b == 0 {{ lo = if a >= 0 {{ 0xFFFF_FFFF }} else {{ 1 }}; hi = a as u32; }} else {{ lo = a.wrapping_div(b) as u32; hi = a.wrapping_rem(b) as u32; }} }}")
            else:
                out.append(f"{{ let a = {rd(rs)}; let b = {rd(rt)}; if b == 0 {{ lo = 0xFFFF_FFFF; hi = a; }} else {{ lo = a / b; hi = a % b; }} }}")
        elif fn in (0x20, 0x21):
            out.append(wr(rd_, f"{rd(rs)}.wrapping_add({rd(rt)})"))
        elif fn in (0x22, 0x23):
            out.append(wr(rd_, f"{rd(rs)}.wrapping_sub({rd(rt)})"))
        elif fn == 0x24:
            out.append(wr(rd_, f"{rd(rs)} & {rd(rt)}"))
        elif fn == 0x25:
            out.append(wr(rd_, f"{rd(rs)} | {rd(rt)}"))
        elif fn == 0x26:
            out.append(wr(rd_, f"{rd(rs)} ^ {rd(rt)}"))
        elif fn == 0x27:
            out.append(wr(rd_, f"!({rd(rs)} | {rd(rt)})"))
        elif fn == 0x2A:
            out.append(wr(rd_, f"(({rd(rs)} as i32) < ({rd(rt)} as i32)) as u32"))
        elif fn == 0x2B:
            out.append(wr(rd_, f"({rd(rs)} < {rd(rt)}) as u32"))
        else:
            out.append(f"BAD_SPECIAL_{fn:02X}")
    elif op == 0x09:  # addiu
        out.append(wr(rt, f"{rd(rs)}.wrapping_add({simm}i32 as u32)"))
    elif op == 0x0C:
        out.append(wr(rt, f"{rd(rs)} & {imm}u32"))
    elif op == 0x0D:
        out.append(wr(rt, f"{rd(rs)} | {imm}u32"))
    elif op == 0x0F:
        out.append(wr(rt, f"({imm}u32) << 16"))
    elif op == 0x23:
        out.append(wr(rt, f"mem.read_u32({addr_str(rs, simm)})"))
    elif op == 0x2B:
        out.append(f"mem.write_u32({addr_str(rs, simm)}, {rd(rt)});")
    elif op == 0x20:
        out.append(wr(rt, f"(mem.read_u8({addr_str(rs, simm)}) as i8 as i32) as u32"))
    elif op == 0x24:
        out.append(wr(rt, f"mem.read_u8({addr_str(rs, simm)}) as u32"))
    elif op == 0x21:
        out.append(wr(rt, f"(mem.read_u16({addr_str(rs, simm)}) as i16 as i32) as u32"))
    elif op == 0x25:
        out.append(wr(rt, f"mem.read_u16({addr_str(rs, simm)}) as u32"))
    elif op == 0x28:
        out.append(f"mem.write_u8({addr_str(rs, simm)}, {rd(rt)} as u8);")
    elif op == 0x29:
        out.append(f"mem.write_u16({addr_str(rs, simm)}, {rd(rt)} as u16);")
    elif op == 0x22:  # lwl
        out.append(f"{{ let a = {addr_str(rs, simm)}; let al = a & !3; let word = mem.read_u32(al); let sh = (a & 3) * 8; let mask = 0x00FF_FFFFu32 >> sh; {wr(rt, f'({rd(rt)} & mask) | (word << (24 - sh))')} }}")
    elif op == 0x26:  # lwr
        out.append(f"{{ let a = {addr_str(rs, simm)}; let al = a & !3; let word = mem.read_u32(al); let sh = (a & 3) * 8; let mask = 0xFFFF_FF00u32 << (24 - sh); {wr(rt, f'({rd(rt)} & mask) | (word >> sh)')} }}")
    elif op == 0x2A:  # swl
        out.append(f"{{ let a = {addr_str(rs, simm)}; let al = a & !3; let word = mem.read_u32(al); let off = a & 3; let sh = 8 * (off + 1); let keep = if sh >= 32 {{ 0 }} else {{ 0xFFFF_FFFFu32 << sh }}; mem.write_u32(al, (word & keep) | ({rd(rt)} >> (24 - off * 8))); }}")
    elif op == 0x2E:  # swr
        out.append(f"{{ let a = {addr_str(rs, simm)}; let al = a & !3; let word = mem.read_u32(al); let sh = (a & 3) * 8; let keep = if sh == 0 {{ 0 }} else {{ (1u32 << sh) - 1 }}; mem.write_u32(al, (word & keep) | ({rd(rt)} << sh)); }}")
    else:
        out.append(f"BAD_OP_{op:02X}")

def emit_function(start, insns, prefix="exe"):
    name = f"{prefix}_{start:08x}"
    lines = []
    lines.append(f"pub fn {name}(cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) {{")
    lines.append("    let mut r = cpu.regs;")
    lines.append("    let mut hi = cpu.hi;")
    lines.append("    let mut lo = cpu.lo;")
    lines.append(f"    let mut pc: u32 = 0x{start:08x};")
    lines.append("    loop {")
    lines.append("        match pc {")
    n = len(insns)
    i = 0
    bad = False
    while i < n:
        va, w = insns[i]
        op = w >> 26
        # branches/jumps: incluem o delay slot
        is_br = op in (0x04, 0x05, 0x06, 0x07) or (op == 0x01)
        is_j = op in (0x02, 0x03) or (op == 0 and (w & 0x3F) in (0x08, 0x09))
        out = []
        if is_br:
            # delay slot
            if i + 1 >= n:
                return None
            emit_alu(insns[i + 1][1], insns[i + 1][0], out)
            if any(x.startswith("BAD_") for x in out):
                return None
            rs = (w >> 21) & 31; rt = (w >> 16) & 31
            imm = w & 0xFFFF; simm = sx(imm, 16)
            tgt = va + 4 + (simm << 2)
            fall = va + 8
            if op == 0x04:
                cond = f"{rd(rs)} == {rd(rt)}"
            elif op == 0x05:
                cond = f"{rd(rs)} != {rd(rt)}"
            elif op == 0x06:
                cond = f"({rd(rs)} as i32) <= 0"
            elif op == 0x07:
                cond = f"({rd(rs)} as i32) > 0"
            else:
                rtf = (w >> 16) & 31
                if rtf == 0x00:
                    cond = f"({rd(rs)} as i32) < 0"
                elif rtf == 0x01:
                    cond = f"({rd(rs)} as i32) >= 0"
                else:
                    return None
            # A condicao e avaliada ANTES do delay slot (no hardware o slot nao e
            # visivel para o branch), entao vai para o inicio do bloco.
            out.insert(0, f"let c = {cond};")
            out.append(f"if c {{ pc = 0x{tgt:08x}; }} else {{ pc = 0x{fall:08x}; }}")
            lines.append(f"            0x{va:08x} => {{")
            for s in out:
                lines.append(f"                {s}")
            lines.append("            }")
            i += 2
            continue
        elif op == 0x03:  # jal: chamada direta
            if i + 1 >= n:
                return None
            tgt = ((va + 4) & 0xF0000000) | ((w & 0x03FFFFFF) << 2)
            # o link acontece ANTES do delay slot (o slot pode sobrescrever $ra)
            out.append(f"r[31] = 0x{va + 8:08x};")
            emit_alu(insns[i + 1][1], insns[i + 1][0], out)
            if any(x.startswith("BAD_") for x in out):
                return None
            out.append("cpu.regs = r; cpu.hi = hi; cpu.lo = lo;")
            out.append(f"let ok = dispatch(cpu, mem, hle, 0x{tgt:08x}, 0x{va + 8:08x});")
            out.append("r = cpu.regs; hi = cpu.hi; lo = cpu.lo;")
            out.append("if !ok { return; }")
            out.append(f"pc = 0x{va + 8:08x};")
            lines.append(f"            0x{va:08x} => {{")
            for s in out:
                lines.append(f"                {s}")
            lines.append("            }")
            i += 2
            continue
        elif op == 0 and (w & 0x3F) == 0x09:  # jalr $ra, rs
            rd_ = (w >> 11) & 31
            rs = (w >> 21) & 31
            if rd_ != 31 or i + 1 >= n:
                return None
            # alvo lido ANTES do link/slot
            out.append(f"let target = r[{rs}];")
            out.append(f"r[31] = 0x{va + 8:08x};")
            emit_alu(insns[i + 1][1], insns[i + 1][0], out)
            if any(x.startswith("BAD_") for x in out):
                return None
            out.append("cpu.regs = r; cpu.hi = hi; cpu.lo = lo;")
            out.append(f"let ok = dispatch(cpu, mem, hle, target, 0x{va + 8:08x});")
            out.append("r = cpu.regs; hi = cpu.hi; lo = cpu.lo;")
            out.append("if !ok { return; }")
            out.append(f"pc = 0x{va + 8:08x};")
            lines.append(f"            0x{va:08x} => {{")
            for s in out:
                lines.append(f"                {s}")
            lines.append("            }")
            i += 2
            continue
        elif op == 0x02:  # j: tail call
            if i + 1 >= n:
                return None
            emit_alu(insns[i + 1][1], insns[i + 1][0], out)
            if any(x.startswith("BAD_") for x in out):
                return None
            tgt = ((va + 4) & 0xF0000000) | ((w & 0x03FFFFFF) << 2)
            out.append(f"let target = 0x{tgt:08x};")
            out.append("let ret = r[31];")
            out.append("cpu.regs = r; cpu.hi = hi; cpu.lo = lo;")
            out.append("dispatch(cpu, mem, hle, target, ret);")
            out.append("return;")
            lines.append(f"            0x{va:08x} => {{")
            for s in out:
                lines.append(f"                {s}")
            lines.append("            }")
            i += 2
            continue
        elif op == 0 and (w & 0x3F) == 0x08:  # jr
            if i + 1 >= n:
                return None
            rs = (w >> 21) & 31
            if rs == 31:
                # retorno: alvo lido ANTES do delay slot
                out.append("let t = r[31];")
                emit_alu(insns[i + 1][1], insns[i + 1][0], out)
                if any(x.startswith("BAD_") for x in out):
                    return None
                out.append("cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = t;")
                out.append("return;")
            else:
                # tail call indireto: alvo lido ANTES do slot; retorno = ra corrente
                out.append(f"let target = r[{rs}];")
                emit_alu(insns[i + 1][1], insns[i + 1][0], out)
                if any(x.startswith("BAD_") for x in out):
                    return None
                out.append("let ret = r[31];")
                out.append("cpu.regs = r; cpu.hi = hi; cpu.lo = lo;")
                out.append("dispatch(cpu, mem, hle, target, ret);")
                out.append("return;")
            lines.append(f"            0x{va:08x} => {{")
            for s in out:
                lines.append(f"                {s}")
            lines.append("            }")
            i += 2
            continue
        else:
            emit_alu(w, va, out)
            if any(x.startswith("BAD_") for x in out):
                return None
            out.append(f"pc = 0x{va + 4:08x};")
            lines.append(f"            0x{va:08x} => {{")
            for s in out:
                lines.append(f"                {s}")
            lines.append("            }")
            i += 1
    lines.append("            _ => { cpu.regs = r; cpu.hi = hi; cpu.lo = lo; cpu.pc = pc; return; }")
    lines.append("        }")
    lines.append("    }")
    lines.append("}")
    return name, lines

# ---------- helpers de multi-imagem ----------
def set_image(text_bytes, base_va):
    global text, base, n_words
    text = text_bytes
    base = base_va
    n_words = len(text) // 4

def discover_jal_targets(lo, hi):
    out = set()
    for i in range(n_words):
        w = word(i)
        if (w >> 26) == 0x03:
            tgt = ((va_of(i) + 4) & 0xF0000000) | ((w & 0x03FFFFFF) << 2)
            if lo <= tgt < hi:
                out.add(tgt)
    return out

def lift_image(starts, cap, prefix):
    funcs = []
    for s in sorted(starts):
        r = scan_function(s)
        if r:
            funcs.append((s, r[0]))
        if len(funcs) >= cap:
            break
    emitted = []
    for start, insns in funcs:
        r = emit_function(start, insns, prefix)
        if r:
            emitted.append((start, r[0], r[1]))
    return funcs, emitted

def gen_hle_call():
    """Gera hle_call(target,...) direto a partir das tabelas de hle.rs."""
    import re
    here = os.path.dirname(__file__)
    src = open(os.path.join(here, "..", "src", "hle.rs"), encoding="utf-8").read()
    def block(name):
        i = src.index(name)
        j = src.index("];", i)
        return src[i:j]
    psyq = re.findall(r'\((0x[0-9A-Fa-f_]+),\s*"([^"]+)"\)', block("pub const PSYQ_HOOKS"))
    bios = re.findall(r'\((0x[0-9A-Fa-f_]+),\s*(0x[0-9A-Fa-f_]+),\s*(0x[0-9A-Fa-f_]+)\)',
                      block("pub const BIOS_STUBS"))
    out = [
        "/// Chamada direta de HLE no ponto de entrada (match por endereco, sem busca linear).",
        "pub fn hle_call(target: u32, cpu: &mut CpuContext, mem: &mut Memory, hle: &mut Hle) -> bool {",
        "    match target {",
    ]
    seen = set()
    for addr, name in psyq:
        a = int(addr.replace("_", ""), 16)
        if a in seen:
            continue
        seen.add(a)
        out.append(f'        0x{a:08x} => {{ handle_psyq("{name}", cpu, mem, hle); true }}')
    for addr, vec, func in bios:
        a = int(addr.replace("_", ""), 16)
        if a in seen:
            continue
        seen.add(a)
        v = int(vec.replace("_", ""), 16)
        fn_ = int(func.replace("_", ""), 16)
        out.append(f'        0x{a:08x} => {{ handle_bios({v}, {fn_}, cpu, mem, hle); true }}')
    out += ["        _ => false,", "    }", "}"]
    fire_names = {"VSync", "CdReadSync", "CdBusy", "CD_sync", "WaitRead"}
    fire_addrs = sorted({int(a.replace("_", ""), 16) for a, n in psyq if n in fire_names})
    out += [
        "",
        "/// Pontos onde o callback assincrono do CD pode ser disparado.",
        "pub fn hle_fire_point(target: u32) -> bool {",
        "    matches!(target, " + " | ".join(f"0x{a:08x}" for a in fire_addrs) + ")",
        "}",
    ]
    return "\n".join(out)

FN_T = "fn(&mut CpuContext, &mut Memory, &mut Hle)"
OVL_BASE = 0x800AD450

if SYNTH:
    set_image(b"".join(struct.pack("<I", w) for w in SYNTH_WORDS), SYNTH_BASE)
    starts = set(SYNTH_ENTRIES.values())
    exe_funcs, exe_emitted = lift_image(starts, 1000, "f")
    overlay_emitted = {}
    overlay_files = []
    overlay_entries = []
else:
    # ---------- EXE ----------
    exe_text = text
    exe_base = load_addr
    set_image(exe_text, exe_base)
    starts = {entry} | discover_jal_targets(exe_base, exe_base + len(exe_text))
    exe_funcs, exe_emitted = lift_image(starts, MAX_FUNCS, "exe")

    # ---------- tabela de estados -> handlers por overlay ----------
    import re, glob
    STATE_TABLE = 0x800558A8
    STATE_STRIDE = 0x1C
    STATE_COUNT = 39
    def exe_word(va):
        return struct.unpack_from("<I", exe_text, va - exe_base)[0]
    handlers = {}
    for i in range(STATE_COUNT):
        off = STATE_TABLE + i * STATE_STRIDE
        oid = exe_word(off)
        for k in (4, 8, 12):
            h = exe_word(off + k)
            if h:
                handlers.setdefault(oid, set()).add(h)

    # ---------- overlays (0..5 = estados) ----------
    ovl_dir = os.path.join(os.path.dirname(__file__), "..", "analysis", "overlays")
    only_ovl = {int(x) for x in os.environ.get("LIFT_OVERLAYS", "0,1,2,3,4,5").split(",") if x.strip()}
    OVL_CAP = int(os.environ.get("LIFT_OVL_MAX", "80"))
    overlay_emitted = {}
    overlay_files = []
    overlay_entries = []
    for path in sorted(glob.glob(os.path.join(ovl_dir, "ovl_*_lba_*.bin"))):
        m = re.match(r"ovl_(\d+)_lba_(\d+)\.bin$", os.path.basename(path))
        if not m:
            continue
        oid = int(m.group(1))
        lba = int(m.group(2))
        data = open(path, "rb").read()
        rel = "analysis/overlays/" + os.path.basename(path)
        overlay_files.append((oid, lba, rel))
        if oid not in only_ovl:
            continue
        set_image(data, OVL_BASE)
        ov_starts = set(handlers.get(oid, set()))
        ov_starts |= discover_jal_targets(OVL_BASE, OVL_BASE + len(data))
        ov_starts = {s for s in ov_starts if OVL_BASE <= s < OVL_BASE + len(data)}
        ofuncs, oemitted = lift_image(ov_starts, OVL_CAP, f"o{oid}")
        overlay_emitted[oid] = oemitted
        for start, name, _ in oemitted:
            overlay_entries.append((oid, start))
        print(f"overlay {oid}: lba={lba} bytes={len(data)} candidatas={len(ofuncs)} geradas={len(oemitted)}")

# ---------- arquivo final ----------
with open(OUT, "w", encoding="utf-8") as f:
    f.write("// GERADO por tools/lift_mips.py -- nao editar a mao.\n")
    f.write("#![allow(dead_code, unused_variables, unused_mut, unused_assignments)]\n")
    f.write("use crate::cpu::CpuContext;\n")
    f.write("use crate::hle::{handle_bios, handle_psyq, Hle};\n")
    f.write("use crate::memory::Memory;\n")
    f.write(gen_hle_call())
    f.write("\n\n")
    f.write(DISPATCH_SRC)
    f.write("\n")
    for _, _, lines in exe_emitted:
        f.write("\n".join(lines))
        f.write("\n\n")
    for oid in sorted(overlay_emitted):
        for _, _, lines in overlay_emitted[oid]:
            f.write("\n".join(lines))
            f.write("\n\n")

    # lookup(overlay, pc)
    f.write(f"pub fn lookup(overlay: u32, pc: u32) -> Option<{FN_T}> {{\n")
    if SYNTH:
        f.write("    let _ = overlay;\n")
        f.write("    match pc {\n")
        for start, name, _ in exe_emitted:
            f.write(f"        0x{start:08x} => Some({name}),\n")
        f.write("        _ => None,\n    }\n}\n\n")
    else:
        f.write(f"    if pc >= 0x{OVL_BASE:08x} {{\n        match overlay {{\n")
        for oid in sorted(overlay_emitted):
            f.write(f"            {oid} => ovl_{oid}_lookup(pc),\n")
        f.write("            _ => None,\n        }\n    } else {\n        exe_lookup(pc)\n    }\n}\n\n")
        f.write(f"fn exe_lookup(pc: u32) -> Option<{FN_T}> {{\n    match pc {{\n")
        for start, name, _ in exe_emitted:
            f.write(f"        0x{start:08x} => Some({name}),\n")
        f.write("        _ => None,\n    }\n}\n\n")
        for oid in sorted(overlay_emitted):
            f.write(f"fn ovl_{oid}_lookup(pc: u32) -> Option<{FN_T}> {{\n    match pc {{\n")
            for start, name, _ in overlay_emitted[oid]:
                f.write(f"        0x{start:08x} => Some({name}),\n")
            f.write("        _ => None,\n    }\n}\n\n")

    f.write("pub const LIFTED: &[u32] = &[\n")
    for start, _, _ in exe_emitted:
        f.write(f"    0x{start:08x},\n")
    f.write("];\n")

    if not SYNTH:
        f.write("\npub const OVERLAY_BASE: u32 = 0x800AD450;\n")
        f.write("/// (id, lba, base, size) para detectar o overlay carregado pelo LBA.\n")
        f.write("pub const OVERLAYS: &[(u32, u32, u32, u32)] = &[\n")
        for oid, lba, rel in overlay_files:
            data = open(os.path.join(os.path.dirname(__file__), "..", rel), "rb").read()
            f.write(f"    ({oid}, {lba}, 0x{OVL_BASE:08x}, {len(data)}),\n")
        f.write("];\n")
        f.write("/// (id, endereco) das funcoes de overlay geradas (para o teste diferencial).\n")
        f.write("pub const OVERLAY_ENTRIES: &[(u32, u32)] = &[\n")
        for oid, start in overlay_entries:
            f.write(f"    ({oid}, 0x{start:08x}),\n")
        f.write("];\n")
        f.write("/// (id, caminho) dos arquivos de overlay.\n")
        f.write("pub const OVERLAY_FILES: &[(u32, &str)] = &[\n")
        for oid, _, rel in overlay_files:
            f.write(f'    ({oid}, "{rel}"),\n')
        f.write("];\n")

    if SYNTH:
        f.write(f"\npub const SYNTH_BASE: u32 = 0x{SYNTH_BASE:08x};\n")
        f.write("pub const SYNTH_WORDS: &[u32] = &[\n")
        for w_ in SYNTH_WORDS:
            f.write(f"    0x{w_:08x},\n")
        f.write("];\n")
        f.write("pub const SYNTH_ENTRIES: &[(&str, u32)] = &[\n")
        for n_, a_ in SYNTH_ENTRIES.items():
            f.write(f'    ("{n_}", 0x{a_:08x}),\n')
        f.write("];\n")

print(f"entry=0x{entry:08X} text=0x{text_size:X} load=0x{load_addr:08X} synth={SYNTH}")
print(f"EXE: candidatas={len(exe_funcs)} geradas={len(exe_emitted)}")
if not SYNTH:
    total_ovl = sum(len(v) for v in overlay_emitted.values())
    print(f"overlays gerados: ids={sorted(overlay_emitted)} funcoes={total_ovl}")
