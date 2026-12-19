/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Walk each role in detection order. Measurements and diagnostic keys stay put while
//! roles change from kernel records to handles, or between handles and saved positions.

use super::*;

type Input<M> = FeatureDetails<
    <M as Map>::InFace,
    <M as Map>::InEdge,
    <M as Map>::InVertex,
    <M as Map>::InThread,
    <M as Map>::InDiagnostic,
>;

type Output<M> = FeatureDetails<
    <M as Map>::OutFace,
    <M as Map>::OutEdge,
    <M as Map>::OutVertex,
    <M as Map>::OutThread,
    <M as Map>::OutDiagnostic,
>;

pub(super) trait Map {
    type InFace: Copy;
    type OutFace;
    fn face(&mut self, value: Self::InFace) -> Result<Self::OutFace>;
    type InEdge: Copy;
    type OutEdge;
    fn edge(&mut self, value: Self::InEdge) -> Result<Self::OutEdge>;
    type InVertex: Copy;
    type OutVertex;
    fn vertex(&mut self, value: Self::InVertex) -> Result<Self::OutVertex>;
    type InThread: Copy;
    type OutThread;
    fn thread(&mut self, value: Self::InThread) -> Result<Self::OutThread>;
    type InDiagnostic: Copy;
    type OutDiagnostic;
    fn diagnostic(
        &mut self,
        key: EntityId,
        value: Option<Self::InDiagnostic>,
    ) -> Result<Option<Self::OutDiagnostic>>;
    fn details(&mut self, row: &Input<Self>) -> Result<Output<Self>> {
        Ok(FeatureDetails {
            status: row.status,
            occlusion_status: row.occlusion_status,
            chord: row.chord,
            angle: row.angle,
            thin_walls: row
                .thin_walls
                .iter()
                .map(|v| self.thinwall(v))
                .collect::<Result<_>>()?,
            holes: row
                .holes
                .iter()
                .map(|v| self.hole(v))
                .collect::<Result<_>>()?,
            threads: row
                .threads
                .iter()
                .map(|v| self.thread_row(v))
                .collect::<Result<_>>()?,
            pockets: row
                .pockets
                .iter()
                .map(|v| self.pocket(v))
                .collect::<Result<_>>()?,
            fillets: row
                .fillets
                .iter()
                .map(|v| self.fillet(v))
                .collect::<Result<_>>()?,
            chamfers: row
                .chamfers
                .iter()
                .map(|v| self.chamfer(v))
                .collect::<Result<_>>()?,
            blends: row
                .blends
                .iter()
                .map(|v| self.blend(v))
                .collect::<Result<_>>()?,
            occluded: row
                .occluded
                .iter()
                .map(|v| self.region(v))
                .collect::<Result<_>>()?,
            sharp_corners: row
                .sharp_corners
                .iter()
                .map(|v| self.corner(v))
                .collect::<Result<_>>()?,
            skipped: row
                .skipped
                .iter()
                .map(|v| self.skipped(v))
                .collect::<Result<_>>()?,
            preparation_skipped: row
                .preparation_skipped
                .iter()
                .map(|v| self.diagnostic_row(v))
                .collect::<Result<_>>()?,
            stage_failures: row.stage_failures.clone(),
            skipped_messages: row.skipped_messages.clone(),
        })
    }
    fn thinwall(&mut self, row: &ThinWall<Self::InFace>) -> Result<ThinWall<Self::OutFace>> {
        Ok(ThinWall {
            faces: [self.face(row.faces[0])?, self.face(row.faces[1])?],
            thickness: row.thickness,
            points: row.points,
        })
    }
    fn hole(
        &mut self,
        row: &Hole<Self::InFace, Self::InThread>,
    ) -> Result<Hole<Self::OutFace, Self::OutThread>> {
        Ok(Hole {
            axis: row.axis,
            kind: row.kind,
            diameter: row.diameter,
            depth: row.depth,
            sections: row
                .sections
                .iter()
                .map(|v| self.section(v))
                .collect::<Result<_>>()?,
            faces: row
                .faces
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
            entry_occluded: row.entry_occluded,
            exit_occluded: row.exit_occluded,
            thread: row
                .thread
                .as_ref()
                .map(|v| self.thread_row(v))
                .transpose()?,
            possible_thread: row.possible_thread.clone(),
        })
    }
    fn section(&mut self, row: &HoleSection<Self::InFace>) -> Result<HoleSection<Self::OutFace>> {
        Ok(HoleSection {
            kind: row.kind,
            start: row.start,
            length: row.length,
            faces: row
                .faces
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
            diameter: row.diameter,
            min_diameter: row.min_diameter,
            max_diameter: row.max_diameter,
            depth: row.depth,
            tip_angle_radians: row.tip_angle_radians,
            half_angle_radians: row.half_angle_radians,
            fillet: row
                .fillet
                .as_ref()
                .map(|faces| faces.iter().map(|&f| self.face(f)).collect::<Result<_>>())
                .transpose()?,
            base: row
                .base
                .as_ref()
                .map(|faces| faces.iter().map(|&f| self.face(f)).collect::<Result<_>>())
                .transpose()?,
        })
    }
    fn thread_row(
        &mut self,
        row: &Thread<Self::InFace, Self::InThread>,
    ) -> Result<Thread<Self::OutFace, Self::OutThread>> {
        Ok(Thread {
            kind: row.kind,
            axis: row.axis,
            major_diameter: row.major_diameter,
            minor_diameter: row.minor_diameter,
            pitch_diameter: row.pitch_diameter,
            major_faces: row
                .major_faces
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
            minor_faces: row
                .minor_faces
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
            flanks: row
                .flanks
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
            faces: row
                .faces
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
            side: row.side,
            hand: row.hand,
            pitch: row.pitch,
            starts: row.starts,
            flank_angle_radians: row.flank_angle_radians,
            taper: row.taper,
            length: row.length,
            designation: row.designation.clone(),
            cosmetic: row.cosmetic.map(|t| self.thread(t)).transpose()?,
        })
    }
    fn pocket(&mut self, row: &Pocket<Self::InFace>) -> Result<Pocket<Self::OutFace>> {
        Ok(Pocket {
            region: row.region,
            floors: row
                .floors
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
            up: row.up,
            faces: row
                .faces
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
        })
    }
    fn fillet(&mut self, row: &Fillet<Self::InFace>) -> Result<Fillet<Self::OutFace>> {
        Ok(Fillet {
            faces: row
                .faces
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
            min_radius: row.min_radius,
            max_radius: row.max_radius,
            convex: row.convex,
        })
    }
    fn chamfer(&mut self, row: &Chamfer<Self::InFace>) -> Result<Chamfer<Self::OutFace>> {
        Ok(Chamfer {
            faces: row
                .faces
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
            width: row.width,
        })
    }
    fn blend(&mut self, row: &Blend<Self::InFace>) -> Result<Blend<Self::OutFace>> {
        Ok(Blend {
            fillets: row
                .fillets
                .iter()
                .map(|v| self.fillet(v))
                .collect::<Result<_>>()?,
            chamfers: row
                .chamfers
                .iter()
                .map(|v| self.chamfer(v))
                .collect::<Result<_>>()?,
            others: row
                .others
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
            faces: row
                .faces
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
        })
    }
    fn corner(
        &mut self,
        row: &SharpCorner<Self::InFace, Self::InEdge, Self::InVertex>,
    ) -> Result<SharpCorner<Self::OutFace, Self::OutEdge, Self::OutVertex>> {
        Ok(SharpCorner {
            vertices: row
                .vertices
                .iter()
                .map(|&v| self.vertex(v))
                .collect::<Result<_>>()?,
            faces: row
                .faces
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
            edges: row
                .edges
                .iter()
                .map(|&v| self.edge(v))
                .collect::<Result<_>>()?,
        })
    }
    fn region(&mut self, row: &FeatureFaces<Self::InFace>) -> Result<FeatureFaces<Self::OutFace>> {
        Ok(FeatureFaces {
            faces: row
                .faces
                .iter()
                .map(|&v| self.face(v))
                .collect::<Result<_>>()?,
        })
    }
    fn skipped(
        &mut self,
        row: &FeatureSkipped<Self::InDiagnostic>,
    ) -> Result<FeatureSkipped<Self::OutDiagnostic>> {
        Ok(FeatureSkipped {
            debug_record_key: row.debug_record_key,
            entity: self.diagnostic(row.debug_record_key, row.entity)?,
            message: row.message.clone(),
        })
    }
    fn diagnostic_row(
        &mut self,
        row: &FeatureDiagnostic<Self::InDiagnostic>,
    ) -> Result<FeatureDiagnostic<Self::OutDiagnostic>> {
        Ok(FeatureDiagnostic {
            stage: row.stage,
            debug_record_key: row.debug_record_key,
            entity: self.diagnostic(row.debug_record_key, row.entity)?,
            message: row.message.clone(),
        })
    }
}

