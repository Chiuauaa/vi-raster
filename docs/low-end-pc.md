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
| Worker pools 3/2/2 + 1 pipeline worker under 8 logical CPUs (was 8/6/4 + 3) | `crates/anyxboxx/src/run/settings.rs` | unit tests; not measured in the game |
| `anyxboxx run --console series-s` passed on to `victory run` | `crates/anyxboxx/src/run/` | unit test |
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

## What to measure first (diagnostics build)

1. Exceptions from console-only instructions: the log line `a console CPU instruction this CPU lacks` and the
   per-site counts. `rdpid`, lone `clzero` and SSE4a `extrq`/`insertq` are emulated on every pass today;
   `clwb`, `monitorx`/`mwaitx`, `rdpru` (this branch) and `clzero` loops are patched after the first fault.
2. `dstorage: last 5.0 s` debug lines: `mb_per_s`, `reading_workers`, `waiting` with and without
   `VICTORY_DSTORAGE_HDD=1`.
3. CPU per thread (`VICTORY_PROFILE=<from>,<to>,<ms>,<file>`): the title's threads against ours.
4. Working set and page faults: at 16 GB, paging to disk would cost more than anything else here.

## Next, in order

1. Patch the remaining console-only instructions at their first fault (SSE4a immediate forms through a stub,
   `rdpid`), after step 1 above says they are hot.
2. Rewrite `emulate` in `victory-loader/src/console_insn.rs`: its steps were ported from XCL's `eh.rs`,
   GPL-2.0-only, which a GPL-3.0-or-later program cannot include (AGENTS.md rule 10). The decoder it used
   (`console_insn_decode.rs`, XCL's `insn.rs`) is replaced on this branch by `console_decode.rs`, written from
   the public encodings and compared with it on 3 million generated inputs. `emulate` should be rewritten by
   someone who has not read it (this branch's author has), or relicensed by XCL's author.
3. Mesh shaders on Pascal: the fallback above is in place; measure it in the game (draw counts, frame time,
   the cap's cuts in the log) and compare its picture with a mesh-capable card's.
4. RAM: cap the shader/pipeline caches and the layer's card buffers for 16 GB.
