//! Decoding of the few instructions a Zen 2 console runs and an Intel PC may lack, written from
//! the public encodings (Intel SDM vol. 2, AMD APM vol. 3 and 4): their kind, operands and length,
//! for [`super::console_insn`] to emulate or patch. Anything else is `None`.
//!
//! | Instruction | Encoding |
//! | --- | --- |
//! | `clwb m8` | `66 [REX] 0F AE /6`, memory operand |
//! | `clzero` | `0F 01 FC` (`67`: the line at EAX) |
//! | `monitorx` / `mwaitx` / `rdpru` | `0F 01 FA` / `FB` / `FD` |
//! | `rdpid r64` | `F3 [REX] 0F C7 /7`, register operand |
//! | `extrq xmm, imm8, imm8` / `extrq xmm1, xmm2` | `66 [REX] 0F 78 /0 ib ib` / `66 [REX] 0F 79 /r` |
//! | `insertq xmm1, xmm2, imm8, imm8` / `insertq xmm1, xmm2` | `F2 [REX] 0F 78 /r ib ib` / `F2 [REX] 0F 79 /r` |
//! | `ud2` | `0F 0B` |

/// What [`decode`] found. Register numbers are 0..15: general registers in CONTEXT order (rax, rcx,
/// rdx, rbx, rsp, rbp, rsi, rdi, r8..r15), XMM registers by number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleOnly {
    /// Write back a cache line: nothing to do on a coherent PC.
    Clwb,
    /// Zero the 64-byte line holding rAX.
    Clzero,
    /// The loop `clzero; add rax, 0x40; cmp rax, <end_reg>; jb <clzero>` (12 bytes): zero lines up
    /// to the end register.
    ClzeroLoop { end_reg: u8 },
    /// Read MPERF (ecx 0) or APERF (ecx 1) into edx:eax.
    Rdpru,
    /// Wait hints.
    Monitorx,
    Mwaitx,
    /// Read TSC_AUX (the processor number) into a general register.
    Rdpid(u8),
    /// SSE4a field extract from the low quadword of `dst`. `src: Some(x)`: length and index come
    /// from bits 5:0 and 13:8 of xmm `x` (`len`, `idx` 0); `None`: from the immediates.
    Extrq { dst: u8, src: Option<u8>, len: u8, idx: u8 },
    /// SSE4a field insert of `src`'s low bits into `dst`'s low quadword. `reg`: length and index
    /// come from bits 69:64 and 77:72 of `src` (`len`, `idx` 0); otherwise from the immediates.
    Insertq { dst: u8, src: u8, reg: bool, len: u8, idx: u8 },
    /// The title's own trap; never emulated.
    Ud2,
}

/// Legacy prefixes the decoder steps over (operand size, address size, repeats, segments). `LOCK`
/// is not one: on these instructions it raises #UD on the console too, so nothing is emulated.
fn is_prefix(byte: u8) -> bool {
    matches!(byte, 0x66 | 0x67 | 0xf2 | 0xf3 | 0x2e | 0x36 | 0x3e | 0x26 | 0x64 | 0x65)
}

/// The longest an x86 instruction may be.
const MOST: usize = 15;

/// What precedes the opcode: the legacy prefixes seen, the REX byte (0 for none) and where the
/// opcode starts.
struct Prefixes {
    operand_size: bool,
    /// The last of `F2` and `F3` seen, if any, and whether `F3` was seen at all.
    last_repeat: Option<u8>,
    rep: bool,
    rex: u8,
    opcode_at: usize,
}

impl Prefixes {
    fn read(code: &[u8]) -> Option<Prefixes> {
        let mut p = Prefixes { operand_size: false, last_repeat: None, rep: false, rex: 0, opcode_at: 0 };
        while let Some(&byte) = code.get(p.opcode_at) {
            if !is_prefix(byte) {
                break;
            }
            match byte {
                0x66 => p.operand_size = true,
                0xf2 | 0xf3 => {
                    p.last_repeat = Some(byte);
                    p.rep |= byte == 0xf3;
                }
                _ => {}
            }
            p.opcode_at += 1;
            if p.opcode_at >= MOST {
                return None;
            }
        }
        // A REX byte counts only right before the opcode.
        if let Some(&byte) = code.get(p.opcode_at)
            && byte & 0xf0 == 0x40
        {
            p.rex = byte;
            p.opcode_at += 1;
        }
        Some(p)
    }

    /// REX.R, REX.B as the fourth bit of a register number.
    fn r(&self) -> u8 {
        (self.rex >> 2 & 1) << 3
    }

    fn b(&self) -> u8 {
        (self.rex & 1) << 3
    }