/// Each distinct saved handle once per table, in order of first use.
#[derive(Default)]
pub struct FeatureHandles {
    /// The face roles.
    pub faces: Vec<crate::ModellingFace>,
    /// The edge roles.
    pub edges: Vec<crate::ModellingEdge>,
    /// The vertex roles.
    pub vertices: Vec<crate::ModellingVertex>,
    /// The thread roles.
    pub threads: Vec<crate::ModellingThread>,
    /// The diagnostic roles.
    pub diagnostics: Vec<crate::EntityHandle>,
}

pub(super) struct Detect<'a>(pub &'a Part);

fn invalid(message: impl Into<String>) -> ModelError {
    ModelError::new(ErrorKind::Io, "features", message)
}

// Roles can repeat, but new positions must appear in order and every handle must be used.
struct Roles<'a, T> {
    items: &'a [T],
    next: usize,
}

impl<'a, T: Copy> Roles<'a, T> {
    fn new(items: &'a [T]) -> Self {
        Self { items, next: 0 }
    }

    fn take(&mut self, index: usize) -> Result<T> {
        let item = self
            .items
            .get(index)
            .ok_or_else(|| invalid("missing feature role"))?;
        if index > self.next {
            return Err(invalid("out of order feature role"));
        }
        if index == self.next {
            self.next += 1;
        }
        Ok(*item)
    }

