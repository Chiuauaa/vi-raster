//! The geometry shader that stands in for barycentrics in an ordinary
//! vertex/pixel pipeline on a host without them (NVIDIA Pascal under
//! vkd3d-proton: `BarycentricsSupported` false, every pixel shader using
//! `SV_Barycentrics` or `GetAttributeAtVertex` refused).
//!
//! Such a pixel shader is translated with stand-ins
//! ([`super::translate_with_vertex_copies`]): it reads its barycentric
//! weights from [`BARY_NAME`] (two floats, the weights of vertices 1 and
//! 2, interpolated with the console's mode) and vertices 1 and 2 of what it
//! reads per vertex from constant copies ([`VERTEX_NAMES`], index
//! [`super::mesh_fallback::copy_index`] of the copied register and first
//! column); vertex 0 is the constant element itself, the provoking vertex.
//! The mesh fallback's vertex shader writes those for its own draws; here
//! nothing does, so this stage sits between the title's vertex shader and
//! that pixel shader. Per triangle it emits the three vertices in the order
//! it receives them, with:
//!
//! * every vertex shader output as it is, register for register;
//! * the weights one-hot: (0, 0), (1, 0), (0, 1) at vertices 0, 1, 2, so
//!   the host's interpolation of the pixel shader's mode (perspective or
//!   not, centroid, sample) makes the weights;
//! * the copies: the same value at all three vertices, that of vertex 1 or
//!   2 of the vertex shader output holding that register and column (0
//!   where no output holds it);
//! * the primitive id when the pixel shader declares one and the vertex
//!   shader does not write it (the host hands it to the geometry stage).
//!
//! Only the pixel shader's own stand-ins are added: their number is what it
//! reads per vertex, not a copy of every input (pixel shaders whose inputs
//! filled all 31 locations with copies killed NVIDIA's compiler, run of
//! 2026-11-27).
//!
//! shortcut: vertex 0, 1 and 2 are the order the host hands the triangle
//! to the geometry stage. That this is the order of native
//! `GetAttributeAtVertex` (for strips too) is checked against WARP, which
//! has barycentrics, in `bary_gs_tests`; not measured on the console.

use super::bitcode::{Attr, Cast, Term, V};
use super::container::SigElement;
use super::mesh_fallback::{BARY_NAME, VERTEX_NAMES, copy_place};
use super::shader::{Geometry, Shader};
use crate::ShaderError;
use crate::dxbc::{Container, FourCC};

/// Vertices emitted per triangle.
const VERTICES: u32 = 3;

/// The scalars a geometry shader may emit per invocation (vertices times
/// output components).
const MAX_SCALARS: u32 = 1024;

/// Whether the translated pixel shader `ps` (DXIL) reads barycentric
/// stand-ins ([`BARY_NAME`] or [`VERTEX_NAMES`]), which an ordinary
/// vertex/pixel pipeline needs [`bary_gs`] for.
pub fn reads_bary_stand_ins(ps: &[u8]) -> bool {
    match inputs_of(ps) {
        Ok(inputs) => inputs.iter().any(is_stand_in),
        Err(_) => false,
    }
}

fn is_stand_in(e: &SigElement) -> bool {
    e.name == BARY_NAME || VERTEX_NAMES.contains(&e.name.as_str())
}

fn inputs_of(ps: &[u8]) -> Result<Vec<SigElement>, ShaderError> {
    let c = Container::parse(ps)?;
    match c.part(FourCC::ISG1) {
        Some(part) => super::signature(part.data),
        None => Ok(Vec::new()),
    }
}

/// The geometry shader (a DXIL container) between the translated vertex
/// shader `vs` and the pixel shader `ps` translated with vertex copies
/// (both as [`super::HostShader::dxil`]); see the module notes. It binds
/// nothing.
pub fn bary_gs(vs: &[u8], ps: &[u8]) -> Result<Vec<u8>, ShaderError> {
    let c = Container::parse(vs)?;
    let outputs = match c.part(FourCC::OSG1) {
        Some(part) => super::signature(part.data)?,
        None => Vec::new(),
    };
    build(outputs, &inputs_of(ps)?)
}

/// Where each output of the stage comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Source {
    /// Input element `id`, per vertex.
    Pass(usize),
    /// The one-hot weights of vertices 1 and 2.
    Bary,
    /// Vertex `k` of the triangle, per column: input element and its
    /// column (none: 0).
    Corner { k: u8, from: [Option<(usize, u8)>; 4] },
    /// The primitive id.
    Primitive,
}

