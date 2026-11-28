//! Mesh programs on hosts without mesh shaders (the GTX 10 series, other
//! cards below D3D12 mesh shader tier 1): the program runs as a compute
//! shader that writes what it would hand the rasterizer to a buffer, and a
//! vertex shader of ours draws that buffer as a triangle list.
//!
//! * **The compute shader** ([`translate_mesh_compute`]) is the mesh
//!   program translated as usual, with the same thread group, user data,
//!   descriptors, static samplers and root views, plus the root UAV
//!   `u<SLOT_MESH_OUT>` in [`super::ROOT_CBV_SPACE`] (a raw buffer). Group
//!   `g` of a dispatch owns the record at `g * group_bytes`
//!   ([`MeshLayout::group_bytes`]): first one dword per primitive (the
//!   three 9-bit corner indices at bits 0, 10 and 20; 0, a triangle of
//!   one point, for a culled primitive or one no lane exports), then the
//!   per-primitive outputs of each primitive, then the outputs of each
//!   vertex. An output element takes as many dwords as it has columns,
//!   elements in signature order; values are the 32-bit patterns the mesh
//!   shader would store. Every primitive slot is written by every group,
//!   so stale records never draw; vertex slots no lane exports keep
//!   whatever the buffer held, as a mesh shader's do.
//! * **The vertex shader** ([`mesh_fallback_vs`]) reads that buffer as the
//!   root SRV `t<SLOT_MESH_OUT>` in [`super::ROOT_CBV_SPACE`]. Vertex `id`
//!   of a non-indexed triangle-list draw of `groups * vertices_per_group`
//!   vertices is corner `id % 3` of primitive `id / 3`; it outputs that
//!   corner's vertex outputs and its primitive's per-primitive outputs,
//!   the latter constant (nointerpolation, the same at all three corners).
//!   A culled primitive's corners all go to one point outside the view
//!   volume, so it covers no pixel.
//!
//! The draw path runs the compute shader over the title's group count,
//! puts a UAV barrier and a transition to a shader resource between the
//! two, and draws. The buffer must hold `groups * group_bytes` bytes.

use super::bitcode::{Attr, Bin, Cast, Term, V, pred};
use super::container::SigElement;
use super::shader::Shader;
use super::{HostShader, lower};
use crate::ShaderError;
use crate::dxbc::{Container, FourCC};
use crate::native::HwStage;

/// The root view of the fallback's output buffer: `u<SLOT_MESH_OUT>` in the
/// compute shader, `t<SLOT_MESH_OUT>` in the vertex shader, both in
/// [`super::ROOT_CBV_SPACE`]. Below the host's other reserved slots (252-255).
pub const SLOT_MESH_OUT: u8 = 251;

/// The input a pixel shader translated for a host without barycentrics
/// reads in place of `SV_Barycentrics` (`super::set_host_barycentrics`):
/// two floats, the weights of vertices 1 and 2 (the console's i and j; the
/// weight of vertex 0 is never read), which this vertex shader writes as
/// (0, 0), (1, 0) and (0, 1) at corners 0, 1 and 2.
pub(crate) const BARY_NAME: &str = "VICTORYBARY";

/// The root CBV `b<SLOT_MESH_TABLE>` in [`super::ROOT_CBV_SPACE`] of a
/// fallback draw: where a pixel shader translated for a host without
/// barycentrics finds vertices 1 and 2 of its primitive in the output
/// buffer ([`fetch_table`]) instead of copies through the interface.
pub const SLOT_MESH_TABLE: u8 = 251;

/// Dwords of [`fetch_table`]: a header of [`TABLE_HEAD`], then one per
/// input register and column (32 x 4).
pub const TABLE_DWORDS: usize = TABLE_HEAD + 128;
/// The table's header: primitive slots per group, bytes of a group's
/// record, byte offset of vertex 0 in a record, bytes of a vertex.
pub(crate) const TABLE_HEAD: usize = 8;
/// A table entry for a register column no vertex output holds: the pixel
/// shader keeps the provoking vertex's value (a per-primitive input is the
/// same at every corner).
pub const TABLE_NONE: u32 = u32::MAX;

