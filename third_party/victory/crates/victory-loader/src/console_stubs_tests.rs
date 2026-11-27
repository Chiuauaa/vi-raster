//! Tests for the console stubs: the generated code runs on the real CPU. The CPU may lack SSE4a,
//! so a real `extrq` / `insertq` is never executed: the site holds the patch (a jmp into the
//! stub) followed by `ret`, which is where the stub jumps back.

use super::*;
use crate::console_decode::{extrq, insertq};
use std::arch::global_asm;
use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
use windows_sys::Win32::System::Threading::{GetCurrentProcessorNumber, GetCurrentThread, SetThreadAffinityMask};

/// Register file in and out of a run. Offsets are used by the assembly below.
#[repr(C, align(16))]
#[derive(Clone)]
struct Ctx {
    gpr_in: [u64; 16],    // 0
    xmm_in: [[u64; 2]; 16], // 128
    flags_in: u64,        // 384
    flags_out: u64,       // 392
    gpr_out: [u64; 16],   // 400
    xmm_out: [[u64; 2]; 16], // 528
    rsp_in: u64,          // 784
}

global_asm!(
    ".text",
    ".globl vl_stub_run_site",
    ".p2align 4",
    "vl_stub_run_site:",
    "push rbx", "push rbp", "push rdi", "push rsi", "push r12", "push r13", "push r14", "push r15",
    "sub rsp, 184",
    "movups [rsp+0], xmm6", "movups [rsp+16], xmm7", "movups [rsp+32], xmm8", "movups [rsp+48], xmm9",
    "movups [rsp+64], xmm10", "movups [rsp+80], xmm11", "movups [rsp+96], xmm12", "movups [rsp+112], xmm13",
    "movups [rsp+128], xmm14", "movups [rsp+144], xmm15",
    "mov [rsp+160], rcx",
    "mov [rsp+168], rdx",
    "mov rax, rcx",
    "mov [rax+784], rsp",
    "movups xmm0, [rax+128]", "movups xmm1, [rax+144]", "movups xmm2, [rax+160]", "movups xmm3, [rax+176]",
    "movups xmm4, [rax+192]", "movups xmm5, [rax+208]", "movups xmm6, [rax+224]", "movups xmm7, [rax+240]",
    "movups xmm8, [rax+256]", "movups xmm9, [rax+272]", "movups xmm10, [rax+288]", "movups xmm11, [rax+304]",
    "movups xmm12, [rax+320]", "movups xmm13, [rax+336]", "movups xmm14, [rax+352]", "movups xmm15, [rax+368]",
    "push qword ptr [rax+384]",
    "popfq",
    "mov rcx, [rax+8]", "mov rdx, [rax+16]", "mov rbx, [rax+24]", "mov rbp, [rax+40]",
    "mov rsi, [rax+48]", "mov rdi, [rax+56]", "mov r8, [rax+64]", "mov r9, [rax+72]",
    "mov r10, [rax+80]", "mov r11, [rax+88]", "mov r12, [rax+96]", "mov r13, [rax+104]",
    "mov r14, [rax+112]", "mov r15, [rax+120]",
    "mov rax, [rax]",
    "call qword ptr [rsp+168]",
    "pushfq",
    "push rax",
    "mov rax, [rsp+16+160]",
    "pop qword ptr [rax+400]",
    "pop qword ptr [rax+392]",
    "mov [rax+408], rcx", "mov [rax+416], rdx", "mov [rax+424], rbx", "mov [rax+432], rsp",
    "mov [rax+440], rbp", "mov [rax+448], rsi", "mov [rax+456], rdi", "mov [rax+464], r8",
    "mov [rax+472], r9", "mov [rax+480], r10", "mov [rax+488], r11", "mov [rax+496], r12",
    "mov [rax+504], r13", "mov [rax+512], r14", "mov [rax+520], r15",
    "movups [rax+528], xmm0", "movups [rax+544], xmm1", "movups [rax+560], xmm2", "movups [rax+576], xmm3",
    "movups [rax+592], xmm4", "movups [rax+608], xmm5", "movups [rax+624], xmm6", "movups [rax+640], xmm7",
    "movups [rax+656], xmm8", "movups [rax+672], xmm9", "movups [rax+688], xmm10", "movups [rax+704], xmm11",
    "movups [rax+720], xmm12", "movups [rax+736], xmm13", "movups [rax+752], xmm14", "movups [rax+768], xmm15",
    "movups xmm6, [rsp+0]", "movups xmm7, [rsp+16]", "movups xmm8, [rsp+32]", "movups xmm9, [rsp+48]",
    "movups xmm10, [rsp+64]", "movups xmm11, [rsp+80]", "movups xmm12, [rsp+96]", "movups xmm13, [rsp+112]",
    "movups xmm14, [rsp+128]", "movups xmm15, [rsp+144]",
    "add rsp, 184",
    "pop r15", "pop r14", "pop r13", "pop r12", "pop rsi", "pop rdi", "pop rbp", "pop rbx",
    "ret",
);

