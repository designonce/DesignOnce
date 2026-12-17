/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::rc::Rc;

use golf_xt::NodeRef;
use golf_xt::XtFile;

use crate::FaceId;
use crate::topology;

pub(super) type Vector = [f64; 3];

pub(super) fn dot(a: Vector, b: Vector) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

pub(super) struct Face<'a> {
    pub node: u32,
    pub node_id: Option<i64>,
    pub body: Option<u32>,
    pub sense: Option<u8>,
    pub id: FaceId,
    pub surface: Option<NodeRef<'a>>,
    pub fins: Rc<[NodeRef<'a>]>,
    pub shared: bool,
    pub identity: Vec<i32>,
    pub colour: Option<Vector>,
}

impl Face<'_> {
    pub fn surface_text(&self) -> Option<String> {
        let surface = self.surface?;
        match surface.type_name() {
            "PLANE" => Some(Axis::plane(self)?.plane_text()),
            "CYLINDER" => Some(format!(
                "cylinder({}, radius={})",
                Axis::surface(surface)?.text(),
                super::mm(surface.real("radius")?)
            )),
            "CONE" => {
                let slope = surface.real("sin_half_angle")? / surface.real("cos_half_angle")?;
                slope.is_finite().then_some(format!(
                    "cone({}, radius_at_axis_point={}, radial_change_per_axial_mm={})",
                    Axis::surface(surface)?.text(),
                    super::mm(surface.real("radius")?),
                    super::number(slope)
                ))
            }
            "TORUS" => Some(format!(
                "torus({}, major_radius={}, minor_radius={})",
                Axis::surface(surface)?.text(),
                super::mm(surface.real("major_radius")?),
                super::mm(surface.real("minor_radius")?.abs())
            )),
            "SPHERE" => Some(format!(
                "sphere(center={}, radius={})",
                super::vector(surface.vector("centre")?, super::mm),
                super::mm(surface.real("radius")?)
            )),
            _ => None,
        }
    }

    pub fn points(&self) -> impl Iterator<Item = Vector> + '_ {
        self.fins.iter().filter_map(|fin| {
            if let Some(vertex) = fin.target("vertex") {
                return vertex.target("point")?.vector("pvec");
            }
            // A full circular edge can have no vertices. Its centre has the
            // same axial coordinate as every point on the rim.
            let curve = fin.target("edge")?.target("curve")?;
            curve.vector("centre")
        })
    }
}

// Follow each fin once, even if the file contains a broken or cyclic loop.
pub(super) fn by_feature(file: &XtFile) -> BTreeMap<i32, Vec<Face<'_>>> {
    let mut fins = BTreeMap::<_, Vec<_>>::new();
    for fin in file.nodes_named("FIN") {
        if let Some(face) = fin.target("loop").and_then(|l| l.pointer("face")) {
            fins.entry(face).or_default().push(fin);
        }
    }
    let mut faces = BTreeMap::<_, Vec<_>>::new();
    for face in topology::attributes(file).0 {
        // Coplanar faces can merge. Keep each feature in the listing
        // without treating the merged boundary as that feature's extent.
        let owners = face
            .attributes
            .iter()
            .filter(|a| a.name == "FACE_ID_2001")
            .filter_map(|a| Some((a.face_id()?.feature_id, a)))
            .collect::<BTreeMap<_, _>>();
        let colour = ["SDL/TYSA_COLOUR", "SDL/TYSA_COLOUR_2"]
            .into_iter()
            .find_map(|name| {
                face.attribute(name)?.values.iter().find_map(|value| {
                    let crate::AttributeValue::Reals(values) = value else {
                        return None;
                    };
                    let &[r, g, b, ..] = values.as_slice() else {
                        return None;
                    };
                    let rgb = [r, g, b];
                    rgb.iter().all(|v| (0. ..=1.).contains(v)).then_some(rgb)
                })
            });
        let shared = owners.len() > 1;
        let boundary: Rc<[_]> = fins.remove(&face.node).unwrap_or_default().into();
        for (_, attribute) in owners {
            let Some(id) = attribute.face_id() else {
                continue;
            };
            faces.entry(id.feature_id).or_default().push(Face {
                node: face.node,
                colour,
                node_id: face.node_id,
                sense: file.node(face.node).and_then(|n| n.char("sense")),
                body: file
                    .node(face.node)
                    .and_then(|n| n.target("shell")?.target("body").map(|b| b.index())),
                id,
                shared,
                identity: attribute
                    .values
                    .iter()
                    .find_map(|v| match v {
                        crate::AttributeValue::Ints(ints) => Some(ints.clone()),
                        _ => None,
                    })
                    .unwrap_or_default(),
                surface: file.node(face.node).and_then(|n| n.target("surface")),
                fins: boundary.clone(),
            });
        }
    }
    faces
}