/// What a fallback draw's pixel shader reads to find another vertex of its
/// primitive ([`SLOT_MESH_TABLE`]): the header, then for register `r`,
/// column `c` (entry `TABLE_HEAD + 4r + c`) the dword of a vertex's outputs
/// that this vertex shader writes there, or [`TABLE_NONE`]. The vertex
/// shader keeps the mesh program's registers, so the table depends on the
/// layout alone.
pub fn fetch_table(layout: &MeshLayout) -> Vec<u32> {
    let mut t = vec![0u32; TABLE_DWORDS];
    t[0] = layout.max_primitives.max(1);
    t[1] = layout.group_bytes();
    t[2] = layout.vertex_base();
    t[3] = 4 * layout.vertex_dwords();
    for row in 0..32u32 {
        for col in 0..4u8 {
            t[TABLE_HEAD + (row as usize) * 4 + usize::from(col)] =
                vertex_dwords(layout, row, col, 1)[0].unwrap_or(TABLE_NONE);
        }
    }
    t
}

/// The constant inputs such a pixel shader reads in place of
/// `GetAttributeAtVertex` for vertex 1 and 2 (index 0 is not used: vertex
/// 0, the provoking one, is the constant element itself). The index of
/// one is [`copy_index`] of the register and first column of the element
/// it copies; this vertex shader writes those columns of the primitive's
/// vertex 1 or 2.
pub(crate) const VERTEX_NAMES: [&str; 3] = ["VICTORYVTXA", "VICTORYVTXB", "VICTORYVTXC"];

/// The semantic index of the copy of the element at `row` from column
/// `col`: one register can hold several elements (xyz and w, say), and two
/// copies of one name and index would be linked to one output.
pub(crate) fn copy_index(row: u32, col: u8) -> u32 {
    row * 4 + u32::from(col)
}

/// The register and first column a copy's index names ([`copy_index`]).
pub(crate) fn copy_place(index: u32) -> (u32, u8) {
    (index / 4, (index % 4) as u8)
}

/// Input registers of a pixel shader.
pub(crate) const INPUT_ROWS: u32 = 32;

/// Bits of a primitive dword per corner (a 9-bit index; the edge flag
/// above it is not kept).
pub(crate) const CORNER_BITS: u32 = 10;

/// Where a mesh program's compute form puts its outputs (see the module
/// notes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeshLayout {
    /// The thread group's lanes.
    pub threads: u32,
    /// Vertex slots per group (the program's maximum, at most `threads`:
    /// lane n writes vertex n only).
    pub max_vertices: u32,
    /// Primitive slots per group, likewise.
    pub max_primitives: u32,
    /// Per-vertex output elements, as the mesh shader's output signature.
    pub(crate) vertex: Vec<SigElement>,
    /// Per-primitive output elements.
    pub(crate) primitive: Vec<SigElement>,
}

impl MeshLayout {
    /// Dwords of one vertex's outputs.
    pub fn vertex_dwords(&self) -> u32 {
        self.vertex.iter().map(|e| u32::from(e.cols)).sum()
    }

    /// Dwords of one primitive's per-primitive outputs.
    pub fn primitive_dwords(&self) -> u32 {
        self.primitive.iter().map(|e| u32::from(e.cols)).sum()
    }

    /// Bytes of one group's record.
    pub fn group_bytes(&self) -> u32 {
        4 * (self.max_primitives * (1 + self.primitive_dwords())
            + self.max_vertices * self.vertex_dwords())
    }

    /// Vertices the draw takes per group: three per primitive slot.
    pub fn vertices_per_group(&self) -> u32 {
        3 * self.max_primitives
    }

    /// Byte offset in a record of primitive `0`'s per-primitive outputs.
    pub(crate) fn primitive_base(&self) -> u32 {
        4 * self.max_primitives
    }

    /// Byte offset in a record of vertex `0`'s outputs.
    pub(crate) fn vertex_base(&self) -> u32 {
        4 * self.max_primitives * (1 + self.primitive_dwords())
    }

