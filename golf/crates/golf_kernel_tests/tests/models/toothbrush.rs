/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `electric_toothbrush`: an oscillating electric toothbrush with its charging base. The handle
//! stands on the z axis with its bottom at z = 0, the button side facing +y, and its two shells
//! part on the plane y = 0.

use std::sync::OnceLock;

use golf_modelling_api::Axis;
use golf_modelling_api::CurveKind;
use golf_modelling_api::Filter;
use golf_modelling_api::Group;
use golf_modelling_api::Keep;
use golf_modelling_api::Location;
use golf_modelling_api::Member;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Result;
use golf_modelling_api::Sketch;
use golf_modelling_api::SortBy;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::Vector3;

use crate::check::check_part;
use crate::check::parts;
use crate::shapes::at;
use crate::shapes::group;
use crate::shapes::revolve_profile;
use crate::shapes::zcyl;

// Handle outline: z, width along x, depth along y, corner radius.
const HANDLE_SECTIONS: [(f64, f64, f64, f64); 5] = [
    (0., 30., 27., 9.),
    (10., 31., 28., 10.),
    (70., 32., 28., 11.),
    (130., 27., 25., 10.),
    (165., 22., 21., 9.),
];
const HANDLE_TOP_Z: f64 = 165.;
const WALL: f64 = 1.8;
const DRAFT_ANGLE: f64 = 1.;

const CHARGE_RECESS_D: f64 = 10.5;
const CHARGE_RECESS_DEPTH: f64 = 22.;
const CHARGE_CUP_WALL: f64 = 1.2;

const BOSS_D: f64 = 5.;
const BOSS_HOLE_D: f64 = 1.6;
const BOSS_TOP_Y: f64 = -2.;
const BOSS_POSITIONS: [(f64, f64); 4] = [(-10., 30.), (10., 30.), (-9., 100.), (9., 100.)];

const RIB_T: f64 = 1.2;
const RIB_H: f64 = 3.;
const RIB_ZS: [f64; 3] = [40., 58., 76.];

const SNAP_ZS: [f64; 2] = [50., 140.];
const SNAP_W: f64 = 5.;
const SNAP_T: f64 = 1.2;
const SNAP_REACH: f64 = 3.;

const BUTTON_Z: f64 = 125.;
const BUTTON_W: f64 = 9.;
const BUTTON_L: f64 = 18.;
const BUTTON_RECESS: f64 = 0.8;
const PLUNGER_D: f64 = 4.;

const CHASSIS_Z0: f64 = 25.;
const CHASSIS_Z1: f64 = 112.;
const CHASSIS_T: f64 = 1.5;
const SCREW_HEAD_D: f64 = 3.8;
const SCREW_HEAD_H: f64 = 1.3;

const BATTERY_D: f64 = 10.;
const BATTERY_L: f64 = 44.;
const BATTERY_Z0: f64 = 26.;
const DEVICE_Y: f64 = 4.6;

const MOTOR_D: f64 = 11.;
const MOTOR_L: f64 = 24.;
const MOTOR_Z0: f64 = 86.;
const MOTOR_X: f64 = -4.5;
const MOTOR_Y: f64 = 5.2;
const MOTOR_SHAFT_D: f64 = 1.5;

const CAM_D: f64 = 6.;
const CAM_H: f64 = 2.;
const CAM_ECCENTRICITY: f64 = 0.8;
const CAM_PIN_D: f64 = 1.5;

const SHAFT_D: f64 = 3.;
const SHAFT_FLAT: f64 = 0.5;
const SHAFT_Z0: f64 = 116.;
const SHAFT_Z1: f64 = 205.;

const FORK_Z0: f64 = 116.5;
const FORK_H: f64 = 2.5;
const BRIDGE_Z0: f64 = 122.;
const BRIDGE_H: f64 = 4.;
const BUSHING_OD: f64 = 5.;
const BUSHING_L: f64 = 4.;

const SPIGOT_D: f64 = 12.;
const SPIGOT_Z1: f64 = 185.;
const ORING_Z: f64 = 172.;
const ORING_CS: f64 = 1.2;

const NECK_Z1: f64 = 230.;
const HEAD_Z: f64 = 245.;
const DISC_D: f64 = 11.6;
const DISC_T: f64 = 3.;
const DISC_Y0: f64 = 1.2;
const TUFT_D: f64 = 1.3;
const TUFT_HOLE_D: f64 = 1.4;
const TUFT_LEN: f64 = 9.;
const TUFT_RINGS: [(f64, usize); 3] = [(0., 1), (2.3, 6), (4.4, 12)];

const BASE_W: f64 = 70.;
const BASE_D: f64 = 56.;
const BASE_R: f64 = 14.;
const BASE_Z0: f64 = -14.;
const BASE_TOP_Z: f64 = 2.;
const BASE_WALL: f64 = 2.;
const DISH_FLOOR: f64 = 1.5;
const BASE_DRAFT: f64 = 6.;
const POST_D: f64 = 10.;
const POST_H: f64 = 20.;
const FOOT_D: f64 = 8.;
const FOOT_H: f64 = 1.6;

/// build123d's default angle between a countersink's sides, in degrees.
const COUNTERSINK_ANGLE: f64 = 82.;

fn cuboid(at_x: f64, at_y: f64, at_z: f64, x: f64, y: f64, z: f64) -> Result<Part> {
    Part::cuboid(x, y, z, Some(&at(at_x, at_y, at_z)))
}

/// A cylinder along the y axis through (x, z), from y0 to y1.
fn ycyl(r: f64, y0: f64, y1: f64, x: f64, z: f64) -> Result<Part> {
    Part::cylinder(
        r,
        y1 - y0,
        Some(
            &(at(x, (y0 + y1) / 2., z)
                * Location::rotation(-90., 0., 0.).expect("finite location"))
            .expect("finite product"),
        ),
    )
}

