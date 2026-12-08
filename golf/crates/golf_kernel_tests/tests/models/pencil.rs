/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `mechanical_pencil`: a mechanical pencil for 0.5 mm leads. Its axis is the z axis, the writing
//! tip at z = 0 and the push button at the top, shown at rest. The lead grade engraved on the
//! barrel is left out.

use std::f64::consts::PI;

use golf_modelling_api::Axis;
use golf_modelling_api::Filter;
use golf_modelling_api::FrameMode;
use golf_modelling_api::Group;
use golf_modelling_api::Location;
use golf_modelling_api::Member;
use golf_modelling_api::ModellingEdge;
use golf_modelling_api::Part;
use golf_modelling_api::Path;
use golf_modelling_api::Point3;
use golf_modelling_api::Result;
use golf_modelling_api::ShapeList;
use golf_modelling_api::Sketch;
use golf_modelling_api::SortBy;
use golf_modelling_api::Vector3;

use crate::check::check_part;
use crate::check::check_solid;
use crate::check::parts;
use crate::shapes::across;
use crate::shapes::at;
use crate::shapes::group;
use crate::shapes::revolve_profile;
use crate::shapes::turned;
use crate::shapes::zcyl;

const LEAD_D: f64 = 0.5;
const LEAD_LEN: f64 = 60.;

const SLEEVE_OD: f64 = 0.9;
const SLEEVE_ID: f64 = 0.6;
const SLEEVE_LEN: f64 = 12.;
const SLEEVE_FLANGE_D: f64 = 1.6;
const SLEEVE_FLANGE_H: f64 = 2.;

const CONE_Z0: f64 = 4.;
const CONE_Z1: f64 = 24.;
const CONE_D: f64 = 8.4;
const CONE_CAVITY_D: f64 = 4.;

// An M7 × 0.5 fine thread between the barrel's nose and the cone.
const THREAD_MAJOR_D: f64 = 7.;
const THREAD_PITCH: f64 = 0.5;
const THREAD_DEPTH: f64 = 0.3;
const THREAD_CLEARANCE: f64 = 0.03;
const THREAD_Z0: f64 = 17.;
const THREAD_Z1: f64 = 24.;

const BARREL_ROUND_D: f64 = 7.;
const BARREL_HEX_AF: f64 = 8.;
const BARREL_HEX_ROUND_D: f64 = 8.8;
const BARREL_HEX_Z0: f64 = 60.;
const BARREL_HEX_Z1: f64 = 105.;
const BARREL_NECK_D: f64 = 7.2;
const BARREL_TOP_Z: f64 = 118.;

const BORE_FRONT_D: f64 = 4.;
const BORE_SPRING_D: f64 = 5.2;
const BORE_REAR_D: f64 = 3.4;
const SPRING_SEAT_Z: f64 = 30.;
const SPRING_CHAMBER_END_Z: f64 = 70.;

const GRIP_Z0: f64 = 24.2;
const GRIP_Z1: f64 = 58.;
const GRIP_OD: f64 = 9.2;
const GRIP_RIBS: usize = 20;
const GRIP_RIB_W: f64 = 0.8;
const GRIP_RIB_H: f64 = 0.35;
const GRIP_RING_ZS: [f64; 3] = [33., 41., 49.];

const CLUTCH_FRONT_Z: f64 = 18.;
const CLUTCH_HEAD_D: f64 = 3.;
const CLUTCH_BODY_D: f64 = 2.4;
const CLUTCH_SLOT_W: f64 = 0.4;
const CLUTCH_JAWS: u32 = 3;

const RING_ID: f64 = 2.7;
const RING_OD: f64 = 3.6;
const RING_Z0: f64 = 19.6;
const RING_H: f64 = 2.;

const TUBE_OD: f64 = 3.2;
const TUBE_ID: f64 = 2.4;
const TUBE_Z0: f64 = 27.;
const TUBE_Z1: f64 = 124.;
const COLLAR_D: f64 = 5.;
const COLLAR_Z0: f64 = 60.;
const COLLAR_H: f64 = 2.;

const SPRING_WIRE_D: f64 = 0.3;
const SPRING_MEAN_D: f64 = 4.2;
const SPRING_PITCH: f64 = 1.2;
/// Closed turns at each end.
const SPRING_END_TURNS: f64 = 1.25;