unsafe extern "C" {
    fn vl_stub_run_site(ctx: *mut Ctx, site: usize);
}

/// Status flags plus DF, OF; the ones a stub must preserve.
const FLAG_MASK: u64 = 0x0CD5;
const SITE_OFF: usize = 0x1000;
const STUB_OFF: usize = 0x2000;

/// Deterministic generator (splitmix64).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

struct Arena {
    base: usize,
}

impl Arena {
    fn new() -> Self {
        let p = unsafe { VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) };
        assert!(!p.is_null(), "VirtualAlloc failed");
        Arena { base: p as usize }
    }

    fn site(&self) -> usize {
        self.base + SITE_OFF
    }

    fn stub(&self) -> usize {
        self.base + STUB_OFF
    }

    /// Write the patch (`len` bytes) and a `ret` after it, then the stub.
    fn install(&self, patch: &[u8], stub: &[u8]) {
        unsafe {
            std::ptr::copy_nonoverlapping(patch.as_ptr(), self.site() as *mut u8, patch.len());
            *((self.site() + patch.len()) as *mut u8) = 0xC3;
            std::ptr::copy_nonoverlapping(stub.as_ptr(), self.stub() as *mut u8, stub.len());
        }
    }

    fn run(&self, ctx: &mut Ctx) {
        unsafe { vl_stub_run_site(ctx, self.site()) }
    }
}

fn random_ctx(rng: &mut Rng) -> Ctx {
    let mut c = Ctx {
        gpr_in: [0; 16],
        xmm_in: [[0; 2]; 16],
        flags_in: 0,
        flags_out: 0,
        gpr_out: [0; 16],
        xmm_out: [[0; 2]; 16],
        rsp_in: 0,
    };
    for g in c.gpr_in.iter_mut() {
        *g = rng.next();
    }
    for x in c.xmm_in.iter_mut() {
        *x = [rng.next(), rng.next()];
    }
    c.flags_in = 0x2 | (rng.next() & FLAG_MASK & !0x400);
    c
}

/// A value with interesting bit patterns now and then (all ones, zero, single bits).
fn tricky(rng: &mut Rng) -> u64 {
    match rng.below(8) {
        0 => 0,
        1 => u64::MAX,
        2 => 1u64 << rng.below(64),
        _ => rng.next(),
    }
}

/// Everything but the registers listed must be unchanged; rsp balanced.
fn check_untouched(c: &Ctx, skip_gpr: Option<usize>, skip_xmm: Option<usize>, what: &str) {
    for i in 0..16 {
        if i == 4 {
            assert_eq!(c.gpr_out[4], c.rsp_in, "{what}: rsp not balanced");
        } else if Some(i) != skip_gpr {
            assert_eq!(c.gpr_out[i], c.gpr_in[i], "{what}: gpr {i} changed");
        }
        if Some(i) != skip_xmm {
            assert_eq!(c.xmm_out[i], c.xmm_in[i], "{what}: xmm {i} changed");
        }
    }
    assert_eq!(c.flags_out & FLAG_MASK, c.flags_in & FLAG_MASK, "{what}: rflags changed");
}

#[test]
fn extrq_stub_matches_reference_on_the_cpu() {
    let (arena, mut rng) = (Arena::new(), Rng(1));
    for n in 0..6000 {
        let mut c = random_ctx(&mut rng);
        let (dst, len, idx) = (rng.below(16) as u8, rng.below(256) as u8, rng.below(256) as u8);
        let (len, idx) = if n % 5 == 0 { (0, 63 - rng.below(4) as u8) } else { (len, if n % 3 == 0 { 60 + rng.below(4) as u8 } else { idx }) };
        c.xmm_in[dst as usize][0] = tricky(&mut rng);
        let site_len = 6 + (n % 3) as usize;
        let stub = extrq_imm_stub(arena.site(), site_len, arena.stub(), dst, len, idx).unwrap();
        arena.install(&patch_bytes(arena.site(), arena.stub(), site_len).unwrap(), &stub);
        arena.run(&mut c);
        let what = format!("extrq xmm{dst}, len {len}, idx {idx}");
        assert_eq!(c.xmm_out[dst as usize][0], extrq(c.xmm_in[dst as usize][0], len, idx), "{what}");
        assert_eq!(c.xmm_out[dst as usize][1], 0, "{what}: high quadword");
        check_untouched(&c, None, Some(dst as usize), &what);
    }
}