/// A rounded rectangle on the plane z = `z`.
fn rounded_at(z: f64, w: f64, d: f64, r: f64) -> Result<Sketch> {
    Ok(Sketch::rounded_rectangle(w, d, r)?
        .moved(&at(0., 0., z))
        .expect("finite placement"))
}

/// The handle's form as a loft of its rounded rectangles, each inset by `inset`.
fn handle_loft(inset: f64) -> Result<Part> {
    let sections = HANDLE_SECTIONS
        .iter()
        .map(|&(z, w, d, r)| rounded_at(z, w - 2. * inset, d - 2. * inset, r - inset))
        .collect::<Result<Vec<_>>>()?;
    Part::loft(&sections, golf_modelling_api::LoftMatching::Length)
}

/// Half the handle's width at height `z`, inset by `inset`, linear between its sections.
fn handle_half_width(z: f64, inset: f64) -> f64 {
    let w = HANDLE_SECTIONS
        .windows(2)
        .find(|w| w[0].0 <= z && z <= w[1].0)
        .expect("the height is between the handle's first and last sections");
    let t = (z - w[0].0) / (w[1].0 - w[0].0);
    (w[0].1 + (w[1].1 - w[0].1) * t) / 2. - inset
}

/// The inside of the moulding: the sections inset by the wall, from a wall above the bottom, and
/// open through the top.
fn handle_cavity() -> Result<Part> {
    let [(z0, w0, d0, r0), (z1, w1, d1, r1), ..] = HANDLE_SECTIONS;
    let f = WALL / (z1 - z0);
    let first = (
        WALL,
        w0 + (w1 - w0) * f,
        d0 + (d1 - d0) * f,
        r0 + (r1 - r0) * f,
    );
    let sections = core::iter::once(first)
        .chain(HANDLE_SECTIONS[1..].iter().copied())
        .map(|(z, w, d, r)| rounded_at(z, w - 2. * WALL, d - 2. * WALL, r - WALL))
        .collect::<Result<Vec<_>>>()?;
    let (zt, wt, dt, rt) = HANDLE_SECTIONS[4];
    let top_opening =
        rounded_at(zt - 1., wt - 2. * WALL, dt - 2. * WALL, rt - WALL)?.extrude(3.)?;
    let mut part = Part::loft(&sections, golf_modelling_api::LoftMatching::Length)?;
    part.fuse(&top_opening)?;
    Ok(part)
}

/// The moulded handle before it is split, and its outer form.
struct Handle {
    body: Part,
    outer: Part,
}

fn handle() -> Result<Handle> {
    let outer = handle_loft(0.)?;
    let r_in = CHARGE_RECESS_D / 2.;
    // A closed cup for the charger post in the bottom.
    let mut body = outer.fork()?;
    body.cut(&handle_cavity()?)?;
    body.fuse(&zcyl(
        r_in + CHARGE_CUP_WALL,
        0.,
        CHARGE_RECESS_DEPTH + CHARGE_CUP_WALL,
        0.,
        0.,
    )?)?;
    body.cut(&zcyl(r_in, -1., CHARGE_RECESS_DEPTH, 0., 0.)?)?;
    let rim = body
        .edges()
        .filter_by(&body, &Filter::Curve(CurveKind::Circle))?
        .filter_by_position(&body, &Axis::Z, -1e-6, 1e-6)?
        .into_vec()
        .into_iter()
        .filter_map(|e| {
            e.radius(&body)
                .map(|r| r.is_some_and(|r| (r - r_in).abs() < 1e-3).then_some(e))
                .transpose()
        })
        .collect::<Result<Vec<_>>>()?;
    body.chamfer(&rim, 0.5)?;
    Ok(Handle { body, outer })
}

/// The plane y = 0, its normal along +y.
fn parting() -> Result<Plane> {
    Plane::new(Point3::ZERO, Vector3::X, Vector3::Y)
}

/// A cantilever snap hook on the front shell reaching past the parting plane, its barb pointing
/// into a pocket in the rear shell's wall. The script mirrors the hook after clipping it to the
/// handle; here it is mirrored before, as the loft matches its sections' points by their share of
/// the way round from a corner, which is not its own mirror image, so a mirrored hook would lie
/// about 1e-4 off the other side.
fn snap_hook(x_sign: f64, z: f64, outer: &Part) -> Result<Part> {
    let x_wall = handle_half_width(z, WALL);
    let arm = cuboid(
        x_wall - SNAP_T / 2. + 1.,
        -SNAP_REACH / 2. + 1.,
        z,
        SNAP_T + 2.,
        SNAP_REACH + 2.,
        SNAP_W,
    )?;
    let barb = Sketch::polygon(&[
        Point2::new(x_wall - SNAP_T, -SNAP_REACH),
        Point2::new(x_wall + 0.8, -SNAP_REACH),
        Point2::new(x_wall - SNAP_T, -SNAP_REACH + 1.6),
    ])?
    .moved(&at(0., 0., z - SNAP_W / 2.))
    .expect("finite placement")
    .extrude(SNAP_W)?;
    let mut hook = arm;
    hook.fuse(&barb)?;
    if x_sign < 0. {
        hook.mirror_by(&Plane::YZ)?;
    }
    hook.intersect(outer)?;
    Ok(hook)
}

