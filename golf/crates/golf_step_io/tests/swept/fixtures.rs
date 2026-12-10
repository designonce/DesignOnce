/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::error::Error;
use std::io;
use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::FrameMode;
use golf_core::geometry::Line;
use golf_core::geometry::Offset;
use golf_core::geometry::OffsetOptions;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::part::Assembly;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Coedge;
use golf_core::part::Part;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

/// Spatial error requested for the stored spline frame.
const FRAME_TOLERANCE: f64 = 1e-6;
/// Radius enclosing either profile.
const PROFILE_RADIUS: f64 = 0.25;

pub fn assembly(part: Arc<Part>) -> Assembly {
    let mut assembly = Assembly::new();
    let key = assembly.store_part(part.clone()).expect("complete fixture");
    for owner in part.owners() {
        assembly
            .place_body(
                assembly.root_key(),
                golf_core::part::PlacedBody {
                    part: key,
                    owner,
                    name: "fitted geometry".into(),
                    colour: None,
                    placement: golf_spaces::typed::Isometry::identity(),
                },
            )
            .expect("fixture body");
    }
    assembly
}

pub fn sweep(spline: bool, circle: bool, turns: f64) -> Result<Arc<Part>, Box<dyn Error>> {
    let path: Curve = if spline {
        golf_core::geometry::NurbsCurve::new(golf_core::nurbs::Spline::bezier(vec![
            Point3::new(0., 0., 0.),
            Point3::new(1., 0.2, 0.1),
            Point3::new(2., -0.2, 0.3),
            Point3::new(3., 0., 0.2),
        ])?)?
        .into()
    } else {
        Sinusoid::helix(3., 2., turns)?.into()
    };
    let span = path.span();
    let path = Placed::new(path, golf_spaces::Rigid::IDENTITY);
    let frame = if spline {
        golf_surfacing::rotation_minimizing_frame(
            path,
            Vector3::Z,
            &golf_surfacing::FrameOptions {
                tolerance: FRAME_TOLERANCE,
                profile_radius: PROFILE_RADIUS,
                ..Default::default()
            },
        )?
    } else {
        SweepFrame::analytic(path, -Vector3::X, FrameMode::Frenet)?
    };
    let mut sketch = Sketch::new(SketchSurface::XY);
    if circle {
        sketch.circle(Point2::ZERO, 0.2);
    } else {
        sketch.polygon(&[
            Point2::new(-0.1, -0.05),
            Point2::new(0.1, -0.05),
            Point2::new(0.1, 0.05),
            Point2::new(-0.1, 0.05),
        ]);
    }
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, BASE_TOLERANCE)?)
        .pop()
        .ok_or_else(|| io::Error::other("missing sweep profile"))?;
    Ok(golf_ops::sweep_framed(
        &region,
        Arc::new(frame),
        [Umm(span * 0.1), Umm(span * 0.9)],
        &Default::default(),
    )?
    .0
    .into())
}

pub fn offset(rational: bool, distance: f64, trimmed: bool) -> Result<Arc<Part>, Box<dyn Error>> {
    let base = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::bezier(2)?,
        golf_core::nurbs::KnotVector::bezier(1)?,
        [(-1., 0.1), (0., -0.1), (1., 0.1)]
            .into_iter()
            .flat_map(|(x, z)| [Point3::new(x, 0., z), Point3::new(x, 1., z)])
            .collect(),
        rational.then(|| vec![1., 1., 2., 2., 4., 4.]),
    )?;
    offset_sheet(base, distance, trimmed)
}

pub fn closed_offset(rational: bool, distance: f64) -> Result<Arc<Part>, Box<dyn Error>> {
    let controls = [
        3. * Vector3::X,
        3. * Vector3::Y,
        -3. * Vector3::X,
        -3. * Vector3::Y,
    ];
    let base = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new((-3..=7).map(f64::from).collect(), 3, true)?,
        golf_core::nurbs::KnotVector::bezier(1)?,
        (0..7)
            .flat_map(|i| [controls[i % 4], controls[i % 4] + 2. * Vector3::Z])
            .collect(),
        rational.then(|| {
            (0..14)
                .map(|i| if (i / 2) % 2 == 0 { 1. } else { 2. })
                .collect()
        }),
    )?;
    offset_sheet(base, distance, true)
}

fn offset_sheet(
    base: golf_core::nurbs::SplineSurface,
    distance: f64,
    trimmed: bool,
) -> Result<Arc<Part>, Box<dyn Error>> {
    let (base, back) = golf_core::geometry::NurbsSurface::standardised(base)?;
    let (lo, hi) = base.spline().domain();
    let offset = Offset::new(
        Arc::new(base.into()),
        distance,
        [UVmm(lo), UVmm(hi)],
        &OffsetOptions::default(),
    )?;
    let surface = Arc::new(Placed::new(
        golf_core::geometry::Surface::from(offset),
        golf_spaces::Rigid::new(back).expect("finite placement"),
    ));
    let fraction = if trimmed { 0.1 } else { 0. };
    let low = lo + (hi - lo) * fraction;
    let high = hi - (hi - lo) * fraction;
    let corners = [
        low,
        Point2::new(high.x, low.y),
        high,
        Point2::new(low.x, high.y),
    ];
    let mut operation = golf_core::part::Operation::construction()?;
    let mut batch = operation.batch()?;
    let support = batch.add_surface(surface.geometry.clone())?;
    let vertices = corners.map(|uv| {
        batch
            .add_vertex(back * surface.geometry.point(UVmm(uv)), BASE_TOLERANCE)
            .expect("the tolerance is valid")
    });
    let coedges = (0..corners.len())
        .map(|i| {
            let next = (i + 1) % corners.len();
            let axis = i % 2;
            let mut a = corners[i];
            let mut b = corners[next];
            a[axis] = if i < 2 { lo[axis] } else { hi[axis] };
            b[axis] = if i < 2 { hi[axis] } else { lo[axis] };
            let (line, isometry) = Line::between(&a, &b)?;
            let pcurve = Pcurve::new(
                line.into(),
                golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
            );
            let curve = batch.add_surface_curve(support, Arc::new(pcurve.clone()))?;
            let edge = batch.add_edge(
                curve,
                back,
                (
                    Umm(line.length() * fraction),
                    Umm(line.length() * (1. - fraction)),
                ),
                [vertices[i], vertices[next]],
                BASE_TOLERANCE,
            )?;
            Ok::<_, Box<dyn Error>>(Coedge::new(edge, false).with_pcurve(Some(Arc::new(pcurve))))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let face = batch.add_face(support, back, true, vec![coedges], BASE_TOLERANCE)?;
    let shell = batch.add_shell(vec![face])?;
    batch.add_sheet(shell, None)?;
    batch.materialize()?;
    Ok(operation.commit()?.0.into())
}
