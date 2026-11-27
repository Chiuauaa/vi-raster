//! Machine-code stubs that replace console-only instructions (SSE4a `extrq` / `insertq` with
//! immediates, `rdpid`) on a CPU that lacks them.
//!
//! Instead of raising an illegal-instruction exception on every execution, the exception handler
//! patches the instruction's site with a `jmp rel32` ([`patch_bytes`]) to one of the stubs built
//! here. A stub does the same work with instructions every x86-64 CPU of the last decade has
//! (plain shifts and masks on general registers, `rdtscp`), keeps every other register and RFLAGS
//! intact, and jumps back to the instruction after the site.
//!
//! The functions are pure: they return bytes and touch no memory, so the caller decides where the
//! stub lives (it must be within +-2 GiB of the site and of the return address) and writes it.
//! Stacks: the stubs only use `push` / `pop` (Windows x64 has no red zone, and nothing is ever
//! written below RSP without moving RSP first).
//!
//! Semantics follow the reference `extrq` / `insertq` of the decoder: a field length of 0 means
//! 64, length and index are taken modulo 64, and the high quadword of the destination is zeroed.
//! Clean room: written from the Intel SDM / AMD APM encodings, not from the emulation code.

const JMP_REL32: u8 = 0xE9;
const JMP_LEN: usize = 5;

/// `rel32` for a branch whose next instruction is at `end`, targeting `to`.
fn rel32(end: usize, to: usize) -> Option<i32> {
    i32::try_from((to as i128) - (end as i128)).ok()
}

/// Append `jmp rel32` placed at `from` (the address of the jmp itself) to `to`.
fn push_jmp(code: &mut Vec<u8>, from: usize, to: usize) -> Option<()> {
    let rel = rel32(from.checked_add(JMP_LEN)?, to)?;
    code.push(JMP_REL32);
    code.extend_from_slice(&rel.to_le_bytes());
    Some(())
}