fn front_shell(handle: &Handle) -> Result<Part> {
    let mut front = handle.body.fork()?;
    front.split(&parting()?, Keep::Above)?;
    front = SNAP_ZS
        .into_iter()
        .flat_map(|z| [1., -1.].map(|sign| (sign, z)))
        .try_fold(front, |mut front, (sign, z)| {
            front.fuse(&snap_hook(sign, z, &handle.outer)?)?;
            Ok(front)
        })?;
    // The membrane recess and the plunger hole for the power button.
    let recess_plane = Plane::new(Point3::new(0., 20., BUTTON_Z), Vector3::Z, Vector3::NEG_Y)?;
    let mut pocket_tool = Sketch::slot_overall(BUTTON_L, BUTTON_W)?
        .placed_on(&recess_plane)
        .expect("finite plane placement")
        .extrude(20.)?;
    let mut skin = handle.outer.fork()?;
    skin.cut(&handle_loft(BUTTON_RECESS)?)?;
    front.cut(&{
        pocket_tool.intersect(&skin)?;
        pocket_tool
    })?;
    front.cut(&ycyl(PLUNGER_D / 2., 0., 20., 0., BUTTON_Z)?)?;
    front.set_name("front_shell")?;
    Ok(front)
}

/// A drafted screw boss standing on the rear wall, with a pilot hole.
fn boss(x: f64, z: f64, outer: &Part) -> Result<Part> {
    let mut b = ycyl(BOSS_D / 2., -20., BOSS_TOP_Y, x, z)?;
    let side = b
        .faces()
        .filter_by(&b, &Filter::Surface(SurfaceKind::Cylinder))?
        .into_vec();
    // The script gives the plane's normal alone; x is the direction build123d takes for it.
    let neutral = Plane::new(Point3::new(x, BOSS_TOP_Y, z), Vector3::X, Vector3::Y)?;
    b.draft(&side, &neutral, DRAFT_ANGLE)?;
    b.intersect(outer)?;
    b.cut(&ycyl(BOSS_HOLE_D / 2., -9., BOSS_TOP_Y + 1., x, z)?)?;
    Ok(b)
}

fn rear_shell(handle: &Handle) -> Result<Part> {
    let mut rear = handle.body.fork()?;
    rear.split(&parting()?, Keep::Below)?;
    // Reaching just into the wall, so that the features fuse with it.
    let inner = handle_loft(WALL - 0.2)?;
    rear = BOSS_POSITIONS
        .into_iter()
        .try_fold(rear, |mut rear, (x, z)| {
            rear.fuse(&boss(x, z, &handle.outer)?)?;
            Ok(rear)
        })?;
    // Stiffening ribs that follow the wall, stopping short of the chassis plate.
    let mut band = inner;
    band.cut(&handle_loft(WALL + RIB_H)?)?;
    rear = RIB_ZS.into_iter().try_fold(rear, |mut rear, z| {
        rear.fuse(&{
            let mut part = cuboid(0., -11.5, z, 40., 18., RIB_T)?;
            part.intersect(&band)?;
            part
        })?;
        Ok(rear)
    })?;
    // Pockets that take the snap hooks' barbs.
    for z in SNAP_ZS {
        let x_wall = handle_half_width(z, WALL);
        let mut pocket = cuboid(x_wall + 0.25, -SNAP_REACH + 0.6, z, 2.5, 2.2, SNAP_W + 0.4)?;
        rear.cut(&pocket)?;
        rear.cut(&{
            pocket.mirror_by(&Plane::YZ)?;
            pocket
        })?;
    }
    rear.set_name("rear_shell")?;
    Ok(rear)
}

/// The soft membrane that fills the recess, with a dome and a plunger stem.
fn button_membrane(handle: &Handle) -> Result<Part> {
    let plane = Plane::new(Point3::new(0., 0., BUTTON_Z), Vector3::Z, Vector3::Y)?;
    let mut pad = Sketch::slot_overall(BUTTON_L - 0.2, BUTTON_W - 0.2)?
        .placed_on(&plane)
        .expect("finite plane placement")
        .extrude(20.)?;
    pad.intersect(&{
        let mut part = handle.outer.fork()?;
        part.cut(&handle_loft(BUTTON_RECESS)?)?;
        part
    })?;
    let y_face = pad
        .faces()
        .sort_by(&pad, &SortBy::Axis(Axis::Y))?
        .reversed()
        .into_vec()[0]
        .centre(&pad)?
        .y;
    let mut dome = ycyl(2.8, y_face - 0.3, y_face + 1., 0., BUTTON_Z)?;
    let top = dome.edges().highest(&dome, &Axis::Y)?.into_vec();
    pad.fuse(&{
        dome.fillet(&top, 0.6)?;
        dome
    })?;
    pad.fuse(&ycyl(
        PLUNGER_D / 2. - 0.15,
        y_face - 4.5,
        y_face - 0.4,
        0.,
        BUTTON_Z,
    )?)?;
    pad.set_name("button_membrane")?;
    Ok(pad)
}

