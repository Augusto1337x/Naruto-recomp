"""
Funcoes MIPS escritas a mao para testar o lifter (sem depender do EXE do jogo).

Cada funcao e uma folha que termina em `jr ra` + delay slot. Os casos foram
escolhidos para reproduzir problemas conhecidos de lifters:
  - hazard de delay slot (o slot escreve o registrador que o branch compara);
  - `jr ra` com o slot alterando `ra`;
  - LWL/LWR/SWL/SWR em qualquer alinhamento;
  - mult/div/shift/slt com valores de borda.
"""
import struct

SYNTH_BASE = 0x801F0000

R = {n: i for i, n in enumerate(
    "zero at v0 v1 a0 a1 a2 a3 t0 t1 t2 t3 t4 t5 t6 t7 "
    "s0 s1 s2 s3 s4 s5 s6 s7 t8 t9 k0 k1 gp sp fp ra".split())}


class Asm:
    def __init__(self):
        self.w = []
        self.labels = {}
        self.fix = []      # branches
        self.fix_jal = []  # jal -> label
        self.fix_la = []   # la rt, label (lui+ori)
        self.entries = {}

    def pc(self):
        return SYNTH_BASE + 4 * len(self.w)

    def entry(self, name):
        self.entries[name] = self.pc()

    def label(self, name):
        self.labels[name] = len(self.w)

    def _r(self, fn, rs="zero", rt="zero", rd="zero", sa=0):
        self.w.append((R[rs] << 21) | (R[rt] << 16) | (R[rd] << 11) | ((sa & 31) << 6) | fn)

    def _i(self, op, rs, rt, imm):
        self.w.append((op << 26) | (R[rs] << 21) | (R[rt] << 16) | (imm & 0xFFFF))

    def _br(self, op, rs, rt, label, rtfield=None):
        idx = len(self.w)
        self.w.append(0)
        self.fix.append((idx, op, rs, rt, label, rtfield))

    # --- instrucoes ---
    def nop(self): self.w.append(0)
    def sll(self, rd, rt, sa): self._r(0x00, rt=rt, rd=rd, sa=sa)
    def srl(self, rd, rt, sa): self._r(0x02, rt=rt, rd=rd, sa=sa)
    def sra(self, rd, rt, sa): self._r(0x03, rt=rt, rd=rd, sa=sa)
    def sllv(self, rd, rt, rs): self._r(0x04, rs=rs, rt=rt, rd=rd)
    def srlv(self, rd, rt, rs): self._r(0x06, rs=rs, rt=rt, rd=rd)
    def srav(self, rd, rt, rs): self._r(0x07, rs=rs, rt=rt, rd=rd)
    def jr(self, rs): self._r(0x08, rs=rs)
    def jalr(self, rs): self._r(0x09, rs=rs, rd="ra")
    def j(self, lab):
        self.fix_jal.append((len(self.w), lab, True))
        self.w.append(0)
    def jal(self, lab):
        self.fix_jal.append((len(self.w), lab, False))
        self.w.append(0)
    def la(self, rt, lab):
        self.fix_la.append((len(self.w), rt, lab))
        self.w.append(0)
        self.w.append(0)
    def mfhi(self, rd): self._r(0x10, rd=rd)
    def mflo(self, rd): self._r(0x12, rd=rd)
    def mult(self, rs, rt): self._r(0x18, rs=rs, rt=rt)
    def multu(self, rs, rt): self._r(0x19, rs=rs, rt=rt)
    def div(self, rs, rt): self._r(0x1A, rs=rs, rt=rt)
    def divu(self, rs, rt): self._r(0x1B, rs=rs, rt=rt)
    def addu(self, rd, rs, rt): self._r(0x21, rs=rs, rt=rt, rd=rd)
    def subu(self, rd, rs, rt): self._r(0x23, rs=rs, rt=rt, rd=rd)
    def and_(self, rd, rs, rt): self._r(0x24, rs=rs, rt=rt, rd=rd)
    def or_(self, rd, rs, rt): self._r(0x25, rs=rs, rt=rt, rd=rd)
    def xor(self, rd, rs, rt): self._r(0x26, rs=rs, rt=rt, rd=rd)
    def nor(self, rd, rs, rt): self._r(0x27, rs=rs, rt=rt, rd=rd)
    def slt(self, rd, rs, rt): self._r(0x2A, rs=rs, rt=rt, rd=rd)
    def sltu(self, rd, rs, rt): self._r(0x2B, rs=rs, rt=rt, rd=rd)
    def addiu(self, rt, rs, imm): self._i(0x09, rs, rt, imm)
    def andi(self, rt, rs, imm): self._i(0x0C, rs, rt, imm)
    def ori(self, rt, rs, imm): self._i(0x0D, rs, rt, imm)
    def lui(self, rt, imm): self._i(0x0F, "zero", rt, imm)
    def lb(self, rt, off, rs): self._i(0x20, rs, rt, off)
    def lh(self, rt, off, rs): self._i(0x21, rs, rt, off)
    def lwl(self, rt, off, rs): self._i(0x22, rs, rt, off)
    def lw(self, rt, off, rs): self._i(0x23, rs, rt, off)
    def lbu(self, rt, off, rs): self._i(0x24, rs, rt, off)
    def lhu(self, rt, off, rs): self._i(0x25, rs, rt, off)
    def lwr(self, rt, off, rs): self._i(0x26, rs, rt, off)
    def sb(self, rt, off, rs): self._i(0x28, rs, rt, off)
    def sh(self, rt, off, rs): self._i(0x29, rs, rt, off)
    def swl(self, rt, off, rs): self._i(0x2A, rs, rt, off)
    def sw(self, rt, off, rs): self._i(0x2B, rs, rt, off)
    def swr(self, rt, off, rs): self._i(0x2E, rs, rt, off)
    def beq(self, rs, rt, lab): self._br(0x04, rs, rt, lab)
    def bne(self, rs, rt, lab): self._br(0x05, rs, rt, lab)
    def blez(self, rs, lab): self._br(0x06, rs, "zero", lab)
    def bgtz(self, rs, lab): self._br(0x07, rs, "zero", lab)
    def bltz(self, rs, lab): self._br(0x01, rs, "zero", lab, rtfield=0)
    def bgez(self, rs, lab): self._br(0x01, rs, "zero", lab, rtfield=1)

    def finish(self):
        for idx, op, rs, rt, lab, rtfield in self.fix:
            off = self.labels[lab] - (idx + 1)
            rtv = R[rt] if rtfield is None else rtfield
            self.w[idx] = (op << 26) | (R[rs] << 21) | (rtv << 16) | (off & 0xFFFF)
        for idx, lab, is_j in self.fix_jal:
            tgt = SYNTH_BASE + 4 * self.labels[lab]
            op = 0x02 if is_j else 0x03
            self.w[idx] = (op << 26) | ((tgt >> 2) & 0x03FFFFFF)
        for idx, rt, lab in self.fix_la:
            addr = SYNTH_BASE + 4 * self.labels[lab]
            hi = (addr >> 16) & 0xFFFF
            lo = addr & 0xFFFF
            self.w[idx] = (0x0F << 26) | (R[rt] << 16) | hi
            self.w[idx + 1] = (0x0D << 26) | (R[rt] << 21) | (R[rt] << 16) | lo
        return self.w