    /// The mandatory prefix of an SSE-style opcode, as the CPU picks it (Intel SDM vol. 2, 2.1.2):
    /// the last of `F2`/`F3` if there is one (`66` is then ignored), otherwise `66`.
    fn mandatory(&self) -> Option<u8> {
        self.last_repeat.or(self.operand_size.then_some(0x66))
    }
}

/// A ModRM byte's fields.
#[derive(Clone, Copy)]
struct ModRm {
    mode: u8,
    reg: u8,
    rm: u8,
}

impl ModRm {
    fn new(byte: u8) -> ModRm {
        ModRm { mode: byte >> 6, reg: byte >> 3 & 7, rm: byte & 7 }
    }
}

/// Bytes the ModRM byte at `code[0]` and what follows it (SIB, displacement) take, in 64-bit
/// mode (32-bit addressing under `67` encodes the same way).
fn modrm_bytes(code: &[u8]) -> Option<usize> {
    let m = ModRm::new(*code.first()?);
    if m.mode == 3 {
        return Some(1);
    }
    let mut n = 1;
    let mut base = m.rm;
    if m.rm == 4 {
        base = *code.get(1)? & 7;
        n += 1;
    }
    n += match m.mode {
        0 if base == 5 => 4, // disp32 (rip-relative without a SIB, absolute with one)
        0 => 0,
        1 => 1,
        _ => 4,
    };
    Some(n)
}

/// The instruction at the start of `code` and its length, if it is one of [`ConsoleOnly`]'s.
pub fn decode(code: &[u8]) -> Option<(ConsoleOnly, usize)> {
    let p = Prefixes::read(code)?;
    let at = p.opcode_at;
    if *code.get(at)? != 0x0f {
        return None;
    }
    let op = *code.get(at + 1)?;
    let after = at + 2;
    let found = match op {
        0x0b => (ConsoleOnly::Ud2, after),
        0x01 => {
            let what = match *code.get(after)? {
                0xfa => ConsoleOnly::Monitorx,
                0xfb => ConsoleOnly::Mwaitx,
                0xfc => ConsoleOnly::Clzero,
                0xfd => ConsoleOnly::Rdpru,
                _ => return None,
            };
            if what == ConsoleOnly::Clzero
                && at == 0
                && let Some(end_reg) = clzero_loop_end(&code[after + 1..])
            {
                return Some((ConsoleOnly::ClzeroLoop { end_reg }, LOOP_LEN));
            }
            (what, after + 1)
        }
        // Where the SDM leaves several prefixes unpredictable (`clwb`, `rdpid` with F2 and F3 too),
        // the instruction is taken: emulated, the title goes on; refused, it stops.
        0xae if p.operand_size => {
            let m = ModRm::new(*code.get(after)?);
            if m.mode == 3 || m.reg != 6 {
                return None;
            }
            let end = after + modrm_bytes(&code[after..])?;
            if end > code.len() {
                return None;
            }
            (ConsoleOnly::Clwb, end)
        }
        0xc7 if p.rep => {
            let m = ModRm::new(*code.get(after)?);
            if m.mode != 3 || m.reg != 7 {
                return None;
            }
            (ConsoleOnly::Rdpid(m.rm | p.b()), after + 1)
        }
        0x78 | 0x79 => {
            let m = ModRm::new(*code.get(after)?);
            if m.mode != 3 {
                return None;
            }
            let immediates = op == 0x78;
            let (len, idx) = if immediates { (*code.get(after + 1)?, *code.get(after + 2)?) } else { (0, 0) };
            let end = after + 1 + if immediates { 2 } else { 0 };
            let what = match p.mandatory()? {
                0x66 if immediates => {
                    if m.reg != 0 {
                        return None;
                    }
                    ConsoleOnly::Extrq { dst: m.rm | p.b(), src: None, len, idx }
                }
                0x66 => ConsoleOnly::Extrq { dst: m.reg | p.r(), src: Some(m.rm | p.b()), len: 0, idx: 0 },
                0xf2 => ConsoleOnly::Insertq { dst: m.reg | p.r(), src: m.rm | p.b(), reg: !immediates, len, idx },
                _ => return None,
            };
            (what, end)
        }
        _ => return None,
    };
    (found.1 <= MOST).then_some(found)
}

/// Bytes of the whole `clzero` loop.
const LOOP_LEN: usize = 12;

/// After a `clzero` with no prefix: `add rax, 0x40` (`48 83 C0 40`), `cmp rax, r64`
/// (`REX.W [+R] 39 /r`, ModRM register form with rax as r/m), `jb` back to the `clzero` (`72 F4`):
/// the end register.
fn clzero_loop_end(rest: &[u8]) -> Option<u8> {
    let tail = rest.get(..LOOP_LEN - 3)?;
    if tail[..4] != [0x48, 0x83, 0xc0, 0x40] || !matches!(tail[4], 0x48 | 0x4c) || tail[5] != 0x39 {
        return None;
    }
    let m = ModRm::new(tail[6]);
    if m.mode != 3 || m.rm != 0 || tail[7..9] != [0x72, 0xf4] {
        return None;
    }
    Some(m.reg | (tail[4] >> 2 & 1) << 3)
}