/// The moulded carrier: a back plate with saddles for the battery and motor, screw tabs, and a
/// bridge that carries the lower shaft bushing.
fn chassis() -> Result<Part> {
    let mut plate = cuboid(
        0.,
        BOSS_TOP_Y + CHASSIS_T / 2.,
        (CHASSIS_Z0 + CHASSIS_Z1) / 2.,
        40.,
        CHASSIS_T,
        CHASSIS_Z1 - CHASSIS_Z0,
    )?;
    plate.intersect(&handle_loft(WALL + 0.4)?)?;
    // Clearance notches for the front shell's snap hooks.
    for z in SNAP_ZS
        .into_iter()
        .filter(|z| CHASSIS_Z0 < *z && *z < CHASSIS_Z1)
    {
        let mut notch = cuboid(
            handle_half_width(z, WALL) - SNAP_T / 2.,
            BOSS_TOP_Y,
            z,
            SNAP_T + 3.,
            4.,
            SNAP_W + 1.,
        )?;
        plate.cut(&notch)?;
        plate.cut(&{
            notch.mirror_by(&Plane::YZ)?;
            notch
        })?;
    }
    // Saddles: ribs with round cut-outs for the battery and the motor.
    plate = [BATTERY_Z0 + 6., BATTERY_Z0 + BATTERY_L - 6.]
        .into_iter()
        .try_fold(plate, |mut plate, z| {
            let mut rib = cuboid(0., BOSS_TOP_Y + 3.5, z, BATTERY_D + 3., 7., 2.)?;
            plate.fuse(&{
                rib.cut(&zcyl(BATTERY_D / 2., z - 2., z + 2., 0., DEVICE_Y)?)?;
                rib
            })?;
            Ok(plate)
        })?;
    plate = [MOTOR_Z0 + 5., MOTOR_Z0 + MOTOR_L - 5.]
        .into_iter()
        .try_fold(plate, |mut plate, z| {
            let mut rib = cuboid(MOTOR_X, BOSS_TOP_Y + 3.5, z, MOTOR_D + 3., 7., 2.)?;
            plate.fuse(&{
                rib.cut(&zcyl(MOTOR_D / 2., z - 2., z + 2., MOTOR_X, MOTOR_Y)?)?;
                rib
            })?;
            Ok(plate)
        })?;
    // The bridge on two posts above the motor, with the bushing's bore.
    plate = [-9.5, 9.5].into_iter().try_fold(plate, |mut plate, x| {
        plate.fuse(&cuboid(
            x,
            BOSS_TOP_Y + 2.5,
            (CHASSIS_Z1 - 1.5 + BRIDGE_Z0 + BRIDGE_H) / 2.,
            2.5,
            5.,
            BRIDGE_Z0 + BRIDGE_H - CHASSIS_Z1 + 1.5,
        )?)?;
        Ok(plate)
    })?;
    plate.fuse(&cuboid(
        0.,
        BOSS_TOP_Y + 2.5,
        BRIDGE_Z0 + BRIDGE_H / 2.,
        21.5,
        5.,
        BRIDGE_H,
    )?)?;
    plate.fuse(&zcyl(
        BUSHING_OD / 2. + 1.2,
        BRIDGE_Z0,
        BRIDGE_Z0 + BRIDGE_H,
        0.,
        0.,
    )?)?;
    plate.cut(&zcyl(
        BUSHING_OD / 2.,
        BRIDGE_Z0 - 1.,
        BRIDGE_Z0 + BRIDGE_H + 1.,
        0.,
        0.,
    )?)?;
    // Screw tabs over the bosses, with counterbored holes.
    plate = BOSS_POSITIONS
        .into_iter()
        .try_fold(plate, |mut plate, (x, z)| {
            plate.fuse(&ycyl(
                BOSS_D / 2. + 0.5,
                BOSS_TOP_Y,
                BOSS_TOP_Y + CHASSIS_T,
                x,
                z,
            )?)?;
            Ok(plate)
        })?;
    let top = Plane::new(
        Point3::new(0., BOSS_TOP_Y + CHASSIS_T, 0.),
        Vector3::X,
        Vector3::Y,
    )?;
    let holes = BOSS_POSITIONS
        .iter()
        .map(|&(x, z)| {
            top.moved_local(&at(x, -z, 0.))
                .expect("finite placement")
                .location()
                .expect("finite placement")
        })
        .collect::<Vec<_>>();
    plate.counter_bore_hole(&holes, 1.1, SCREW_HEAD_D / 2. + 0.2, 0.6, None)?;
    plate.set_name("chassis")?;
    Ok(plate)
}

/// M2 pan head self-tapping screws holding the chassis to the bosses.
fn screws() -> Result<Vec<Part>> {
    let y_seat = BOSS_TOP_Y + CHASSIS_T - 0.6;
    BOSS_POSITIONS
        .iter()
        .enumerate()
        .map(|(i, &(x, z))| {
            let head = ycyl(SCREW_HEAD_D / 2., y_seat, y_seat + SCREW_HEAD_H, x, z)?;
            let top = head.edges().highest(&head, &Axis::Y)?.into_vec();
            let mut screw = head;
            screw.fillet(&top, 0.4)?;
            screw.fuse(&ycyl(0.8, y_seat - 6.5, y_seat, x, z)?)?;
            screw.cut(&cuboid(x, y_seat + SCREW_HEAD_H, z, 0.5, 1.2, 2.6)?)?;
            screw.set_name(format!("screw_{}", i + 1))?;
            Ok(screw)
        })
        .collect()
}

fn battery() -> Result<Part> {
    let mut cell = zcyl(
        BATTERY_D / 2.,
        BATTERY_Z0,
        BATTERY_Z0 + BATTERY_L,
        0.,
        DEVICE_Y,
    )?;
    let edges = cell.edges().into_vec();
    cell.fillet(&edges, 0.5)?;
    cell.fuse(&zcyl(
        1.6,
        BATTERY_Z0 + BATTERY_L,
        BATTERY_Z0 + BATTERY_L + 0.8,
        0.,
        DEVICE_Y,
    )?)?;
    cell.set_name("battery")?;
    Ok(cell)
}

fn motor() -> Result<Part> {
    let mut can = zcyl(MOTOR_D / 2., MOTOR_Z0, MOTOR_Z0 + MOTOR_L, MOTOR_X, MOTOR_Y)?;
    let edges = can.edges().into_vec();
    let top = MOTOR_Z0 + MOTOR_L;
    can.chamfer(&edges, 0.5)?;
    can.fuse(&zcyl(2., top, top + 1., MOTOR_X, MOTOR_Y)?)?;
    can.fuse(&zcyl(
        MOTOR_SHAFT_D / 2.,
        top + 1.,
        FORK_Z0 - 0.5 - CAM_H + 1.5,
        MOTOR_X,
        MOTOR_Y,
    )?)?;
    can.set_name("motor")?;
    Ok(can)
}