a = Asm()

# 1) laco de contagem: o `bne` precisa ver o a0 ANTIGO (o slot decrementa a0).
a.entry("delay_bne_count")
a.label("c_loop")
a.addiu("v0", "v0", 1)
a.bne("a0", "zero", "c_loop")
a.addiu("a0", "a0", -1)          # slot
a.jr("ra"); a.nop()

# 2) bltz com o slot negando a0: a condicao usa o a0 antigo.
a.entry("delay_bltz_neg")
a.bltz("a0", "n_neg")
a.subu("a0", "zero", "a0")       # slot
a.ori("v0", "zero", 1)
a.jr("ra"); a.nop()
a.label("n_neg")
a.ori("v0", "zero", 2)
a.jr("ra"); a.nop()

# 3) beq com o slot copiando a1 em a0: se a condicao fosse lida depois, sempre igual.
a.entry("delay_beq_copy")
a.beq("a0", "a1", "b_eq")
a.addu("a0", "a1", "zero")       # slot
a.ori("v0", "zero", 1)
a.jr("ra"); a.nop()
a.label("b_eq")
a.ori("v0", "zero", 2)
a.jr("ra"); a.nop()

# 4) bgtz com slot que zera a0 (hazard 'ficou 0 no slot').
a.entry("delay_bgtz_clear")
a.bgtz("a0", "g_pos")
a.addu("a0", "zero", "zero")     # slot
a.ori("v0", "zero", 1)
a.jr("ra"); a.nop()
a.label("g_pos")
a.ori("v0", "zero", 2)
a.jr("ra"); a.nop()