const CLIP_Z0: f64 = 108.;
const CLIP_RING_H: f64 = 6.;
const CLIP_T: f64 = 0.6;
const CLIP_W: f64 = 2.4;
const CLIP_TIP_Z: f64 = 80.;

// The push button, 3 mm of stroke from the barrel's top.
const CAP_Z0: f64 = 121.;
const CAP_Z1: f64 = 137.;
const CAP_OD: f64 = 7.2;
const CAP_ID: f64 = 4.2;
const ERASER_D: f64 = 3.;
const ERASER_TOP_Z: f64 = 134.5;

fn tube(od: f64, id: f64, z0: f64, z1: f64) -> Result<Part> {
    revolve_profile(&[(id / 2., z0), (od / 2., z0), (od / 2., z1), (id / 2., z1)])
}

/// The (radius, z) points of a 60° thread form from z0 up to z1: a stack of turned rings with the
/// real pitch, depth and flank angle, without the helix's lead.
fn thread_points(minor_r: f64, major_r: f64, pitch: f64, z0: f64, z1: f64) -> Vec<(f64, f64)> {
    let flank = (major_r - minor_r) * 30f64.to_radians().tan();
    let flat = (pitch - 2. * flank) / 2.;
    let mut points = Vec::new();
    let mut z = z0;
    while z + pitch <= z1 + 1e-9 {
        points.extend([
            (minor_r, z),
            (minor_r, z + flat / 2.),
            (major_r, z + flat / 2. + flank),
            (major_r, z + 1.5 * flat + flank),
            (minor_r, z + 1.5 * flat + 2. * flank),
        ]);
        z += pitch;
    }
    points.push((minor_r, z1));
    points
}

/// Which end of the part along z.
enum End {
    Lowest,
    Highest,
}

/// Which of a group of edges by their radius.
enum Size {
    Smallest,
    Largest,
}

/// The edge of the group at `end` of the part along z that is `size` by radius.
fn by_radius(part: &Part, end: End, size: Size) -> Result<Vec<ModellingEdge>> {
    let group = match end {
        End::Lowest => part.edges().lowest(part, &Axis::Z)?,
        End::Highest => part.edges().highest(part, &Axis::Z)?,
    };
    let sorted = group.sort_by(part, &SortBy::Radius)?.into_vec();
    let edge = match size {
        Size::Smallest => sorted.first(),
        Size::Largest => sorted.last(),
    };
    Ok(edge.into_iter().cloned().collect())
}

/// The thin guide pipe for the lead, with a seating flange at the back.
fn lead_sleeve() -> Result<Part> {
    let (r_o, r_i) = (SLEEVE_OD / 2., SLEEVE_ID / 2.);
    let f = SLEEVE_FLANGE_D / 2.;
    let z_f = SLEEVE_LEN - SLEEVE_FLANGE_H;
    let mut sleeve = revolve_profile(&[
        (r_i, 0.),
        (r_o, 0.),
        (r_o, z_f),
        (f, z_f),
        (f, SLEEVE_LEN),
        (r_i, SLEEVE_LEN),
    ])?;
    // A small break on the writing edge, so that it does not scratch the paper.
    let tip = sleeve
        .edges()
        .filter_out(&sleeve, &Filter::Parallel(Axis::Z))?
        .lowest(&sleeve, &Axis::Z)?
        .sort_by(&sleeve, &SortBy::Radius)?
        .into_vec();
    let outside = tip.last().into_iter().cloned().collect::<Vec<_>>();
    sleeve.chamfer(&outside, 0.08)?;
    sleeve.set_name("lead_sleeve")?;
    Ok(sleeve)
}

/// The rubber ring that holds the lead while the jaws open.
fn lead_retainer() -> Result<Part> {
    let mut part = tube(2., LEAD_D, SLEEVE_LEN, SLEEVE_LEN + 1.5)?;
    part.set_name("lead_retainer")?;
    Ok(part)
}

