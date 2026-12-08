/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The base schema `SCH_13006`: every node type the XT Format Reference
//! (October 2006) lists, with the names, types and classes of its transmitted
//! fields.

use std::borrow::Cow;

use crate::schema::FieldDef;
use crate::schema::FieldType;
use crate::schema::NodeDef;

const fn field(name: &'static str, ty: FieldType, class: u16, n_elts: u32) -> FieldDef {
    FieldDef {
        name: Cow::Borrowed(name),
        ty,
        class,
        n_elts,
        transmit: true,
    }
}
const fn u(name: &'static str) -> FieldDef {
    field(name, FieldType::Byte, 0, 0)
}
const fn c(name: &'static str) -> FieldDef {
    field(name, FieldType::Char, 0, 0)
}
const fn l(name: &'static str) -> FieldDef {
    field(name, FieldType::Logical, 0, 0)
}
const fn n(name: &'static str) -> FieldDef {
    field(name, FieldType::Short, 0, 0)
}
const fn d(name: &'static str) -> FieldDef {
    field(name, FieldType::Int, 0, 0)
}
const fn f(name: &'static str) -> FieldDef {
    field(name, FieldType::Real, 0, 0)
}
const fn i(name: &'static str) -> FieldDef {
    field(name, FieldType::Interval, 0, 0)
}
const fn v(name: &'static str) -> FieldDef {
    field(name, FieldType::Vector, 0, 0)
}
const fn p(name: &'static str, class: u16) -> FieldDef {
    field(name, FieldType::Pointer, class, 0)
}

/// A node definition whose fields live in their own static, as a temporary in a static's
/// initializer cannot hold a type with a destructor.
macro_rules! node {
    ($code:expr, $name:expr, $description:expr, $fields:expr $(,)?) => {{
        static FIELDS: &[FieldDef] = $fields;
        NodeDef {
            code: $code,
            name: Cow::Borrowed($name),
            description: Cow::Borrowed($description),
            fields: Cow::Borrowed(FIELDS),
        }
    }};
}

// Node classes, from the reference's "Node Classes".
const GEOMETRY: u16 = 1003;
const PART: u16 = 1005;
const SURFACE: u16 = 1006;
const SURFACE_OWNER: u16 = 1007;
const CURVE: u16 = 1008;
const CURVE_OWNER: u16 = 1010;
const POINT_OWNER: u16 = 1011;
const LIS_BLOCK: u16 = 1012;
const LIST_OWNER: u16 = 1013;
const ATTRIBUTE_OWNER: u16 = 1015;
const GROUP_OWNER: u16 = 1016;
const GROUP_MEMBER: u16 = 1017;
const FIELD_VALUES: u16 = 1018;
const ATTRIB_GROUP: u16 = 1019;
const TRANSFORM_OWNER: u16 = 1023;
const PE_DATA: u16 = 1027;
const PE_INT_GEOM: u16 = 1028;
const SHELL_OR_BODY: u16 = 1029;
const FIELD_NAME: u16 = 1037;

// Node types used as pointer classes.
const ASSEMBLY: u16 = 10;
const INSTANCE: u16 = 11;
const BODY: u16 = 12;
const SHELL: u16 = 13;
const FACE: u16 = 14;
const LOOP: u16 = 15;
const EDGE: u16 = 16;
const FIN: u16 = 17;
const VERTEX: u16 = 18;
const REGION: u16 = 19;
const POINT: u16 = 29;
const CHART: u16 = 40;
const LIMIT: u16 = 41;
const BSPLINE_VERTICES: u16 = 45;
const LIST: u16 = 70;
const POINTER_LIS_BLOCK: u16 = 74;
const ATT_DEF_ID: u16 = 79;
const ATTRIB_DEF: u16 = 80;
const ATTRIBUTE: u16 = 81;
const INT_VALUES: u16 = 82;
const REAL_VALUES: u16 = 83;
const GROUP: u16 = 90;
const MEMBER_OF_GROUP: u16 = 91;
const FIELD_NAMES: u16 = 99;
const TRANSFORM: u16 = 100;
const WORLD: u16 = 101;
const KEY: u16 = 102;
const SURFACE_DATA: u16 = 125;
const NURBS_SURF: u16 = 126;
const KNOT_MULT: u16 = 127;
const KNOT_SET: u16 = 128;
const B_CURVE: u16 = 134;
const CURVE_DATA: u16 = 135;
const NURBS_CURVE: u16 = 136;
const GEOMETRIC_OWNER: u16 = 141;
const HELIX_CU_FORM: u16 = 184;