    /// The first dword of the vertex's position (`SV_Position`, four 32-bit
    /// floats) within its outputs; `None` without one.
    pub(crate) fn position_dword(&self) -> Option<u32> {
        let id = self.vertex.iter().position(|e| e.kind == 3 && e.cols == 4 && e.comp == 9 && !e.half)?;
        Some(Self::element_dword(&self.vertex, id))
    }

    /// The first dword of element `id` within its vertex or primitive.
    pub(crate) fn element_dword(elements: &[SigElement], id: usize) -> u32 {
        elements[..id].iter().map(|e| u32::from(e.cols)).sum()
    }

    /// The layout as bytes, for a shader cache ([`MeshLayout::from_bytes`]).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for n in [self.threads, self.max_vertices, self.max_primitives] {
            out.extend(n.to_le_bytes());
        }
        for list in [&self.vertex, &self.primitive] {
            out.extend((list.len() as u32).to_le_bytes());
            for e in list {
                out.extend((e.name.len() as u32).to_le_bytes());
                out.extend(e.name.as_bytes());
                out.extend(e.index.to_le_bytes());
                out.extend([e.kind, e.comp, e.interp, e.col, e.cols, e.usage, u8::from(e.half)]);
                out.extend(e.row.unwrap_or(u32::MAX).to_le_bytes());
            }
        }
        out
    }

    /// The layout [`MeshLayout::to_bytes`] wrote (`None`: not such bytes).
    pub fn from_bytes(mut data: &[u8]) -> Option<Self> {
        fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
            let (head, tail) = data.split_at_checked(n)?;
            *data = tail;
            Some(head)
        }
        fn u32_of(data: &mut &[u8]) -> Option<u32> {
            Some(u32::from_le_bytes(take(data, 4)?.try_into().ok()?))
        }
        let (threads, max_vertices, max_primitives) =
            (u32_of(&mut data)?, u32_of(&mut data)?, u32_of(&mut data)?);
        let mut lists = [Vec::new(), Vec::new()];
        for list in &mut lists {
            let count = u32_of(&mut data)?;
            for _ in 0..count {
                let len = u32_of(&mut data)? as usize;
                let name = String::from_utf8(take(&mut data, len)?.to_vec()).ok()?;
                let index = u32_of(&mut data)?;
                let b = take(&mut data, 7)?;
                let row = u32_of(&mut data)?;
                list.push(SigElement {
                    name,
                    index,
                    kind: b[0],
                    comp: b[1],
                    interp: b[2],
                    row: (row != u32::MAX).then_some(row),
                    col: b[3],
                    cols: b[4],
                    usage: b[5],
                    half: b[6] != 0,
                });
            }
        }
        let [vertex, primitive] = lists;
        data.is_empty().then_some(MeshLayout {
            threads,
            max_vertices,
            max_primitives,
            vertex,
            primitive,
        })
    }
}

/// A mesh program as a compute shader, and where it writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeshFallback {
    /// The compute shader ([`HwStage::Cs`]): the binding scheme of
    /// [`super::translate`] plus the root UAV `u<SLOT_MESH_OUT>`.
    pub cs: HostShader,
    pub layout: MeshLayout,
}

/// Translates the mesh program of a console shader container as the
/// compute shader of the fallback (module notes).
pub fn translate_mesh_compute(container: &[u8]) -> Result<MeshFallback, ShaderError> {
    lower::with_mesh_compute(|| {
        let cs = super::translate(container)?;
        mesh_result(cs)
    })
}

/// [`translate_mesh_compute`] for tools and tests that ran the earlier
/// stages themselves ([`super::emit`]).
pub fn emit_mesh_compute(
    c: &Container,
    native: &crate::native::NativeProgram,
    p: &crate::ir::Program,
    st: &crate::structure::Structured,
    io: &crate::io::Io,
    res: &crate::resource::Resources,
) -> Result<MeshFallback, ShaderError> {
    lower::with_mesh_compute(|| {
        let cs = super::emit(c, native, p, st, io, res)?;
        mesh_result(cs)
    })
}

fn mesh_result(mut cs: HostShader) -> Result<MeshFallback, ShaderError> {
    let layout = lower::take_mesh_layout().ok_or(ShaderError::Unsupported {
        offset: 0,
        what: "a mesh fallback of a program that is not a mesh program",
    })?;
    cs.stage = HwStage::Cs;
    Ok(MeshFallback { cs, layout })
}