pub(super) fn sub(a: Vector, b: Vector) -> Vector {
    std::array::from_fn(|i| a[i] - b[i])
}

// Precision required of unit vectors read from the stored geometry.
pub(super) const UNIT_PRECISION: f64 = 1e-9;

pub(super) fn parallel(a: Vector, b: Vector) -> bool {
    (dot(a, b).abs() - 1.).abs() <= UNIT_PRECISION
}

pub(super) fn cross([a, b, c]: Vector, [x, y, z]: Vector) -> Vector {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}

pub(super) fn length(v: Vector) -> f64 {
    dot(v, v).sqrt()
}

pub(super) fn read_vector(bytes: &[u8], at: usize) -> Option<Vector> {
    use crate::archive::f64_at;
    let v = [
        f64_at(bytes, at)?,
        f64_at(bytes, at + 8)?,
        f64_at(bytes, at + 16)?,
    ];
    v.iter().all(|x| x.is_finite()).then_some(v)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Axis {
    pub origin: Vector,
    pub direction: Vector,
}

impl Axis {
    pub fn surface(s: NodeRef<'_>) -> Option<Self> {
        let origin = match s.type_name() {
            "CYLINDER" | "CONE" => s.vector("pvec")?,
            "TORUS" => s.vector("centre")?,
            "SPUN_SURF" => s.vector("base")?,
            _ => return None,
        };
        Some(Self {
            origin,
            direction: s.vector("axis")?,
        })
    }

    pub fn plane(face: &Face<'_>) -> Option<Self> {
        let s = face.surface?;
        if s.type_name() != "PLANE" {
            return None;
        }
        Some(Self {
            origin: s.vector("pvec")?,
            direction: s.vector("normal")?,
        })
    }

    pub fn plane_text(self) -> String {
        format!(
            "plane(point={}, n={})",
            super::vector(self.origin, super::mm),
            super::vector(self.direction, super::number)
        )
    }

    pub fn same_line(self, other: Self) -> bool {
        parallel(self.direction, other.direction)
            && length(cross(sub(self.origin, other.origin), self.direction))
                <= crate::check::LENGTH_MATCH
    }

    pub fn text(self) -> String {
        format!(
            "axis(point={}, dir={})",
            super::vector(self.origin, super::mm),
            super::vector(self.direction, super::number)
        )
    }
}

pub(super) fn scale(v: Vector, factor: f64) -> Vector {
    v.map(|x| x * factor)
}

pub(super) fn add(a: Vector, b: Vector) -> Vector {
    std::array::from_fn(|i| a[i] + b[i])
}

pub(super) fn unit(v: Vector) -> Option<Vector> {
    let n = length(v);
    (n > crate::check::LENGTH_MATCH && n.is_finite()).then(|| scale(v, n.recip()))
}

pub(super) struct Reference {
    pub end: usize,
    pub axis: Axis,
    pub reverse: Option<bool>,
}

// Component references store two -12345 sentinels followed by flags
// and version fields. The payload starts with a point or parameter bounds.
pub(super) fn selections(bytes: &[u8], version: u32) -> impl Iterator<Item = usize> + '_ {
    let offset = match version {
        ..9000 => 16,
        9000..12000 => 24,
        12000..16000 => 28,
        _ => 32,
    };
    const SENTINEL: [u8; 12] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0, 0, 0, 0];
    bytes
        .windows(SENTINEL.len())
        .enumerate()
        .filter(|(_, b)| *b == SENTINEL)
        .map(move |(i, _)| i + offset)
}

pub(super) fn references(
    bytes: &[u8],
    version: u32,
    plane: bool,
) -> impl Iterator<Item = Reference> + '_ {
    selections(bytes, version).filter_map(move |i| {
        let at = i + if plane { 32 } else { 16 };
        let axis = Axis {
            origin: read_vector(bytes, at)?,
            direction: read_vector(bytes, at + 24)?,
        };
        if (dot(axis.direction, axis.direction) - 1.).abs() > UNIT_PRECISION {
            return None;
        }
        let reverse = match bytes.get(at + 48..at + 50) {
            Some([0, flag @ (0 | 1)]) => Some(*flag == 1),
            _ => None,
        };
        Some(Reference {
            axis,
            reverse,
            end: at + 48,
        })
    })
}