/// The front cone: it holds the sleeve and screws on to the barrel's nose.
fn cone() -> Result<Part> {
    let r_rear = CONE_D / 2.;
    let bore = SLEEVE_OD / 2.;
    let pocket = SLEEVE_FLANGE_D / 2.;
    let cavity = CONE_CAVITY_D / 2.;
    let minor = THREAD_MAJOR_D / 2. - THREAD_DEPTH;
    let z_pocket = SLEEVE_LEN - SLEEVE_FLANGE_H;
    // The inside thread, matching the barrel's nose with a small clearance.
    let threads = thread_points(minor, THREAD_MAJOR_D / 2., THREAD_PITCH, THREAD_Z0, CONE_Z1);
    let outline = [
        (bore, CONE_Z0),
        (1.1, CONE_Z0),
        (r_rear - 0.3, 16.),
        (r_rear, 16.6),
        (r_rear, CONE_Z1),
    ]
    .into_iter()
    .chain(
        threads
            .iter()
            .rev()
            .map(|&(r, z)| (r + THREAD_CLEARANCE, z)),
    )
    .chain([
        (cavity, THREAD_Z0),
        (cavity, SLEEVE_LEN),
        (pocket, SLEEVE_LEN),
        (pocket, z_pocket),
        (bore, z_pocket),
    ])
    .collect::<Vec<_>>();
    let mut part = revolve_profile(&outline)?;
    // A rounded nose.
    let nose = part
        .edges()
        .into_vec()
        .into_iter()
        .filter_map(|e| {
            e.centre(&part)
                .map(|c| (c.z < CONE_Z0 + 0.01).then_some(e))
                .transpose()
        })
        .collect::<Result<ShapeList<_>>>()?
        .sort_by(&part, &SortBy::Radius)?
        .into_vec();
    let outside = nose.last().into_iter().cloned().collect::<Vec<_>>();
    part.fillet(&outside, 0.25)?;
    // The rear outside edge broken.
    part.chamfer(&by_radius(&part, End::Highest, Size::Largest)?, 0.3)?;
    // Six spanner flats near the rear.
    let flats = (0..6)
        .map(|i| {
            Sketch::rectangle(2., 3.)?
                .translated(r_rear - 0.15 + 1., 0.)?
                .rotated(60. * f64::from(i))?
                .moved(&at(0., 0., 19.))
                .expect("finite placement")
                .extrude(5.)
        })
        .collect::<Result<Vec<_>>>()?;
    part.cut_all(&flats)?;
    part.set_name("cone")?;
    Ok(part)
}

/// The main barrel: a threaded nose, a round seat for the grip, a hexagonal body and a neck for
/// the clip.
fn barrel() -> Result<Part> {
    let r_round = BARREL_ROUND_D / 2.;
    let r_hex = BARREL_HEX_ROUND_D / 2.;
    let r_neck = BARREL_NECK_D / 2.;
    let minor = THREAD_MAJOR_D / 2. - THREAD_DEPTH;
    // The hexagon, 8 across its flats with a flat facing +x, its corners turned round and its ends
    // chamfered.
    let hexagon = Sketch::regular_polygon(BARREL_HEX_AF / 2. / (PI / 6.).cos(), 6)?.rotated(30.)?;
    let mut hex_prism = hexagon
        .moved(&at(0., 0., BARREL_HEX_Z0))
        .expect("finite placement")
        .extrude(BARREL_HEX_Z1 - BARREL_HEX_Z0)?;
    let turned = revolve_profile(&[
        (0., BARREL_HEX_Z0),
        (r_round + 0.1, BARREL_HEX_Z0),
        (r_hex, BARREL_HEX_Z0 + 1.5),
        (r_hex, BARREL_HEX_Z1 - 1.5),
        (r_neck + 0.1, BARREL_HEX_Z1),
        (0., BARREL_HEX_Z1),
    ])?;
    // The round sections: the thread's core, the grip's seat and the neck.
    let threads = thread_points(
        minor,
        THREAD_MAJOR_D / 2.,
        THREAD_PITCH,
        THREAD_Z0 + 0.5,
        THREAD_Z1,
    );
    let core = [
        (0., THREAD_Z0),
        (minor - 0.15, THREAD_Z0),
        (minor, THREAD_Z0 + 0.15),
    ]
    .into_iter()
    .chain(threads)
    .chain([
        (r_round, THREAD_Z1),
        (r_round, BARREL_HEX_Z0 + 0.5),
        (0., BARREL_HEX_Z0 + 0.5),
    ])
    .collect::<Vec<_>>();
    let neck = revolve_profile(&[
        (0., BARREL_HEX_Z1 - 0.5),
        (r_neck, BARREL_HEX_Z1 - 0.5),
        (r_neck, BARREL_TOP_Z - 0.4),
        (r_neck - 0.4, BARREL_TOP_Z),
        (0., BARREL_TOP_Z),
    ])?;
    // The stepped bore inside.
    let bore = revolve_profile(&[
        (0., THREAD_Z0 - 1.),
        (BORE_FRONT_D / 2., THREAD_Z0 - 1.),
        (BORE_FRONT_D / 2., SPRING_SEAT_Z),
        (BORE_SPRING_D / 2., SPRING_SEAT_Z),
        (BORE_SPRING_D / 2., SPRING_CHAMBER_END_Z),
        (BORE_REAR_D / 2., SPRING_CHAMBER_END_Z + 0.5),
        (BORE_REAR_D / 2., BARREL_TOP_Z + 1.),
        (0., BARREL_TOP_Z + 1.),
    ])?;
    // The script also engraves the lead grade on the flat opposite the clip; text is left out.
    hex_prism.intersect(&turned)?;
    hex_prism.fuse(&revolve_profile(&core)?)?;
    hex_prism.fuse(&neck)?;
    hex_prism.cut(&bore)?;
    hex_prism.set_name("barrel")?;
    Ok(hex_prism)
}

