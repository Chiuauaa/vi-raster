//! Tests of the barycentric stage ([`super::bary_gs`]) that need no
//! device; the pictures against native barycentrics are in
//! `barycentric_tests` (`barycentric_stage_draws_as_native_barycentrics`).

use super::bary_gs::{Source, build, plan};
use super::container::SigElement;
use crate::dxbc::{Container, FourCC};
use super::mesh_fallback::{BARY_NAME, VERTEX_NAMES, copy_index};

fn element(name: &str, index: u32, kind: u8, comp: u8, row: u32, col: u8, cols: u8) -> SigElement {
    SigElement { name: name.into(), index, kind, comp, interp: 0, row: Some(row), col, cols, usage: 0, half: false }
}

/// A position, and a register holding two elements: TEXCOORD0 (xy, float)
/// and TEXCOORD1 (zw, integer).
fn vs_outputs() -> Vec<SigElement> {
    vec![
        element("SV_Position", 0, 3, 9, 0, 0, 4),
        element("TEXCOORD", 0, 0, 9, 1, 0, 2),
        element("TEXCOORD", 1, 0, 5, 1, 2, 2),
    ]
}

/// The pixel shader reads TEXCOORD1 at vertex 1 and TEXCOORD0 at vertex 2,
/// the weights and the primitive id.
fn ps_inputs() -> Vec<SigElement> {
    let mut v = vs_outputs();
    v.push(SigElement { interp: 4, ..element(BARY_NAME, 0, 0, 9, 31, 0, 2) });
    v.push(SigElement { interp: 1, ..element(VERTEX_NAMES[1], copy_index(1, 2), 0, 5, 30, 0, 2) });
    v.push(SigElement { interp: 1, ..element(VERTEX_NAMES[2], copy_index(1, 0), 0, 9, 30, 2, 2) });
    v.push(element("SV_PrimitiveID", 0, 10, 5, 29, 0, 1));
    v
}

/// Every vertex output passes through; the weights, the copies (each
/// column from the element that holds it in the vertex shader) and the
/// primitive id are added at the pixel shader's registers.
#[test]
fn the_stage_adds_weights_copies_and_the_primitive_id() {
    let out = plan(&vs_outputs(), &ps_inputs()).unwrap();
    let sources: Vec<Source> = out.iter().map(|(_, s)| *s).collect();
    assert_eq!(sources[..3], [Source::Pass(0), Source::Pass(1), Source::Pass(2)]);
    assert_eq!(sources[3], Source::Primitive);
    assert_eq!(out[3].0.row, Some(29));
    assert_eq!(sources[4], Source::Bary);
    assert_eq!((out[4].0.row, out[4].0.cols, out[4].0.interp), (Some(31), 2, 4));
    // TEXCOORD1 (element 2, columns 0 and 1) of vertex 1.
    assert_eq!(sources[5], Source::Corner { k: 1, from: [Some((2, 0)), Some((2, 1)), None, None] });
    // TEXCOORD0 (element 1) of vertex 2.
    assert_eq!(sources[6], Source::Corner { k: 2, from: [Some((1, 0)), Some((1, 1)), None, None] });
    assert_eq!(out.len(), 7);
}

/// A copy of a register no vertex output holds reads 0; a pixel shader
/// without stand-ins gets the vertex outputs alone.
#[test]
fn copies_of_unwritten_registers_and_plain_pixel_shaders() {
    let ps = vec![SigElement { interp: 1, ..element(VERTEX_NAMES[1], copy_index(7, 0), 0, 9, 30, 0, 4) }];
    let out = plan(&vs_outputs(), &ps).unwrap();
    assert_eq!(out[3].1, Source::Corner { k: 1, from: [None; 4] });
    let plain = plan(&vs_outputs(), &vs_outputs()).unwrap();
    assert_eq!(plain.len(), 3);
}

/// Refused with a reason: a stand-in on a register a vertex output has,
/// no position, more components than three vertices may carry.
#[test]
fn stages_that_cannot_be_made_are_refused() {
    let clash = vec![element(BARY_NAME, 0, 0, 9, 1, 1, 2)];
    assert!(plan(&vs_outputs(), &clash).is_err());
    assert!(build(vs_outputs()[1..].to_vec(), &ps_inputs()).is_err());
    let mut many = vec![element("SV_Position", 0, 3, 9, 0, 0, 4)];
    many.extend((1..=90).map(|row| element("TEXCOORD", row - 1, 0, 9, row, 0, 4)));
    assert!(build(many, &[]).is_err());
}

/// The stage is a geometry shader of triangles in and three strip
/// vertices out, with the planned outputs; the validator, where there is
/// one, accepts it.
#[test]
fn the_barycentric_stage_is_a_geometry_shader() {
    let gs = build(vs_outputs(), &ps_inputs()).unwrap();
    let c = Container::parse(&gs).unwrap();
    // Program version: geometry (2), shader model 6.6.
    assert_eq!(c.part(FourCC::DXIL).unwrap().data[..4], [0x66, 0, 2, 0]);
    let psv = c.part(FourCC::PSV0).unwrap().data;
    // Triangles in, triangle strips out, stream 0, a position.
    assert_eq!(psv[4..17], [3, 0, 0, 0, 5, 0, 0, 0, 1, 0, 0, 0, 1]);
    // Geometry stage, three vertices, three inputs, seven outputs.
    assert_eq!(psv[28..34], [2, 0, 3, 0, 3, 7]);
    let outs = super::signature(c.part(FourCC::OSG1).unwrap().data).unwrap();
    let names: Vec<&str> = outs.iter().map(|e| e.name.as_str()).collect();
    // By register, as every signature the container writes (copies at row
    // 30 before the weights at 31): stages link by semantic and register.
    assert_eq!(names, ["SV_Position", "TEXCOORD", "TEXCOORD", "SV_PrimitiveID", VERTEX_NAMES[1], VERTEX_NAMES[2], BARY_NAME]);
    if let Ok(mut v) =
        super::validator::Validator::load(super::validator::Validator::default_path().as_deref())
    {
        v.validate(&mut gs.clone()).unwrap();
    }
}