/// The vertex shader that draws what the compute shader of `layout`
/// wrote, with outputs that link with the pixel shader `ps` (a DXIL
/// container as [`HostShader::dxil`]; none: a pipeline without one).
///
/// Its output signature is the mesh shader's vertex outputs, register for
/// register, followed by the per-primitive outputs. A per-primitive output
/// the pixel shader reads takes the register and column the pixel shader
/// declares for it; one that would share a register with a vertex output
/// otherwise moves past them.
pub fn mesh_fallback_vs(layout: &MeshLayout, ps: Option<&[u8]>) -> Result<HostShader, ShaderError> {
    let wanted = match ps {
        Some(ps) => {
            let c = Container::parse(ps)?;
            match c.part(FourCC::ISG1) {
                Some(part) => super::signature(part.data)?,
                None => Vec::new(),
            }
        }
        None => Vec::new(),
    };
    let dxil = build_vs(layout, &wanted)?;
    Ok(HostShader {
        stage: HwStage::Vs,
        dxil,
        user_data: Vec::new(),
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        root_srvs: vec![SLOT_MESH_OUT],
        root_uavs: Vec::new(),
        root_indexed_views: Vec::new(),
    })
}

/// Where each output of the vertex shader comes from.
#[derive(Clone, Copy)]
enum Source {
    /// The vertex's outputs, from this dword.
    Vertex(u32),
    /// The primitive's outputs, from this dword.
    Primitive(u32),
    /// The corner's barycentric weights: 1 at its own corner, 0 elsewhere.
    Bary,
    /// Vertex `k` of the primitive: each column from this dword of the
    /// vertex's outputs (none: 0).
    Corner { k: u32, dwords: [Option<u32>; 4] },
}

/// Where the columns `col..col + cols` of vertex register `row` are in a
/// vertex's outputs.
fn vertex_dwords(layout: &MeshLayout, row: u32, col: u8, cols: u8) -> [Option<u32>; 4] {
    let mut out = [None; 4];
    for (c, slot) in out.iter_mut().enumerate().take(usize::from(cols.min(4))) {
        let ch = col + c as u8;
        *slot = layout.vertex.iter().enumerate().find_map(|(id, e)| {
            (e.row == Some(row) && ch >= e.col && ch < e.col + e.cols)
                .then(|| MeshLayout::element_dword(&layout.vertex, id) + u32::from(ch - e.col))
        });
    }
    out
}

/// The outputs standing in for barycentrics that the pixel shader `wanted`
/// reads (`BARY_NAME`, `VERTEX_NAMES`), at its registers.
fn bary_outputs(layout: &MeshLayout, wanted: &[SigElement]) -> Vec<(SigElement, Source)> {
    let mut out = Vec::new();
    for w in wanted {
        if w.row.is_none() {
            continue;
        }
        let mut e = w.clone();
        e.usage = (1 << e.cols) - 1;
        let source = if w.name == BARY_NAME {
            Source::Bary
        } else if let Some(k) = VERTEX_NAMES[1..].iter().position(|n| *n == w.name) {
            let (row, col) = copy_place(w.index);
            let dwords = vertex_dwords(layout, row, col, w.cols);
            Source::Corner { k: k as u32 + 1, dwords }
        } else {
            continue;
        };
        out.push((e, source));
    }
    out
}