macro_rules! curve {
    ($($extra:expr),* $(,)?) => {
        &[
            d("node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            p("owner", CURVE_OWNER),
            p("next", CURVE),
            p("previous", CURVE),
            p("geometric_owner", GEOMETRIC_OWNER),
            c("sense"),
            $($extra),*
        ]
    };
}

macro_rules! surface {
    ($($extra:expr),* $(,)?) => {
        &[
            d("node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            p("owner", SURFACE_OWNER),
            p("next", SURFACE),
            p("previous", SURFACE),
            p("geometric_owner", GEOMETRIC_OWNER),
            c("sense"),
            $($extra),*
        ]
    };
}

/// Every node type of `SCH_13006`, by increasing code.
pub static SCH_13006: &[NodeDef] = &[
    node!(
        10,
        "ASSEMBLY",
        "Assembly",
        &[
            d("highest_node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            p("attribute_chains", LIST),
            p("list", LIST),
            p("surface", SURFACE),
            p("curve", CURVE),
            p("point", POINT),
            p("key", KEY),
            f("res_size"),
            f("res_linear"),
            p("ref_instance", INSTANCE),
            p("next", ASSEMBLY),
            p("previous", ASSEMBLY),
            u("state"),
            p("owner", WORLD),
            u("type"),
            p("sub_instance", INSTANCE),
        ],
    ),
    node!(
        11,
        "INSTANCE",
        "Instance",
        &[
            d("node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            u("type"),
            p("part", PART),
            p("transform", TRANSFORM),
            p("assembly", ASSEMBLY),
            p("next_in_part", INSTANCE),
            p("prev_in_part", INSTANCE),
            p("next_of_part", INSTANCE),
            p("prev_of_part", INSTANCE),
        ],
    ),
    node!(
        12,
        "BODY",
        "Body",
        &[
            d("highest_node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            p("attribute_chains", LIST),
            p("surface", SURFACE),
            p("curve", CURVE),
            p("point", POINT),
            p("key", KEY),
            f("res_size"),
            f("res_linear"),
            p("ref_instance", INSTANCE),
            p("next", BODY),
            p("previous", BODY),
            u("state"),
            p("owner", WORLD),
            u("body_type"),
            // In the reference's field table but not its C struct; every file has it.
            u("nom_geom_state"),
            p("shell", SHELL),
            p("boundary_surface", SURFACE),
            p("boundary_curve", CURVE),
            p("boundary_point", POINT),
            p("region", REGION),
            p("edge", EDGE),
            p("vertex", VERTEX),
        ],
    ),
    node!(
        13,
        "SHELL",
        "Shell",
        &[
            d("node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            p("body", BODY),
            p("next", SHELL),
            p("face", FACE),
            p("edge", EDGE),
            p("vertex", VERTEX),
            p("region", REGION),
            p("front_face", FACE),
        ],
    ),
    node!(
        14,
        "FACE",
        "Face",
        &[
            d("node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            f("tolerance"),
            p("next", FACE),
            p("previous", FACE),
            p("loop", LOOP),
            p("shell", SHELL),
            p("surface", SURFACE),
            c("sense"),
            p("next_on_surface", FACE),
            p("previous_on_surface", FACE),
            p("next_front", FACE),
            p("previous_front", FACE),
            p("front_shell", SHELL),
        ],
    ),
    node!(
        15,
        "LOOP",
        "Loop",
        &[
            d("node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            p("fin", FIN),
            p("face", FACE),
            p("next", LOOP),
        ],
    ),
    node!(
        16,
        "EDGE",
        "Edge",
        &[
            d("node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            f("tolerance"),
            p("fin", FIN),
            p("previous", EDGE),
            p("next", EDGE),
            p("curve", CURVE),
            p("next_on_curve", EDGE),
            p("previous_on_curve", EDGE),
            p("owner", SHELL_OR_BODY),
        ],
    ),
    node!(
        17,
        "FIN",
        "Fin",
        &[
            p("attributes_groups", ATTRIB_GROUP),
            p("loop", LOOP),
            p("forward", FIN),
            p("backward", FIN),
            p("vertex", VERTEX),
            p("other", FIN),
            p("edge", EDGE),
            p("curve", CURVE),
            p("next_at_vx", FIN),
            c("sense"),
        ],
    ),
    node!(
        18,
        "VERTEX",
        "Vertex",
        &[
            d("node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            p("fin", FIN),
            p("previous", VERTEX),
            p("next", VERTEX),
            p("point", POINT),
            f("tolerance"),
            p("owner", SHELL_OR_BODY),
        ],
    ),
    node!(
        19,
        "REGION",
        "Region",
        &[
            d("node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            p("body", BODY),
            p("next", REGION),
            p("previous", REGION),
            p("shell", SHELL),
            c("type"),
        ],
    ),
    node!(
        29,
        "POINT",
        "Point",
        &[
            d("node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            p("owner", POINT_OWNER),
            p("next", POINT),
            p("previous", POINT),
            v("pvec"),
        ],
    ),
    node!(
        30,
        "LINE",
        "Straight line",
        curve![v("pvec"), v("direction")]
    ),
    node!(
        31,
        "CIRCLE",
        "Circle",
        curve![v("centre"), v("normal"), v("x_axis"), f("radius")],
    ),
    // The reference's ELLIPSE struct leaves out `sense`, which all curves share.
    node!(
        32,
        "ELLIPSE",
        "Ellipse",
        curve![
            v("centre"),
            v("normal"),
            v("x_axis"),
            f("major_radius"),
            f("minor_radius"),
        ],
    ),
    node!(
        38,
        "INTERSECTION",
        "Intersection",
        curve![
            field("surface", FieldType::Pointer, SURFACE, 2),
            p("chart", CHART),
            p("start", LIMIT),
            p("end", LIMIT),
        ],
    ),
    node!(
        40,
        "CHART",
        "Chart",
        &[
            f("base_parameter"),
            f("base_scale"),
            d("chart_count"),
            f("chordal_error"),
            f("angular_error"),
            field("parameter_error", FieldType::Real, 0, 2),
            field("hvec", FieldType::Hvec, 0, 1),
        ],
    ),
    node!(
        41,
        "LIMIT",
        "Limit",
        &[c("type"), field("hvec", FieldType::Hvec, 0, 1)],
    ),
    node!(
        45,
        "BSPLINE_VERTICES",
        "B-spline vertices",
        &[field("vertices", FieldType::Real, 0, 1)],
    ),
    node!(
        50,
        "PLANE",
        "Plane",
        surface![v("pvec"), v("normal"), v("x_axis")]
    ),
    node!(
        51,
        "CYLINDER",
        "Cylinder",
        surface![v("pvec"), v("axis"), f("radius"), v("x_axis")],
    ),
    node!(
        52,
        "CONE",
        "Cone",
        surface![
            v("pvec"),
            v("axis"),
            f("radius"),
            f("sin_half_angle"),
            f("cos_half_angle"),
            v("x_axis"),
        ],
    ),
    node!(
        53,
        "SPHERE",
        "Sphere",
        surface![v("centre"), f("radius"), v("axis"), v("x_axis")],
    ),
    node!(
        54,
        "TORUS",
        "Torus",
        surface![
            v("centre"),
            v("axis"),
            f("major_radius"),
            f("minor_radius"),
            v("x_axis"),
        ],
    ),
    node!(
        56,
        "BLENDED_EDGE",
        "Blended edge",
        surface![
            c("blend_type"),
            field("surface", FieldType::Pointer, SURFACE, 2),
            p("spine", CURVE),
            field("range", FieldType::Real, 0, 2),
            field("thumb_weight", FieldType::Real, 0, 2),
            field("boundary", FieldType::Pointer, SURFACE, 2),
            p("start", LIMIT),
            p("end", LIMIT),
        ],
    ),
    node!(
        59,
        "BLEND_BOUND",
        "Blend boundary",
        surface![n("boundary"), p("blend", SURFACE)],
    ),
    node!(
        60,
        "OFFSET_SURF",
        "Offset surface",
        surface![
            c("check"),
            l("true_offset"),
            p("surface", SURFACE),
            f("offset"),
            f("scale"),
        ],
    ),
    node!(
        67,
        "SWEPT_SURF",
        "Swept surface",
        surface![p("section", CURVE), v("sweep"), f("scale")],
    ),
    node!(
        68,
        "SPUN_SURF",
        "Spun surface",
        surface![
            p("profile", CURVE),
            v("base"),
            v("axis"),
            v("start"),
            v("end"),
            f("start_param"),
            f("end_param"),
            v("x_axis"),
            f("scale"),
        ],
    ),
    node!(
        70,
        "LIST",
        "List Header",
        &[
            d("node_id"),
            p("owner", LIST_OWNER),
            p("next", LIST),
            p("previous", LIST),
            d("list_type"),
            d("list_length"),
            d("block_length"),
            d("size_of_entry"),
            p("list_block", LIS_BLOCK),
            p("finger_block", LIS_BLOCK),
            d("finger_index"),
            l("notransmit"),
        ],
    ),
    node!(
        74,
        "POINTER_LIS_BLOCK",
        "Pointer List",
        &[
            d("n_entries"),
            p("next_block", POINTER_LIS_BLOCK),
            field("entries", FieldType::Pointer, 0, 1),
        ],
    ),
    node!(
        79,
        "ATT_DEF_ID",
        "name field type for attrib def",
        &[field("string", FieldType::Char, 0, 1)],
    ),
    node!(
        80,
        "ATTRIB_DEF",
        "attribute definition",
        &[
            p("next", ATTRIB_DEF),
            p("identifier", ATT_DEF_ID),
            d("type_id"),
            field("actions", FieldType::Byte, 0, 8),
            p("field_names", FIELD_NAMES),
            field("legal_owners", FieldType::Logical, 0, 14),
            field("fields", FieldType::Byte, 0, 1),
        ],
    ),
    node!(
        81,
        "ATTRIBUTE",
        "Attribute",
        &[
            d("node_id"),
            p("definition", ATTRIB_DEF),
            p("owner", ATTRIBUTE_OWNER),
            p("next", ATTRIB_GROUP),
            p("previous", ATTRIB_GROUP),
            p("next_of_type", ATTRIBUTE),
            p("previous_of_type", ATTRIBUTE),
            field("fields", FieldType::Pointer, FIELD_VALUES, 1),
        ],
    ),
    node!(
        82,
        "INT_VALUES",
        "Int values",
        &[field("values", FieldType::Int, 0, 1)],
    ),
    node!(
        83,
        "REAL_VALUES",
        "Real values",
        &[field("values", FieldType::Real, 0, 1)],
    ),
    node!(
        84,
        "CHAR_VALUES",
        "Character values",
        &[field("values", FieldType::Char, 0, 1)],
    ),
    node!(
        85,
        "POINT_VALUES",
        "Point values",
        &[field("values", FieldType::Vector, 0, 1)],
    ),
    node!(
        86,
        "VECTOR_VALUES",
        "Vector values",
        &[field("values", FieldType::Vector, 0, 1)],
    ),
    node!(
        87,
        "AXIS_VALUES",
        "Axis values",
        &[field("values", FieldType::Vector, 0, 1)],
    ),
    node!(
        88,
        "TAG_VALUES",
        "Tag values",
        &[field("values", FieldType::Tag, 0, 1)],
    ),
    node!(
        89,
        "DIRECTION_VALUES",
        "Direction values",
        &[field("values", FieldType::Vector, 0, 1)],
    ),
    node!(
        90,
        "GROUP",
        "Group",
        &[
            d("node_id"),
            p("attributes_groups", ATTRIB_GROUP),
            p("owner", GROUP_OWNER),
            p("next", ATTRIB_GROUP),
            p("previous", ATTRIB_GROUP),
            u("type"),
            p("first_member", MEMBER_OF_GROUP),
        ],
    ),
    node!(
        91,
        "MEMBER_OF_GROUP",
        "Member of group",
        &[
            d("dummy_node_id"),
            p("owning_group", GROUP),
            p("owner", GROUP_MEMBER),
            p("next", ATTRIB_GROUP),
            p("previous", ATTRIB_GROUP),
            p("next_member", MEMBER_OF_GROUP),
            p("previous_member", MEMBER_OF_GROUP),
        ],
    ),
    node!(
        98,
        "UNICODE_VALUES",
        "Unicode character values",
        &[field("values", FieldType::Unicode, 0, 1)],
    ),
    node!(
        99,
        "FIELD_NAMES",
        "attribute field name",
        &[field("names", FieldType::Pointer, FIELD_NAME, 1)],
    ),
    node!(
        100,
        "TRANSFORM",
        "Transformation",
        &[
            d("node_id"),
            p("owner", TRANSFORM_OWNER),
            p("next", TRANSFORM),
            p("previous", TRANSFORM),
            field("rotation_matrix", FieldType::Real, 0, 9),
            v("translation_vector"),
            f("scale"),
            // The reference's field table says byte, its C struct `$d`.
            d("flag"),
            v("perspective_vector"),
        ],
    ),
    node!(
        101,
        "WORLD",
        "World",
        &[
            p("assembly", ASSEMBLY),
            p("attribute", ATTRIBUTE),
            p("body", BODY),
            p("transform", TRANSFORM),
            p("surface", SURFACE),
            p("curve", CURVE),
            p("point", POINT),
            l("alive"),
            p("attrib_def", ATTRIB_DEF),
            d("highest_id"),
            d("current_id"),
        ],
    ),
    node!(102, "KEY", "Key", &[field("string", FieldType::Char, 0, 1)],),
    node!(
        120,
        "PE_SURF",
        "PE_surface",
        surface![
            c("type"),
            p("data", PE_DATA),
            p("tf", TRANSFORM),
            field("internal_geom", FieldType::Pointer, PE_INT_GEOM, 1),
        ],
    ),
    node!(
        121,
        "INT_PE_DATA",
        "int_PE_data",
        &[
            d("geom_type"),
            p("real_array", REAL_VALUES),
            p("int_array", INT_VALUES),
        ],
    ),
    node!(
        122,
        "EXT_PE_DATA",
        "ext_PE_data",
        &[
            p("key", KEY),
            p("real_array", REAL_VALUES),
            p("int_array", INT_VALUES),
        ],
    ),
    node!(
        124,
        "B_SURFACE",
        "B surface",
        surface![p("nurbs", NURBS_SURF), p("data", SURFACE_DATA)],
    ),
    node!(
        125,
        "SURFACE_DATA",
        "auxiliary surface data",
        &[
            i("original_uint"),
            i("original_vint"),
            i("extended_uint"),
            i("extended_vint"),
            u("self_int"),
            c("original_u_start"),
            c("original_u_end"),
            c("original_v_start"),
            c("original_v_end"),
            c("extended_u_start"),
            c("extended_u_end"),
            c("extended_v_start"),
            c("extended_v_end"),
            c("analytic_form_type"),
            c("swept_form_type"),
            c("spun_form_type"),
            c("blend_form_type"),
            p("analytic_form", 0),
            p("swept_form", 0),
            p("spun_form", 0),
            p("blend_form", 0),
        ],
    ),
    node!(
        126,
        "NURBS_SURF",
        "NURBS surface",
        &[
            l("u_periodic"),
            l("v_periodic"),
            n("u_degree"),
            n("v_degree"),
            d("n_u_vertices"),
            d("n_v_vertices"),
            u("u_knot_type"),
            u("v_knot_type"),
            d("n_u_knots"),
            d("n_v_knots"),
            l("rational"),
            l("u_closed"),
            l("v_closed"),
            u("surface_form"),
            n("vertex_dim"),
            p("bspline_vertices", BSPLINE_VERTICES),
            p("u_knot_mult", KNOT_MULT),
            p("v_knot_mult", KNOT_MULT),
            p("u_knots", KNOT_SET),
            p("v_knots", KNOT_SET),
        ],
    ),
    node!(
        127,
        "KNOT_MULT",
        "Knot multiplicities",
        &[field("mult", FieldType::Short, 0, 1)],
    ),
    node!(
        128,
        "KNOT_SET",
        "Knot set",
        &[field("knots", FieldType::Real, 0, 1)],
    ),
    node!(
        130,
        "PE_CURVE",
        "PE_curve",
        curve![
            c("type"),
            p("data", PE_DATA),
            p("tf", TRANSFORM),
            field("internal_geom", FieldType::Pointer, PE_INT_GEOM, 1),
        ],
    ),
    node!(
        133,
        "TRIMMED_CURVE",
        "Trimmed Curve",
        curve![
            p("basis_curve", CURVE),
            v("point_1"),
            v("point_2"),
            f("parm_1"),
            f("parm_2"),
        ],
    ),
    node!(
        134,
        "B_CURVE",
        "B curve",
        curve![p("nurbs", NURBS_CURVE), p("data", CURVE_DATA)],
    ),
    node!(
        135,
        "CURVE_DATA",
        "curve_data",
        &[u("self_int"), p("analytic_form", HELIX_CU_FORM)],
    ),
    node!(
        136,
        "NURBS_CURVE",
        "NURBS curve",
        &[
            n("degree"),
            d("n_vertices"),
            n("vertex_dim"),
            d("n_knots"),
            u("knot_type"),
            l("periodic"),
            l("closed"),
            l("rational"),
            u("curve_form"),
            p("bspline_vertices", BSPLINE_VERTICES),
            p("knot_mult", KNOT_MULT),
            p("knots", KNOT_SET),
        ],
    ),
    node!(
        137,
        "SP_CURVE",
        "SP curve",
        curve![
            p("surface", SURFACE),
            p("b_curve", B_CURVE),
            p("original", CURVE),
            f("tolerance_to_original"),
        ],
    ),
    node!(
        141,
        "GEOMETRIC_OWNER",
        "geometric owner of geometry",
        &[
            p("owner", GEOMETRY),
            p("next", GEOMETRIC_OWNER),
            p("previous", GEOMETRIC_OWNER),
            p("shared_geometry", GEOMETRY),
        ],
    ),
    node!(
        163,
        "HELIX_SU_FORM",
        "helical surface form",
        &[
            v("axis_pt"),
            v("axis_dir"),
            c("hand"),
            i("turns"),
            f("pitch"),
            f("gap"),
            f("tol"),
        ],
    ),
    node!(
        184,
        "HELIX_CU_FORM",
        "helical curve form",
        &[
            v("axis_pt"),
            v("axis_dir"),
            v("point"),
            c("hand"),
            i("turns"),
            f("pitch"),
            f("tol"),
        ],
    ),
];

/// The base schema's definition of a node type.
pub fn base_def(code: u16) -> Option<&'static NodeDef> {
    SCH_13006
        .binary_search_by_key(&code, |def| def.code)
        .ok()
        .and_then(|at| SCH_13006.get(at))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::schema::Count;
    use crate::schema::class_members;

    /// The codes in the reference's "Node Types" table.
    const NODE_TYPES: [u16; 65] = [
        10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 29, 30, 31, 32, 38, 40, 41, 45, 50, 51, 52, 53, 54,
        56, 59, 60, 67, 68, 70, 74, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 98, 99,
        100, 101, 102, 120, 121, 122, 124, 125, 126, 127, 128, 130, 133, 134, 135, 136, 137, 141,
        163, 184,
    ];
    /// The codes in the reference's "Node Classes" table.
    const NODE_CLASSES: [u16; 19] = [
        1003, 1005, 1006, 1007, 1008, 1010, 1011, 1012, 1013, 1015, 1016, 1017, 1018, 1019, 1023,
        1027, 1028, 1029, 1037,
    ];

    #[test]
    fn the_table_has_each_node_type_of_the_reference_once_in_order() {
        let codes: Vec<u16> = SCH_13006.iter().map(|def| def.code).collect();
        assert_eq!(codes, NODE_TYPES);
        let names: HashSet<&str> = SCH_13006.iter().map(|def| def.name.as_ref()).collect();
        assert_eq!(names.len(), SCH_13006.len(), "node type names are unique");
    }

    #[test]
    fn fields_are_consistent() {
        for def in SCH_13006 {
            let names: HashSet<&str> = def.fields.iter().map(|f| f.name.as_ref()).collect();
            assert_eq!(
                names.len(),
                def.fields.len(),
                "{}: field names are unique",
                def.name
            );
            let variable: Vec<usize> = (0..def.fields.len())
                .filter(|&at| def.fields[at].count() == Count::Variable)
                .collect();
            assert!(
                variable.is_empty() || variable == [def.fields.len() - 1],
                "{}: only the last field is variable length",
                def.name
            );
            for field in def.fields.iter() {
                assert!(field.transmit, "{}.{} is transmitted", def.name, field.name);
                match field.ty {
                    FieldType::Pointer => assert!(
                        field.class == 0
                            || NODE_TYPES.contains(&field.class)
                            || NODE_CLASSES.contains(&field.class),
                        "{}.{}: class {} is a node type or class",
                        def.name,
                        field.name,
                        field.class
                    ),
                    _ => assert_eq!(
                        field.class, 0,
                        "{}.{} is not a pointer",
                        def.name, field.name
                    ),
                }
            }
        }
    }

    #[test]
    fn every_class_has_members_of_the_table() {
        for class in NODE_CLASSES {
            let members = class_members(class).unwrap_or_default();
            assert!(!members.is_empty(), "class {class} has members");
            for member in members {
                assert!(
                    NODE_TYPES.contains(member),
                    "class {class}: {member} is a node type"
                );
            }
            let unique: HashSet<&u16> = members.iter().collect();
            assert_eq!(
                unique.len(),
                members.len(),
                "class {class} lists each member once"
            );
        }
    }

    #[test]
    fn field_counts_match_the_reference() {
        // BODY with nom_geom_state, the reference's POINT example, and a variable-length node.
        let count = |code| base_def(code).map(|def| def.fields.len());
        assert_eq!(count(12), Some(23));
        assert_eq!(count(29), Some(6));
        assert_eq!(count(81), Some(8));
        assert_eq!(base_def(83).map(NodeDef::is_variable), Some(true));
        assert_eq!(base_def(1), None);
    }
}