#[test]
fn insertq_stub_matches_reference_on_the_cpu() {
    let (arena, mut rng) = (Arena::new(), Rng(2));
    for n in 0..6000 {
        let mut c = random_ctx(&mut rng);
        let (dst, src) = (rng.below(16) as u8, rng.below(16) as u8);
        let (len, idx) = (rng.below(256) as u8, rng.below(256) as u8);
        let (len, idx) = if n % 5 == 0 { (0, 63 - rng.below(4) as u8) } else { (len, if n % 3 == 0 { 60 + rng.below(4) as u8 } else { idx }) };
        c.xmm_in[dst as usize][0] = tricky(&mut rng);
        c.xmm_in[src as usize][0] = tricky(&mut rng);
        let site_len = 6 + (n % 3) as usize;
        let stub = insertq_imm_stub(arena.site(), site_len, arena.stub(), dst, src, len, idx).unwrap();
        arena.install(&patch_bytes(arena.site(), arena.stub(), site_len).unwrap(), &stub);
        arena.run(&mut c);
        let what = format!("insertq xmm{dst}, xmm{src}, len {len}, idx {idx}");
        let want = insertq(c.xmm_in[dst as usize][0], c.xmm_in[src as usize][0], len, idx);
        assert_eq!(c.xmm_out[dst as usize][0], want, "{what}");
        assert_eq!(c.xmm_out[dst as usize][1], 0, "{what}: high quadword");
        check_untouched(&c, None, Some(dst as usize), &what);
    }
}

#[test]
fn rdpid_stub_returns_the_processor_number_in_every_register() {
    let (arena, mut rng) = (Arena::new(), Rng(3));
    unsafe {
        let cpu = GetCurrentProcessorNumber();
        assert_ne!(SetThreadAffinityMask(GetCurrentThread(), 1usize << cpu), 0, "pinning failed");
    }
    let cpu = u64::from(unsafe { GetCurrentProcessorNumber() });
    for n in 0..800 {
        let reg = [0u8, 1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15][n % 15];
        let mut c = random_ctx(&mut rng);
        c.gpr_in[reg as usize] = u64::MAX;
        let stub = rdpid_stub(arena.site(), 5, arena.stub(), reg).unwrap();
        arena.install(&patch_bytes(arena.site(), arena.stub(), 5).unwrap(), &stub);
        arena.run(&mut c);
        assert_eq!(c.gpr_out[reg as usize], cpu, "rdpid r{reg}");
        check_untouched(&c, Some(reg as usize), None, &format!("rdpid r{reg}"));
    }
}

#[test]
fn rdpid_refuses_rsp_and_bad_registers() {
    assert!(rdpid_stub(0x1000, 5, 0x2000, 4).is_none());
    assert!(rdpid_stub(0x1000, 5, 0x2000, 16).is_none());
    assert!(rdpid_stub(0x1000, 5, 0x2000, 15).is_some());
}

#[test]
fn stubs_refuse_what_is_out_of_reach() {
    let far = 0x1_0000_0000usize;
    assert!(extrq_imm_stub(0x1000, 6, 0x1000 + far, 0, 8, 8).is_none());
    assert!(insertq_imm_stub(0x1000, 6, 0x1000 + far, 0, 1, 8, 8).is_none());
    assert!(rdpid_stub(0x1000, 5, 0x1000 + far, 0).is_none());
    assert!(patch_bytes(0x1000, 0x1000 + far, 6).is_none());
    // The jump back is checked as well: stub near the site but the site far from at + len is
    // impossible, so check the stub's own end instead.
    assert!(extrq_imm_stub(far * 2, 6, 0x1000, 0, 8, 8).is_none());
    // Too short to hold a jmp rel32.
    assert!(patch_bytes(0x1000, 0x2000, 4).is_none());
    assert!(extrq_imm_stub(0x1000, 4, 0x2000, 0, 8, 8).is_none());
    assert!(extrq_imm_stub(0x1000, 6, 0x2000, 16, 8, 8).is_none());
}

#[test]
fn patch_bytes_layout() {
    let p = patch_bytes(0x1000, 0x2000, 5).unwrap();
    assert_eq!(p, [0xE9, 0xFB, 0x0F, 0x00, 0x00]);
    assert_eq!(patch_bytes(0x1000, 0x2000, 6).unwrap()[5..], [0x90]);
    assert_eq!(patch_bytes(0x1000, 0x2000, 7).unwrap()[5..], [0x66, 0x90]);
    assert_eq!(patch_bytes(0x1000, 0x2000, 20).unwrap().len(), 20);
    // A backward jump.
    assert_eq!(patch_bytes(0x2000, 0x1000, 5).unwrap(), [0xE9, 0xFB, 0xEF, 0xFF, 0xFF]);
}