/// The vertex shader's outputs: the vertex outputs as they are, then the
/// per-primitive ones (constant) placed as the module notes say.
fn vs_outputs(layout: &MeshLayout, wanted: &[SigElement]) -> Result<Vec<(SigElement, Source)>, ShaderError> {
    let unsupported = |what| ShaderError::Unsupported { offset: 0, what };
    let mut out = Vec::new();
    for (id, e) in layout.vertex.iter().enumerate() {
        if e.row.is_none() {
            return Err(unsupported("a mesh fallback vertex output without a register"));
        }
        let mut e = e.clone();
        e.usage = (1 << e.cols) - 1;
        out.push((e, Source::Vertex(MeshLayout::element_dword(&layout.vertex, id))));
    }
    if !out.iter().any(|(e, _)| e.kind == 3) {
        return Err(unsupported("a mesh fallback without a position"));
    }
    let next_row = |out: &[(SigElement, Source)]| {
        out.iter().filter_map(|(e, _)| e.row).max().map_or(0, |r| r + 1)
    };
    for (id, e) in layout.primitive.iter().enumerate() {
        let mut e = e.clone();
        e.interp = 1;
        e.usage = (1 << e.cols) - 1;
        let at = wanted
            .iter()
            .find(|w| w.name.eq_ignore_ascii_case(&e.name) && w.index == e.index && w.row.is_some());
        if let Some(w) = at {
            e.row = w.row;
            e.col = w.col;
        }
        let clash = out.iter().any(|(o, _)| {
            o.row == e.row && (o.interp != 1 || o.col < e.col + e.cols && e.col < o.col + o.cols)
        });
        if e.row.is_none() || clash {
            e.row = Some(next_row(&out));
            e.col = 0;
        }
        out.push((e, Source::Primitive(MeshLayout::element_dword(&layout.primitive, id))));
    }
    for (e, source) in bary_outputs(layout, wanted) {
        let clash = out.iter().any(|(o, _)| {
            o.row == e.row && o.col < e.col + e.cols && e.col < o.col + o.cols
        });
        if clash {
            return Err(unsupported("a mesh fallback barycentrics input on a used register"));
        }
        out.push((e, source));
    }
    Ok(out)
}

