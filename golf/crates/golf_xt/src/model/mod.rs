/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A typed model of the topology and geometry in an [`XtFile`], with evaluation of every curve
//! and surface type.
//!
//! [`Model::build`] reads every topological and geometric node of the file, whatever links
//! them, so a part of the file that no body reaches is still in the model. A node whose required
//! fields are missing or of the wrong type is left out or kept with the parts it has, with an
//! [`Issue`] in [`Model::issues`]. Entities are identified by the index of their node in the file.

mod attributes;
mod blend;
mod build;
pub mod consistency;
mod eval;
mod geometry;
mod intersection;
pub mod nurbs;
mod project;
mod real;
mod topology;
mod vec;

use std::collections::BTreeMap;
use std::sync::OnceLock;

pub use attributes::Attribute;
pub use attributes::AttributeDefinition;
pub use attributes::AttributeValue;
pub use attributes::Group;
pub use attributes::system;
pub use eval::CurveDomain;
pub use eval::CurvePoint;
pub use eval::EdgeBounds;
pub use eval::EvalError;
pub use eval::SurfaceDomain;
pub use eval::SurfacePoint;
pub use geometry::BCurve;
pub use geometry::BSurface;
pub use geometry::BlendBound;
pub use geometry::BlendedEdge;
pub use geometry::Chart;
pub use geometry::Circle;
pub use geometry::Cone;
pub use geometry::Curve;
pub use geometry::CurveKind;
pub use geometry::Cylinder;
pub use geometry::Ellipse;
pub use geometry::HelixCurveForm;
pub use geometry::HelixSurfaceForm;
pub use geometry::Intersection;
pub use geometry::Limit;
pub use geometry::LimitKind;
pub use geometry::Line;
pub use geometry::OffsetSurface;
pub use geometry::PeGeometry;
pub use geometry::Plane;
pub use geometry::Point;
pub use geometry::SpCurve;
pub use geometry::Sphere;
pub use geometry::SpunSurface;
pub use geometry::Surface;
pub use geometry::SurfaceData;
pub use geometry::SurfaceKind;
pub use geometry::SweptSurface;
pub use geometry::Torus;
pub use geometry::Transform;
pub use geometry::TrimmedCurve;
pub use project::CurveProjection;
pub use project::SurfaceProjection;
pub use topology::Assembly;
pub use topology::Body;
pub use topology::BodyType;
pub use topology::Edge;
pub use topology::EdgeOwner;
pub use topology::Face;
pub use topology::FaceSide;
pub use topology::Fin;
pub use topology::Instance;
pub use topology::Loop;
pub use topology::LoopKind;
pub use topology::Part;
pub use topology::Partition;
pub use topology::Region;
pub use topology::RegionKind;
pub use topology::Shell;
pub use topology::Vertex;
pub use topology::VertexOwner;
pub use vec::Vec3;

use crate::file::NodeRef;
use crate::file::XtFile;

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident,)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub u32);

        impl From<$name> for u32 {
            fn from(id: $name) -> u32 {
                id.0
            }
        }
    )*};
}

ids! {
    /// A BODY node's index.
    BodyId,
    /// A REGION node's index.
    RegionId,
    /// A SHELL node's index.
    ShellId,
    /// A FACE node's index.
    FaceId,
    /// A LOOP node's index.
    LoopId,
    /// A FIN node's index.
    FinId,
    /// An EDGE node's index.
    EdgeId,
    /// A VERTEX node's index.
    VertexId,
    /// An ASSEMBLY node's index.
    AssemblyId,
    /// An INSTANCE node's index.
    InstanceId,
    /// A TRANSFORM node's index.
    TransformId,
    /// A POINT node's index.
    PointId,
    /// The index of a node of a curve type: LINE, CIRCLE, ELLIPSE, INTERSECTION, TRIMMED_CURVE,
    /// PE_CURVE, B_CURVE, SP_CURVE or a newer type the file describes.
    CurveId,
    /// The index of a node of a surface type: PLANE, CYLINDER, CONE, SPHERE, TORUS,
    /// BLENDED_EDGE, BLEND_BOUND, OFFSET_SURF, SWEPT_SURF, SPUN_SURF, PE_SURF, B_SURFACE or a newer
    /// type the file describes.
    SurfaceId,
}

/// A curve's or face's orientation relative to its geometry: `+` or `-` in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sense {
    /// `+`: the same way as the geometry.
    Positive,
    /// `-`: the opposite way to the geometry.
    Negative,
}

impl Sense {
    /// The sense a `+` or `-` byte gives; `None` for any other byte.
    pub fn from_char(c: u8) -> Option<Self> {
        match c {
            b'+' => Some(Self::Positive),
            b'-' => Some(Self::Negative),
            _ => None,
        }
    }

    /// 1 or -1.
    pub fn sign(self) -> f64 {
        match self {
            Self::Positive => 1.0,
            Self::Negative => -1.0,
        }
    }

    /// The other sense.
    pub fn reversed(self) -> Self {
        match self {
            Self::Positive => Self::Negative,
            Self::Negative => Self::Positive,
        }
    }

    /// The product of two senses: [`Positive`](Self::Positive) when both are the same, else
    /// [`Negative`](Self::Negative).
    pub fn times(self, other: Self) -> Self {
        if self == other {
            Self::Positive
        } else {
            Self::Negative
        }
    }
}

/// Something in the file that the model could not take as the format describes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// What is wrong.
    pub kind: IssueKind,
    /// The node the issue is about.
    pub index: u32,
    /// A description for people, which names the node's type and index.
    pub message: String,
}