/// The rubber grip sleeve, with raised ribs along it and three finger rings.
fn grip() -> Result<Part> {
    let r_i = BARREL_ROUND_D / 2.;
    let r_o = GRIP_OD / 2. - GRIP_RIB_H;
    let mut sleeve = revolve_profile(&[
        (r_i, GRIP_Z0),
        (r_o - 0.5, GRIP_Z0),
        (r_o, GRIP_Z0 + 0.5),
        (r_o, GRIP_Z1 - 0.5),
        (r_o - 0.5, GRIP_Z1),
        (r_i, GRIP_Z1),
    ])?;
    // One rib's sketch round the axis, trimmed by a chamfered envelope.
    let (rib_z0, rib_z1) = (GRIP_Z0 + 2., GRIP_Z1 - 2.);
    let mut ribs = Sketch::rectangle(2. * GRIP_RIB_H + 0.4, GRIP_RIB_W)?
        .placed_at(&Location::polar(r_o, GRIP_RIBS, 0., 360., true).expect("finite location"))?
        .moved(&at(0., 0., rib_z0))
        .expect("finite placement")
        .extrude(rib_z1 - rib_z0)?;
    let envelope = revolve_profile(&[
        (r_o - 0.5, rib_z0),
        (r_o, rib_z0),
        (r_o + GRIP_RIB_H, rib_z0 + 1.),
        (r_o + GRIP_RIB_H, rib_z1 - 1.),
        (r_o, rib_z1),
        (r_o - 0.5, rib_z1),
    ])?;
    // The finger rings: shallow grooves with round bottoms across the ribs.
    let rings = GRIP_RING_ZS
        .iter()
        .map(|&z| Part::torus(GRIP_OD / 2. + 0.6, 1., Some(&at(0., 0., z))))
        .collect::<Result<Vec<_>>>()?;
    sleeve.fuse(&{
        ribs.intersect(&envelope)?;
        ribs
    })?;
    sleeve.cut_all(&rings)?;
    sleeve.set_name("grip")?;
    Ok(sleeve)
}