fn build_vs(layout: &MeshLayout, wanted: &[SigElement]) -> Result<Vec<u8>, ShaderError> {
    let outputs = vs_outputs(layout, wanted)?;
    let mut s = Shader::new(false);
    s.inputs = vec![SigElement {
        name: "SV_VertexID".into(),
        index: 0,
        kind: 1,
        comp: 5,
        interp: 0,
        row: Some(0),
        col: 0,
        cols: 1,
        usage: 1,
        half: false,
    }];
    s.outputs = outputs.iter().map(|(e, _)| e.clone()).collect();
    let b = s.entry;
    let i32t = s.t.i32;
    let k = |s: &mut Shader, v: u32| s.m.i32(v);

    // Vertex `id`: corner `id % 3` of primitive `id / 3`, which is slot
    // `prim % max_primitives` of group `prim / max_primitives`.
    let args = [k(&mut s, 0), k(&mut s, 0), s.m.i8(0), s.m.undef(i32t)];
    let id = s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &args);
    let three = k(&mut s, 3);
    let prim = s.m.bin(b, Bin::UDiv, id, three);
    let corner = s.m.bin(b, Bin::URem, id, three);
    let slots = k(&mut s, layout.max_primitives.max(1));
    let group = s.m.bin(b, Bin::UDiv, prim, slots);
    let slot = s.m.bin(b, Bin::URem, prim, slots);
    let record = k(&mut s, layout.group_bytes());
    let base = s.m.bin(b, Bin::Mul, group, record);
    let buffer = s.root_srv_handle(SLOT_MESH_OUT);

    // The primitive's corner indices, and the vertex this corner names.
    let four = k(&mut s, 4);
    let at = s.m.bin(b, Bin::Mul, slot, four);
    let at = s.m.bin(b, Bin::Add, base, at);
    let packed = load(&mut s, buffer, at, 1)[0];
    let bits = k(&mut s, CORNER_BITS);
    let shift = s.m.bin(b, Bin::Mul, corner, bits);
    let vertex = s.m.bin(b, Bin::LShr, packed, shift);
    let mask = k(&mut s, 0x1FF);
    let vertex = s.m.bin(b, Bin::And, vertex, mask);
    let zero = k(&mut s, 0);
    let culled = s.m.cmp(b, pred::EQ, packed, zero);

    let vertex_bytes = k(&mut s, 4 * layout.vertex_dwords());
    let v_at = s.m.bin(b, Bin::Mul, vertex, vertex_bytes);
    let v_base = k(&mut s, layout.vertex_base());
    let v_at = s.m.bin(b, Bin::Add, v_at, v_base);
    let v_at = s.m.bin(b, Bin::Add, base, v_at);
    let prim_bytes = k(&mut s, 4 * layout.primitive_dwords());
    let p_at = s.m.bin(b, Bin::Mul, slot, prim_bytes);
    let p_base = k(&mut s, layout.primitive_base());
    let p_at = s.m.bin(b, Bin::Add, p_at, p_base);
    let p_at = s.m.bin(b, Bin::Add, base, p_at);
    // A culled primitive's corners read the record's first bytes for every
    // output (one cache line for the whole group) instead of a vertex and
    // a primitive each: what they read is not used, the corners go past
    // the far plane below. Most slots of a group the title fills partly
    // are culled ones.
    // With `VICTORY_MESH_CULL=1` only (off until measured).
    let (v_at, p_at) = if super::mesh_cull() {
        (s.m.select(b, culled, base, v_at), s.m.select(b, culled, base, p_at))
    } else {
        (v_at, p_at)
    };

    for (id, (e, source)) in outputs.iter().enumerate() {
        let values = match *source {
            Source::Vertex(d) | Source::Primitive(d) => {
                let from = if matches!(*source, Source::Vertex(_)) { v_at } else { p_at };
                let offset = k(&mut s, 4 * d);
                let at = s.m.bin(b, Bin::Add, from, offset);
                load(&mut s, buffer, at, u32::from(e.cols))
            }
            Source::Bary => (0..u32::from(e.cols))
                .map(|c| {
                    // Column c is the weight of vertex c + 1.
                    let at = k(&mut s, c + 1);
                    let mine = s.m.cmp(b, pred::EQ, corner, at);
                    let (one, nought) = (k(&mut s, 1f32.to_bits()), k(&mut s, 0));
                    s.m.select(b, mine, one, nought)
                })
                .collect(),
            Source::Corner { k: which, dwords } => {
                // Vertex `which` of the primitive, whichever corner this is.
                let shift = k(&mut s, which * CORNER_BITS);
                let other = s.m.bin(b, Bin::LShr, packed, shift);
                let other = s.m.bin(b, Bin::And, other, mask);
                let at = s.m.bin(b, Bin::Mul, other, vertex_bytes);
                let at = s.m.bin(b, Bin::Add, at, v_base);
                let at = s.m.bin(b, Bin::Add, base, at);
                dwords[..usize::from(e.cols.min(4))]
                    .iter()
                    .map(|d| match *d {
                        Some(d) => {
                            let offset = k(&mut s, 4 * d);
                            let at = s.m.bin(b, Bin::Add, at, offset);
                            load(&mut s, buffer, at, 1)[0]
                        }
                        None => k(&mut s, 0),
                    })
                    .collect()
            }
        };
        for (col, &x) in values.iter().enumerate() {
            // A culled primitive: every corner at one point past the far
            // plane (x, y, z = 2 w), so it covers nothing.
            let x = if e.kind == 3 {
                let out = k(&mut s, if col == 3 { 1.0f32 } else { 2.0 }.to_bits());
                s.m.select(b, culled, out, x)
            } else {
                x
            };
            let (name, x) = if e.comp == 9 {
                let f32t = s.t.f32;
                ("storeOutput.f32", s.m.cast(b, Cast::Bitcast, x, f32t))
            } else {
                ("storeOutput.i32", x)
            };
            let args = [k(&mut s, id as u32), k(&mut s, 0), s.m.i8(col as u8), x];
            let void = s.t.void;
            s.op(b, name, Attr::NoUnwind, void, 5, &args);
        }
    }
    s.m.terminate(b, Term::Ret);
    Ok(s.finish())
}

/// `n` (1 to 4) dwords of the raw buffer `h` from byte `at`, as integers.
fn load(s: &mut Shader, h: V, at: V, n: u32) -> Vec<V> {
    let b = s.entry;
    let (res, i32t) = (s.t.res_ret, s.t.i32);
    let iu = s.m.undef(i32t);
    let mask = s.m.i8((1u8 << n) - 1);
    let align = s.m.i32(4);
    let r = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, res, 139, &[h, at, iu, mask, align]);
    (0..n)
        .map(|c| {
            let x = s.m.extract(b, r, c);
            s.m.cast(b, Cast::Bitcast, x, i32t)
        })
        .collect()
}