/// The stage's outputs: the vertex shader's, then the primitive id, then
/// the pixel shader's stand-ins at its registers.
pub(super) fn plan(
    inputs: &[SigElement],
    ps_inputs: &[SigElement],
) -> Result<Vec<(SigElement, Source)>, ShaderError> {
    let unsupported = |what| ShaderError::Unsupported { offset: 0, what };
    let mut out: Vec<(SigElement, Source)> =
        inputs.iter().enumerate().map(|(id, e)| (e.clone(), Source::Pass(id))).collect();
    let overlaps = |out: &[(SigElement, Source)], e: &SigElement| {
        out.iter().any(|(o, _)| o.row == e.row && o.col < e.col + e.cols && e.col < o.col + o.cols)
    };
    let wanted_id = ps_inputs
        .iter()
        .find(|e| e.kind == 10 && e.row.is_some())
        .filter(|_| !inputs.iter().any(|o| o.kind == 10));
    if let Some(e) = wanted_id {
        // Alone in its columns, and in a row of constant elements.
        let clash = inputs.iter().any(|o| {
            let overlap = o.col < e.col + e.cols && e.col < o.col + o.cols;
            o.row == e.row && (o.interp != 1 || overlap)
        });
        if clash {
            return Err(unsupported("a barycentric stage whose primitive id shares a register with a vertex output"));
        }
        out.push((SigElement { interp: 1, usage: (1 << e.cols) - 1, ..e.clone() }, Source::Primitive));
    }
    for w in ps_inputs.iter().filter(|w| w.row.is_some()) {
        let source = if w.name == BARY_NAME {
            Source::Bary
        } else if let Some(k) = VERTEX_NAMES[1..].iter().position(|n| *n == w.name) {
            let (row, col) = copy_place(w.index);
            let mut from = [None; 4];
            for (c, slot) in from.iter_mut().enumerate().take(usize::from(w.cols.min(4))) {
                let ch = col + c as u8;
                *slot = inputs.iter().position(|e| e.row == Some(row) && ch >= e.col && ch < e.col + e.cols)
                    .map(|id| (id, ch - inputs[id].col));
            }
            Source::Corner { k: k as u8 + 1, from }
        } else {
            continue;
        };
        let e = SigElement { usage: (1 << w.cols) - 1, ..w.clone() };
        if overlaps(&out, &e) {
            return Err(unsupported("a barycentric stand-in on a register a vertex output has"));
        }
        out.push((e, source));
    }
    let scalars: u32 = out.iter().map(|(e, _)| u32::from(e.cols)).sum();
    if scalars * VERTICES > MAX_SCALARS {
        return Err(unsupported("a barycentric stage with more output components than a geometry shader emits"));
    }
    Ok(out)
}

/// [`bary_gs`] from the vertex shader's outputs and the pixel shader's
/// inputs.
pub(super) fn build(mut inputs: Vec<SigElement>, ps_inputs: &[SigElement]) -> Result<Vec<u8>, ShaderError> {
    let unsupported = |what| ShaderError::Unsupported { offset: 0, what };
    if inputs.iter().any(|e| e.row.is_none()) {
        return Err(unsupported("a barycentric stage input without a register"));
    }
    if !inputs.iter().any(|e| e.kind == 3) {
        return Err(unsupported("a barycentric stage without a position"));
    }
    for e in &mut inputs {
        // Interpolation as `emit_program` declares a vertex shader's
        // outputs; a geometry shader's inputs carry the same modes.
        e.interp = match (e.kind, e.comp) {
            (3, _) => 4,
            (0 | 6 | 7, 9) => 2,
            (0, _) => 1,
            _ => 0,
        };
        e.usage = (1 << e.cols) - 1;
    }
    let outputs = plan(&inputs, ps_inputs)?;
    let mut s = Shader::new(false);
    s.geometry = Some(Geometry { max_vertices: VERTICES });
    s.inputs = inputs;
    s.outputs = outputs.iter().map(|(e, _)| e.clone()).collect();
    let b = s.entry;

    // Every input of the three vertices: [element][column][vertex].
    let mut corners: Vec<Vec<[V; 3]>> = Vec::new();
    for id in 0..s.inputs.len() {
        let columns = (0..s.inputs[id].cols).map(|col| [0, 1, 2].map(|v| load(&mut s, id, col, v))).collect();
        corners.push(columns);
    }
    let primitive = outputs
        .iter()
        .any(|(_, src)| *src == Source::Primitive)
        .then(|| s.op(b, "primitiveID.i32", Attr::ReadNone, s.t.i32, 108, &[]));
    let stream = s.m.i8(0);
    for vertex in 0..VERTICES as usize {
        for (id, (e, source)) in outputs.iter().enumerate() {
            let float = e.comp == 9;
            for col in 0..e.cols {
                let c = usize::from(col);
                let x = match *source {
                    Source::Pass(i) => corners[i][c][vertex],
                    Source::Bary => {
                        let one = usize::from(col) + 1 == vertex;
                        let bits = if one { 1f32.to_bits() } else { 0 };
                        if float { s.m.f32(bits) } else { s.m.i32(bits) }
                    }
                    Source::Corner { k, from } => match from[c] {
                        Some((i, ic)) => {
                            let x = corners[i][usize::from(ic)][usize::from(k)];
                            let from_float = s.inputs[i].comp == 9;
                            retype(&mut s, x, from_float, float)
                        }
                        None if float => s.m.f32(0),
                        None => s.m.i32(0),
                    },
                    Source::Primitive => primitive.expect("primitive id loaded"),
                };
                let name = if float { "storeOutput.f32" } else { "storeOutput.i32" };
                let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), x];
                s.op(b, name, Attr::NoUnwind, s.t.void, 5, &args);
            }
        }
        s.op(b, "emitStream", Attr::NoUnwind, s.t.void, 97, &[stream]);
    }
    s.op(b, "cutStream", Attr::NoUnwind, s.t.void, 98, &[stream]);
    s.m.terminate(b, Term::Ret);
    Ok(s.finish())
}

/// Column `col` of input `id` at vertex `vertex` of the triangle.
fn load(s: &mut Shader, id: usize, col: u8, vertex: u32) -> V {
    let (name, ty) = if s.inputs[id].comp == 9 { ("loadInput.f32", s.t.f32) } else { ("loadInput.i32", s.t.i32) };
    let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), s.m.i32(vertex)];
    let entry = s.entry;
    s.op(entry, name, Attr::ReadNone, ty, 4, &args)
}

/// `x` (a float if `from_float`) as the bits of the other type if the
/// output's differs.
fn retype(s: &mut Shader, x: V, from_float: bool, to_float: bool) -> V {
    let entry = s.entry;
    match (from_float, to_float) {
        (true, false) => s.m.cast(entry, Cast::Bitcast, x, s.t.i32),
        (false, true) => s.m.cast(entry, Cast::Bitcast, x, s.t.f32),
        _ => x,
    }
}