    fn finished(&self) -> bool {
        self.next == self.items.len()
    }
}

struct Read<'a> {
    faces: Roles<'a, crate::ModellingFace>,
    edges: Roles<'a, crate::ModellingEdge>,
    vertices: Roles<'a, crate::ModellingVertex>,
    threads: Roles<'a, crate::ModellingThread>,
    diagnostics: Roles<'a, crate::EntityHandle>,
}

impl<'a> Read<'a> {
    fn new(handles: &'a FeatureHandles) -> Self {
        Self {
            faces: Roles::new(&handles.faces),
            edges: Roles::new(&handles.edges),
            vertices: Roles::new(&handles.vertices),
            threads: Roles::new(&handles.threads),
            diagnostics: Roles::new(&handles.diagnostics),
        }
    }

    fn finished(&self) -> bool {
        self.faces.finished()
            && self.edges.finished()
            && self.vertices.finished()
            && self.threads.finished()
            && self.diagnostics.finished()
    }
}

impl Map for Detect<'_> {
    type InFace = EntityId;
    type OutFace = crate::ModellingFace;
    fn face(&mut self, value: EntityId) -> Result<crate::ModellingFace> {
        self.0.debug_face_by_record_key(&value)
    }
    type InEdge = EntityId;
    type OutEdge = crate::ModellingEdge;
    fn edge(&mut self, value: EntityId) -> Result<crate::ModellingEdge> {
        self.0.debug_edge_by_record_key(&value)
    }
    type InVertex = EntityId;
    type OutVertex = crate::ModellingVertex;
    fn vertex(&mut self, value: EntityId) -> Result<crate::ModellingVertex> {
        self.0.debug_vertex_by_record_key(&value)
    }
    type InThread = EntityId;
    type OutThread = crate::ModellingThread;
    fn thread(&mut self, value: EntityId) -> Result<crate::ModellingThread> {
        match self.0.debug_entity_by_record_key(value) {
            Some(crate::EntityHandle::Thread(t)) => Ok(t),
            _ => Err(ModelError::new(
                ErrorKind::NotFound,
                "features",
                format!("no thread {value}"),
            )),
        }
    }
    type InDiagnostic = EntityId;
    type OutDiagnostic = crate::EntityHandle;
    fn diagnostic(
        &mut self,
        key: EntityId,
        _value: Option<EntityId>,
    ) -> Result<Option<crate::EntityHandle>> {
        Ok(self.0.debug_entity_by_record_key(key))
    }
}
fn diagnostic_bytes(role: &crate::EntityHandle) -> Result<Vec<u8>> {
    use crate::EntityHandle as H;
    match role {
        H::Face(v) => v.saved(),
        H::Edge(v) => v.saved(),
        H::Vertex(v) => v.saved(),
        H::Body(v) => v.saved(),
        H::Sheet(v) => v.saved(),
        H::Wireframe(v) => v.saved(),
        H::Sketch(v) => v.saved(),
        H::Chain(v) => v.saved(),
        H::Mark(v) => v.saved(),
        H::Thread(v) => v.saved(),
    }
}