/// The field length an SSE4a length field (6 bits) stands for: 0 means 64.
fn field_bits(len: u8) -> u32 {
    match u32::from(len & 63) {
        0 => 64,
        n => n,
    }
}

/// A mask of the low `bits` bits (1..=64).
fn low_mask(bits: u32) -> u64 {
    if bits >= 64 { u64::MAX } else { (1 << bits) - 1 }
}

/// `extrq`: the `len`-bit field of `value` starting at bit `idx` (6 bits each), moved down and
/// zero-extended. A field past bit 63 is undefined on the console; here it takes what is there.
pub fn extrq(value: u64, len: u8, idx: u8) -> u64 {
    let shift = u32::from(idx & 63);
    (value >> shift) & low_mask(field_bits(len))
}

/// `insertq`: `dst` with the `len` bits from `idx` on replaced by `src`'s low `len` bits.
pub fn insertq(dst: u64, src: u64, len: u8, idx: u8) -> u64 {
    let shift = u32::from(idx & 63);
    let field = low_mask(field_bits(len)).checked_shl(shift).unwrap_or(0);
    let placed = src.checked_shl(shift).unwrap_or(0);
    (dst & !field) | (placed & field)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(code: &[u8]) -> Option<(ConsoleOnly, usize)> {
        decode(code)
    }

    #[test]
    fn plain_three_byte_forms() {
        assert_eq!(one(&[0x0f, 0x01, 0xfc]), Some((ConsoleOnly::Clzero, 3)));
        assert_eq!(one(&[0x0f, 0x01, 0xfa]), Some((ConsoleOnly::Monitorx, 3)));
        assert_eq!(one(&[0x0f, 0x01, 0xfb]), Some((ConsoleOnly::Mwaitx, 3)));
        assert_eq!(one(&[0x0f, 0x01, 0xfd]), Some((ConsoleOnly::Rdpru, 3)));
        assert_eq!(one(&[0x0f, 0x0b]), Some((ConsoleOnly::Ud2, 2)));
        assert_eq!(one(&[0x0f, 0x01, 0xf9]), None); // rdtscp: the PC has it
        assert_eq!(one(&[0x90]), None);
    }

    #[test]
    fn clzero_under_an_address_size_prefix() {
        assert_eq!(one(&[0x67, 0x0f, 0x01, 0xfc]), Some((ConsoleOnly::Clzero, 4)));
    }

    #[test]
    fn the_clzero_loop_names_its_end_register() {
        // clzero; add rax, 0x40; cmp rax, rdx; jb -12
        let mut l = [0x0f, 0x01, 0xfc, 0x48, 0x83, 0xc0, 0x40, 0x48, 0x39, 0xd0, 0x72, 0xf4];
        assert_eq!(one(&l), Some((ConsoleOnly::ClzeroLoop { end_reg: 2 }, 12)));
        // cmp rax, r9
        l[7] = 0x4c;
        l[9] = 0xc8;
        assert_eq!(one(&l), Some((ConsoleOnly::ClzeroLoop { end_reg: 9 }, 12)));
        // another branch: a plain clzero
        l[10] = 0x73;
        assert_eq!(one(&l), Some((ConsoleOnly::Clzero, 3)));
        // `cmp rsi, rcx` is not the loop's compare (rax must be the r/m operand)
        let l = [0x0f, 0x01, 0xfc, 0x48, 0x83, 0xc0, 0x40, 0x48, 0x39, 0xce, 0x72, 0xf4];
        assert_eq!(one(&l), Some((ConsoleOnly::Clzero, 3)));
        // a segment prefix changes the address: not the loop (the plain form keeps the prefix)
        let mut p = vec![0x64];
        p.extend([0x0f, 0x01, 0xfc, 0x48, 0x83, 0xc0, 0x40, 0x48, 0x39, 0xd0, 0x72, 0xf4]);
        assert_eq!(one(&p), Some((ConsoleOnly::Clzero, 4)));
    }

    #[test]
    fn clwb_takes_its_memory_operand_length() {
        assert_eq!(one(&[0x66, 0x0f, 0xae, 0x30]), Some((ConsoleOnly::Clwb, 4))); // [rax]
        assert_eq!(one(&[0x66, 0x41, 0x0f, 0xae, 0x70, 0x40]), Some((ConsoleOnly::Clwb, 6))); // [r8+0x40]
        assert_eq!(one(&[0x66, 0x0f, 0xae, 0x34, 0x24]), Some((ConsoleOnly::Clwb, 5))); // [rsp]
        assert_eq!(one(&[0x66, 0x0f, 0xae, 0xb0, 0, 1, 0, 0]), Some((ConsoleOnly::Clwb, 8))); // [rax+disp32]
        assert_eq!(one(&[0x66, 0x0f, 0xae, 0x35, 1, 2, 3, 4]), Some((ConsoleOnly::Clwb, 8))); // [rip+disp32]
        assert_eq!(one(&[0x66, 0x0f, 0xae, 0x34, 0x25, 1, 2, 3, 4]), Some((ConsoleOnly::Clwb, 9))); // [disp32]
        assert_eq!(one(&[0x66, 0x0f, 0xae, 0xf0]), None); // tpause-like register form
        assert_eq!(one(&[0x0f, 0xae, 0x30]), None); // xsaveopt, not clwb
        assert_eq!(one(&[0x66, 0x0f, 0xae, 0xb0, 0, 1]), None); // its displacement cut short
    }

    #[test]
    fn rdpid_names_its_register() {
        assert_eq!(one(&[0xf3, 0x0f, 0xc7, 0xf8]), Some((ConsoleOnly::Rdpid(0), 4)));
        assert_eq!(one(&[0xf3, 0x41, 0x0f, 0xc7, 0xfb]), Some((ConsoleOnly::Rdpid(11), 5)));
        assert_eq!(one(&[0xf3, 0x0f, 0xc7, 0x38]), None); // memory form
        assert_eq!(one(&[0x0f, 0xc7, 0xf8]), None); // rdseed
    }

    #[test]
    fn sse4a_forms() {
        assert_eq!(
            one(&[0x66, 0x0f, 0x78, 0xc1, 8, 4]),
            Some((ConsoleOnly::Extrq { dst: 1, src: None, len: 8, idx: 4 }, 6))
        );
        assert_eq!(
            one(&[0x66, 0x41, 0x0f, 0x78, 0xc1, 8, 4]),
            Some((ConsoleOnly::Extrq { dst: 9, src: None, len: 8, idx: 4 }, 7))
        );
        assert_eq!(one(&[0x66, 0x0f, 0x78, 0xc9, 8, 4]), None); // /1 is not extrq
        assert_eq!(
            one(&[0x66, 0x0f, 0x79, 0xca]),
            Some((ConsoleOnly::Extrq { dst: 1, src: Some(2), len: 0, idx: 0 }, 4))
        );
        assert_eq!(
            one(&[0xf2, 0x45, 0x0f, 0x78, 0xca, 16, 32]),
            Some((ConsoleOnly::Insertq { dst: 9, src: 10, reg: false, len: 16, idx: 32 }, 7))
        );
        assert_eq!(
            one(&[0xf2, 0x0f, 0x79, 0xca]),
            Some((ConsoleOnly::Insertq { dst: 1, src: 2, reg: true, len: 0, idx: 0 }, 4))
        );
        assert_eq!(one(&[0x0f, 0x78, 0xc1]), None); // vmread
        // F2 wins over 66, and the last of F2/F3 over the other
        assert_eq!(
            one(&[0x66, 0xf2, 0x0f, 0x79, 0xca]),
            Some((ConsoleOnly::Insertq { dst: 1, src: 2, reg: true, len: 0, idx: 0 }, 5))
        );
        assert_eq!(one(&[0xf2, 0xf3, 0x0f, 0xc7, 0xf8]), Some((ConsoleOnly::Rdpid(0), 5)));
        assert_eq!(one(&[0xf3, 0xf2, 0x0f, 0xc7, 0xf8]), Some((ConsoleOnly::Rdpid(0), 5)));
    }

    #[test]
    fn field_arithmetic() {
        assert_eq!(extrq(0xabcd_ef12, 8, 8), 0xef);
        assert_eq!(extrq(u64::MAX, 0, 0), u64::MAX); // length 0 is 64
        assert_eq!(extrq(0x8000_0000_0000_0000, 1, 63), 1);
        assert_eq!(insertq(0, 0xff, 8, 8), 0xff00);
        assert_eq!(insertq(u64::MAX, 0, 4, 60), 0x0fff_ffff_ffff_ffff);
        assert_eq!(insertq(0x1234, 0xffff_ffff, 0, 0), 0xffff_ffff); // the whole quadword
    }

    #[test]
    fn a_lock_prefix_is_no_instruction() {
        assert_eq!(one(&[0xf0, 0x0f, 0x01, 0xfc]), None);
        assert_eq!(one(&[0xf0, 0x0f, 0x0b]), None);
    }

    #[test]
    fn too_many_prefixes_is_no_instruction() {
        let mut code = vec![0x66; 15];
        code.extend([0x0f, 0x0b]);
        assert_eq!(one(&code), None);
    }
}
