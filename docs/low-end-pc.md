# Low-end PC target (branch `pascal-hdd-i3`)

Goal: the Xbox Series build 1.0.2.1 of GTA VI in the world at about 25 fps, rasterised (no ray tracing), on

| Part | Machine | What it means here |
| --- | --- | --- |
| CPU | Core i3-8100: 4 cores, 4 threads, 3.6 GHz, no turbo | the console has 8 Zen 2 cores / 16 threads (about 7 for the title); no `clzero`, `clwb`, `rdpid`, `rdpru`, SSE4a, SHA |
| GPU | GeForce GTX 1070 8 GB (Pascal) | no mesh shaders (D3D12 tier none, no `VK_EXT_mesh_shader`), 32-lane waves |
| RAM | 16 GB | the layer and the title take 20-25 GB on the measured machines |
| Storage | 5,400-7,200 rpm hard disks (btrfs); the only SSD holds the systems | the console streams from NVMe at 2.4 GB/s |
| OS | CachyOS (Linux) and Windows 11 on the SSD (13 GB free) | Linux runs VIctory through Proton/vkd3d-proton |

Honest expectation: the title's own CPU work was measured at a steady 30 fps with nothing drawn on an 8-core
desktop. On 4 threads without SMT that work alone is likely below 25 fps in the world, before the layer's own
threads. Everything below cuts the layer's share; whether the title fits is measured on day one.

## Done on this branch