/// The disc pressed on the motor's shaft, with an offset crank pin.
fn eccentric_cam() -> Result<Part> {
    let z0 = FORK_Z0 - 0.5 - CAM_H;
    // The pin is offset towards the drive shaft, its rest position.
    let angle = (-MOTOR_Y).atan2(-MOTOR_X);
    let (px, py) = (
        MOTOR_X + CAM_ECCENTRICITY * angle.cos(),
        MOTOR_Y + CAM_ECCENTRICITY * angle.sin(),
    );
    let mut disc = zcyl(CAM_D / 2., z0, z0 + CAM_H, MOTOR_X, MOTOR_Y)?;
    disc.cut(&zcyl(
        MOTOR_SHAFT_D / 2.,
        z0 - 1.,
        z0 + 1.5,
        MOTOR_X,
        MOTOR_Y,
    )?)?;
    disc.fuse(&zcyl(CAM_PIN_D / 2., z0 + CAM_H, FORK_Z0 + FORK_H, px, py)?)?;
    let top = disc.edges().highest(&disc, &Axis::Z)?.into_vec();
    disc.chamfer(&top, 0.2)?;
    disc.set_name("eccentric_cam")?;
    Ok(disc)
}

/// The fork clamped on the drive shaft's flat: the cam pin runs in its slot and rocks the shaft.
fn rocker_fork() -> Result<Part> {
    let dist = MOTOR_X.hypot(MOTOR_Y);
    let angle = MOTOR_Y.atan2(MOTOR_X).to_degrees();
    let outline = Sketch::circle(2.6)?
        .fuse(&Sketch::rectangle(dist + 2., 3.6)?.translated(dist / 2. + 1., 0.)?)?
        // The D shaped bore that keys on the shaft's flat, and the pin's slot.
        .cut(&Sketch::circle(SHAFT_D / 2.)?)?
        .cut(&Sketch::slot_overall(4., CAM_PIN_D + 0.1)?.translated(dist - 0.5, 0.)?)?;
    // The bore's flat side, facing -y in the fork's coordinates.
    let flat = Sketch::rectangle(SHAFT_D * 0.9, SHAFT_FLAT)?
        .translated(0., -(SHAFT_D / 2. - SHAFT_FLAT / 2.))?
        .intersect(&Sketch::circle(SHAFT_D / 2.)?)?;
    let mut fork = outline
        .fuse(&flat)?
        .moved(&at(0., 0., FORK_Z0))
        .expect("finite placement")
        .extrude(FORK_H)?;
    let ends = fork
        .edges()
        .filter_by(&fork, &Filter::Parallel(Axis::Z))?
        .filter_by_position(&fork, &Axis::X, dist, f64::INFINITY)?
        .into_vec();
    fork.fillet(&ends, 0.8)?;
    fork.move_by(&Location::rotation(0., 0., angle).expect("finite location"))?;
    fork.set_name("rocker_fork")?;
    Ok(fork)
}

/// The steel shaft, with a flat at each end: one for the fork, one for the head.
fn drive_shaft() -> Result<Part> {
    let mut shaft = zcyl(SHAFT_D / 2., SHAFT_Z0, SHAFT_Z1, 0., 0.)?;
    let edges = shaft.edges().into_vec();
    let angle = MOTOR_Y.atan2(MOTOR_X).to_degrees();
    let flat_y = -(SHAFT_D / 2. - SHAFT_FLAT);
    let mut low = cuboid(
        0.,
        flat_y - 1.,
        FORK_Z0 + FORK_H / 2. - 0.5,
        4.,
        2.,
        FORK_H + 2.,
    )?;
    low.move_by(&Location::rotation(0., 0., angle).expect("finite location"))?;
    let high = cuboid(0., flat_y - 1., SHAFT_Z1 - 7.5, 4., 2., 15.1)?;
    shaft.chamfer(&edges, 0.2)?;
    shaft.cut(&low)?;
    shaft.cut(&high)?;
    shaft.set_name("drive_shaft")?;
    Ok(shaft)
}

fn bushings() -> Result<Vec<Part>> {
    let bore = zcyl(SHAFT_D / 2., 0., 300., 0., 0.)?;
    let mut lower = zcyl(BUSHING_OD / 2., BRIDGE_Z0, BRIDGE_Z0 + BUSHING_L, 0., 0.)?;
    lower.cut(&bore)?;
    let mut upper = zcyl(BUSHING_OD / 2., SPIGOT_Z1 - BUSHING_L, SPIGOT_Z1, 0., 0.)?;
    upper.cut(&bore)?;
    lower.set_name("lower_bushing")?;
    upper.set_name("upper_bushing")?;
    Ok(vec![lower, upper])
}

/// The neck cap: it plugs the top of the shells and carries the spigot, the upper bushing and a
/// shaft seal.
fn top_cap() -> Result<Part> {
    let (z_top, w, d, r) = HANDLE_SECTIONS[4];
    let mut plug = rounded_at(
        z_top - 5.,
        w - 2. * WALL - 0.2,
        d - 2. * WALL - 0.2,
        r - WALL - 0.1,
    )?
    .extrude(5.)?;
    let mut flange = rounded_at(z_top, w, d, r)?.extrude(2.)?;
    let rim = flange.edges().highest(&flange, &Axis::Z)?.into_vec();
    flange.fillet(&rim, 0.8)?;
    let spigot = revolve_profile(&[
        (0., z_top + 2.),
        (SPIGOT_D / 2., z_top + 2.),
        (SPIGOT_D / 2., SPIGOT_Z1 - 0.8),
        (SPIGOT_D / 2. - 0.8, SPIGOT_Z1),
        (0., SPIGOT_Z1),
    ])?;
    // The O-ring's groove.
    let groove_r = SPIGOT_D / 2. - ORING_CS * 0.75;
    let groove = revolve_profile(&[
        (groove_r, ORING_Z - ORING_CS / 2. - 0.1),
        (SPIGOT_D / 2. + 1., ORING_Z - ORING_CS / 2. - 0.1),
        (SPIGOT_D / 2. + 1., ORING_Z + ORING_CS / 2. + 0.1),
        (groove_r, ORING_Z + ORING_CS / 2. + 0.1),
    ])?;
    // Clearance for the shaft, the bushing's pocket, and a keying flat so the head fits one way.
    plug.fuse(&flange)?;
    plug.fuse(&spigot)?;
    plug.cut(&groove)?;
    plug.cut(&zcyl(
        SHAFT_D / 2. + 0.3,
        z_top - 6.,
        SPIGOT_Z1 + 1.,
        0.,
        0.,
    )?)?;
    plug.cut(&zcyl(
        BUSHING_OD / 2.,
        SPIGOT_Z1 - BUSHING_L,
        SPIGOT_Z1 + 1.,
        0.,
        0.,
    )?)?;
    plug.cut(&cuboid(
        0.,
        -SPIGOT_D / 2. - 0.5 + 0.6,
        (SPIGOT_Z1 + ORING_Z) / 2. + 2.,
        SPIGOT_D,
        1.,
        10.,
    )?)?;
    plug.set_name("top_cap")?;
    Ok(plug)
}