// A saved handle includes its kind, issuing revision, record, original tracking identity and
// binding. Resolved equality would collapse distinct roles when their faces have merged.
#[derive(Default)]
struct Write {
    handles: FeatureHandles,
    positions: std::collections::HashMap<Vec<u8>, usize>,
    diagnostics: std::collections::HashMap<Vec<u8>, usize>,
}

fn position<T>(
    positions: &mut std::collections::HashMap<Vec<u8>, usize>,
    items: &mut Vec<T>,
    bytes: Vec<u8>,
    handle: T,
) -> usize {
    *positions.entry(bytes).or_insert_with(|| {
        let index = items.len();
        items.push(handle);
        index
    })
}

impl Map for Write {
    type InFace = crate::ModellingFace;
    type OutFace = usize;
    fn face(&mut self, value: crate::ModellingFace) -> Result<usize> {
        let handle = value.historical();
        Ok(position(
            &mut self.positions,
            &mut self.handles.faces,
            handle.saved()?,
            handle,
        ))
    }
    type InEdge = crate::ModellingEdge;
    type OutEdge = usize;
    fn edge(&mut self, value: crate::ModellingEdge) -> Result<usize> {
        let handle = value.historical();
        Ok(position(
            &mut self.positions,
            &mut self.handles.edges,
            handle.saved()?,
            handle,
        ))
    }
    type InVertex = crate::ModellingVertex;
    type OutVertex = usize;
    fn vertex(&mut self, value: crate::ModellingVertex) -> Result<usize> {
        let handle = value.historical();
        Ok(position(
            &mut self.positions,
            &mut self.handles.vertices,
            handle.saved()?,
            handle,
        ))
    }
    type InThread = crate::ModellingThread;
    type OutThread = usize;
    fn thread(&mut self, value: crate::ModellingThread) -> Result<usize> {
        let handle = value.historical();
        Ok(position(
            &mut self.positions,
            &mut self.handles.threads,
            handle.saved()?,
            handle,
        ))
    }
    type InDiagnostic = crate::EntityHandle;
    type OutDiagnostic = usize;
    fn diagnostic(
        &mut self,
        key: EntityId,
        value: Option<crate::EntityHandle>,
    ) -> Result<Option<usize>> {
        value
            .map(|value| {
                if value.debug_record_key() != key {
                    return Err(invalid("wrong diagnostic role"));
                }
                let handle = value.historical();
                Ok(position(
                    &mut self.diagnostics,
                    &mut self.handles.diagnostics,
                    diagnostic_bytes(&handle)?,
                    handle,
                ))
            })
            .transpose()
    }
}
impl Map for Read<'_> {
    type InFace = usize;
    type OutFace = crate::ModellingFace;
    fn face(&mut self, value: usize) -> Result<crate::ModellingFace> {
        self.faces.take(value)
    }
    type InEdge = usize;
    type OutEdge = crate::ModellingEdge;
    fn edge(&mut self, value: usize) -> Result<crate::ModellingEdge> {
        self.edges.take(value)
    }
    type InVertex = usize;
    type OutVertex = crate::ModellingVertex;
    fn vertex(&mut self, value: usize) -> Result<crate::ModellingVertex> {
        self.vertices.take(value)
    }
    type InThread = usize;
    type OutThread = crate::ModellingThread;
    fn thread(&mut self, value: usize) -> Result<crate::ModellingThread> {
        self.threads.take(value)
    }
    type InDiagnostic = usize;
    type OutDiagnostic = crate::EntityHandle;
    fn diagnostic(
        &mut self,
        key: EntityId,
        value: Option<usize>,
    ) -> Result<Option<crate::EntityHandle>> {
        value
            .map(|value| {
                let role = self.diagnostics.take(value)?;
                if role.debug_record_key() != key {
                    return Err(invalid("inconsistent diagnostic key"));
                }
                Ok(role)
            })
            .transpose()
    }
}