# 5) `jr ra` cujo slot altera ra: o alvo e o ra de antes do slot.
a.entry("jr_ra_slot_clobbers_ra")
a.jr("ra")
a.addu("ra", "zero", "zero")     # slot

# 6) desalinhados: copia 4 bytes de (a0) para (a1) com LWR/LWL e SWR/SWL.
a.entry("unaligned_copy")
a.lwr("v0", 0, "a0"); a.lwl("v0", 3, "a0")
a.swr("v0", 0, "a1"); a.swl("v0", 3, "a1")
a.lwl("v1", 0, "a0"); a.lwr("t0", 2, "a0")
a.swl("t0", 1, "a1"); a.swr("v1", 2, "a1")
a.jr("ra"); a.nop()

# 7) ALU/mult/div com valores de borda.
a.entry("alu_edges")
a.mult("a0", "a1"); a.mflo("v0"); a.mfhi("v1")
a.multu("a0", "a1"); a.mflo("t0"); a.mfhi("t1")
a.div("a0", "a1"); a.mflo("t2"); a.mfhi("t3")
a.divu("a0", "a1"); a.mflo("t4"); a.mfhi("t5")
a.slt("t6", "a0", "a1"); a.sltu("t7", "a0", "a1")
a.sra("s0", "a0", 31); a.srl("s1", "a0", 1); a.sll("s2", "a0", 7)
a.srav("s3", "a0", "a1"); a.srlv("s4", "a0", "a1"); a.sllv("s5", "a0", "a1")
a.nor("s6", "a0", "a1"); a.xor("s7", "a0", "a1")
a.lui("t8", 0x8000); a.ori("t8", "t8", 0xFFFF); a.andi("t9", "a0", 0xFFFF)
a.jr("ra"); a.nop()

# 8) chamada direta (jal): call_nested dobra o retorno do helper.
a.entry("call_helper")          # v0 = a0 + 1
a.label("call_helper")
a.addiu("v0", "a0", 1)
a.jr("ra"); a.nop()

a.entry("call_nested")
a.addiu("sp", "sp", -24)        # prologo: salva ra (jal sobrescreve ra)
a.sw("ra", 20, "sp")
a.jal("call_helper")
a.nop()                         # delay slot
a.addu("v0", "v0", "v0")        # v0 = 2*(a0+1)
a.lw("ra", 20, "sp")
a.addiu("sp", "sp", 24)
a.jr("ra"); a.nop()

# 9) jalr ra, t9 (alvo carregado em registrador).
a.entry("call_jalr")
a.addiu("sp", "sp", -24)
a.sw("ra", 20, "sp")
a.la("t9", "call_helper")
a.jalr("t9")
a.nop()                         # delay slot
a.addu("v0", "v0", "v0")
a.lw("ra", 20, "sp")
a.addiu("sp", "sp", 24)
a.jr("ra"); a.nop()

# 10) tail call com `j`: o helper retorna direto ao chamador original.
a.entry("tail_jump")
a.j("call_helper")
a.nop()                         # delay slot

SYNTH_WORDS = a.finish()
SYNTH_ENTRIES = a.entries