/// What an [`Issue`] found wrong with a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IssueKind {
    /// A field the node type needs is absent, null, unset or of another type.
    MissingField,
    /// A pointer reaches a node of a type the field does not allow.
    WrongType,
    /// A field holds a value outside those the format defines.
    BadValue,
    /// A chain or ring revisits a node before its end, or is longer than the file.
    Cycle,
    /// Two nodes disagree about how they are linked, such as a fin whose loop does not list it.
    Inconsistent,
    /// Geometry data that cannot be used, such as NURBS knots that do not suit the vertices.
    BadGeometry,
    /// A node of a curve or surface type the model does not know; it is kept as unknown
    /// geometry.
    UnknownGeometry,
}

/// The typed model of one XT file. See the module documentation.
pub struct Model<'a> {
    file: &'a XtFile,
    pub(crate) bodies: BTreeMap<u32, Body>,
    pub(crate) regions: BTreeMap<u32, Region>,
    pub(crate) shells: BTreeMap<u32, Shell>,
    pub(crate) faces: BTreeMap<u32, Face>,
    pub(crate) loops: BTreeMap<u32, Loop>,
    pub(crate) fins: BTreeMap<u32, Fin>,
    pub(crate) edges: BTreeMap<u32, Edge>,
    pub(crate) vertices: BTreeMap<u32, Vertex>,
    pub(crate) assemblies: BTreeMap<u32, Assembly>,
    pub(crate) instances: BTreeMap<u32, Instance>,
    pub(crate) transforms: BTreeMap<u32, Transform>,
    pub(crate) points: BTreeMap<u32, Point>,
    pub(crate) curves: BTreeMap<u32, Curve>,
    pub(crate) surfaces: BTreeMap<u32, Surface>,
    pub(crate) parts: Vec<Part>,
    pub(crate) partition: Option<Partition>,
    pub(crate) issues: Vec<Issue>,
    /// The parameters and surface positions of each INTERSECTION's chart, computed when first
    /// needed.
    pub(crate) charts: BTreeMap<u32, OnceLock<Result<intersection::ChartFit, EvalError>>>,
    /// The feet of each rolling-ball blend's ball along its spine, computed when first needed.
    pub(crate) blends: BTreeMap<u32, OnceLock<Result<blend::BlendFit, EvalError>>>,
    /// The linear precision: the first body's or assembly's `res_linear`, else 1e-8.
    pub(crate) precision: f64,
}

/// Parasolid's default linear precision, in metres.
pub const DEFAULT_PRECISION: f64 = 1e-8;

macro_rules! accessors {
    ($($one:ident, $all:ident, $map:ident, $id:ident, $ty:ident;)*) => {$(
        /// The entity built from the node at this index; `None` when the model has none there.
        pub fn $one(&self, id: $id) -> Option<&$ty> {
            self.$map.get(&id.0)
        }

        /// Every one in the model, by increasing node index.
        pub fn $all(&self) -> impl Iterator<Item = &$ty> + '_ {
            self.$map.values()
        }
    )*};
}

impl<'a> Model<'a> {
    /// Builds the model of every topological and geometric node in `file`.
    pub fn build(file: &'a XtFile) -> Self {
        build::build(file)
    }

    /// The file the model was built from.
    pub fn file(&self) -> &'a XtFile {
        self.file
    }

    /// The node an entity of the model was built from.
    pub fn node(&self, entity: impl Into<u32>) -> Option<NodeRef<'a>> {
        self.file.node(entity.into())
    }

    /// Every issue found while building, in the order found.
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    /// The number of issues of each kind.
    pub fn issue_counts(&self) -> BTreeMap<IssueKind, usize> {
        self.issues
            .iter()
            .fold(BTreeMap::new(), |mut counts, issue| {
                *counts.entry(issue.kind).or_default() += 1;
                counts
            })
    }

    /// The parts the file transmits: the root body or assembly, the entries of a root part
    /// list, or a partition's bodies and assemblies.
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The partition structure, when the file's root is a WORLD.
    pub fn partition(&self) -> Option<&Partition> {
        self.partition.as_ref()
    }

    /// The linear precision the file was written with, in metres: the root part's `res_linear`,
    /// else [`DEFAULT_PRECISION`].
    pub fn precision(&self) -> f64 {
        self.precision
    }

    accessors! {
        body, bodies, bodies, BodyId, Body;
        region, regions, regions, RegionId, Region;
        shell, shells, shells, ShellId, Shell;
        face, faces, faces, FaceId, Face;
        loop_, loops, loops, LoopId, Loop;
        fin, fins, fins, FinId, Fin;
        edge, edges, edges, EdgeId, Edge;
        vertex, vertices, vertices, VertexId, Vertex;
        assembly, assemblies, assemblies, AssemblyId, Assembly;
        instance, instances, instances, InstanceId, Instance;
        transform, transforms, transforms, TransformId, Transform;
        point, points, points, PointId, Point;
        curve, curves, curves, CurveId, Curve;
        surface, surfaces, surfaces, SurfaceId, Surface;
    }
}

impl std::fmt::Debug for Model<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Model")
            .field("bodies", &self.bodies.len())
            .field("faces", &self.faces.len())
            .field("edges", &self.edges.len())
            .field("vertices", &self.vertices.len())
            .field("curves", &self.curves.len())
            .field("surfaces", &self.surfaces.len())
            .field("issues", &self.issues.len())
            .finish_non_exhaustive()
    }
}