/// Measurements with their ordered handle roles saved separately.
pub trait FeatureRow: Sized {
    /// Saves measurements and role positions, keeping the handles available for normal binding.
    ///
    /// # Errors
    ///
    /// Returns an error for inconsistent diagnostics or a measurement that cannot be encoded.
    fn pack(&self) -> Result<(Vec<u8>, FeatureHandles)>;

    /// Rejoins the measurements with the handles saved alongside them.
    ///
    /// # Errors
    ///
    /// Returns an error if the row, role positions or handle counts disagree.
    fn unpack(bytes: &[u8], handles: &FeatureHandles) -> Result<Self>;

    /// Save the row with detached handle identities. No geometry is included.
    ///
    /// # Errors
    ///
    /// Returns an error if a measurement or role cannot be encoded.
    fn saved(&self) -> Result<Vec<u8>> {
        let (row, roles) = self.pack()?;
        bitcode::serialize(&roles.save(row)?).map_err(|e| invalid(e.to_string()))
    }

    /// Read a row detached, or bind it to the part restored alongside it.
    ///
    /// # Errors
    ///
    /// Refuses malformed roles, another row type or a part unrelated to a saved handle.
    fn from_saved(bytes: &[u8], part: Option<&Part>) -> Result<Self> {
        let saved: SavedRoles = bitcode::deserialize(bytes).map_err(|e| invalid(e.to_string()))?;
        Self::unpack(&saved.row, &saved.restore(part)?)
    }
}

macro_rules! rows {
    ($($name:ident => $method:ident),* $(,)?) => {$(
        impl FeatureRow for $name {
            fn pack(&self) -> Result<(Vec<u8>, FeatureHandles)> {
                let mut roles = Write::default();
                let data = roles.$method(self)?;
                let mut bytes = feature_header!($name).to_vec();
                bytes.extend(bitcode::serialize(&data).map_err(|e| invalid(e.to_string()))?);
                Ok((bytes, roles.handles))
            }

            fn unpack(bytes: &[u8], handles: &FeatureHandles) -> Result<Self> {
                let data = bytes.strip_prefix(feature_header!($name)).ok_or_else(|| {
                    invalid("wrong feature type or version, rebuild the feature report")
                })?;
                let data = bitcode::deserialize(data).map_err(|e| invalid(e.to_string()))?;
                let mut read = Read::new(handles);
                let result = read.$method(&data)?;
                if !read.finished() {
                    return Err(invalid("inconsistent number of feature handles"));
                }
                Ok(result)
            }
        }
    )*}
}

macro_rules! feature_format_version {
    () => {
        4
    };
}

/// Saved feature report and feature row format version.
pub const FEATURE_FORMAT_VERSION: u32 = feature_format_version!();

macro_rules! feature_header {
    ($name:ident) => {
        concat!(
            "golf.feature.",
            feature_format_version!(),
            "/",
            stringify!($name),
            "\0"
        )
        .as_bytes()
    };
}

rows! {
    FeatureDetails => details,
    ThinWall => thinwall,
    Hole => hole,
    HoleSection => section,
    Thread => thread_row,
    Pocket => pocket,
    Fillet => fillet,
    Chamfer => chamfer,
    Blend => blend,
    SharpCorner => corner,
    FeatureFaces => region,
    FeatureSkipped => skipped,
    FeatureDiagnostic => diagnostic_row,
}

#[derive(Serialize, Deserialize)]
struct SavedRoles {
    row: Vec<u8>,
    faces: Vec<Vec<u8>>,
    edges: Vec<Vec<u8>>,
    vertices: Vec<Vec<u8>>,
    threads: Vec<Vec<u8>>,
    diagnostics: Vec<(crate::EntityKind, Vec<u8>)>,
}

impl FeatureHandles {
    /// Binds detached roles to the part restored with the report.
    ///
    /// # Errors
    ///
    /// Returns an error if the part was saved on another history.
    pub fn bind(&mut self, part: &Part) -> Result<()> {
        *self = self.save(Vec::new())?.restore(Some(part))?;
        Ok(())
    }