/// The O-ring, squeezed to fill the gap between the groove's bottom and the head's socket.
fn o_ring() -> Result<Part> {
    let groove_r = SPIGOT_D / 2. - ORING_CS * 0.75;
    let socket_r = SPIGOT_D / 2. + 0.05;
    let cs = socket_r - groove_r - 0.02;
    let mut part = Part::torus(
        groove_r + cs / 2. + 0.01,
        cs / 2.,
        Some(&at(0., 0., ORING_Z)),
    )?;
    part.set_name("o_ring")?;
    Ok(part)
}

/// The replaceable head: a socket over the spigot, a lofted neck, and a cup for the bristle disc.
fn head_housing() -> Result<Part> {
    let z0 = HANDLE_TOP_Z + 2.5;
    let mut neck = Part::loft(
        &[
            Sketch::circle(7.8)?
                .moved(&at(0., 0., z0))
                .expect("finite placement"),
            Sketch::circle(7.2)?
                .moved(&at(0., 0., SPIGOT_Z1 + 2.))
                .expect("finite placement"),
            rounded_at(NECK_Z1, 9., 7., 3.)?,
        ],
        golf_modelling_api::LoftMatching::Length,
    )?;
    let mut cup = ycyl(DISC_D / 2. + 1.4, -3.5, DISC_Y0 + DISC_T, 0., HEAD_Z)?;
    let back = cup.edges().lowest(&cup, &Axis::Y)?.into_vec();
    cup.fillet(&back, 1.5)?;
    let bridge = cuboid(
        0.,
        -0.5,
        (NECK_Z1 + HEAD_Z) / 2. - 1.,
        8.,
        6.,
        HEAD_Z - NECK_Z1,
    )?;
    // The socket for the spigot, with its keying flat, and the rod's passage.
    let mut key = cuboid(
        0.,
        -SPIGOT_D / 2. + 0.6 - 0.45,
        (SPIGOT_Z1 + ORING_Z) / 2. + 2.25,
        SPIGOT_D,
        0.9,
        9.5,
    )?;
    key.intersect(&zcyl(SPIGOT_D / 2. + 0.06, z0, SPIGOT_Z1, 0., 0.)?)?;
    neck.fuse(&cup)?;
    neck.fuse(&bridge)?;
    neck.cut(&zcyl(
        SPIGOT_D / 2. + 0.05,
        z0 - 1.,
        SPIGOT_Z1 + 0.5,
        0.,
        0.,
    )?)?;
    neck.fuse(&key)?;
    neck.cut(&zcyl(2.1, SPIGOT_Z1, HEAD_Z - 2.5, 0., 0.)?)?;
    neck.cut(&ycyl(DISC_D / 2. + 0.2, DISC_Y0 - 0.2, 10., 0., HEAD_Z)?)?;
    neck.cut(&ycyl(0.6, -2., DISC_Y0, 0., HEAD_Z)?)?;
    neck.set_name("head_housing")?;
    Ok(neck)
}

/// The rod that sits on the shaft's upper flat and carries a crank pin into the back of the
/// bristle disc.
fn head_drive_rod() -> Result<Part> {
    let flat_y = -(SHAFT_D / 2. - SHAFT_FLAT);
    let mut socket = zcyl(1.95, SHAFT_Z1 - 13., SHAFT_Z1 + 2., 0., 0.)?;
    let mut bore = zcyl(SHAFT_D / 2. + 0.02, SHAFT_Z1 - 14., SHAFT_Z1, 0., 0.)?;
    let mut key = cuboid(0., flat_y - 0.5, SHAFT_Z1 - 7., 4., 1., 14.)?;
    key.intersect(&bore)?;
    socket.cut(&{
        bore.cut(&key)?;
        bore
    })?;
    socket.fuse(&zcyl(1.2, SHAFT_Z1 + 2., HEAD_Z - 3.5, 0., 0.)?)?;
    socket.fuse(&ycyl(0.5, -0.5, DISC_Y0 + 1., 0., HEAD_Z - 4.)?)?;
    socket.set_name("head_drive_rod")?;
    Ok(socket)
}