/// Multi-byte NOPs (Intel SDM recommended forms), index = length - 1.
const NOPS: [&[u8]; 8] = [
    &[0x90],
    &[0x66, 0x90],
    &[0x0F, 0x1F, 0x00],
    &[0x0F, 0x1F, 0x40, 0x00],
    &[0x0F, 0x1F, 0x44, 0x00, 0x00],
    &[0x66, 0x0F, 0x1F, 0x44, 0x00, 0x00],
    &[0x0F, 0x1F, 0x80, 0x00, 0x00, 0x00, 0x00],
    &[0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
];

/// The `len` bytes to write over an instruction at `at`: `jmp rel32` to `stub`, then NOP padding.
/// None when `len` is under 5 or the stub is out of rel32 reach.
pub(crate) fn patch_bytes(at: usize, stub: usize, len: usize) -> Option<Vec<u8>> {
    if len < JMP_LEN {
        return None;
    }
    let mut code = Vec::with_capacity(len);
    push_jmp(&mut code, at, stub)?;
    let mut pad = len - JMP_LEN;
    while pad > 0 {
        let n = pad.min(NOPS.len());
        code.extend_from_slice(NOPS[n - 1]);
        pad -= n;
    }
    Some(code)
}

/// Close a stub: `jmp` back to `at + len`, checking that the site can reach the stub too.
fn finish(mut code: Vec<u8>, at: usize, len: usize, stub: usize) -> Option<Vec<u8>> {
    rel32(at.checked_add(JMP_LEN)?, stub)?;
    let jmp_at = stub.checked_add(code.len())?;
    push_jmp(&mut code, jmp_at, at.checked_add(len)?)?;
    Some(code)
}

const RAX: u8 = 0;
const RCX: u8 = 1;
const RDX: u8 = 2;
const PUSHFQ: u8 = 0x9C;
const POPFQ: u8 = 0x9D;

fn push_r64(code: &mut Vec<u8>, r: u8) {
    code.push(0x50 + r);
}

fn pop_r64(code: &mut Vec<u8>, r: u8) {
    code.push(0x58 + r);
}

/// `movq r64, xmm` (66 REX.W 0F 7E) or `movq xmm, r64` (66 REX.W 0F 6E, zeroes bits 127:64).
fn movq(code: &mut Vec<u8>, to_gpr: bool, gpr: u8, xmm: u8) {
    code.push(0x66);
    code.push(0x48 | ((xmm >> 3) << 2) | (gpr >> 3));
    code.extend_from_slice(&[0x0F, if to_gpr { 0x7E } else { 0x6E }]);
    code.push(0xC0 | ((xmm & 7) << 3) | (gpr & 7));
}

/// `shl` (`left`) or `shr` of a low register (rax, rcx, rdx) by an immediate; nothing for 0.
fn shift(code: &mut Vec<u8>, left: bool, r: u8, amount: u32) {
    if amount != 0 {
        code.extend_from_slice(&[0x48, 0xC1, (if left { 0xE0 } else { 0xE8 }) | r, amount as u8]);
    }
}

/// SSE4a's six-bit length (0 is 64) and index.
fn field(len: u8, idx: u8) -> (u32, u32) {
    (if len & 63 == 0 { 64 } else { u32::from(len & 63) }, u32::from(idx & 63))
}

/// Stub for `extrq xmm, imm8 (len), imm8 (idx)` (66 [REX] 0F 78 /0 ib ib) at `at`, `len` bytes
/// long: `dst.low64 = (dst.low64 >> idx) & mask(len)`, `dst.high64 = 0`. Clobbers nothing.
pub(crate) fn extrq_imm_stub(at: usize, len: usize, stub: usize, dst_xmm: u8, field_len: u8, field_idx: u8) -> Option<Vec<u8>> {
    if dst_xmm > 15 || len < JMP_LEN {
        return None;
    }
    let (flen, idx) = field(field_len, field_idx);
    let mut c = Vec::new();
    push_r64(&mut c, RAX);
    c.push(PUSHFQ);
    movq(&mut c, true, RAX, dst_xmm);
    if idx + flen >= 64 {
        // The field reaches bit 63 (or past it): the shift alone leaves exactly the field.
        shift(&mut c, false, RAX, idx);
    } else {
        shift(&mut c, true, RAX, 64 - flen - idx);
        shift(&mut c, false, RAX, 64 - flen);
    }
    movq(&mut c, false, RAX, dst_xmm);
    c.push(POPFQ);
    pop_r64(&mut c, RAX);
    finish(c, at, len, stub)
}

/// Stub for `insertq xmm1, xmm2, imm8 (len), imm8 (idx)` (F2 [REX] 0F 78 /r ib ib) at `at`:
/// the low `len` bits of `src.low64` replace bits `idx..idx+len` of `dst.low64`;
/// `dst.high64 = 0`. Clobbers nothing.
pub(crate) fn insertq_imm_stub(at: usize, len: usize, stub: usize, dst_xmm: u8, src_xmm: u8, field_len: u8, field_idx: u8) -> Option<Vec<u8>> {
    if dst_xmm > 15 || src_xmm > 15 || len < JMP_LEN {
        return None;
    }
    let (flen, idx) = field(field_len, field_idx);
    let ones = if flen >= 64 { u64::MAX } else { (1u64 << flen) - 1 };
    let keep = !ones.checked_shl(idx).unwrap_or(0);
    let mut c = Vec::new();
    for r in [RAX, RCX, RDX] {
        push_r64(&mut c, r);
    }
    c.push(PUSHFQ);
    movq(&mut c, true, RAX, dst_xmm);
    movq(&mut c, true, RCX, src_xmm);
    if flen < 64 {
        shift(&mut c, true, RCX, 64 - flen);
        shift(&mut c, false, RCX, 64 - flen);
    }
    shift(&mut c, true, RCX, idx);
    c.extend_from_slice(&[0x48, 0xBA]); // mov rdx, imm64 (the bits of dst to keep)
    c.extend_from_slice(&keep.to_le_bytes());
    c.extend_from_slice(&[0x48, 0x21, 0xD0]); // and rax, rdx
    c.extend_from_slice(&[0x48, 0x09, 0xC8]); // or rax, rcx
    movq(&mut c, false, RAX, dst_xmm);
    c.push(POPFQ);
    for r in [RDX, RCX, RAX] {
        pop_r64(&mut c, r);
    }
    finish(c, at, len, stub)
}

/// Stub for `rdpid r64` (F3 REX 0F C7 /7, 5 bytes) at `at`: `reg` gets the processor number
/// (TSC_AUX from `rdtscp`), zero-extended; every other register and RFLAGS are unchanged.
/// `reg` is in CONTEXT order (rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi, r8..r15); rsp is refused.
pub(crate) fn rdpid_stub(at: usize, len: usize, stub: usize, reg: u8) -> Option<Vec<u8>> {
    if reg > 15 || reg == 4 || len < JMP_LEN {
        return None;
    }
    let mut c = Vec::new();
    // rdtscp writes eax, edx and ecx; keep the ones that are not the target.
    let saved: Vec<u8> = [RAX, RCX, RDX].into_iter().filter(|&r| r != reg).collect();
    for &r in &saved {
        push_r64(&mut c, r);
    }
    c.extend_from_slice(&[0x0F, 0x01, 0xF9]); // rdtscp: TSC_AUX in ecx
    if reg != RCX {
        if reg >= 8 {
            c.push(0x41);
        }
        c.extend_from_slice(&[0x89, 0xC8 | (reg & 7)]); // mov r32, ecx (zero-extends)
    }
    for &r in saved.iter().rev() {
        pop_r64(&mut c, r);
    }
    finish(c, at, len, stub)
}

#[cfg(test)]
#[path = "console_stubs_tests.rs"]
mod tests;
