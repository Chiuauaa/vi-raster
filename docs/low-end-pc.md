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
| Zero-copy title memory under Wine/vkd3d-proton, opt-in: the page pool's views opened in place through a view of ours (`VICTORY_INPLACE_VIEWS=1`, with `VICTORY_INPLACE=1` or `2`); on in `linux-nvidia` since 2026-11-29 (level 1 + views + stitch) | `third_party/victory/crates/victory-gpu/src/inplace/wine.rs`, `inplace.rs`; `LINUX_NVIDIA_ZERO_COPY` in `crates/anyxboxx/src/run/settings.rs` | unit tests (verdict, chunk lines) and WARP tests (written, not yet compiled); not measured in the game |
| From [M1LK](https://github.com/3cvil/M1LK): write-combining copy-back skipped (`VICTORY_SKIP_WC_BACK=1`), the title's watchdog disarmed (`VICTORY_NO_WATCHDOG=1`), both in the `linux-nvidia` profile only; clear rectangles sent in batches of 16 (every GPU, same result) | `third_party/victory/crates/victory-gpu/src/wc_back.rs`, `host.rs`, `list.rs`; `victory-hle/src/modules/xmem.rs`; `victory-loader/src/watchdog.rs`; `apps/victory/src/run.rs` | unit tests (written, not yet compiled); measured by M1LK on Windows (below), not on Linux |
| From [VIctory-Tux](https://github.com/itzwayago/VIctory-Tux): renderer port 2's Wine copy hooks (`VICTORY_PORT_DESCRIPTORS=1`), slot bias (`VICTORY_SLOT_BIAS=1`), named-only tables (`VICTORY_TABLE_NAMED_ONLY=1`), `VICTORY_HEAP_ROUND`, async texture read-backs (`VICTORY_TEXBACK_ASYNC=1`), selective mip drop (`VICTORY_TEXTURE_MIP_DROP=1`), `VICTORY_SKIP_WC_BACK=2`, dynamic mesh counts also in the mesh fallback (`VICTORY_MESH_DYN_COUNTS=1`), `VICTORY_SKIP_RT=1`; all off by default, the first three with `VICTORY_WAIT_RESIDENT=0` and 256 KiB card buffers in `linux-nvidia` | `third_party/victory/crates/victory-gpu/src/port_descriptors.rs`, `texback.rs`, `resource.rs`, `wc_back.rs`, `shadow.rs`, `pipeline/make.rs`; `victory-hle/src/modules/kernel.rs`; `victory-shader/src/emit/lower.rs`, `shader.rs`, `mod.rs`; `victory-gpu/src/descriptor/host.rs`, `draw.rs`, `pipeline.rs` | unit tests and a WARP/GPU test (written, not yet compiled); measured by VIctory-Tux on an RTX 2060 SUPER under Proton (below), not here |

## Day-one settings to try (Windows first)

Windows avoids Wine's costs on exceptions, write watches and the wineserver: on Linux the measured RX 9070 XT run
was 3.7 fps where Windows machines of the same class reach 20+. The hard disks are btrfs: Windows needs
[WinBtrfs](https://github.com/maharmstone/btrfs) or an NTFS partition to read the package.

```powershell
anyxboxx run --game-dir <your package> --console series-s `
  --override VICTORY_DSTORAGE_HDD=1 `
  --override VICTORY_PORT_CONSTANTS=1
```

- `--console series-s`: the title's Series S path (smaller render targets, 7,776 MiB of title memory instead of
  13.5 GiB).
- The output size is set for you, and on Series S it must stay 1920x1080: FidelityFX renders at 2/3 (1280x720)
  and upscales to 1920x1080. The shipping `amd_fidelityfx_upscaler_xbox.dll` only carries the
  fixed-resolution Quality shader tables for that maximum upscale size. Any other output (`VICTORY_OUTPUT`
  1280x720 or 4K) logs `FSR_API_DEBUG_ERROR: Shipping FSR4 configuration mismatch: maxUpscaleSize must be
  1920x1080; received ...` and later crashes with `0xC0000094` (divide by zero) in the title's upscaler code
  (`+0x28f03e8`, runs of 27/11 at 720p and 4K). Do not override it on Series S.
  `anyxboxx run` now enforces it (905b8a41): on Series S, `VICTORY_OUTPUT`/`VICTORY_DISPLAY_MODE` become 1920x1080
  over any profile, `--override` or inherited value. Low priority, later: finding and guarding the division
  that zeroes (scale ratio, rounded internal size, jitter or mip bias) will need an explicit exception to that
  rule (e.g. `VICTORY_OUTPUT_UNSAFE=1` letting the override through), or the test resolution never reaches the
  title.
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

### Barycentrics on Pascal (pipelines refused, measured; stand-ins written, not measured in game)

The GTX 1070 has no `VK_KHR_fragment_shader_barycentric`, so vkd3d-proton reports `BarycentricsSupported = FALSE`
and refuses with `E_INVALIDARG` every pipeline whose pixel shader declares `SV_Barycentrics` or calls
`GetAttributeAtVertex` (`device.c`, "Attempting to use barycentrics": its emulation is for AMD RDNA1 only). In the
2026-11-27 19:00 UTC run that was 270 refusals of mesh fallback draws (234 distinct shader pairs, read from the log),
plus 20 of ordinary vertex/pixel pipelines. Their draws were dropped.

The host now tells the translator (`set_host_barycentrics`, from D3D12 options 3). Without barycentrics, a pixel
shader reads plain inputs instead: `VICTORYBARY` (three floats, the same interpolation mode) for the weights, and
constant copies `VICTORYVTXB`/`VICTORYVTXC` for vertices 1 and 2 of an attribute (vertex 0 is the provoking one, the
constant element itself). The mesh fallback's vertex shader draws a non-indexed triangle list, so each corner knows
its primitive: it writes 1 at its own corner and 0 at the others (interpolated, those are the weights) and reads
vertices 1 and 2 from the primitive's record. Exact, not an approximation. Tests: the translation tests and two draws
through the fallback on the card (weights add to 1 and vary; the copy holds the attribute). The ordinary vertex/pixel
pipelines (indexed draws) stay refused: there a corner is shared by several triangles. The translation key changes,
so the first run translates shaders again.

First game run with them (2026-11-27 21:25 UTC, measured): 282 fallback draw pipelines made, 3 still refused (the
same three pixel shaders as before), then after 3 min the process died in the driver
(`vkCreateGraphicsPipelines Exception 0xc0000005 in Unix call`) while making a pipeline that was refused before
(one of two in flight). Found with the trace (21:43 UTC run, measured): `[mesh 41b1fbed3ee9b8ff, pixel
b36c288fccc767b0]`. Cause: a register holding two elements (xyz and w, say) got two copies of one name and index
(the register alone), so vkd3d-proton linked one copy to the other's output ("Input signature element VICTORYVTXC4
(reg 27, mask 0x8) not compatible with VICTORYVTXC4 (reg 18, mask 0x7)"): it refused three such pipelines (the three
left) and the driver died making the fourth. A copy's index is now register x 4 + first column; translator version
3, so cached translations are made again. Not the input registers: a synthetic fallback pair using all 32 rows,
with and without the stand-ins, is made on the card. `VICTORY_PIPELINE_TRACE=1` logs each graphics pipeline before
and after it is made, so the one the driver dies on is the last without its "made"; `VICTORY_BARY_STANDINS=0` turns
the stand-ins off (refused as before).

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
card's memory) and does not meet late wait: the profile sets `VICTORY_LATE_WAIT=2` (below), so victory-gpu takes
`VICTORY_INPLACE=2` as `1` (windows only) and logs a warning, unless `VICTORY_INPLACE_LATE_OK=1` asks for both (an
experiment: the flights know shader writes only by the ranges copies declare, and a title buffer in place has no
copy, so a read of ours there could see bytes a submission still in the air has not written; no counter shows it).

### Late wait stage 2 (`VICTORY_LATE_WAIT=2`, in `linux-nvidia`)

Submissions go to the card without a wait for each; the title's bytes are merged under the flights' shader writes
instead of settling them (victory-gpu `host.rs`, `late` and `late_exact`). Measured on the GTX 1070 / i3-8100, runs
Z (`0`) and L2 (`2`), 2026-11-28, both with the memory set (`WINDOW_KB=64`, `WINDOW_TAILS=1`, `TEXTURE_POOL=0`),
`MESH_SHARED=1`, `INPLACE=2` + views, the diagnostics build; frames of 2,000-3,300 draws:

| | Z (`0`) | L2 (`2`) |
| --- | --- | --- |
| fps (median) | 2.6 | 4.3 |
| CPU ms a frame (`/proc` sampler) | 828 | 374 |
| card busy / idle between submissions, ms a frame (`CARD_SPANS`) | ~186 / ~200 | 166 / 67 |
| process CPU (400 % = 4 cores) | 221 % | 158 % |

No new kind of warning, draw counts steady (2,575-2,668 a frame), no device lost. Limits: L2 stayed about
3 minutes in the world in one standing scene, and Z started from another save. Both ran with `INPLACE=2`, which
the profile no longer allows with late wait; the share of the gain left with `INPLACE=1` is still to measure.
On RADV late wait lost the device (fork issue #184): `linux-amd` keeps `0`.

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
| `VICTORY_SKIP_WC_BACK=1` | What shaders wrote to a card copy of memory the title reserved write-combining (it hardly reads it back) is not fetched into title memory; ranges not wholly inside one such reservation are fetched as before. Stale bytes are possible where the CPU writes part of a piece the card wrote. | test 5: copy-back 170 → 28 ms a frame, median 2.8 → 3.6 fps; kept in every later run | ported; `linux-nvidia` set it to 1 until 2026-11-29, now 0: it turned the world white on a GTX 1070 under Linux |
| `VICTORY_NO_WATCHDOG=1` | Two byte-checked patches (build 1.0.2.1; left alone, said so, if the bytes differ) stop the title's watchdog from ending the run when its main thread stalls about 30 s. | on by default in M1LK's launcher; its 20-minute runs had it. A third patch (stopping the watchdog thread) was reverted there: the title never rendered | ported; on in `linux-nvidia` |
| clear batches of 16 | Render-target and depth clears with many rectangles are split into calls of 16: NVIDIA's Windows driver aborts the process at 64 or more | test 8 (with the format fix below): no more device removal | ported, every GPU (same result) |
| `M1LK_LOWCOMMIT_BACKOFF=1` | Texture uploads deferred and look-ahead staging capped when commit is low | test 38: 4.7 vs 4.5 fps walking, peak RAM -0.4 GB, within noise | not ported: our base already does it, on by default (`victory-gpu/src/residency.rs`: `admit_texture_pass`, `allocation_error`, `prefetch_limit`) |
| `M1LK_COPY_PLAIN=1` | Host copies read title memory in place, a fault handler falling back to the kernel read | test 35: copies 86 → 72 ms a frame, same fps | not ported: our base's `VICTORY_SAFE_COPY` (on by default, `safecopy.rs`) is the same idea |
| `M1LK_RAM_SWEEP`, `M1LK_RAM_TRIM_MB` | Shorter idle times for host copies in the Watch/High RAM bands; trimming idle list pools | no isolated measurement | not ported: our window budget (`VICTORY_WINDOW_BUDGET_MB`, in the profile) and `residency::pressured` cover the bands; working-set trimming does little under Wine |
| `M1LK_SECTION_MB=2` | Physical memory in 2 MB sections | merged build (test 4) | not ported: M1LK itself turns it off under Wine |
| `M1LK_TEXTURE_MIP_DROP*`, `M1LK_TEXTURE_MIP_CAP` | Drops the top texture levels (softer surfaces, less memory) | tests 1-4 with other changes; no isolated measurement | not ported as such: VIctory-Tux's selective `VICTORY_TEXTURE_MIP_DROP` (below) is, on this tree's held-levels machinery |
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

## Ported from VIctory-Tux (measured there on Linux NVIDIA, not here)

[itzwayago/VIctory-Tux](https://github.com/itzwayago/VIctory-Tux) (GPL-3.0-or-later, v0.2.0 at `c58a7e3`) runs
VIctory under Wine/Proton-CachyOS (ntsync) and vkd3d-proton 3.2 on an RTX 2060 SUPER 8 GB (PCIe 3.0 x16, BAR1
256 MiB, as here), i5-11400F 6c/12t, 32 GB, NVIDIA 620.70. Its measurements: `preparing` 76.7 → 20-24 ms a frame,
`desc heap sync` 35.1 → 3.4 ms, `copying back` 26.4 → 6.1-12.3 ms, 6.5 → 14-16 fps average. Its base is another
VIctory tree (avatarmanz/VIctory-7900XTX on Marvisak upstream), so its code was adapted, not copied. Nothing here
was compiled or run yet.

| Switch | What it does | VIctory-Tux's measurement | Here |
| --- | --- | --- | --- |
| `VICTORY_PORT_DESCRIPTORS=1` + Wine copy hooks | Renderer port 2 also wraps `memcpy_s`, `memmove_s`, `RtlCopyMemory`, `RtlMoveMemory` and the copies the title asks for through `GetProcAddress`; a copy into a record marks the slot it starts in; a missed writer outside the title is named `module+offset` | `desc heap sync` 15.1 → 3.4 ms, `desc asking` 9.5 → 0.1 ms, 0.00 records missed a frame (with `EVERY=32 CHECK=2`) | ported (`victory-gpu/src/port_descriptors.rs`, `victory-hle/src/modules/kernel.rs`); on in `linux-nvidia` with this tree's fallback budget (16 pages every 8 frames) |
| `VICTORY_TEXBACK_ASYNC=1` | Texture read-backs (the water maps the title's CPU reads) are taken out of their buffer by the landing thread and tiled into title memory by a thread of their own; of several waiting for one texture only the newest is written | part of the copy-back cut above; the wait for the mapping lock stood 100-400 ms in some frames on the landing thread | ported, off unless `1` (on by default there); on in `linux-nvidia`. The read-back pool (`VICTORY_READBACK_POOL`) is not ported |
| `VICTORY_TEXTURE_MIP_DROP=1`, `VICTORY_TEXTURE_MIP_DROP_MIN_SIZE=2048` | Textures of 2048x2048 or more start one level down on the card (up to 3 levels); faces, the interface and smaller maps keep every level; only with held levels on (the default) | its 8 GB profile: no textures refused for room, steady card memory ~7.8 → ~7.2 GB, clean daylight and indoor pictures by its account | ported (`victory-gpu/src/resource.rs`), off unless set; on in `linux-nvidia` |
| `VICTORY_WAIT_RESIDENT=0` | No wait for new memory to be resident (Vulkan has no residency) | 52.2 s of waits → 0 | already ours; on in `linux-nvidia` |
| `VICTORY_CARD_BUFFERS_MIN_KB=256`, `VICTORY_CARD_BUFFERS_MB=1024` | Card copies of title buffers from 256 KiB, up to 1 GiB | 0 refused; 64 KiB gave 6x the card's hash/compare passes and 128 refused | already ours; in `linux-nvidia` (was 1 MiB and 512 MB) |
| `VICTORY_SKIP_WC_BACK=2` (their `VICTORY_WC_NO_BACK=1`) | Copies of at least `VICTORY_SKIP_WC_BACK_MIN_KB` (1024 unless set; 64 there) wholly in write-combining memory keep shader writes on the card with nothing deferred: no snapshot, no card hash/compare, no fetch. `1` stays M1LK's fetch-only skip | part of the copy-back cut above, no device lost in its runs | ported as a second mode of M1LK's switch, not a second switch; `linux-nvidia` keeps `1` (a device removal was reported with M1LK's compare skip) |
| `VICTORY_MESH_DYN_COUNTS=1` | Mesh programs use the counts their `GS_ALLOC_REQ` asks for (`m0 = vertices \| primitives << 12`): as RDNA 2 NGG drops primitive exports from lanes at or past the primitive count, and a vertex past the vertex count holds nothing, those primitives are culled. In the mesh form a dynamic `setMeshOutputCounts`; **in the mesh fallback's compute form (Pascal, ours)** the request's counts are taken at the same place and `emit_indices` stores the packed 0 for a lane at or past the primitive count or a corner at or past the vertex count (the slots start culled per group as before) | measured there on native mesh shaders only (its "dynamic GS_ALLOC_REQ mesh counts", with `VICTORY_MESH_LAUNCH=0`) | ported, off unless `1`; the fallback part is ours, with a WARP/GPU test (`emit/mesh_fallback_tests.rs`); **not** in `linux-nvidia`: nobody has measured the fallback form yet. Worth trying first on the GTX 1070: lanes past the count may export leftover indices, drawn today as stray triangles |
| `VICTORY_SLOT_BIAS=1` | A raw or dword-structured buffer view that begins on a dword but off 16 bytes is made at its 16-byte floor on its buffer's copy, with the bytes past the floor (0/4/8/12) in bits 24..27 of its strides-table word (stride bits 30 → 24); translated shaders add them to their offsets (raw, structured and format loads, the record-count query). Without it such a view gets a copy of its own bytes (`shadow::exact`: a buffer made under one lock and refreshed every frame), made from the heap pass and the tables | views off their copy's elements 1,984 → 1.3 a frame (-99.94 %), the card's hash/compare passes 187/363 → 12/56, no HDR NaNs after its v3 fix | ported (`victory-shader/src/emit/shader.rs`, `lower.rs`; `victory-gpu/src/descriptor/host.rs`, `draw.rs`), off unless `1`, keyed in the shader cache; **not** in `linux-nvidia` (it changes every buffer load's translation and the host's view making; unmeasured here). First thing to try against the heap pass |
| `VICTORY_TABLE_NAMED_ONLY=1` | A descriptor table made afresh is made of the slots its program can read (`victory_shader::emit::table_reads_of`: its scalar loads of the table and the entries its list names; any slot where one is read at a computed offset or picked by root constants), not of every slot up to the last entry. Ours keys such a table on the set of slots (another program reading other slots gets its own table) instead of VIctory-Tux's per-table bitset filled on demand | ~82,000 table slots a frame not made | ported in that simpler form (`victory-gpu/src/draw.rs`, `pipeline.rs`), off unless `1`; **not** in `linux-nvidia`. Costs more dynamic slots when many programs share a table, and a second analysis of each program when its pipeline is made |
| `VICTORY_HEAP_ROUND=64` | The heap pass looks again at a 64th of the unwritten buffer slots each pass instead of a 16th | its code default; measured worse (-17 %) only together with `VICTORY_LATE_WAIT=3` | ported as a switch (default 16 unchanged); an experiment |
| `VICTORY_SKIP_RT=1` | Hardware ray-tracing passes (named list, narrowed in its `2936f3c`) left out without the structure builder; not the screen-space probe and reflection passes nor the voxel one | used with vkd3d-proton's `nodxr` on NVIDIA | ported (`victory-gpu/src/pipeline/make.rs`), off unless `1`; not in `linux-nvidia` (this tree already leaves out the ray resolve and ray activation passes without the builder) |

Not ported, and why:

- The heap pass itself (`heap_buffer_pass`, 123-130 ms of the 165-178 ms of `preparing` in our i3-8100 run):
  VIctory-Tux changed only its round (above), the order of its slot list (sorted and without duplicates) and keeps
  the per-copy spans up to date slot by slot instead of rebuilding them from ~80,000 ranges each pass; its
  `mirror` is ours. Its cut there comes from `VICTORY_SLOT_BIAS` (no `shadow::exact` copies under one lock) and
  renderer port 2. The incremental spans are not ported (a few ms single-threaded at most; worth it once the rest
  is measured).
- `CopyBatch` lock-free batching, the 3-tier `TextureQueue`, `mimalloc`, the AVX2 piece search, the DXIL LICM and
  folding passes (`VICTORY_SHADER_OPT=447`: on this tree the mask is `& 127`, so 447 is 63, the default; a no-op),
  `VICTORY_SPLIT_LDS_OPT`: other code bases, not asked for this pass.
- `VICTORY_ASYNC_SUBMIT=1`: ours exists but needs the relay's late wait (`VICTORY_LATE_WAIT` stage 3 or the relay
  on); `linux-nvidia` now sets `VICTORY_LATE_WAIT=2` with the relay on by default, so it could start, but it is
  not measured here. VIctory-Tux runs it with `VICTORY_RELAY=2` and 3 land threads / 2
  pipeline workers on 6 cores.
- `VICTORY_PORT_CONSTANTS=1` (renderer port 1): left off. VIctory-Tux had to add a probe under Wine (a heap on a
  section view read zeros on RADV, the world black), and title memory in private pages that nothing watches made
  water vanish in another fork. Ours opens it through a view of ours (`inplace/wine.rs`), unmeasured.
- `VICTORY_PORT_GUARD=1`, `VICTORY_PORT_JOURNAL=1` (ports 6 and 7): on in VIctory-Tux, but its `watch.rs` differs
  (Wine placeholder registry); unmeasured on ours, so left as an experiment (below).

### NVIDIA and vkd3d-proton settings of VIctory-Tux

For NVIDIA it sets `DXVK_CONFIG="dxgi.hideNvidiaGpu = False"` (as `linux-nvidia`),
`VKD3D_DISABLE_EXTENSIONS=VK_NV_raw_access_chains,VK_EXT_descriptor_heap` (stalls and bad descriptor indexing on
the 620 driver), `VKD3D_CONFIG=no_staggered_submit,force_static_cbv,memory_allocator_skip_clear,nodxr`,
`VKD3D_SWAPCHAIN_PRESENT_MODE=IMMEDIATE`, `PROTON_USE_NTSYNC=1`, `WINEFSYNC=1`, a `WINE_CPU_TOPOLOGY` from the
sibling pairs, and an NVIDIA shader disk cache of 4 GiB. Rejected there: `single_queue` (-9 %),
`VKD3D_SWAPCHAIN_LATENCY_FRAMES=1`, `VICTORY_TABLE_CONSTANTS=1` (Xid 109), forced Wave64 lists (Xid 109).
Its Xid 109 hangs came from forced Wave64 shader lists and experimental passes, not from the extensions.

For the GTX 1070 (driver 580, Pascal): `linux-nvidia` asks vkd3d-proton for `VKD3D_CONFIG=descriptor_heap`
(the title's 1,245,184 views). Whether the 580 driver exposes `VK_EXT_descriptor_heap` or `VK_NV_raw_access_chains`
at all is not known here: check with `vulkaninfo | grep -E "descriptor_heap|raw_access_chains"` before copying
VIctory-Tux's `VKD3D_DISABLE_EXTENSIONS` (if neither is listed it changes nothing). `nodxr` is worth adding on
Pascal (DXR is too slow there and the profile keeps the builder off). On 4 threads without SMT the sibling
topology is the identity: `WINE_CPU_TOPOLOGY` brings nothing.

### Cheap to try with the current build (env only)

These switches already exist in the tree as built today (before this port):

- `--override VICTORY_WAIT_RESIDENT=0`, `--override VICTORY_CARD_BUFFERS_MIN_KB=256 --override
  VICTORY_CARD_BUFFERS_MB=1024` (the measured memory values above).
- `--override VICTORY_PORT_DESCRIPTORS=1` (without the new copy hooks: fewer records told, more for the fallback).

With this port built, against the heap pass first: `--override VICTORY_SLOT_BIAS=1`, then
`--override VICTORY_TABLE_NAMED_ONLY=1`, then `--override VICTORY_HEAP_ROUND=64`, one at a time (the log's
`heap buffers` and `preparing` lines, and the picture).
- `--override VICTORY_PORT_GUARD=1 --override VICTORY_PORT_JOURNAL=1` (ports 6 and 7, CPU side of the write
  watch).
- `VKD3D_CONFIG=descriptor_heap,nodxr,no_staggered_submit,memory_allocator_skip_clear` and
  `VKD3D_SWAPCHAIN_PRESENT_MODE=IMMEDIATE` in the environment.
- Not `VICTORY_SHADER_OPT=447` (a no-op here), nor `VICTORY_ASYNC_SUBMIT=1` (unmeasured with the
  profile's `VICTORY_LATE_WAIT=2`).

## Memory at world entry (run 3, measured on the GTX 1070 / i3-8100)

With vkd3d-proton master (`71cae09`, dxil-spirv `b540c8a`) built next to `victory.exe`, no pipeline thread died and
the queue drained: the world drew at 1,271 to 2,481 draws a frame. Within 30 s card memory went from 2.3 to
7.3 GB of 7.4, the driver fell back to system memory, RAM from 9.3 to 15.0 GB of 15.5, frames took 3 to 6 s and
the kernel's OOM killer ended `victory.exe` (zram still had 7 GB free). That run reported 3840x2160 to the title
(`VICTORY_OUTPUT` unset): its render targets were made for a 4K output, not 720p.

`VICTORY_MEMWATCH=1` (`victory-gpu/src/memwatch.rs`, off by default) logs, once a second, the card's own and
shared memory, the process's memory as Linux counts it (`/proc/self/status` read through Wine's `Z:`), the PC's
available memory, and host resources alive by kind (textures the title fills, targets, host copies of title
buffers) with how many were made and let go that second; every 10 s the slope of card and process memory (leak or
peak) and the target shapes holding the most bytes; and every target as it is made (size, format, bytes, how many
of that shape alive and made).

Next run: `--override VICTORY_MEMWATCH=1 --override VICTORY_CARD_BUFFERS_MB=512
--override VICTORY_TEXTURE_ROOM_PERCENT=60` (no `VICTORY_OUTPUT`: with `--console series-s` anything but 1920x1080
crashes the title's FidelityFX upscaler). Any budget must keep room for the ~2,850 indirect executions a frame
still dropped: they will add card memory once they draw.

### Mesh fallback buffers shared between lists (written, not measured in game)

Run of 22:11 UTC: in the world the card went to 7.5 GB in 5 s, then the driver's pinned PC memory from 4.5 to
10.1 GB in 35 s and the OOM killer ended the run, while memwatch's kinds (textures, targets, buffer copies) stayed
flat. Read from the code: each host list kept its mesh fallback output and argument buffers
(`HostList::mesh_out` / `mesh_plan`, card memory) for as long as it lived, and an indirect mesh execution asks for
the whole cap (`VICTORY_MESH_FALLBACK_MB`, 64 MiB). The idle list pool (`list.rs`, up to 512 lists) counted only
their upload chunks, so hundreds of lists could each hold 64 MiB of card memory doing nothing. Forks without the
mesh fallback (fxceless, 9 min in the world on this card) never had these buffers.

Now (`host.rs`, `MESH_SPARE`): a list takes them from a shared spare (the smallest that holds what it needs) or
makes them at its first fallback pass of a recording, and gives them back at its reset, which only happens after
its last submission ran (its fence); a list the idle pool does not keep gives them back too. The spare keeps at
most `VICTORY_MESH_SPARE_MB` (512 by default) and frees the rest; `VICTORY_MESH_SPARE_MB=0` restores the old
per-list buffers. memwatch now also logs "card scratch held by lists" (mesh fallback output and arguments,
clamped indirect arguments) and "spare mesh fallback buffers", so the next run says whether this was the missing
~5 GB. Unit tests for the spare pass; the victory-gpu suite on the GTX 1070 shows only the failures it had
before (watch ×3, descriptor views ×1, anisotropic sampler mip ×1).

## Barycentric stand-ins: the NVIDIA compiler crash (measured 2026-11-27, GTX 1070, driver 580)

With the stand-ins on (`VICTORY_BARY_STANDINS` unset), `vkCreateGraphicsPipelines` died (0xc0000005 in the
Unix call) during the first translation. `VICTORY_PIPELINE_TRACE=1` logs each mesh fallback pipeline's
signatures before it is made; `gta6-pc-research/standin-components.py` counts them. Three runs:

| run | layout | crashed on (stand-in registers) | largest made |
|---|---|---|---|
| A | stand-ins from register 31 down | 437f1c94 (17), 994f3767 (18) | 15 registers |
| B | `VICTORY_BARY_ROWS=after`: right after the title's rows, no gap (highest location 26, 108 of 128 components) | 437f1c94 (17) | — |
| C | vertex copies packed into shared registers (`VICTORY_BARY_PACK`, on) | 994f3767, 005fe88e, 41b1fbed (17 each) | 15 registers (437f1c94: 17 copies in 15 registers, made) |

Not the 128-component limit as such (B crashed at 108), not the top registers (B), not `SV_IsFrontFace`, not
a race: with the pipeline book (`VICTORY_PIPELINE_BOOK=1`, 83,539 pipelines) and `victory warm --these <n>`
(one pipeline, one process, no game), `41b1fbed/b36c288f` and `72da0ba1/52f3df4a` killed the compiler **20 times
in 20** each, and with `VICTORY_BARY_STANDINS=0` the same entries were refused cleanly. Deterministic, caused by
the interface the stand-ins make: the five pixel shaders that killed it all had every one of the 31 user
locations taken (107-108 components); none of ~260 with fewer did (2 of 7 with all 31 were made). A loop that
denied each culprit and ran again found a new one each round (five), so it was stopped.

**Now (`VICTORY_BARY_FETCH`, on): no copies through the interface.** A fallback draw's pixel shader reads
vertices 1 and 2 of an attribute from the fallback's output buffer itself (root SRV `t251`, now visible to the
pixel stage and left in `ALL_SHADER_RESOURCE`), by `SV_PrimitiveID`: every fallback draw starts at vertex 0 with
one instance, three vertices a primitive, so the primitive id is the vertex number over 3, as the fallback's
vertex shader finds its primitive (direct `DrawInstanced(n, 1, 0, 0)` and the plan's indirect draws "from vertex
0"). Where a register column is in a vertex's record comes from a per-pipeline table (root CBV `b251`,
`victory_shader::emit::fetch_table`): the fallback's vertex shader keeps the mesh program's registers, so the
table depends on the mesh layout alone. The weights stand-in `VICTORYBARY` keeps its interpolation mode
(perspective or linear/noperspective, centre/centroid/sample) and is two floats now, the weights of vertices 1
and 2 (the console's i and j; vertex 0's was never read). So a pixel shader takes at most one extra register.
`TRANSLATOR_VERSION` 4 (every shader translates again once).

Checked: `fetched_vertices_draw_as_copied_ones` (an attribute different at each vertex, first-half
interpolation through the fallback: fetched and copied pictures equal, varying 0.016-0.484, on the GTX 1070 (correction 2026-11-28: under Wine DXGI has no WARP, `EnumWarpAdapter` returns the hardware adapter, so the "WARP" half of these tests ran on the GTX 1070 as well: one implementation only, no cross-check)) and the other 30 barycentric and mesh fallback tests; the four book entries of the two culprit pairs
made 12 times in 12 with `victory warm --these`. `VICTORY_BARY_FETCH=0`: copies as before (with packing,
`VICTORY_BARY_PACK`, and at most `VICTORY_BARY_MAX_ROWS` stand-in registers). Test aids kept:
`VICTORY_FALLBACK_DENY=<hashes>` (refuse those fallback pipelines before the driver sees them),
`VICTORY_FALLBACK_SERIAL=1` (one at a time), `VICTORY_BARY_ROWS=after`.

## Barycentric geometry stage for ordinary vertex/pixel pipelines (2026-11-28: hair drawn again in game)

The 2026-11-28 03:14 UTC run still refused (`E_INVALIDARG`) 38 ordinary vertex/pixel pipelines of one
vertex shader, `0260409b066ffdbe` (hair, read from the trace: `VICTORY_PIPELINE_TRACE=1` signatures), with
their pixel shaders. Their pixel shaders read other vertices, so on Pascal they were translated with the
stand-ins (`VICTORYBARY`, `SV_PrimitiveID` for the fetch); no vertex shader writes those, and there is no
fallback buffer to fetch from in such a pipeline.

Now (`VICTORY_BARY_GS`, on unless `0`), on a host without barycentrics, such a pipeline gets:

- the pixel shader translated a second way, with vertices 1 and 2 copied through the interface
  (`translate_with_vertex_copies`; its own shader-cache key), only for this path; the mesh fallback keeps
  the fetch;
- a geometry shader generated per vertex/pixel pair (`victory_shader::emit::bary_gs`): the vertex shader's
  outputs as they are, the weights one-hot per corner (two floats, interpolated in the pixel shader's own
  mode, perspective or not), and constant copies of only the registers that pixel shader reads at vertex 1
  or 2, plus the primitive id if it wants one. Triangles only (other topologies refused as before).

Tests written: plan and container checks (`bary_gs_tests`), and a picture test against WARP's native
barycentrics for a triangle list and a strip, perspective and noperspective, on vertices of different w
(`barycentric_stage_draws_as_native_barycentrics`). All pass on the GTX 1070 (vkd3d-proton master under Wine), 2026-11-28 (correction 2026-11-28: under Wine DXGI has no WARP, `EnumWarpAdapter` returns the hardware adapter, so the "WARP" half of these tests ran on the GTX 1070 as well: one implementation only, no cross-check). In game (01:04 run): the hair draws, 41 "graphics + barycentrics" pipelines made, none refused.

## Mesh fallback: output sized by the counts seen, culling (2026-11-28, off by default, not measured)

Both off until a baseline run with `VICTORY_CARD_SPANS=1` and the `/proc` sampler measures them (item c of the
optimisation plan):

- `VICTORY_MESH_FIT=1`: an indirect mesh execution through the fallback takes an output buffer for twice the
  largest group count seen so far (at least 256 groups, a power of two, never past the cap) instead of the whole
  64 MiB cap. The largest counts seen in the world were 652 and 124 groups (2-19 MB). The counts come a run late
  from words the CPU already reads (the list's budget notes): no new CPU work.
- `VICTORY_MESH_CULL=1`: the fallback's compute shader culls each primitive whose three corners lie past the same
  side plane (x or y beyond +-w), after a group barrier; the vertex shader then reads one cache line for culled
  primitives. Picture test: culling changes no texel (GTX 1070 (correction 2026-11-28: under Wine DXGI has no WARP, `EnumWarpAdapter` returns the hardware adapter, so the "WARP" half of these tests ran on the GTX 1070 as well: one implementation only, no cross-check)). Part of the translation (cache key).
- memwatch shows the fallback's buffers as their own line ("mesh fallback buffers (of the card scratch)").
- With `VICTORY_MESH_FIT=1`, nothing is written or drawn past the fitted buffer (the plan cuts each record to
  the room, as it always cut to the cap), and the records the room cuts are counted on the card (the plan's
  counting form, budget word 5) and logged in the frame report (`VICTORY_MESH_FIT: ... records a frame cut`). Off,
  the plan is the pass of before: no extra binding, write or read.

## Zero copy across sections: stitched views (`VICTORY_INPLACE_STITCH=1`, 2026-11-28, off by default, not measured in a run)

With `VICTORY_INPLACE=2` and `VICTORY_INPLACE_VIEWS=1`, run1 (2026-11-28) had only about 450 MB of title memory in
place; 470 title windows were turned down as "not one run of a section": their 64 KiB pages come from several
sections of the page pool, or from one section out of order, so no part of a view of ours holds them in the title's
order, and they stayed copies (host copies of title buffers: 2.4 GB of pinned PC memory near the end of the run).
With `VICTORY_INPLACE_STITCH=1` (only with `VICTORY_INPLACE_VIEWS=1`, only under Wine) such a window gets a stitched
view: the title's pieces (section, offset, bytes) are mapped one after the other into a placeholder of ours
(`VirtualAlloc2` + `MapViewOfFile3` with `MEM_REPLACE_PLACEHOLDER`) and the whole of it is opened as ONE heap
(`OpenExistingHeapFromAddress1`). The GPU then reads and writes the title's pages themselves. It costs CPU only when a
view is made, nothing per frame. A later ask inside the same stretch, while the title still shows the same pieces
there, takes the same view at its offset. The GPU's look at a new view (`check`) is the same as for regions: if the
host did not import the memory, `VICTORY_INPLACE_VIEWS` goes off for the run. Stitched views count against
`VICTORY_INPLACE_VIEWS_MB` (2048) with the regions, are forgotten when one of their sections goes, and their own views
stay mapped then (a placed buffer may still hold the heap), as our views of whole sections do. When the title maps
other pages at the address, the placed buffer is let go as any memory in place.

Measured: feasibility on the GTX 1070 under Wine with vkd3d-proton master 71cae09, pages of two sections out of order
opened as one heap, read and written by the GPU (`warp_a_stitched_view_of_two_sections_opens_as_one_heap`); the whole
path from title views of two sections (`warp_scattered_title_memory_is_used_in_place_through_a_stitched_view`); the
pieces of a stretch (`pieces_follow_the_title_views_and_join_runs_of_a_section`). Note: the older in-place GPU tests
use `warp()`, which asks for the software adapter; under Wine `EnumWarpAdapter` returns the card, so they skip there
silently. The new tests take the card (`warp_or_card`) and say when they skip.

## Mesh fallback: one shared output buffer (`VICTORY_MESH_SHARED=1`, 2026-11-28, off by default, not measured)

Runs A and A-fit showed about 110 host lists holding a mesh fallback buffer each (~18 MB) from their
recording to their reset: ~2 GB of the card's memory, and `VICTORY_MESH_FIT` (smaller buffers) barely changed it.
With `VICTORY_MESH_SHARED=1` every list bakes one shared output buffer and one shared argument buffer instead.
It is safe because the host has a single direct queue, so lists with fallback work run one after the other on
the card; each pass takes the buffer from the common state with an explicit transition, which waits for earlier
work on it, and each execution writes what it reads. A list that needs more makes a new, larger shared buffer;
lists that baked the old one keep it alive until their reset. Tests: the sharing and lifetime logic
(`mesh_shared_tests`). Expected: the fallback's ~2 GB becomes tens of MB. To measure in a run.

## Stability: `VICTORY_SHADER_LOOP_LIMIT` is ignored by release builds (found 2026-11-27, not fixed)

The `linux-nvidia` and `linux-amd` profiles (and `docs/running-gta6.md`) set `VICTORY_SHADER_LOOP_LIMIT=256`, but
`victory_shader::emit::loop_limit` reads the variable only in builds with the `diagnostics` feature; a release
build keeps the built-in limit of 2^20 iterations per lane and loop entry. So the cut the profile documents ("at
1024 the device was lost on an RTX 3060 Ti with the default 2-second timeout; 256 held") is not applied in the
builds people run: a translated loop that never meets its exit can hold the card for seconds (TDR / device lost),
not only cost frame time. Seen because the diagnostics run of 2026-11-27 logged "translated loops stop sooner
limit=256" and, the value being part of the translation key, found none of the release build's 2,271 cached
translations. Fix to decide (stability item, not performance): honour the variable in release builds too (it
changes the translation key, so the first run retranslates), or drop it from the profiles and the docs.

## Switching options while the game runs (`VICTORY_LIVE=<file>`, diagnostics builds, 2026-11-29, not run in game yet)

A load from the HDD takes about 8 minutes, so one session should measure several settings. With
`VICTORY_LIVE=<file>` (victory-gpu `live.rs`) the file is looked at every 2 seconds, at the end of a present; only
lines added after the start count, each ending with a newline:

- `VICTORY_<NAME>=<value>` switches an option. The switches of one look are applied together after the flights in
  the air have landed, and logged as `live switch <NAME>=<value>: ...` with the frame (or `... refused: <why>`).
- `mark: <text>` is logged as `live mark: <text>` with the frame (bind a keyboard shortcut that appends one).

| Switchable | What changes |
| --- | --- |
| `VICTORY_SKIP_PIPELINES` | hashes, `@<file>` of them (e.g. the 48 of `skip-dathinel-48.txt`), or empty; per draw |
| `VICTORY_AMBIENT`, `VICTORY_AMBIENT_AO`, `VICTORY_AMBIENT_SMOOTH` | the indirect light stand-in; per dispatch (its passes are made whatever the start value) |
| `VICTORY_SKIP_WC_BACK` | `0` or `1`; per piece landed. Armed, the write-combining reservations are kept from the start so `1` works when switched on later. Turning `1` off leaves what was skipped stale until shaders write it again |
| `VICTORY_MESH_FIT` | `0` or `1`; per execution. Armed, the budget's sixth word is always zeroed and sent back and both forms of the plan can be made, so a list recorded across the switch stays consistent; at the switch the shared and spare fallback buffers are let go so the new size shows at once |

Fixed for the run (refused with the reason): `VICTORY_LATE_WAIT` (read outside the submission lock where a
submission is sent or a fence waited for, and the relay, its stage and `VICTORY_INPLACE`'s level are fixed from it
at the start: a switch between those reads could leave flights nobody settles), `VICTORY_RELAY`, `VICTORY_INPLACE`,
`VICTORY_LAZY_BACK` (runtime hooks put in at the start), `VICTORY_MESH_SHARED` (lists bake the buffer),
`VICTORY_SKIP_WC_BACK=2` (asked once per copy and kept), and every option keyed in the shader cache, worker pools
and budgets. Lists the title is recording at the switch may hold draws of both settings; each switchable option is
decided per draw, dispatch or landed piece, so either way is consistent. Cost when not armed: none (the module is
not in release builds); armed, a lock read per draw for the skip list and a file read every 2 s.

## Profile and copy-back changes (2026-11-29)

- Root constant views of bytes a shader wrote (`VICTORY_PLACE_CONSTANTS`, on; `0` = the old CPU fill). A root CBV
  whose host-copy address is not 256-byte aligned was filled from title memory on the CPU at submission; when a shader
  earlier in the queue wrote those bytes, the submitting thread waited for the flights to land. Run M (GTX 1070, late
  wait 2, diagnostics blame lines): 150-180 ms a frame for one 208-byte root view, 40-50 ms for a 400-byte one. The
  list now copies the bytes on the card at the draw's place (as for textures, `place_source`). Test on the 1070;
  not yet measured in the game.
- `linux-nvidia` turns zero copy on: `VICTORY_INPLACE=1`, `VICTORY_INPLACE_VIEWS=1`, `VICTORY_INPLACE_STITCH=1`
  (Run Z: 14 minutes in the world, no crash, pinned driver memory 4.5 -> 3.3 GB). Level 1, not 2: title buffers in
  place do not meet late wait stage 2. `--override VICTORY_INPLACE=0` turns it off.
- `linux-nvidia` sets `VICTORY_SKIP_WC_BACK=0` (was 1): skipping the write-combining copy-back made the world white a
  few seconds in; Run A with 0 kept drawing for 16 minutes.
- `VICTORY_AMBIENT_AO` takes a third value, `thin` (XeGTAO's thin occluder compensation): an occluder's distance
  along the view is stretched by `1 + thin` before the falloff, so grass blades in front of the ground no longer
  hide its whole sky (the ground went black under the grass at Jason's house: rays are off and the stand-in is
  all the light it has). GPU test on the 1070: a wall behind one-pixel blades 0.70 -> 0.98 of an open wall with
  `thin` 4, a corner's edge still 0.78; 0 is the old result to the bit. `linux-nvidia` sets `1,1.5,4`; it switches
  live (`VICTORY_LIVE`).
- Shader writes to title memory in place are declared to late wait's flights (`VICTORY_INPLACE_DECLARE`, on;
  `0` = as before): a range like a read-back's, so a CPU step that reads those bytes waits for the flight; nothing
  is snapshotted or copied back. With it `VICTORY_INPLACE=2` (title buffers in place too, the ~2 GB of host copies
  of run M) meets `VICTORY_LATE_WAIT=2` and is no longer taken as 1. Test on the 1070
  (`in_place_writes_are_in_the_air_until_their_flight_lands`); not measured in the game, so the profile stays at 1:
  try `--override VICTORY_INPLACE=2`.
- The overlay's hardware block says which path the card takes: mesh native or the compute fallback, barycentrics
  native or emulated.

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