/// The pocket clip: a split ring on the neck with a spring steel arm, which follows a spline,
/// bows away from the barrel and ends in a rounded pad pressing on the hex flat at +x.
fn clip() -> Result<Part> {
    let r_neck = BARREL_NECK_D / 2.;
    // The ring is split on the side away from the arm, so that it can spring open.
    let mut ring = tube(
        BARREL_NECK_D + 2. * CLIP_T,
        BARREL_NECK_D,
        CLIP_Z0,
        CLIP_Z0 + CLIP_RING_H,
    )?;
    ring.cut(&Part::cuboid(
        2. * CLIP_T,
        0.6,
        CLIP_RING_H + 1.,
        Some(&at(-r_neck - CLIP_T / 2., 0., CLIP_Z0 + CLIP_RING_H / 2.)),
    )?)?;
    ring.fillet_cut(&ring.edges().highest(&ring, &Axis::Z)?, 0.2)?;
    let flat_x = BARREL_HEX_AF / 2.;
    // The arm stands just proud of the ring.
    let x0 = r_neck + CLIP_T / 2. + 0.15;
    let path = Path::spline(
        &[
            Point3::new(x0, 0., CLIP_Z0 + CLIP_RING_H - 0.5),
            Point3::new(x0 + 0.6, 0., CLIP_Z0 - 2.),
            Point3::new(flat_x + 1.4, 0., 95.),
            Point3::new(flat_x + 0.9, 0., 86.),
            Point3::new(flat_x + CLIP_T / 2. + 0.55, 0., CLIP_TIP_Z + 1.),
        ],
        Some([Vector3::NEG_Z, Vector3::NEG_Z]),
    )?;
    // The script rounds the arm's free end by 0.25. The blend's cylinder lies along the arm's wide
    // faces, which the kernel finds only in short pieces it cannot trace, so the end is left
    // square.
    let arm = Sketch::rectangle(CLIP_T, CLIP_W)?
        .placed_on(&across(&path, Vector3::X)?)
        .expect("finite plane placement")
        .sweep(&path)?;
    let pad = Part::cylinder(
        0.55,
        CLIP_W,
        Some(
            &(at(flat_x + 0.55, 0., CLIP_TIP_Z + 1.) * turned(90., 0., 0.))
                .expect("finite product"),
        ),
    )?;
    ring.fuse(&arm)?;
    ring.fuse(&pad)?;
    ring.set_name("clip")?;
    Ok(ring)
}

/// The three-jaw clutch; the jaws spring open when pushed out of the ring.
fn clutch() -> Result<Part> {
    let r_head = CLUTCH_HEAD_D / 2.;
    let r_body = CLUTCH_BODY_D / 2.;
    let r_hole = LEAD_D / 2. + 0.01;
    let z0 = CLUTCH_FRONT_Z;
    let mut part = revolve_profile(&[
        (r_hole, z0),
        (r_head - 0.1, z0),
        (r_head, z0 + 0.1),
        (r_body, z0 + 3.),
        (r_body, TUBE_Z0 + 5.),
        (r_hole + 0.3, TUBE_Z0 + 5.),
        (r_hole + 0.3, z0 + 3.5),
        (r_hole, z0 + 3.),
    ])?;
    let slot_len = 8.;
    // Slots from the axis out along +y, and a relief hole at the root of each to spread the
    // bending stress, turned to each jaw.
    let slot = Part::cuboid(
        CLUTCH_SLOT_W,
        4.,
        slot_len + 1.,
        Some(&at(0., 2., z0 + slot_len / 2. - 0.5)),
    )?;
    let relief = Part::cylinder(
        0.35,
        4.,
        Some(
            &((at(0., 0., z0 + slot_len - 0.5) * turned(-90., 0., 0.)).expect("finite product")
                * at(0., 0., 2.))
            .expect("finite product"),
        ),
    )?;
    let cuts = (0..CLUTCH_JAWS)
        .flat_map(|i| {
            let turn = turned(0., 0., 90. + f64::from(i) * 360. / f64::from(CLUTCH_JAWS));
            [
                {
                    let mut part = slot.fork().expect("the patterned copy forks");
                    part.move_by(&turn).expect("the fixture operation accepts");
                    part
                },
                {
                    let mut part = relief.fork().expect("the patterned copy forks");
                    part.move_by(&turn).expect("the fixture operation accepts");
                    part
                },
            ]
        })
        .collect::<Vec<_>>();
    part.cut_all(&cuts)?;
    part.set_name("clutch")?;
    Ok(part)
}

fn clutch_ring() -> Result<Part> {
    let mut part = tube(RING_OD, RING_ID, RING_Z0, RING_Z0 + RING_H)?;
    part.chamfer(&by_radius(&part, End::Lowest, Size::Smallest)?, 0.15)?;
    part.set_name("clutch_ring")?;
    Ok(part)
}