    fn save(&self, row: Vec<u8>) -> Result<SavedRoles> {
        Ok(SavedRoles {
            row,
            faces: self
                .faces
                .iter()
                .map(crate::ModellingFace::saved)
                .collect::<Result<_>>()?,
            edges: self
                .edges
                .iter()
                .map(crate::ModellingEdge::saved)
                .collect::<Result<_>>()?,
            vertices: self
                .vertices
                .iter()
                .map(crate::ModellingVertex::saved)
                .collect::<Result<_>>()?,
            threads: self
                .threads
                .iter()
                .map(crate::ModellingThread::saved)
                .collect::<Result<_>>()?,
            diagnostics: self
                .diagnostics
                .iter()
                .map(|role| Ok((role.debug_record_key().kind, diagnostic_bytes(role)?)))
                .collect::<Result<_>>()?,
        })
    }
}

impl SavedRoles {
    fn restore(&self, part: Option<&Part>) -> Result<FeatureHandles> {
        use crate::EntityKind as K;
        macro_rules! load {
            ($bytes:expr,$ty:ty) => {
                match part {
                    Some(part) => <$ty>::from_saved_in($bytes, part),
                    None => <$ty>::from_saved($bytes),
                }
            };
        }
        Ok(FeatureHandles {
            faces: self
                .faces
                .iter()
                .map(|b| load!(b, crate::ModellingFace))
                .collect::<Result<_>>()?,
            edges: self
                .edges
                .iter()
                .map(|b| load!(b, crate::ModellingEdge))
                .collect::<Result<_>>()?,
            vertices: self
                .vertices
                .iter()
                .map(|b| load!(b, crate::ModellingVertex))
                .collect::<Result<_>>()?,
            threads: self
                .threads
                .iter()
                .map(|b| load!(b, crate::ModellingThread))
                .collect::<Result<_>>()?,
            diagnostics: self
                .diagnostics
                .iter()
                .map(|(kind, bytes)| match kind {
                    K::Face => load!(bytes, crate::ModellingFace).map(Into::into),
                    K::Edge => load!(bytes, crate::ModellingEdge).map(Into::into),
                    K::Vertex => load!(bytes, crate::ModellingVertex).map(Into::into),
                    K::Body => load!(bytes, crate::ModellingBody).map(Into::into),
                    K::Sheet => load!(bytes, crate::ModellingSheet).map(Into::into),
                    K::Wireframe => load!(bytes, crate::ModellingWireframe).map(Into::into),
                    K::Sketch => load!(bytes, crate::ModellingSketch).map(Into::into),
                    K::Chain => load!(bytes, crate::ModellingChain).map(Into::into),
                    K::Mark => load!(bytes, crate::ModellingMark).map(Into::into),
                    K::Thread => load!(bytes, crate::ModellingThread).map(Into::into),

                    _ => Err(invalid("unsupported diagnostic role")),
                })
                .collect::<Result<_>>()?,
        })
    }
}

// Search rows describe the original capture. A binding changes where a handle may
// be used, not what was detected. Guesses at possible threads are transient.
fn same_roles<'a, T: Copy + Into<crate::EntityHandle> + 'a>(
    left: impl IntoIterator<Item = &'a T>,
    right: impl IntoIterator<Item = &'a T>,
) -> bool {
    let id = |v: &T| (*v).into().stable_entity_id();
    left.into_iter().map(id).eq(right.into_iter().map(id))
}

fn same_optional_faces(
    left: &Option<Vec<crate::ModellingFace>>,
    right: &Option<Vec<crate::ModellingFace>>,
) -> bool {
    match (left, right) {
        (Some(a), Some(b)) => same_roles(a, b),
        (None, None) => true,
        _ => false,
    }
}
impl PartialEq for FeatureDetails {
    fn eq(&self, other: &Self) -> bool {
        self.status == other.status
            && self.occlusion_status == other.occlusion_status
            && self.chord == other.chord
            && self.angle == other.angle
            && self.thin_walls == other.thin_walls
            && self.holes == other.holes
            && self.threads == other.threads
            && self.pockets == other.pockets
            && self.fillets == other.fillets
            && self.chamfers == other.chamfers
            && self.blends == other.blends
            && self.occluded == other.occluded
            && self.sharp_corners == other.sharp_corners
            && self.skipped == other.skipped
            && self.preparation_skipped == other.preparation_skipped
            && self.stage_failures == other.stage_failures
            && self.skipped_messages == other.skipped_messages
    }
}