| Change | Where | Evidence |
| --- | --- | --- |
| Disk mode for DirectStorage: disk-order (C-SCAN) start over 1,024 waiting reads per queue, at most 2 file reads at once, inflate/BCPack on every worker; `VICTORY_DSTORAGE_HDD=1` or Windows seek-penalty detection | `third_party/victory/crates/victory-hle/src/modules/dstorage.rs` | 7 unit tests; Python model on this machine's 5,400 rpm disk: 10.1 → 20.2 MB/s for random 48-512 KiB reads (measured) |
| Worker pools 3/2/2 under 8 logical CPUs (was 8/6/4); pipeline workers stay at 3 (1 left the world black for many minutes on an i3-8100: about 2,100-2,450 draws a frame dropped "being made") | `crates/anyxboxx/src/run/settings.rs` | unit tests; pipeline workers observed in the game (VIctory log), pools not measured |
| `anyxboxx run --console series-s` passed on to `victory run` | `crates/anyxboxx/src/run/` | unit test |
| `linux-nvidia` profile (CLI `--profile linux-nvidia` and the launcher): linux-amd's Proton values for an 8 GB card and `DXVK_CONFIG=dxgi.hideNvidiaGpu = False`; profiles and overrides accept `DXVK_` names | `crates/anyxboxx/src/run/settings.rs`, `crates/anyxboxx-launcher/profiles.toml` | unit tests; not measured in the game |
| SSE4a `extrq`/`insertq` immediate forms and `rdpid r8..r15` replaced at their first fault by a jump to a stub doing the same with Intel instructions (`VICTORY_PATCH_SSE4A=0`, `VICTORY_PATCH_RDPID=0` to emulate each time) | `third_party/victory/crates/victory-loader/src/console_stubs.rs` | stubs run on the CPU against the reference for 6,000 random fields each, all registers and flags checked; a test of the first-fault patch |
| `rdpru` replaced by `rdtsc; nop` at its first fault (`VICTORY_PATCH_RDPRU=0` to emulate each time) | `third_party/victory/crates/victory-loader/src/console_insn.rs` | test running the patched code |
| Console-only instruction decoder rewritten from the Intel and AMD encodings (XCL's GPL-2.0-only copy removed); fixes a `clzero` loop taken from a `cmp` without rax, and loops behind segment prefixes | `third_party/victory/crates/victory-loader/src/console_decode.rs` | 10 unit tests; same answers as the old decoder on 3 million generated inputs apart from those two fixes |

## Day-one settings to try (Windows first)

Windows avoids Wine's costs on exceptions, write watches and the wineserver: on Linux the measured RX 9070 XT run
was 3.7 fps where Windows machines of the same class reach 20+. The hard disks are btrfs: Windows needs
[WinBtrfs](https://github.com/maharmstone/btrfs) or an NTFS partition to read the package.

```powershell
anyxboxx run --game-dir <your package> --console series-s `
  --override VICTORY_OUTPUT=1280x720 `
  --override VICTORY_DSTORAGE_HDD=1 `
  --override VICTORY_PORT_CONSTANTS=1
```

- `--console series-s`: the title's Series S path (smaller render targets, 7,776 MiB of title memory instead of
  13.5 GiB).
- `VICTORY_OUTPUT=1280x720`: the smallest output mode the title has; its upscaler then renders at 2/3 (about
  853x480).
- `VICTORY_PORT_CONSTANTS=1`: the title's 185 MB constants heap opened in place (no 17 MB/frame upload, no
  ~6,000 constant fills a frame on the CPU). Off by default upstream: check the log and the picture.
- Mesh-shader draws (foliage among them) go through the mesh fallback on Pascal (`VICTORY_MESH_FALLBACK`, on by
  default where the host has no mesh shaders; `0` drops them as before, counted as `DROPPED`). Each mesh program
  also runs as a compute shader writing its vertices and primitives to a per-list buffer, drawn by a pass-through
  vertex shader with the title's pixel shader and state. Indirect mesh executions read their group counts on the
  GPU: a small pass turns the clamped records into one indirect dispatch (the largest count) and one indirect
  draw per record. The buffer is capped by `VICTORY_MESH_FALLBACK_MB` (64 MiB by default, per command list):
  groups of a dispatch past what fits are cut, and an indirect execution always takes a buffer of the cap.
  Tested on the GTX 1070 with test programs only, not yet in the game. `DispatchMeshX` with indirect arguments
  stays dropped, as on mesh-capable cards.

## The GTX 1070 under vkd3d-proton (measured)

vkd3d-proton 3.2 (Proton Experimental), NVIDIA 580.196.7, a probe of our own: shader model 6.6, resource binding
tier 3, wave ops with 32 lanes, 64-bit atomics on typed and descriptor-heap resources,
`OpenExistingHeapFromAddress` (it opened 1 MiB of our memory), DXR tier 1.0 (too slow on Pascal to use); no mesh
shaders, no native 16-bit ops (the translator never asks for them). By default DXVK's `dxgi.dll` reports the card
as an AMD one (vendor 0x1002, device 0x73df): the `linux-nvidia` profile turns that off.

VIctory's shader tests on the card (`victory-shader` lib, Wine, `--test-threads=1`): 315 passed, 1 failed:
`stub_pipeline_is_created` expects the runtime to refuse a DXIL container with a wrong digest, which vkd3d-proton
does not check. Mesh tests skip (no mesh shaders).

## RAM at 16 GB (read from the code, not measured)

- VIctory's "limited host" mode is already on for any PC with 32 GB or less (`residency::limited_host_ram`):
  the measured 20-25 GB were taken with it.
- Title memory is committed when mapped and resident when touched (`xmem.rs`); the console model does not cap
  it (`--console series-s` only changes what the title itself asks for). A large paging file is needed.
- The layer's own biggest shares: host copies of title buffers (no CPU-side cap; `VICTORY_PORT_CONSTANTS=1`
  removes the 185 MB constants heap's copy), windows of title memory (3.3-3.6 GB in cited runs; capped only by
  `VICTORY_WINDOW_BUDGET_MB`, unset by default, and only under memory pressure), snapshots (pool bounded at
  512 MiB), texture staging (2.1 GB at the end of an older run), the memory-mapped pipeline library (1.3-1.5 GB,
  file-backed, trimmed when idle).
- On an 8 GB card, VRAM overflow lands in RAM (6 GB of shared memory seen on an RTX 5060 8 GB): the
  `linux-nvidia` profile takes the launcher's measured 8 GB values (`VICTORY_CARD_BUFFERS_MB=512`,
  `VICTORY_TEXTURE_ROOM_PERCENT=85`).
- To try on day one (unmeasured): `VICTORY_WINDOW_BUDGET_MB=1536`, `VICTORY_SNAPSHOT_POOL=64`,
  `VICTORY_DSTORAGE_STAGING_MB=128`. `VICTORY_LIST_POOL_MB`, `VICTORY_STAGING_POOL_MB`,
  `VICTORY_VRAM_IDLE_MS` and `VICTORY_TEXTURE_MAX_SIZE`, named in older docs and presets, are not read by this
  code.

## What to measure first (diagnostics build)

1. Exceptions from console-only instructions: the log line `a console CPU instruction this CPU lacks` and the
   per-site counts. Patched after the first fault: `clwb`, `monitorx`/`mwaitx`, `clzero` loops, and on this
   branch `rdpru`, the SSE4a immediate forms and `rdpid r8..r15`. Still emulated on every pass: lone `clzero`,
   the SSE4a register forms and `rdpid` of rax..rdi (4 bytes: too short for a jump).
2. `dstorage: last 5.0 s` debug lines: `mb_per_s`, `reading_workers`, `waiting` with and without
   `VICTORY_DSTORAGE_HDD=1`.
3. CPU per thread (`VICTORY_PROFILE=<from>,<to>,<ms>,<file>`): the title's threads against ours.
4. Working set and page faults: at 16 GB, paging to disk would cost more than anything else here.

## Next, in order

1. If step 1 above shows the 4-byte forms hot: patch them by relocating the following instruction into the stub
   (needs a length decoder and no branch target inside the moved bytes).
2. Licence, settled: XCL is GPL-3.0-or-later since its commit 06f90c1 (2026-11-27, pull request #3002), so
   `emulate` in `victory-loader/src/console_insn.rs` (ported from XCL's `eh.rs`) may stay. The decoder is
   `console_decode.rs` anyway, written from the public encodings. XCL's code can now be ported: its zero-copy
   unified memory (`crates/xcl/src/gpu/uma.rs`), its XMA2 decoder and its direct DXIL emitter.
3. Mesh shaders on Pascal: the fallback above is in place; measure it in the game (draw counts, frame time,
   the cap's cuts in the log) and compare its picture with a mesh-capable card's.
4. RAM: cap the shader/pipeline caches and the layer's card buffers for 16 GB.