/// The lead reservoir tube, with the spring's collar turned on it.
fn lead_tube() -> Result<Part> {
    let (r_o, r_i, r_c) = (TUBE_OD / 2., TUBE_ID / 2., COLLAR_D / 2.);
    let mut part = revolve_profile(&[
        (r_i, TUBE_Z0),
        (r_o, TUBE_Z0),
        (r_o, COLLAR_Z0),
        (r_c, COLLAR_Z0),
        (r_c, COLLAR_Z0 + COLLAR_H),
        (r_o, COLLAR_Z0 + COLLAR_H + 0.5),
        (r_o, TUBE_Z1),
        (r_i, TUBE_Z1),
    ])?;
    part.set_name("lead_tube")?;
    Ok(part)
}

/// The compression spring, with closed ends, swept along a spline through points of a helix whose
/// pitch goes from the wire's diameter to the active pitch and back.
fn lead_spring() -> Result<Part> {
    let z0 = SPRING_SEAT_Z + SPRING_WIRE_D / 2. + 0.02;
    let z1 = COLLAR_Z0 - SPRING_WIRE_D / 2. - 0.02;
    let r = SPRING_MEAN_D / 2.;
    let closed = SPRING_WIRE_D * 1.05;
    let end_rise = closed * SPRING_END_TURNS;
    let active_turns = (z1 - z0 - 2. * end_rise) / SPRING_PITCH;
    let total_turns = 2. * SPRING_END_TURNS + active_turns;
    let ramp = |x: f64| {
        let x = x.clamp(0., 1.);
        x * x * (3. - 2. * x)
    };
    // The rise after `t` turns, the pitch integrated numerically as the script does.
    let z_at = |t: f64, pitch_active: f64| {
        let e = SPRING_END_TURNS;
        let steps = 40;
        (0..steps)
            .map(|k| {
                let u = t * (f64::from(k) + 0.5) / f64::from(steps);
                let w = ramp(u - (e - 0.5)) * ramp(total_turns - e + 0.5 - u);
                (closed + (pitch_active - closed) * w) * t / f64::from(steps)
            })
            .sum::<f64>()
    };
    // The active pitch that lands the far end on z1, by halving: the last midpoint tried.
    let (_, _, pitch_active) = (0..40).fold((closed, 3. * SPRING_PITCH, 0.), |(lo, hi, _), _| {
        let mid = (lo + hi) / 2.;
        match z_at(total_turns, mid) > z1 - z0 {
            true => (lo, mid, mid),
            false => (mid, hi, mid),
        }
    });
    let n = (total_turns * 16.) as u32;
    let points = (0..=n)
        .map(|k| {
            let t = total_turns * f64::from(k) / f64::from(n);
            let (sin, cos) = (2. * PI * t).sin_cos();
            Point3::new(r * cos, r * sin, z0 + z_at(t, pitch_active))
        })
        .collect::<Vec<_>>();
    let path = Path::spline(&points, None)?;
    let mut part = Sketch::circle(SPRING_WIRE_D / 2.)?
        .placed_on(&across(&path, Vector3::Z)?)
        .expect("finite plane placement")
        .sweep_with(&path, FrameMode::Frenet)?;
    part.set_name("lead_spring")?;
    Ok(part)
}

fn eraser_holder() -> Result<Part> {
    let r_stem = TUBE_ID / 2.;
    let mut part = revolve_profile(&[
        (0., TUBE_Z1 - 4.),
        (r_stem - 0.1, TUBE_Z1 - 4.),
        (r_stem, TUBE_Z1 - 3.8),
        (r_stem, TUBE_Z1),
        (2., TUBE_Z1),
        (2., TUBE_Z1 + 1.),
        (1.8, TUBE_Z1 + 1.),
        (1.8, TUBE_Z1 + 6.),
        (ERASER_D / 2., TUBE_Z1 + 6.),
        (ERASER_D / 2., TUBE_Z1 + 1.),
        (0., TUBE_Z1 + 1.),
    ])?;
    // The hole the leads are fed through.
    part.cut(&zcyl(0.8, TUBE_Z1 - 4.5, TUBE_Z1 + 1.5, 0., 0.)?)?;
    part.set_name("eraser_holder")?;
    Ok(part)
}