/// The round bristle carrier: tuft holes in rings, a pivot pin at the back, and a radial slot for
/// the crank pin.
fn bristle_disc() -> Result<Part> {
    let back = Plane::new(Point3::new(0., DISC_Y0, HEAD_Z), Vector3::X, Vector3::Y)?;
    let mut disc = Sketch::circle(DISC_D / 2.)?
        .placed_on(&back)
        .expect("finite plane placement")
        .extrude(DISC_T)?;
    let front = disc.edges().highest(&disc, &Axis::Y)?.into_vec();
    disc.fillet(&front, 0.5)?;
    let face = Plane::new(
        Point3::new(0., DISC_Y0 + DISC_T, HEAD_Z),
        Vector3::X,
        Vector3::Y,
    )?;
    for (radius, count) in TUFT_RINGS {
        let locations = match count {
            1 => vec![at(0., 0., 0.)],
            _ => Location::polar(radius, count, 0., 360., true).expect("finite location"),
        };
        let holes = Sketch::circle(TUFT_HOLE_D / 2.)?
            .placed_at(&locations)?
            .placed_on(&face)
            .expect("finite plane placement")
            .extrude(-2.)?;
        disc.cut(&holes)?;
    }
    // The crank pin's slot in the back face.
    let slot_plane = Plane::new(
        Point3::new(0., DISC_Y0, HEAD_Z - 4.),
        Vector3::Z,
        Vector3::Y,
    )?;
    let slot = Sketch::slot_overall(3., 1.1)?
        .placed_on(&slot_plane)
        .expect("finite plane placement")
        .extrude(1.1)?;
    disc.cut(&slot)?;
    disc.fuse(&ycyl(0.55, -1.8, DISC_Y0, 0., HEAD_Z)?)?;
    disc.set_name("bristle_disc")?;
    Ok(disc)
}

/// The nylon tufts, one solid each, with rounded ends.
fn bristles() -> Result<Part> {
    let y0 = DISC_Y0 + DISC_T - 2.;
    let proto = ycyl(TUFT_D / 2., 0., 1., 0., 0.)?;
    let rim = proto.edges().highest(&proto, &Axis::Y)?.into_vec();
    let mut tip = proto;
    tip.fillet(&rim, TUFT_D / 2. - 0.05)?;
    let tufts = TUFT_RINGS
        .iter()
        .flat_map(|&(radius, count)| {
            (0..count).map(move |i| {
                let a = core::f64::consts::TAU * i as f64 / count as f64;
                let length = TUFT_LEN - if radius > 4. { 0.6 } else { 0. };
                (radius * a.cos(), HEAD_Z + radius * a.sin(), length)
            })
        })
        .map(|(x, z, length)| {
            let top = y0 + 2. + length;
            let mut part = tip.fork().expect("the patterned copy forks");
            part.move_by(&at(x, top - 1., z))?;
            part.fuse(&ycyl(TUFT_D / 2., y0, top - 1., x, z)?)?;
            Ok(part)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut rest = tufts.into_iter();
    let mut first = rest.next().expect("the pattern contains tufts");
    first.fuse_all(rest.as_slice())?;
    first.set_name("bristles")?;
    Ok(first)
}

/// The charging stand: drafted outer walls, open underneath, a dish shaped to the handle's bottom,
/// and the inductive post.
fn base_housing() -> Result<Part> {
    let mut block = rounded_at(BASE_Z0, BASE_W, BASE_D, BASE_R)?.extrude(BASE_TOP_Z - BASE_Z0)?;
    let sides = block
        .faces()
        .filter_out(&block, &Filter::Parallel(Axis::Z))?
        .into_vec();
    block.draft(
        &sides,
        &Plane::XY.offset(BASE_Z0).expect("finite plane placement"),
        BASE_DRAFT,
    )?;
    // Hollowed from below, then its top edge rounded.
    let bottom = block.faces().lowest(&block, &Axis::Z)?.into_vec();
    let mut housing = block;
    let block = housing.snapshot();
    housing.shell(BASE_WALL, &bottom)?;
    let rim = housing.edges().highest(&housing, &Axis::Z)?.into_vec();
    housing.fillet(&rim, 2.)?;
    // The dish matching the handle's bottom, on a thickened pad under the top skin.
    let (_, w, d, r) = HANDLE_SECTIONS[0];
    let mut pad = rounded_at(-DISH_FLOOR, w + 4.6, d + 4.6, r + 2.3)?.extrude(DISH_FLOOR)?;
    pad.intersect(&block)?;
    let dish = rounded_at(0., w + 0.6, d + 0.6, r + 0.3)?.extrude(5.)?;
    // The post, hollow for the coil inside it.
    let mut post = zcyl(POST_D / 2., -1., POST_H, 0., 0.)?;
    let post_top = post.edges().highest(&post, &Axis::Z)?.into_vec();
    housing.fuse(&pad)?;
    housing.cut(&dish)?;
    housing.fuse(&{
        post.fillet(&post_top, 1.5)?;
        post
    })?;
    housing.cut(&zcyl(POST_D / 2. - 1.2, BASE_Z0, POST_H - 1.2, 0., 0.)?)?;
    // Screw bosses for the base plate.
    for x in [-24., 24.] {
        housing.fuse(&{
            let mut part = zcyl(3., BASE_Z0 + 2., 0., x, 0.)?;
            part.intersect(&block)?;
            part
        })?;
        housing.cut(&zcyl(1., BASE_Z0, -3., x, 0.)?)?;
    }
    // The cord's exit notch in the back wall.
    housing.cut(&cuboid(0., -BASE_D / 2., BASE_Z0 + 2.5, 6., 10., 5.)?)?;
    housing.set_name("base_housing")?;
    Ok(housing)
}

/// The bottom cover, with countersunk screw holes and pockets for the feet.
fn base_plate() -> Result<Part> {
    let inset = BASE_WALL + 0.2;
    let mut plate = rounded_at(
        BASE_Z0,
        BASE_W - 2. * inset,
        BASE_D - 2. * inset,
        BASE_R - inset,
    )?
    .extrude(2.)?;
    // The script gives the plane's normal alone; x is the direction build123d takes for it.
    let bottom = Plane::new(Point3::new(0., 0., BASE_Z0), Vector3::NEG_X, Vector3::NEG_Z)?;
    let screws = [-24., 24.].map(|x| {
        bottom
            .moved_local(&at(x, 0., 0.))
            .expect("finite placement")
            .location()
            .expect("finite placement")
    });
    let feet = [(-24., -17.), (-24., 17.), (24., -17.), (24., 17.)].map(|(x, y)| {
        bottom
            .moved_local(&at(x, y, 0.))
            .expect("finite placement")
            .location()
            .expect("finite placement")
    });
    plate.counter_sink_hole(&screws, 1.3, 2.6, None, COUNTERSINK_ANGLE)?;
    plate.counter_bore_hole(&feet, 1., FOOT_D / 2. + 0.2, 1., Some(1.))?;
    plate.move_by(&at(0., 0., -2.))?;
    plate.set_name("base_plate")?;
    Ok(plate)
}

fn feet() -> Result<Vec<Part>> {
    let z_top = BASE_Z0 - 2. + 1.;
    [(-24., -17.), (-24., 17.), (24., -17.), (24., 17.)]
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| {
            let mut foot = zcyl(FOOT_D / 2., z_top - FOOT_H, z_top, x, y)?;
            let bottom = foot.edges().lowest(&foot, &Axis::Z)?.into_vec();
            foot.fillet(&bottom, 0.5)?;
            foot.set_name(format!("foot_{}", i + 1))?;
            Ok(foot)
        })
        .collect()
}

fn charging_coil() -> Result<Part> {
    let mut part = zcyl(POST_D / 2. - 1.3, 2., POST_H - 2., 0., 0.)?;
    part.cut(&zcyl(2., 0., POST_H, 0., 0.)?)?;
    part.set_name("charging_coil")?;
    Ok(part)
}

/// The parts cut from the handle, the slowest to build, each built once for the tests that check
/// them and the one that puts the model together.
fn front() -> &'static Part {
    static FRONT: OnceLock<Part> = OnceLock::new();
    FRONT.get_or_init(|| front_shell(moulded()).expect("the front shell builds"))
}

