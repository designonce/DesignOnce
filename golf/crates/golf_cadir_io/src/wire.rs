/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The subset of CADIR 11 consumed by Golf. Serde skips native records and historical states.

use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::IgnoredAny;
use serde::de::SeqAccess;
use serde::de::Visitor;

// Bound record allocation even for highly repetitive inputs. The boiler assembly has
// 3,878 coedges in an 8 MB dump. Allow for about 64 times as many in denser files.
pub fn rows<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<T>, D::Error> {
    struct Rows<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Rows<T> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a CADIR array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let mut result = Vec::new();
            while let Some(row) = seq.next_element()? {
                if result.len() == 250_000 {
                    return Err(serde::de::Error::custom(
                        "CADIR array exceeds 250000 entries",
                    ));
                }
                result.push(row);
            }
            Ok(result)
        }
    }
    d.deserialize_seq(Rows(PhantomData))
}

#[derive(Deserialize)]
pub struct CadIr {
    pub ir_version: String,
    pub fragment: bool,
    pub scope: Scope,
    pub units: Units,
    pub tolerances: Tolerances,
    pub geometry: Geometry,
    #[serde(default)]
    pub model: Model,
    #[serde(default)]
    pub design: Design,
}
#[derive(Deserialize)]
pub struct Scope {
    pub model: bool,
    #[serde(default)]
    pub design: bool,
}
#[derive(Deserialize)]
pub struct Units {
    pub length: String,
    pub angle: String,
    pub mass: String,
    pub time: String,
}
#[derive(Deserialize)]
pub struct Tolerances {
    pub linear: f64,
    pub angular: f64,
}
#[derive(Deserialize, Default)]
pub struct Design {
    #[serde(default, deserialize_with = "rows")]
    pub features: Vec<crate::threads::Feature>,
}
#[derive(Deserialize, Default)]
pub struct Model {
    #[serde(default, deserialize_with = "rows")]
    pub product_definitions: Vec<ProductDefinition>,
    #[serde(default, deserialize_with = "rows")]
    pub occurrences: Vec<Occurrence>,
}
#[derive(Deserialize)]
pub struct Storage {
    pub kind: String,
}
#[derive(Deserialize)]
pub struct ProductDefinition {
    pub storage: Option<Storage>,
    pub id: String,
    pub source_name: Option<String>,
    pub label: Option<String>,
    #[serde(deserialize_with = "rows")]
    pub bodies: Vec<String>,
    #[serde(deserialize_with = "rows")]
    pub occurrences: Vec<String>,
    #[serde(deserialize_with = "rows")]
    pub instance_bodies: Vec<InstanceBodies>,
}
#[derive(Deserialize)]
pub struct InstanceBodies {
    #[serde(deserialize_with = "rows")]
    pub occurrence: Vec<PathStep>,
}
#[derive(Deserialize)]
pub struct PathStep {
    pub occurrence: StepRef,
}
#[derive(Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum StepRef {
    Occurrence(String),
    Native(IgnoredAny),
}
#[derive(Deserialize)]
pub struct Occurrence {
    pub id: String,
    pub prototype: String,
    pub name: Option<String>,
    pub suppressed: Option<bool>,
    pub visible: Option<bool>,
    pub transform: Option<Transform>,
    #[serde(deserialize_with = "rows")]
    pub overrides: Vec<IgnoredAny>,
}
pub type Transform = [[f64; 4]; 3];
#[derive(Deserialize)]
pub struct Geometry {
    #[serde(deserialize_with = "rows")]
    pub bodies: Vec<IrBody>,
    #[serde(deserialize_with = "rows")]
    pub regions: Vec<Region>,
    #[serde(deserialize_with = "rows")]
    pub shells: Vec<Shell>,
    #[serde(deserialize_with = "rows")]
    pub faces: Vec<IrFace>,
    #[serde(deserialize_with = "rows")]
    pub loops: Vec<IrLoop>,
    #[serde(deserialize_with = "rows")]
    pub coedges: Vec<IrCoedge>,
    #[serde(deserialize_with = "rows")]
    pub edges: Vec<IrEdge>,
    #[serde(deserialize_with = "rows")]
    pub vertices: Vec<IrVertex>,
    #[serde(deserialize_with = "rows")]
    pub points: Vec<Point>,
    #[serde(deserialize_with = "rows")]
    pub surfaces: Vec<IrSurface>,
    #[serde(deserialize_with = "rows")]
    pub curves: Vec<IrCurve>,
}
#[derive(Deserialize, Clone, Copy)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}
#[derive(Deserialize)]
pub struct IrBody {
    pub id: String,
    pub kind: String,
    pub color: Option<Color>,
    pub name: Option<String>,
    pub visible: Option<bool>,
    pub transform: Option<Transform>,
    pub unstated: Option<IgnoredAny>,
}
#[derive(Deserialize)]
pub struct Region {
    pub id: String,
    pub body: String,
    #[serde(deserialize_with = "rows")]
    pub shells: Vec<String>,
    pub unstated: Option<Unstated>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Unstated {
    Voids,
    Exterior {
        #[serde(deserialize_with = "rows")]
        voids: Vec<String>,
    },
    Unclassified {
        #[serde(deserialize_with = "rows")]
        shells: Vec<String>,
    },
}
impl Region {
    /// Shells may still be named even when their role is unknown.
    pub fn known_shells(&self) -> impl Iterator<Item = &String> {
        let partial: &[String] = match &self.unstated {
            Some(Unstated::Exterior { voids }) => voids,
            Some(Unstated::Unclassified { shells }) => shells,
            _ => &[],
        };
        self.shells.iter().chain(partial)
    }
}
#[derive(Deserialize)]
pub struct Shell {
    pub id: String,
    pub region: String,
    #[serde(deserialize_with = "rows")]
    pub members: Vec<IgnoredAny>,
    pub unstated: Option<IgnoredAny>,
}
#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Sense {
    Forward,
    Reversed,
}
#[derive(Deserialize)]
pub struct IrFace {
    pub id: String,
    pub shell: String,
    pub surface: String,
    pub sense: Sense,
    pub loops: FaceLoops,
    pub color: Option<Color>,
    pub tolerance: Option<f64>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FaceLoops {
    Classified {
        outer: String,
        #[serde(deserialize_with = "rows")]
        inner: Vec<String>,
    },
    Unspecified {
        #[serde(deserialize_with = "rows")]
        loops: Vec<String>,
    },
    #[serde(other)]
    Partial,
}
impl FaceLoops {
    pub fn stated(&self) -> Result<impl Iterator<Item = &String>, String> {
        let (outer, inner) = match self {
            Self::Classified { outer, inner } => (Some(outer), inner),
            Self::Unspecified { loops } => (None, loops),
            Self::Partial => return Err("incomplete face loops".into()),
        };
        Ok(outer.into_iter().chain(inner))
    }
}
#[derive(Deserialize)]
pub struct IrLoop {
    pub id: String,
    pub face: String,
    pub boundary: LoopBoundary,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LoopBoundary {
    Ring {
        #[serde(deserialize_with = "rows")]
        coedges: Vec<String>,
    },
    Vertex {
        vertex: String,
    },
}
#[derive(Deserialize)]
pub struct IrCoedge {
    pub id: String,
    pub owner_loop: String,
    pub edge: String,
    pub sense: Sense,
}
#[derive(Deserialize)]
pub struct IrEdge {
    pub id: String,
    pub ends: Option<Ends>,
    pub carrier: EdgeCarrier,
    pub tolerance: Option<f64>,
}
#[derive(Deserialize)]
pub struct Ends {
    pub start: String,
    pub end: String,
}
#[derive(Deserialize)]
pub struct EdgeCarrier {
    pub curve: Option<String>,
    pub param_range: Option<[f64; 2]>,
}
#[derive(Deserialize)]
pub struct IrVertex {
    pub id: String,
    pub point: String,
    pub tolerance: Option<f64>,
}
#[derive(Deserialize)]
pub struct Point {
    pub id: String,
    pub position: Xyz,
}
#[derive(Deserialize, Copy, Clone)]
pub struct Xyz {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}
#[derive(Deserialize)]
pub struct IrCurve {
    pub id: String,
    pub geometry: CurveGeometry,
    pub parameter_range: Option<[f64; 2]>,
}
#[derive(Deserialize)]
pub struct IrSurface {
    pub id: String,
    pub geometry: SurfaceGeometry,
}
pub type CurveGeometry = GeometrySource<SolvedCurveGeometry>;
pub type SurfaceGeometry = GeometrySource<SolvedSurfaceGeometry>;
#[derive(Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum GeometrySource<T> {
    Solved(T),
    Procedural {
        cache: Option<T>,
    },
    #[serde(other)]
    Unsupported,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SolvedCurveGeometry {
    Line {
        origin: Xyz,
        direction: Xyz,
    },
    Circle {
        center: Xyz,
        axis: Xyz,
        ref_direction: Xyz,
        radius: f64,
    },
    Ellipse {
        center: Xyz,
        axis: Xyz,
        major_direction: Xyz,
        major_radius: f64,
        minor_radius: f64,
    },
    Nurbs {
        degree: usize,
        #[serde(deserialize_with = "rows")]
        knots: Vec<f64>,
        poles: Poles,
    },
    Transformed {
        basis: Box<Self>,
        transform: Transform,
    },
    Degenerate,
    #[serde(other)]
    Unsupported,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SolvedSurfaceGeometry {
    Plane {
        origin: Xyz,
        normal: Xyz,
        u_axis: Xyz,
    },
    Cylinder {
        origin: Xyz,
        axis: Xyz,
        ref_direction: Xyz,
        radius: f64,
    },
    Cone {
        origin: Xyz,
        axis: Xyz,
        ref_direction: Xyz,
        radius: f64,
        half_angle: f64,
        ratio: f64,
    },
    Sphere {
        center: Xyz,
        axis: Xyz,
        ref_direction: Xyz,
        radius: f64,
    },
    Torus {
        center: Xyz,
        axis: Xyz,
        ref_direction: Xyz,
        major_radius: f64,
        minor_radius: f64,
    },
    Nurbs {
        u_degree: usize,
        v_degree: usize,
        #[serde(deserialize_with = "rows")]
        u_knots: Vec<f64>,
        #[serde(deserialize_with = "rows")]
        v_knots: Vec<f64>,
        poles: Grid,
        normal_reversed: bool,
    },
    Transformed {
        basis: Box<Self>,
        transform: Transform,
    },
    #[serde(other)]
    Unsupported,
}
#[derive(Deserialize)]
pub struct Weighted {
    pub point: Xyz,
    pub weight: f64,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Poles {
    Polynomial {
        #[serde(deserialize_with = "rows")]
        points: Vec<Xyz>,
    },
    Rational {
        #[serde(deserialize_with = "rows")]
        points: Vec<Weighted>,
    },
}
#[derive(Deserialize)]
pub struct Row<T>(
    #[serde(deserialize_with = "rows", bound(deserialize = "T: Deserialize<'de>"))] pub Vec<T>,
);
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Grid {
    Polynomial {
        #[serde(deserialize_with = "rows")]
        rows: Vec<Row<Xyz>>,
    },
    Rational {
        #[serde(deserialize_with = "rows")]
        rows: Vec<Row<Weighted>>,
    },
}
