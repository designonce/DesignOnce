/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::geometry::Colour;
use golf::geometry::Curve;
use golf::geometry::CurveKey;
use golf::geometry::EdgeKey;
use golf::geometry::FaceKey;
use golf::geometry::Pcurve;
use golf::geometry::ShellKey;
use golf::geometry::Surface;
use golf::geometry::SurfaceKey;
use golf::geometry::Umm;
use golf::geometry::VertexKey;
use golf::part::ShellKind;
use golf::spaces::Isometry3;
use golf::spaces::Point3;
use golf::spaces::Vector3;

pub type ShellData = (Vec<FaceKey>, ShellKind);

#[derive(Clone)]
pub struct VertexData {
    pub point: Point3,
    pub tolerance: f64,
    pub maximum: bool,
}

#[derive(Clone)]
pub struct EdgeData {
    pub curve: CurveKey,
    pub placement: golf::spaces::Rigid<Isometry3>,
    pub ends: [VertexKey; 2],
    pub range: (Umm, Umm),
    pub tolerance: f64,
    pub maximum: bool,
}

#[derive(Clone)]
pub struct CoedgeData {
    pub edge: EdgeKey,
    pub reversed: bool,
    pub pcurve: Option<Pcurve>,
}

#[derive(Clone)]
pub struct FaceData {
    pub surface: SurfaceKey,
    pub placement: golf::spaces::Rigid<Isometry3>,
    pub same_sense: bool,
    pub loops: Vec<Vec<CoedgeData>>,
    pub tolerance: f64,
    pub maximum: bool,
    pub colour: Option<Colour>,
}

#[derive(Clone)]
pub enum CurveData {
    Free(Curve<Vector3>),
    OnSurface {
        surface: SurfaceKey,
        pcurve: Pcurve,
        depth: u8,
    },
}

#[derive(Clone)]
pub struct Graph {
    pub colour: Option<Colour>,
    pub placements: Vec<(golf::geometry::Entity, golf::geometry::BodyPlacement)>,
    pub shells: Vec<(ShellKey, ShellData)>,
    pub vertices: Vec<(VertexKey, VertexData)>,
    pub edges: Vec<(EdgeKey, EdgeData)>,
    pub faces: Vec<(FaceKey, FaceData)>,
    pub curves: Vec<(CurveKey, CurveData)>,
    pub surfaces: Vec<(SurfaceKey, Surface)>,
}