fn rear() -> &'static Part {
    static REAR: OnceLock<Part> = OnceLock::new();
    REAR.get_or_init(|| rear_shell(moulded()).expect("the rear shell builds"))
}

fn button() -> &'static Part {
    static BUTTON: OnceLock<Part> = OnceLock::new();
    BUTTON.get_or_init(|| button_membrane(moulded()).expect("the button membrane builds"))
}

fn moulded() -> &'static Handle {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    HANDLE.get_or_init(|| handle().expect("the handle builds"))
}

fn build() -> Result<Group> {
    let handle = group(
        "handle",
        vec![
            front().snapshot(),
            rear().snapshot(),
            button().snapshot(),
            top_cap()?,
            o_ring()?,
        ],
    );
    let drive = group(
        "drive",
        [
            vec![chassis()?],
            screws()?,
            vec![
                battery()?,
                motor()?,
                eccentric_cam()?,
                rocker_fork()?,
                drive_shaft()?,
            ],
            bushings()?,
        ]
        .into_iter()
        .flatten()
        .collect(),
    );
    let head = group(
        "brush_head",
        vec![
            head_housing()?,
            head_drive_rod()?,
            bristle_disc()?,
            bristles()?,
        ],
    );
    let base = group(
        "charging_base",
        [
            vec![base_housing()?, base_plate()?],
            feet()?,
            vec![charging_coil()?],
        ]
        .into_iter()
        .flatten()
        .collect(),
    );
    Ok(Group {
        name: "electric_toothbrush".to_owned(),
        members: [handle, drive, head, base]
            .into_iter()
            .map(Member::Group)
            .collect(),
    })
}

/// The parts checked in tests of their own, so that the slowest checks run side by side.
const CHECKED_APART: [&str; 3] = ["front_shell", "rear_shell", "button_membrane"];

#[test]
#[ignore = "takes two minutes unoptimised"]
fn electric_toothbrush() {
    let model = build().expect("the model builds");
    let parts = parts(&model);
    assert_eq!(parts.len(), 28);
    for (path, part) in &parts {
        if CHECKED_APART
            .iter()
            .any(|name| path.ends_with(&format!("/{name}")))
        {
            continue;
        }
        let solids = match path.ends_with("/bristles") {
            true => 19,
            false => 1,
        };
        check_part(path, part, solids);
    }
}

#[test]
#[ignore = "takes about a minute unoptimised"]
fn toothbrush_front_shell() {
    check_part("electric_toothbrush/handle/front_shell", front(), 1);
}

#[test]
#[ignore = "takes over a minute unoptimised"]
fn toothbrush_rear_shell() {
    check_part("electric_toothbrush/handle/rear_shell", rear(), 1);
}

#[test]
#[ignore = "takes over a minute unoptimised"]
fn toothbrush_button_membrane() {
    check_part("electric_toothbrush/handle/button_membrane", button(), 1);
}

/// The button pocket cut into the handle's front half alone: the pocket's rounded end crosses one
/// strip of the handle's loft in a piece far shorter than the edge to the next strip it ends by.
#[test]
#[ignore = "takes half a minute unoptimised"]
fn the_button_pocket_cuts_the_front_half_of_the_handle() {
    let outer = handle_loft(0.).expect("the handle lofts");
    let mut front = outer.fork().expect("front branch");
    front
        .split(&parting().expect("the plane is valid"), Keep::Above)
        .expect("the handle splits");
    let recess_plane = Plane::new(Point3::new(0., 20., BUTTON_Z), Vector3::Z, Vector3::NEG_Y)
        .expect("the plane is valid");
    let pocket = Sketch::slot_overall(BUTTON_L, BUTTON_W)
        .expect("the slot is valid")
        .placed_on(&recess_plane)
        .expect("finite plane placement")
        .extrude(20.)
        .expect("the slot extrudes");
    let mut skin = outer;
    skin.cut(&handle_loft(BUTTON_RECESS).expect("the inset handle lofts"))
        .expect("the skin is cut");
    let mut tool = pocket;
    tool.intersect(&skin).expect("the pocket meets the skin");
    let mut cut = front;
    cut.cut(&tool).expect("the pocket cuts the front half");
    check_part("handle_front_pocket", &cut, 1);
}