impl PartialEq for ThinWall {
    fn eq(&self, other: &Self) -> bool {
        same_roles(&self.faces, &other.faces)
            && self.thickness == other.thickness
            && self.points == other.points
    }
}

impl PartialEq for Hole {
    fn eq(&self, other: &Self) -> bool {
        self.axis == other.axis
            && self.kind == other.kind
            && self.diameter == other.diameter
            && self.depth == other.depth
            && self.sections == other.sections
            && same_roles(&self.faces, &other.faces)
            && self.entry_occluded == other.entry_occluded
            && self.exit_occluded == other.exit_occluded
            && self.thread == other.thread
    }
}

impl PartialEq for HoleSection {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.start == other.start
            && self.length == other.length
            && same_roles(&self.faces, &other.faces)
            && self.diameter == other.diameter
            && self.min_diameter == other.min_diameter
            && self.max_diameter == other.max_diameter
            && self.depth == other.depth
            && self.tip_angle_radians == other.tip_angle_radians
            && self.half_angle_radians == other.half_angle_radians
            && same_optional_faces(&self.fillet, &other.fillet)
            && same_optional_faces(&self.base, &other.base)
    }
}

impl PartialEq for Thread {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.axis == other.axis
            && self.major_diameter == other.major_diameter
            && self.minor_diameter == other.minor_diameter
            && self.pitch_diameter == other.pitch_diameter
            && same_roles(&self.major_faces, &other.major_faces)
            && same_roles(&self.minor_faces, &other.minor_faces)
            && same_roles(&self.flanks, &other.flanks)
            && same_roles(&self.faces, &other.faces)
            && self.side == other.side
            && self.hand == other.hand
            && self.pitch == other.pitch
            && self.starts == other.starts
            && self.flank_angle_radians == other.flank_angle_radians
            && self.taper == other.taper
            && self.length == other.length
            && self.designation == other.designation
            && same_roles(&self.cosmetic, &other.cosmetic)
    }
}

impl PartialEq for Pocket {
    fn eq(&self, other: &Self) -> bool {
        self.region == other.region
            && same_roles(&self.floors, &other.floors)
            && self.up == other.up
            && same_roles(&self.faces, &other.faces)
    }
}

impl PartialEq for Fillet {
    fn eq(&self, other: &Self) -> bool {
        same_roles(&self.faces, &other.faces)
            && self.min_radius == other.min_radius
            && self.max_radius == other.max_radius
            && self.convex == other.convex
    }
}

impl PartialEq for Chamfer {
    fn eq(&self, other: &Self) -> bool {
        same_roles(&self.faces, &other.faces) && self.width == other.width
    }
}

impl PartialEq for Blend {
    fn eq(&self, other: &Self) -> bool {
        self.fillets == other.fillets
            && self.chamfers == other.chamfers
            && same_roles(&self.others, &other.others)
            && same_roles(&self.faces, &other.faces)
    }
}

impl PartialEq for SharpCorner {
    fn eq(&self, other: &Self) -> bool {
        same_roles(&self.vertices, &other.vertices)
            && same_roles(&self.faces, &other.faces)
            && same_roles(&self.edges, &other.edges)
    }
}

impl Eq for SharpCorner {}

impl PartialEq for FeatureFaces {
    fn eq(&self, other: &Self) -> bool {
        same_roles(&self.faces, &other.faces)
    }
}

impl Eq for FeatureFaces {}

impl PartialEq for FeatureSkipped {
    fn eq(&self, other: &Self) -> bool {
        self.debug_record_key == other.debug_record_key
            && same_roles(&self.entity, &other.entity)
            && self.message == other.message
    }
}

impl Eq for FeatureSkipped {}

impl PartialEq for FeatureDiagnostic {
    fn eq(&self, other: &Self) -> bool {
        self.stage == other.stage
            && self.debug_record_key == other.debug_record_key
            && same_roles(&self.entity, &other.entity)
            && self.message == other.message
    }
}

impl Eq for FeatureDiagnostic {}
