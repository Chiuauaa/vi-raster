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
| Zero-copy title memory under Wine/vkd3d-proton, opt-in: the page pool's views opened in place through a view of ours (`VICTORY_INPLACE_VIEWS=1`, with `VICTORY_INPLACE=1` or `2`); off in every profile | `third_party/victory/crates/victory-gpu/src/inplace/wine.rs`, `inplace.rs`; `LINUX_NVIDIA_ZERO_COPY` in `crates/anyxboxx/src/run/settings.rs` | unit tests (verdict, chunk lines) and WARP tests (written, not yet compiled); not measured in the game |
| From [M1LK](https://github.com/3cvil/M1LK): write-combining copy-back skipped (`VICTORY_SKIP_WC_BACK=1`), the title's watchdog disarmed (`VICTORY_NO_WATCHDOG=1`), both in the `linux-nvidia` profile only; clear rectangles sent in batches of 16 (every GPU, same result) | `third_party/victory/crates/victory-gpu/src/wc_back.rs`, `host.rs`, `list.rs`; `victory-hle/src/modules/xmem.rs`; `victory-loader/src/watchdog.rs`; `apps/victory/src/run.rs` | unit tests (written, not yet compiled); measured by M1LK on Windows (below), not on Linux |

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

## Zero-copy title memory on Linux (written, not measured)

VIctory keeps a host copy ("mirror") of every title buffer and window of title memory a shader uses, finds what
the title wrote, sends it up and fetches back what shaders wrote: CPU work on the 4 cores and RAM beside the
title's own memory (about 22 GB private on the Windows runs, title memory and mirrors). In place, the GPU reads and
writes the title's own bytes instead.

Why `VICTORY_INPLACE=1` placed only one 2 MB window on Windows: it takes private memory only
(`XMemVirtualAlloc`'s, committed whole). View memory, the page pool the title maps physical pages into, was
turned down: Windows refuses its `SEC_RESERVE` section as a heap, and a heap opened on the title's own view
would stop the title from mapping other pages there (error 87).

What is different under Wine and vkd3d-proton (read from vkd3d-proton's source, `libs/vkd3d/device.c` and
`memory.c`; not measured in the game):

- `xmem` makes the page pool's section with `SEC_COMMIT` under Wine (a sparse file, free until touched).
- `OpenExistingHeapFromAddress1` checks nothing about the address: it imports `[address, address + size)` with
  `VK_EXT_external_memory_host` (the GTX 1070 driver reports 4 KiB for `minImportedHostPointerAlignment`). The plain
  `OpenExistingHeapFromAddress` keeps Windows' rule (the base of a whole allocation, one protection);
  `OpenExistingHeapFromFileMapping` maps the whole section, imports it and unmaps it: never used here.
- When the import fails, vkd3d-proton does not fail: it hands back a heap of its own memory, and the GPU then
  works on other bytes than the title's. Nothing in the call's result shows it.
- Wine knows nothing of the import: `VirtualFree`/`VirtualProtect` never fail with error 87. If the title gave its
  view another page, the GPU would keep the old one, unseen.

What `VICTORY_INPLACE_VIEWS=1` does (Wine only; ignored with a warning elsewhere):

- Each section gets one view of ours of all of it (already made for the landing code, `inplace::beside`), and
  4 MiB-aligned stretches of that view around what is asked for are opened as heaps (regions). A region names
  section pages, not title addresses, so it stays right whatever the title maps where. Never the title's own
  views.
- A title buffer or window whose 64 KiB pages are one run of one section (views that follow one another in
  memory and in the section) becomes a buffer placed in a region: nothing is copied, tracked, sent up or fetched
  back for it. Scattered pages stay copies.
- When the title maps or unmaps pages at such an address, what is placed there is let go before the change
  (`title_memory_freeing`, as for everything in place); the next use places it again or makes a copy.
- Before the first region, a self-test on memory of its own (a committed section, two views, a part of one opened)
  checks that the GPU reads what the CPU wrote through the other view and that its writes show there; if not, the
  switch does nothing for the run. Each new region is then read once by the GPU (64 KiB) against what the CPU
  reads there; most bytes different turns the switch off for the rest of the run.
- `VICTORY_INPLACE_VIEWS_MB` (2048): the most bytes of all regions. A region is kept until its section goes
  (nothing tells when its last buffer lets go of the heap), and our view of a section that had regions stays
  mapped after it goes.
- `VICTORY_INPLACE_PROBE=1` now also runs the self-test and logs it at start.

To try it with the `linux-nvidia` profile (it is not applied by the profile; the set is `LINUX_NVIDIA_ZERO_COPY`
in `crates/anyxboxx/src/run/settings.rs`):

```sh
anyxboxx run --profile linux-nvidia --game-dir <your package> \
  --override VICTORY_INPLACE=2 --override VICTORY_INPLACE_VIEWS=1 --override VICTORY_INPLACE_PROBE=1
```

`VICTORY_INPLACE=1` limits it to windows outside buffers; `2` adds title buffers (not the big ones kept in the
card's memory) and must not meet `VICTORY_LATE_WAIT=1` (the profile sets `0`).

Risks (none measured):

- The driver pins every page of a region: pages of the sparse file never touched become RAM, up to 4 MiB of slack
  around each ask, and pinned pages cannot be swapped.
- The GPU reads these buffers over PCIe 3.0 instead of from its own memory: frames may get slower even where the
  CPU gets lighter.
- Private memory under `VICTORY_INPLACE` 1/2 is opened on the title's own addresses: under Wine the title can free
  those pages while the heap stands (no error 87); the runtime lets go first through its `VirtualFree` hook, but
  a decommit made otherwise would leave the GPU on the old pages. Wine also implements write watches with page
  protection: whether the NVIDIA driver imports such read-only pages is not known (the per-region look catches a
  silent fallback only where the bytes are not zero).
- Between the lookup of what a title address shows and the buffer's use, the title may map other pages there; the
  same window exists in the Windows in-place path and in renderer port 1.
- GPU writes through a placed buffer are not seen by the guards of other copies of the same pages (as with
  renderer port 1).

What to measure: the self-test lines (`in place views self-test:`), then every ten seconds the two `title memory
in place` / `view memory in place` lines (regions, MB pinned, buffers placed, why asks were turned down, the
look's verdicts); against a run without the switches: process private bytes and working set, CPU per thread of
our workers, frame time, and the picture (wrong geometry or flicker means stale or other memory).

## Ported from M1LK (measured there on Windows, not here)

[3cvil/M1LK](https://github.com/3cvil/M1LK) (GPL-3.0-or-later) is a VIctory fork tuned for an RTX 4060 Laptop 8 GB,
i5-12500H and 16 GB under Windows, with a log of 41 scripted test runs (median 4-5 fps walking, Series S,
`--no-rt`; the CPU side is the limit, as here). Its switches are named `M1LK_*` and read as `VICTORY_*` inside;
ours keep the `VICTORY_*` names.

| Switch | What it does | M1LK's measurement | Here |
| --- | --- | --- | --- |
| `VICTORY_SKIP_WC_BACK=1` | What shaders wrote to a card copy of memory the title reserved write-combining (it hardly reads it back) is not fetched into title memory; ranges not wholly inside one such reservation are fetched as before. Stale bytes are possible where the CPU writes part of a piece the card wrote. | test 5: copy-back 170 → 28 ms a frame, median 2.8 → 3.6 fps; kept in every later run | ported; on in `linux-nvidia` (`--override VICTORY_SKIP_WC_BACK=0` turns it off) |
| `VICTORY_NO_WATCHDOG=1` | Two byte-checked patches (build 1.0.2.1; left alone, said so, if the bytes differ) stop the title's watchdog from ending the run when its main thread stalls about 30 s. | on by default in M1LK's launcher; its 20-minute runs had it. A third patch (stopping the watchdog thread) was reverted there: the title never rendered | ported; on in `linux-nvidia` |
| clear batches of 16 | Render-target and depth clears with many rectangles are split into calls of 16: NVIDIA's Windows driver aborts the process at 64 or more | test 8 (with the format fix below): no more device removal | ported, every GPU (same result) |
| `M1LK_LOWCOMMIT_BACKOFF=1` | Texture uploads deferred and look-ahead staging capped when commit is low | test 38: 4.7 vs 4.5 fps walking, peak RAM -0.4 GB, within noise | not ported: our base already does it, on by default (`victory-gpu/src/residency.rs`: `admit_texture_pass`, `allocation_error`, `prefetch_limit`) |
| `M1LK_COPY_PLAIN=1` | Host copies read title memory in place, a fault handler falling back to the kernel read | test 35: copies 86 → 72 ms a frame, same fps | not ported: our base's `VICTORY_SAFE_COPY` (on by default, `safecopy.rs`) is the same idea |
| `M1LK_RAM_SWEEP`, `M1LK_RAM_TRIM_MB` | Shorter idle times for host copies in the Watch/High RAM bands; trimming idle list pools | no isolated measurement | not ported: our window budget (`VICTORY_WINDOW_BUDGET_MB`, in the profile) and `residency::pressured` cover the bands; working-set trimming does little under Wine |
| `M1LK_SECTION_MB=2` | Physical memory in 2 MB sections | merged build (test 4) | not ported: M1LK itself turns it off under Wine |
| `M1LK_TEXTURE_MIP_DROP*`, `M1LK_TEXTURE_MIP_CAP` | Drops the top texture levels (softer surfaces, less memory) | tests 1-4 with other changes; no isolated measurement | not ported: it touches texture creation, copies and views across four files; worth a session of its own with a build |
| `--sparse-textures` | Sets `VICTORY_LEVELS_ON_DEMAND=1` | not measured alone | already ours (`victory-gpu/src/tiles.rs`), off by default |

What M1LK learned about in-place memory: its `M1LK_INPLACE=1` (test 16) walked at 2.6 fps against about 4, but in
a heavier scene (10.6k against 5.9k draws a frame), so not comparable; the picture was clean. Its in-place
constants heap (tests 22, 24, 39) never engaged (0 regions: the heap is split across sections) and gave nothing.
Its GPU detiling (tests 25, 40) scrambled one tiling layout and did not lower texture time. The lesson it draws:
free RAM at launch predicts the result better than any of these switches (run-to-run noise about 0.5-1 fps).

### Series S black picture: what M1LK found

M1LK had a black picture in the world on Series S with the menus missing (test 9), fixed in test 10 by commit
[1dd14db5](https://github.com/3cvil/M1LK/commit/1dd14db5) ("Series S picture"), after a device-removal fix in
[485d2711](https://github.com/3cvil/M1LK/commit/485d2711) (test 8):

1. **Device removal (485d2711).** On Series S the title renders into a full-screen R9G9B9E5 target, which no PC
   GPU draws into. M1LK stands in R11G11B10_FLOAT (same 32 bits a texel), or RGBA16F, only when the card reports
   the original unsupported (`VICTORY_RGB9E5_HOST=0` restores it), and drops the draws of a render-target format
   the host cannot draw into instead of removing the device. **Ours** already stands in RGBA16F for R9G9B9E5
   (`victory-gpu/src/resource.rs` `target_format`), and the clear batching came with that commit (ported).
2. **Both present planes (1dd14db5).** The Series S present has two planes, the scene and the interface, read at a
   72-byte stride and composited. **Ours** already does it (`compose.rs`, `queue.rs` `RetailPlane`,
   `VICTORY_PLANES`, on by default).
3. **The upscaler (1dd14db5).** On Series S the title renders at 1280x720 and upscales with FidelityFX compute
   passes shipped as console machine code (`ACCC` containers) that M1LK could not translate then: their pipelines
   were dropped and the upscaled image was never written, so the world stayed black. M1LK made Series S default
   to its own host upscaler (`VICTORY_UPSCALER=spatial`, through an HLE of `amd_fidelityfx_loader_xbox.dll`:
   `victory-hle/src/modules/fidelityfx.rs`, `ffx_ours.rs`, `victory-gpu/src/upscale.rs`, `external.rs`). Later
   (test 11) it translated the `ACCC` shaders and used the title's own upscaler instead (`M1LK_UPSCALER=6`).
   **Ours** has no FidelityFX HLE (not ported: about 1,500 lines against APIs our base does not have, too much to
   write without a build), but it already translates `ACCC`/`FSPX` compute programs
   (`victory-shader/src/native.rs` `fspx_program`) and has the picker patch `VICTORY_UPSCALER=6|7`
   (`victory-loader/src/resolution.rs`).

So for the GTX 1070's black world with the interface showing in Series S mode, the cheap checks are, in order:
the log for dropped or failed pipelines of the upscaler's compute shaders (an `ACCC`/`FSPX` container) and for
skipped draws of an unsupported render-target format; then a run with `--override VICTORY_UPSCALER=6` (the title's
own upscaler in place of FidelityFX) and one with `VICTORY_UPSCALER=7`. A picture with `6` and not without it
points to the FidelityFX passes, as in M1LK. Not tried here yet.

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
