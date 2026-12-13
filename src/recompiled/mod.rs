use crate::cpu::CpuContext;
use crate::memory::Memory;

/// Espaço reservado para as funções traduzidas automaticamente do SLPS_035.53
#[allow(dead_code)]
pub fn entry_stub(_cpu: &mut CpuContext, _mem: &mut Memory) {
    println!("Stub de execução pronto para receber o código do lifter!");
}