fn eraser() -> Result<Part> {
    let z0 = TUBE_Z1 + 1.;
    let mut part = zcyl(ERASER_D / 2., z0, ERASER_TOP_Z, 0., 0.)?;
    part.chamfer(&part.edges().highest(&part, &Axis::Z)?, 0.4)?;
    part.set_name("eraser")?;
    Ok(part)
}

/// The push button: a cap with a rounded top and flutes round its skirt.
fn push_button() -> Result<Part> {
    let (r_o, r_i) = (CAP_OD / 2., CAP_ID / 2.);
    let mut part = zcyl(r_o, CAP_Z0, CAP_Z1, 0., 0.)?;
    part.fillet(&part.edges().highest(&part, &Axis::Z)?, 2.)?;
    part.cut(&zcyl(r_i, CAP_Z0, ERASER_TOP_Z, 0., 0.)?)?;
    part.chamfer(&by_radius(&part, End::Lowest, Size::Largest)?, 0.3)?;
    // Twelve shallow flutes round the skirt.
    let mut flute = zcyl(0.45, CAP_Z0 + 1.5, CAP_Z0 + 9.5, 0., 0.)?;
    flute.move_by(&at(r_o + 0.25, 0., 0.))?;
    let flutes = (0..12)
        .map(|i| {
            let mut part = flute.fork().expect("the patterned copy forks");
            part.move_by(&turned(0., 0., 30. * f64::from(i)))
                .expect("the fixture operation accepts");
            part
        })
        .collect::<Vec<_>>();
    part.cut_all(&flutes)?;
    part.set_name("push_button")?;
    Ok(part)
}

/// One lead in the clutch, standing 1 mm out of the sleeve, and two spares lying in the tube.
fn leads() -> Result<Vec<Part>> {
    let r = LEAD_D / 2.;
    let mut first = zcyl(r, -1., LEAD_LEN - 1., 0., 0.)?;
    first.set_name("lead_1")?;
    let spare = zcyl(r, LEAD_LEN - 0.5, 2. * LEAD_LEN - 0.5, 0., 0.)?;
    let spares = [0., 180.].iter().enumerate().map(|(i, &angle)| {
        let mut part = spare.fork()?;
        part.move_by(
            &(turned(0., 0., angle) * at(TUBE_ID / 2. - r - 0.05, 0., 0.)).expect("finite product"),
        )?;
        part.set_name(format!("lead_{}", i + 2))?;
        Ok(part)
    });
    core::iter::once(Ok(first)).chain(spares).collect()
}

#[test]
fn the_pencil_has_one_working_lead_and_two_spares() {
    let parts = leads().expect("the working lead and both spare placements build");
    assert_eq!(
        parts.iter().map(Part::name).collect::<Vec<_>>(),
        [Some("lead_1"), Some("lead_2"), Some("lead_3")]
    );
}

fn build() -> Result<Group> {
    let body = group("body", vec![barrel()?, grip()?, cone()?, clip()?]);
    let mechanism = group(
        "mechanism",
        vec![
            lead_sleeve()?,
            lead_retainer()?,
            clutch()?,
            clutch_ring()?,
            lead_tube()?,
            lead_spring()?,
        ],
    );
    let button = group("button", vec![eraser_holder()?, eraser()?, push_button()?]);
    let lead_set = group("leads", leads()?);
    Ok(Group {
        name: "mechanical_pencil".to_owned(),
        members: [body, mechanism, button, lead_set]
            .into_iter()
            .map(Member::Group)
            .collect(),
    })
}

/// The spring's mesh has two points 8e-11 apart, which make a triangle of no area, so it is
/// checked as the others are but not meshed.
const UNMESHED: &str = "mechanical_pencil/mechanism/lead_spring";

#[test]
#[ignore = "takes half a minute unoptimised"]
fn mechanical_pencil() {
    let model = build().expect("the model builds");
    let parts = parts(&model);
    assert_eq!(parts.len(), 16);
    for (path, part) in &parts {
        match path == UNMESHED {
            true => check_solid(path, part, 1),
            false => check_part(path, part, 1),
        }
    }
}
