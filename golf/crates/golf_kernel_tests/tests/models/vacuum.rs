/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `robot_vacuum`: a robot vacuum cleaner. It stands on the floor, z = 0, with its centre on the z
//! axis and its front towards +y. Plain blocks stand in for the motors and the battery.

use std::sync::OnceLock;

use golf_modelling_api::Axis;
use golf_modelling_api::Filter;
use golf_modelling_api::FrameMode;
use golf_modelling_api::Group;
use golf_modelling_api::Location;
use golf_modelling_api::Member;
use golf_modelling_api::Part;
use golf_modelling_api::Path;
use golf_modelling_api::Plane;
use golf_modelling_api::Point3;
use golf_modelling_api::Result;
use golf_modelling_api::Sketch;
use golf_modelling_api::SketchCurve;
use golf_modelling_api::Vector3;

use crate::check::check_part;
use crate::check::parts;
use crate::shapes::across;
use crate::shapes::at;
use crate::shapes::group;
use crate::shapes::p;
use crate::shapes::revolve_profile;
use crate::shapes::start;
use crate::shapes::turned;
use crate::shapes::zcyl;

const CHASSIS_R: f64 = 165.;
const FLOOR_Z: f64 = 8.;
const FLOOR_T: f64 = 2.5;
const WALL_T: f64 = 2.5;
const WALL_TOP_Z: f64 = 62.;
const FLOOR_TOP: f64 = FLOOR_Z + FLOOR_T;

const RIB_T: f64 = 1.5;
const RIB_H: f64 = 6.;
const RIB_PITCH: f64 = 30.;

const COVER_SCREW_ANGLES: [f64; 6] = [0., 180., -45., -135., 70., 110.];
const COVER_SCREW_R: f64 = 155.;
const BOSS_D: f64 = 8.;
const SCREW_CLEAR_D: f64 = 2.8;
const SCREW_CB_D: f64 = 5.;
const SCREW_CB_DEPTH: f64 = 2.;
const PILOT_D: f64 = 2.1;

// The drive wheels: the right one; the left module is its mirror image.
const WHEEL_X: f64 = 118.;
const WHEEL_Y: f64 = 10.;
const WHEEL_D: f64 = 64.;
const WHEEL_W: f64 = 22.;
const HUB_D: f64 = 48.;
const TREAD_DEPTH: f64 = 2.;
const TREAD_COUNT: u32 = 30;
const WHEEL_Z: f64 = WHEEL_D / 2.;
const ARM_X0: f64 = 100.;
const ARM_X1: f64 = 105.;
const PIVOT_Y: f64 = WHEEL_Y - 28.;
const PIVOT_Z: f64 = 40.;
const WHEEL_MOTOR_D: f64 = 20.;
const WHEEL_MOTOR_X0: f64 = 80.;
/// x0, x1, y0, y1 and the top's z.
const WHEEL_HOUSING: (f64, f64, f64, f64, f64) = (76., 134., WHEEL_Y - 50., WHEEL_Y + 42., 70.);
const SUSP_SPRING_WIRE: f64 = 0.9;
const SUSP_SPRING_D: f64 = 7.;
const SUSP_SPRING_PITCH: f64 = 2.6;

const CASTER_Y: f64 = 135.;
const CASTER_TRAIL: f64 = 6.;
const CASTER_WHEEL_D: f64 = 22.;
const CASTER_WHEEL_W: f64 = 10.;

// The main roller brush, its axis along x.
const BRUSH_Y: f64 = 80.;
const BRUSH_Z: f64 = 19.;
const BRUSH_LEN: f64 = 160.;
const BRUSH_CORE_D: f64 = 24.;
const VANE_H: f64 = 6.;
const VANE_T: f64 = 1.5;
const VANE_TWIST: f64 = 180.;
/// The floor's opening: x0, x1, y0, y1.
const BAY: (f64, f64, f64, f64) = (-85., 85., BRUSH_Y - 16., BRUSH_Y + 16.);
const BRUSH_MOTOR_Z: f64 = 32.;

const SIDE_X: f64 = 115.;
const SIDE_Y: f64 = 75.;
const SIDE_GEAR_ANGLE: f64 = 135.;
const SIDE_ARM_R: f64 = 55.;
const SIDE_TUFT_L: f64 = 25.;
const SIDE_ARM_ANGLES: [f64; 3] = [10., 130., 250.];

const BUMPER_R_IN: f64 = 170.;
const BUMPER_T: f64 = 3.;
const BUMPER_Z0: f64 = 14.;
const BUMPER_Z1: f64 = 70.;
const BUMPER_A0: f64 = 12.;
const BUMPER_A1: f64 = 168.;
const BUMPER_PIVOT_ANGLES: [f64; 2] = [22., 158.];
const BUMPER_SPRING_ANGLES: [f64; 2] = [50., 130.];
const BUMPER_TRAVEL: f64 = 5.;
const BUMPER_LUG_Z: f64 = 20.5;

const BIN_X: f64 = 70.;
const BIN_Y0: f64 = -68.;
const BIN_Y1: f64 = 52.;
const BIN_Z0: f64 = 12.;
const BIN_Z1: f64 = 60.;
const BIN_WALL: f64 = 2.;
const FILTER_W: f64 = 90.;
const FILTER_H: f64 = 34.;
const HINGE_Y: f64 = BIN_Y0 - 3.;
const HINGE_Z: f64 = BIN_Z1 + 1.;
const HINGE_R: f64 = 2.5;
const HINGE_PIN_R: f64 = 1.;
const BIN_KNUCKLES_X: [f64; 2] = [-50., 50.];
const LID_KNUCKLES_X: [f64; 3] = [-30., 0., 30.];

const COVER_TOP_Z: f64 = 92.;
const COVER_T: f64 = 2.5;
const COVER_R: f64 = 164.;
const FLAP_GAP: f64 = 0.5;
const TURRET_Y: f64 = 100.;
const TURRET_D: f64 = 76.;

const BLOWER_X: f64 = 45.;
const BLOWER_Y: f64 = -108.;
const IMPELLER_D: f64 = 56.;
const IMPELLER_BLADES: u32 = 11;
const BATTERY_SIZE: (f64, f64, f64) = (80., 50., 25.);
const BATTERY_POS: (f64, f64) = (-55., -100.);

fn polar(r: f64, angle: f64) -> (f64, f64) {
    let (sin, cos) = angle.to_radians().sin_cos();
    (r * cos, r * sin)
}

/// A cylinder along the x axis through (y, z), from x0 to x1.
fn xcyl(r: f64, x0: f64, x1: f64, y: f64, z: f64) -> Result<Part> {
    Part::cylinder(
        r,
        x1 - x0,
        Some(&(at((x0 + x1) / 2., y, z) * turned(0., 90., 0.)).expect("finite product")),
    )
}

fn cuboid(x0: f64, x1: f64, y0: f64, y1: f64, z0: f64, z1: f64) -> Result<Part> {
    Part::cuboid(
        x1 - x0,
        y1 - y0,
        z1 - z0,
        Some(&at((x0 + x1) / 2., (y0 + y1) / 2., (z0 + z1) / 2.)),
    )
}

/// The hexagon of corners `r` from its centre, one of them on the x axis.
fn hexagon(r: f64) -> Result<Sketch> {
    let corners = (0..6)
        .map(|i| {
            let (x, y) = polar(r, 60. * f64::from(i));
            p(x, y)
        })
        .collect::<Vec<_>>();
    Sketch::polygon(&corners)
}

/// A compression spring along +z from z = 0, a circle swept along a helix.
fn coil_spring(mean_d: f64, wire_d: f64, length: f64, pitch: f64) -> Result<Part> {
    let path = Path::helix(
        pitch,
        length - wire_d,
        mean_d / 2.,
        Point3::new(0., 0., wire_d / 2.),
        Vector3::Z,
    )?;
    Sketch::circle(wire_d / 2.)?
        .placed_on(&across(&path, Vector3::X)?)
        .expect("finite plane placement")
        .sweep_with(&path, FrameMode::Frenet)
}

/// The regions of the floor's top that the ribs leave clear.
fn keepouts() -> Result<Vec<Part>> {
    let (hx0, hx1, hy0, hy1, _) = WHEEL_HOUSING;
    let (x0, x1, y0, y1) = BAY;
    let (bx, by) = BATTERY_POS;
    let (sx, sy, _) = BATTERY_SIZE;
    let regions = [
        cuboid(hx0 - 3., hx1, hy0 - 3., hy1 + 3., 0., 40.),
        cuboid(-hx1, -hx0 + 3., hy0 - 3., hy1 + 3., 0., 40.),
        cuboid(x0 - 8., x1 + 8., y0 - 8., y1 + 8., 0., 40.),
        cuboid(x0 - 45., x0, BRUSH_Y - 15., BRUSH_Y + 15., 0., 40.),
        cuboid(-BIN_X - 3., BIN_X + 3., BIN_Y0 - 3., BIN_Y1 + 3., 0., 40.),
        zcyl(26., 0., 40., 0., CASTER_Y),
        zcyl(26., 0., 40., SIDE_X, SIDE_Y),
        // The scroll and its outlet duct.
        zcyl(IMPELLER_D / 2. + 32., 0., 40., BLOWER_X, BLOWER_Y),
        cuboid(
            bx - sx / 2. - 3.,
            bx + sx / 2. + 3.,
            by - sy / 2. - 3.,
            by + sy / 2. + 3.,
            0.,
            40.,
        ),
    ];
    let bosses = COVER_SCREW_ANGLES.map(|angle| {
        let (x, y) = polar(COVER_SCREW_R, angle);
        zcyl(BOSS_D / 2. + 2., 0., 40., x, y)
    });
    regions.into_iter().chain(bosses).collect()
}

/// The moulded bottom pan: floor, wall, ribs, bosses and openings.
fn chassis() -> Result<Part> {
    let mut pan = revolve_profile(&[
        (0., FLOOR_Z),
        (CHASSIS_R - 4., FLOOR_Z),
        (CHASSIS_R, FLOOR_Z + 4.),
        (CHASSIS_R, WALL_TOP_Z),
        (CHASSIS_R - WALL_T, WALL_TOP_Z),
        (CHASSIS_R - WALL_T, FLOOR_TOP),
        (0., FLOOR_TOP),
    ])?;
    // The grid of floor ribs, inside the wall and clear of the modules.
    let along_y = Sketch::rectangle(RIB_T, 2. * CHASSIS_R)?
        .placed_at(&Location::grid(RIB_PITCH, 0., 11, 1).expect("finite location"))?;
    let along_x = Sketch::rectangle(2. * CHASSIS_R, RIB_T)?
        .placed_at(&Location::grid(0., RIB_PITCH, 1, 11).expect("finite location"))?;
    let grid = along_y
        .fuse(&along_x)?
        .intersect(&Sketch::circle(CHASSIS_R - 1.)?)?;
    let mut ribs = grid
        .moved(&at(0., 0., FLOOR_TOP - 0.5))
        .expect("finite placement")
        .extrude(RIB_H + 0.5)?;
    ribs.cut_all(&keepouts()?)?;

    let mut adds = vec![ribs];
    let mut cuts = Vec::new();
    // Screw bosses for the top cover, screwed from below.
    for angle in COVER_SCREW_ANGLES {
        let (x, y) = polar(COVER_SCREW_R, angle);
        adds.push(zcyl(BOSS_D / 2., FLOOR_TOP - 0.5, WALL_TOP_Z, x, y)?);
        cuts.push(zcyl(
            SCREW_CLEAR_D / 2.,
            FLOOR_Z - 1.,
            WALL_TOP_Z + 1.,
            x,
            y,
        )?);
        cuts.push(zcyl(
            SCREW_CB_D / 2.,
            FLOOR_Z - 1.,
            FLOOR_Z + SCREW_CB_DEPTH,
            x,
            y,
        )?);
    }
    // The bumper's pivot pins on bosses, and posts for its springs.
    for angle in BUMPER_PIVOT_ANGLES {
        let (x, y) = polar(CHASSIS_R - 10., angle);
        adds.push(zcyl(1.5, FLOOR_TOP - 0.5, BUMPER_LUG_Z + 2.5, x, y)?);
        adds.push(zcyl(3., FLOOR_TOP - 0.5, BUMPER_LUG_Z - 2., x, y)?);
    }
    for angle in BUMPER_SPRING_ANGLES {
        // Starting inside the wall.
        let (x, y) = polar(CHASSIS_R - 1.5, angle);
        adds.push({
            let mut part = Part::cylinder(1.8, 5., None)?;
            part.move_by(
                &(((at(x, y, 40.) * turned(0., 0., angle - 90.)).expect("finite product")
                    * turned(-90., 0., 0.))
                .expect("finite product")
                    * at(0., 0., 2.5))
                .expect("finite product"),
            )?;
            part
        });
    }
    pan.fuse_all(&adds)?;

    // Wheel wells, the brush bay, the caster, the side brush's shaft and the cliff sensors.
    let well = cuboid(
        WHEEL_X - WHEEL_W / 2. - 3.,
        WHEEL_X + WHEEL_W / 2. + 3.,
        WHEEL_Y - WHEEL_D / 2. - 3.,
        WHEEL_Y + WHEEL_D / 2. + 3.,
        FLOOR_Z - 1.,
        FLOOR_TOP + 1.,
    )?;
    let mut left = well.fork()?;
    left.mirror_by(&Plane::YZ)?;
    cuts.push(left);
    cuts.push(well);
    let (x0, x1, y0, y1) = BAY;
    cuts.push(cuboid(x0, x1, y0, y1, FLOOR_Z - 1., FLOOR_TOP + 1.)?);
    cuts.push(zcyl(
        17.5,
        FLOOR_Z - 1.,
        FLOOR_TOP + 1.,
        0.,
        CASTER_Y - CASTER_TRAIL / 2.,
    )?);
    cuts.push(zcyl(3.5, FLOOR_Z - 1., FLOOR_TOP + 1., SIDE_X, SIDE_Y)?);
    for angle in [60., 120., 20., 160.] {
        let (x, y) = polar(CHASSIS_R - 18., angle);
        cuts.push(Part::cuboid(
            6.,
            14.,
            FLOOR_T + 2.,
            Some(
                &(at(x, y, FLOOR_Z + FLOOR_T / 2.) * turned(0., 0., angle))
                    .expect("finite product"),
            ),
        )?);
    }
    // Slots in the wall for the bumper's pivot lugs.
    for angle in BUMPER_PIVOT_ANGLES {
        let (x, y) = polar(CHASSIS_R - WALL_T / 2., angle);
        cuts.push(Part::cuboid(
            WALL_T + 2.,
            16.,
            6.,
            Some(&(at(x, y, BUMPER_LUG_Z) * turned(0., 0., angle)).expect("finite product")),
        )?);
    }
    pan.cut_all(&cuts)?;
    pan.set_name("chassis")?;
    Ok(pan)
}

/// The open-bottomed housing screwed to the floor, carrying the arm's pivot and the spring seat.
fn wheel_housing() -> Result<Part> {
    let (x0, x1, y0, y1, top) = WHEEL_HOUSING;
    let mut outer = cuboid(x0, x1, y0, y1, FLOOR_TOP, top)?;
    outer.fillet(&outer.edges().highest(&outer, &Axis::Z)?, 4.)?;
    // A mounting flange with counterbored screw holes, screwed down into the floor.
    let mut housing = outer;
    housing.cut(&cuboid(
        x0 + 2.,
        x1 - 2.,
        y0 + 2.,
        y1 - 2.,
        FLOOR_TOP - 1.,
        top - 2.,
    )?)?;
    housing.fuse(&cuboid(x0 - 6., x0, y0, y1, FLOOR_TOP, FLOOR_TOP + 2.5)?)?;
    let holes = [y0 + 8., y1 - 8.].map(|y| at(x0 - 3., y, FLOOR_TOP + 2.5));
    housing.counter_bore_hole(&holes, 1.4, 2.6, 1., Some(2.5))?;
    // The pivot boss on the inboard wall, the spring seat under the roof, and the motor's
    // clearance through the inboard wall.
    housing.fuse(&xcyl(5., x0 - 2., x0 + 4., PIVOT_Y, PIVOT_Z)?)?;
    housing.cut(&xcyl(2.05, x0 - 5., x0 + 5., PIVOT_Y, PIVOT_Z)?)?;
    housing.fuse(&zcyl(
        5.5,
        top - 6.,
        top - 1.,
        (ARM_X0 + ARM_X1) / 2. - 8.,
        WHEEL_Y + 18.,
    )?)?;
    housing.cut(&xcyl(
        WHEEL_MOTOR_D / 2. + 3.,
        x0 - 1.,
        x0 + 3.,
        WHEEL_Y,
        WHEEL_Z,
    )?)?;
    housing.set_name("wheel_housing")?;
    Ok(housing)
}

/// The gearbox case that pivots at the back and carries the wheel's axle.
fn swing_arm() -> Result<Part> {
    let lobes = [
        (PIVOT_Y, PIVOT_Z, 6.),
        (WHEEL_Y, WHEEL_Z, 10.),
        (WHEEL_Y + 14., WHEEL_Z + 10., 6.),
    ]
    .map(|(y, z, r)| Sketch::circle(r).and_then(|c| c.translated(y, z)))
    .into_iter()
    .collect::<Result<Vec<_>>>()?;
    let web = Sketch::rectangle(WHEEL_Y - PIVOT_Y + 16., 16.)?
        .translated((PIVOT_Y + WHEEL_Y) / 2. + 6., (PIVOT_Z + WHEEL_Z) / 2. + 2.)?;
    // The script rounds the outline of the arm's outer face by 0.8. Where the lobes meet the web
    // the body turns more than half way round; there an arc's blend meets a line's through a point
    // where the two are tangent, and the Booleans that join the tools there fail, so the arm is
    // left square.
    let mut arm = lobes
        .iter()
        .try_fold(web, |all, lobe| all.fuse(lobe))?
        .placed_on(&Plane::YZ.offset(ARM_X0).expect("finite plane placement"))
        .expect("finite plane placement")
        .extrude(ARM_X1 - ARM_X0)?;
    // A pocket for the spring on top of the front lobe.
    let mut pocket = zcyl(
        4.6,
        WHEEL_Z + 15.,
        WHEEL_Z + 17.,
        (ARM_X0 + ARM_X1) / 2. - 8.,
        WHEEL_Y + 18.,
    )?;
    pocket.fuse(&cuboid(
        ARM_X0 - 10.,
        ARM_X0 + 1.,
        WHEEL_Y + 13.,
        WHEEL_Y + 23.,
        WHEEL_Z + 15.,
        WHEEL_Z + 17.,
    )?)?;
    arm.cut(&xcyl(2., ARM_X0 - 1., ARM_X1 + 1., PIVOT_Y, PIVOT_Z)?)?;
    arm.cut(&xcyl(3., ARM_X0 - 1., ARM_X1 + 1., WHEEL_Y, WHEEL_Z)?)?;
    arm.fuse(&pocket)?;
    arm.set_name("swing_arm")?;
    Ok(arm)
}

fn wheel_motor() -> Result<Part> {
    let mut m = xcyl(WHEEL_MOTOR_D / 2., WHEEL_MOTOR_X0, ARM_X0, WHEEL_Y, WHEEL_Z)?;
    m.chamfer(&m.edges(), 1.)?;
    m.set_name("wheel_motor")?;
    Ok(m)
}

fn suspension_spring() -> Result<Part> {
    let top = WHEEL_HOUSING.4 - 6.;
    let bottom = WHEEL_Z + 17.;
    let mut part = coil_spring(
        SUSP_SPRING_D,
        SUSP_SPRING_WIRE,
        top - bottom,
        SUSP_SPRING_PITCH,
    )?;
    part.move_by(&at((ARM_X0 + ARM_X1) / 2. - 8., WHEEL_Y + 18., bottom))?;
    part.set_name("suspension_spring")?;
    Ok(part)
}

/// The moulded rim with six spokes and a keyed bore, its axis along x.
fn wheel_hub() -> Result<Part> {
    let w = WHEEL_W;
    let r_rim = HUB_D / 2.;
    let mut rim = revolve_profile(&[
        (4., -w / 2. + 2.),
        (8., -w / 2. + 2.),
        (8., -2.),
        (r_rim - 3., -2.),
        (r_rim - 3., -w / 2.),
        (r_rim, -w / 2.),
        (r_rim, w / 2.),
        (r_rim - 3., w / 2.),
        (r_rim - 3., 2.),
        (8., 2.),
        (8., w / 2. - 2.),
        (4., w / 2. - 2.),
    ])?;
    // Windows between the spokes, and a flat in the bore.
    let windows = Sketch::slot_overall(12., 6.5)?
        .placed_at(&Location::polar(14.5, 6, 30., 360., true).expect("finite location"))?;
    let mut flat = Part::cuboid(1.2, 6., w - 4., Some(&at(3.6, 0., 0.)))?;
    flat.intersect(&zcyl(4., -w, w, 0., 0.)?)?;
    rim.cut(&windows.extrude_both_ways(5.)?)?;
    rim.fuse(&flat)?;
    rim.move_by(&(at(WHEEL_X, WHEEL_Y, WHEEL_Z) * turned(0., 90., 0.)).expect("finite product"))?;
    rim.set_name("wheel_hub")?;
    Ok(rim)
}

/// The rubber tyre with a chevron tread, its axis along x.
fn tyre() -> Result<Part> {
    let w = WHEEL_W;
    let r_o = WHEEL_D / 2.;
    let r_i = HUB_D / 2.;
    let mut body = revolve_profile(&[
        (r_i, -w / 2.),
        (r_o - 1.5, -w / 2.),
        (r_o, -w / 2. + 1.5),
        (r_o, w / 2. - 1.5),
        (r_o - 1.5, w / 2.),
        (r_i, w / 2.),
    ])?;
    // One chevron groove, extruded out through the tread's depth.
    let half_w = w / 2. + 1.;
    let chevron = Sketch::polygon(&[
        p(-half_w, -2.5),
        p(0., 1.),
        p(half_w, -2.5),
        p(half_w, -0.5),
        p(0., 3.),
        p(-half_w, -0.5),
    ])?;
    let plane = Plane::new(
        Point3::new(0., r_o - TREAD_DEPTH, 0.),
        Vector3::Z,
        Vector3::Y,
    )?;
    let groove = chevron
        .placed_on(&plane)
        .expect("finite plane placement")
        .extrude(TREAD_DEPTH + 2.)?;
    let grooves = (0..TREAD_COUNT)
        .map(|i| {
            let mut part = groove.fork().expect("the patterned copy forks");
            part.move_by(&turned(
                0.,
                0.,
                f64::from(i) * 360. / f64::from(TREAD_COUNT),
            ))
            .expect("the fixture operation accepts");
            part
        })
        .collect::<Vec<_>>();
    body.cut_all(&grooves)?;
    body.move_by(&(at(WHEEL_X, WHEEL_Y, WHEEL_Z) * turned(0., 90., 0.)).expect("finite product"))?;
    body.set_name("tyre")?;
    Ok(body)
}

fn axle() -> Result<Part> {
    let mut a = xcyl(3., ARM_X0, WHEEL_X + WHEEL_W / 2. - 2., WHEEL_Y, WHEEL_Z)?;
    // A flat where the hub sits, matching the flat in its bore.
    let flat = cuboid(
        WHEEL_X - WHEEL_W / 2.,
        WHEEL_X + WHEEL_W / 2.,
        WHEEL_Y - 4.,
        WHEEL_Y + 4.,
        WHEEL_Z - 4.,
        WHEEL_Z - 2.95,
    )?;
    a.chamfer(&a.edges(), 0.4)?;
    a.cut(&flat)?;
    a.set_name("axle")?;
    Ok(a)
}

fn pivot_pin() -> Result<Part> {
    let x0 = WHEEL_HOUSING.0;
    let mut part = xcyl(2., x0 - 2., ARM_X1 + 1., PIVOT_Y, PIVOT_Z)?;
    part.fuse(&xcyl(3., x0 - 3., x0 - 2., PIVOT_Y, PIVOT_Z)?)?;
    part.set_name("pivot_pin")?;
    Ok(part)
}

fn wheel_parts() -> Result<Vec<Part>> {
    Ok(vec![
        wheel_housing()?,
        swing_arm()?,
        wheel_motor()?,
        suspension_spring()?,
        wheel_hub()?,
        tyre()?,
        axle()?,
        pivot_pin()?,
    ])
}

/// The right wheel's parts, and the left's, their mirror images, in groups.
fn wheel_modules() -> Result<[Group; 2]> {
    let right = wheel_parts()?;
    let left = right
        .iter()
        .map(|p| {
            let mut part = p.fork()?;
            part.mirror_by(&Plane::YZ)?;
            Ok(part)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok([
        group("right_wheel_module", right),
        group("left_wheel_module", left),
    ])
}

/// The dome over the caster's opening, with the swivel's socket.
fn caster_housing() -> Result<Part> {
    let yc = CASTER_Y - CASTER_TRAIL / 2.;
    let mut dome = zcyl(20., FLOOR_TOP, 34., 0., yc)?;
    dome.fillet(&dome.edges().highest(&dome, &Axis::Z)?, 4.)?;
    let mut flange = zcyl(22., FLOOR_TOP, FLOOR_TOP + 2., 0., yc)?;
    flange.cut(&zcyl(18., 0., 40., 0., yc)?)?;
    dome.cut(&zcyl(18., FLOOR_TOP - 1., 32., 0., yc)?)?;
    dome.fuse(&zcyl(5., 26., 33., 0., CASTER_Y)?)?;
    dome.cut(&zcyl(2.6, 26., 33., 0., CASTER_Y)?)?;
    dome.fuse(&flange)?;
    dome.set_name("caster_housing")?;
    Ok(dome)
}

/// The swivel fork: a stem in the housing's socket, and two legs holding the axle.
fn caster_fork() -> Result<Part> {
    let z_axle = CASTER_WHEEL_D / 2.;
    let yw = CASTER_Y - CASTER_TRAIL;
    let stem = zcyl(2.5, 25., 32.5, 0., CASTER_Y)?;
    let yoke = cuboid(
        -CASTER_WHEEL_W / 2. - 3.,
        CASTER_WHEEL_W / 2. + 3.,
        yw - 6.,
        CASTER_Y + 5.,
        23.,
        25.5,
    )?;
    let leg = cuboid(
        -CASTER_WHEEL_W / 2. - 3.,
        -CASTER_WHEEL_W / 2. - 1.,
        yw - 5.,
        yw + 5.,
        z_axle - 4.,
        23.5,
    )?;
    let mut legs = leg;
    legs.fuse(&{
        let mut part = legs.fork()?;
        part.mirror_by(&Plane::YZ)?;
        part
    })?;
    let mut fork = stem;
    fork.fuse(&yoke)?;
    fork.fuse(&legs)?;
    fork.cut(&xcyl(1.05, -20., 20., yw, z_axle)?)?;
    let feet = fork
        .edges()
        .filter_by(&fork, &Filter::Parallel(Axis::X))?
        .lowest(&fork, &Axis::Z)?;
    fork.fillet(&feet, 2.)?;
    fork.set_name("caster_fork")?;
    Ok(fork)
}

fn caster_wheel() -> Result<Part> {
    let r = CASTER_WHEEL_D / 2.;
    let w = CASTER_WHEEL_W;
    let mut part = revolve_profile(&[
        (1.05, -w / 2.),
        (r - 1.5, -w / 2.),
        (r, -w / 2. + 1.5),
        (r, w / 2. - 1.5),
        (r - 1.5, w / 2.),
        (1.05, w / 2.),
    ])?;
    part.cut(&revolve_profile(&[
        (4., w / 2. - 1.5),
        (r - 3., w / 2. - 1.5),
        (r - 3., w),
        (4., w),
    ])?)?;
    part.cut(&revolve_profile(&[
        (4., -w),
        (r - 3., -w),
        (r - 3., -w / 2. + 1.5),
        (4., -w / 2. + 1.5),
    ])?)?;
    part.move_by(
        &(at(0., CASTER_Y - CASTER_TRAIL, r) * turned(0., 90., 0.)).expect("finite product"),
    )?;
    part.set_name("caster_wheel")?;
    Ok(part)
}

fn caster_axle() -> Result<Part> {
    let mut part = xcyl(
        1.,
        -CASTER_WHEEL_W / 2. - 3.,
        CASTER_WHEEL_W / 2. + 3.,
        CASTER_Y - CASTER_TRAIL,
        CASTER_WHEEL_D / 2.,
    )?;
    part.set_name("caster_axle")?;
    Ok(part)
}

/// The hood over the brush bay, with bearing bores and the outlet duct.
fn brush_housing() -> Result<Part> {
    let (x0, x1, y0, y1) = BAY;
    let r = 22.;
    let mut hood = xcyl(r + 2., x0 - 3., x1 + 3., BRUSH_Y, BRUSH_Z)?;
    hood.fuse(&cuboid(
        x0 - 3.,
        x1 + 3.,
        y0 - 2.,
        y1 + 2.,
        FLOOR_TOP,
        BRUSH_Z,
    )?)?;
    let mut inside = xcyl(r, x0, x1, BRUSH_Y, BRUSH_Z)?;
    inside.fuse(&cuboid(x0, x1, y0, y1, FLOOR_TOP - 1., BRUSH_Z)?)?;
    // The outlet duct towards the dustbin's inlet.
    let passage = cuboid(-37., 37., BIN_Y1, BRUSH_Y - 14., 22.5, 33.5)?;
    let mut duct = cuboid(-40., 40., BIN_Y1 + 0.5, BRUSH_Y - 20., 20., 36.)?;
    duct.cut(&passage)?;
    // The bearing bores in the end walls; the hex drive passes through the left one.
    hood.cut(&inside)?;
    hood.cut(&cuboid(
        x0 - 10.,
        x1 + 10.,
        y0 - 10.,
        y1 + 10.,
        -20.,
        FLOOR_TOP,
    )?)?;
    hood.fuse(&duct)?;
    hood.cut(&passage)?;
    hood.cut(&xcyl(5.1, x0 - 4., x1 + 4., BRUSH_Y, BRUSH_Z)?)?;
    hood.set_name("brush_housing")?;
    Ok(hood)
}

/// The roller's core: a tube with journals at its ends and a hex drive at its left (-x) end.
fn brush_core() -> Result<Part> {
    let half = BRUSH_LEN / 2.;
    let r = BRUSH_CORE_D / 2.;
    let mut core = revolve_profile(&[
        (0., -half - 6.),
        (4., -half - 6.),
        (4., -half),
        (r, -half),
        (r, half),
        (5., half),
        (5., half + 4.),
        (0., half + 4.),
    ])?;
    core.cut(&revolve_profile(&[
        (0., -half + 8.),
        (r - 2., -half + 8.),
        (r - 2., half - 8.),
        (0., half - 8.),
    ])?)?;
    let drive = hexagon(4.6)?
        .moved(&at(0., 0., half + 4.))
        .expect("finite placement")
        .extrude(6.)?;
    core.fuse(&drive)?;
    core.move_by(&(at(0., BRUSH_Y, BRUSH_Z) * turned(0., -90., 0.)).expect("finite product"))?;
    core.set_name("brush_core")?;
    Ok(core)
}

/// A rubber vane following a helix over the core.
fn brush_vane(index: u32) -> Result<Part> {
    let r_mid = BRUSH_CORE_D / 2. + VANE_H / 2.;
    let pitch = BRUSH_LEN * 360. / VANE_TWIST;
    let path = Path::helix(
        pitch,
        BRUSH_LEN,
        r_mid,
        Point3::new(0., 0., -BRUSH_LEN / 2.),
        Vector3::Z,
    )?;
    let start = start(&path)?;
    let mut vane = Sketch::rectangle(VANE_H, VANE_T)?
        .placed_on(&across(&path, Vector3::new(start.x, start.y, 0.))?)
        .expect("finite plane placement")
        .sweep_with(&path, FrameMode::Frenet)?;
    vane.move_by(
        &((at(0., BRUSH_Y, BRUSH_Z) * turned(0., 90., 0.)).expect("finite product")
            * turned(0., 0., f64::from(index) * 180.))
        .expect("finite product"),
    )?;
    vane.set_name(format!("vane_{}", index + 1))?;
    Ok(vane)
}

/// The frame under the bay's opening, held by two latch tabs.
fn brush_guard() -> Result<Part> {
    let (x0, x1, y0, y1) = BAY;
    // The tabs press against the opening's end faces.
    let mut part = cuboid(x0 - 4., x1 + 4., y0 - 4., y1 + 4., FLOOR_Z - 1.5, FLOOR_Z)?;
    part.cut(&cuboid(x0, x1, y0, y1, 0., FLOOR_Z + 1.)?)?;
    part.fuse(&cuboid(
        x0,
        x0 + 1.2,
        y0 + 6.,
        y1 - 6.,
        FLOOR_Z - 0.5,
        FLOOR_TOP - 0.3,
    )?)?;
    part.fuse(&cuboid(
        x1 - 1.2,
        x1,
        y0 + 6.,
        y1 - 6.,
        FLOOR_Z - 0.5,
        FLOOR_TOP - 0.3,
    )?)?;
    part.set_name("brush_guard")?;
    Ok(part)
}

/// The gear case at the brush's left end, with a hex socket for the drive.
fn brush_gearbox() -> Result<Part> {
    let x1 = BAY.0 - 3.5;
    let mut g = cuboid(
        x1 - 9.5,
        x1,
        BRUSH_Y - 12.,
        BRUSH_Y + 12.,
        FLOOR_TOP,
        BRUSH_MOTOR_Z + 10.,
    )?;
    g.fillet(&g.edges().filter_by(&g, &Filter::Parallel(Axis::X))?, 3.)?;
    let mut socket = hexagon(4.75)?.extrude(3.)?;
    socket.move_by(
        &(at(x1 - 2.5, BRUSH_Y, BRUSH_Z) * turned(0., 90., 0.)).expect("finite product"),
    )?;
    g.cut(&socket)?;
    g.set_name("brush_gearbox")?;
    Ok(g)
}

fn brush_motor() -> Result<Part> {
    let x1 = BAY.0 - 3.5 - 9.5;
    let mut m = xcyl(10., x1 - 26., x1, BRUSH_Y, BRUSH_MOTOR_Z)?;
    m.chamfer(&m.edges(), 1.)?;
    m.set_name("brush_motor")?;
    Ok(m)
}

/// The side brush's gearbox: base and lid as one, the worm stage under the motor.
fn side_gearbox() -> Result<Part> {
    let mut case = Sketch::slot_overall(36., 20.)?
        .rotated(SIDE_GEAR_ANGLE)?
        .translated(SIDE_X, SIDE_Y)?
        .moved(&at(0., 0., FLOOR_TOP))
        .expect("finite placement")
        .extrude(18.)?;
    case.fillet(&case.edges().highest(&case, &Axis::Z)?, 3.)?;
    case.shell(1.8, &case.faces().lowest(&case, &Axis::Z)?)?;
    // Two lid bolts at the end away from the motor.
    let bolts = [-5., 5.].map(|across| {
        let (ax, ay) = polar(-12., SIDE_GEAR_ANGLE);
        let (bx, by) = polar(across, SIDE_GEAR_ANGLE + 90.);
        at(SIDE_X + ax + bx, SIDE_Y + ay + by, FLOOR_TOP + 18.)
    });
    // The bearing boss reaches up to the lid.
    case.counter_bore_hole(&bolts, 0.9, 2., 0.6, Some(6.))?;
    case.fuse(&zcyl(4., FLOOR_TOP, FLOOR_TOP + 17., SIDE_X, SIDE_Y)?)?;
    case.cut(&zcyl(1.6, FLOOR_TOP - 1., FLOOR_TOP + 19., SIDE_X, SIDE_Y)?)?;
    case.set_name("side_gearbox")?;
    Ok(case)
}

fn side_motor() -> Result<Part> {
    let (dx, dy) = polar(14., SIDE_GEAR_ANGLE);
    let mut part = zcyl(
        8.,
        FLOOR_TOP + 18.,
        FLOOR_TOP + 40.,
        SIDE_X + dx,
        SIDE_Y + dy,
    )?;
    part.set_name("side_motor")?;
    Ok(part)
}

/// A hub with three arms angled down, each holding a tuft of bristles.
fn side_brush() -> Result<Part> {
    let (hub_z0, hub_z1) = (3.5, FLOOR_Z - 0.5);
    let mut hub = zcyl(10., hub_z0, hub_z1, SIDE_X, SIDE_Y)?;
    hub.fillet(&hub.edges().lowest(&hub, &Axis::Z)?, 1.5)?;
    hub.fuse(&zcyl(1.55, hub_z1, FLOOR_TOP + 16., SIDE_X, SIDE_Y)?)?;
    SIDE_ARM_ANGLES
        .iter()
        .try_fold(hub, |mut hub, &angle| {
            let (dx, dy) = polar(1., angle);
            let out = Vector3::new(dx, dy, 0.);
            let root = Plane::new(
                Point3::new(SIDE_X, SIDE_Y, (hub_z0 + hub_z1) / 2.),
                Vector3::Z,
                out,
            )?;
            let (tx, ty) = polar(SIDE_ARM_R, angle);
            let tip = Plane::new(
                Point3::new(SIDE_X + tx, SIDE_Y + ty, 4.),
                Vector3::Z,
                out + Vector3::new(0., 0., -0.02),
            )?;
            let arm = Part::loft(
                &[
                    Sketch::rectangle(3., 5.)?
                        .placed_on(&root)
                        .expect("finite plane placement"),
                    Sketch::rectangle(2., 3.)?
                        .placed_on(&tip)
                        .expect("finite plane placement"),
                ],
                golf_modelling_api::LoftMatching::Length,
            )?;
            // The tuft starts inside the arm's end, so that the two fuse.
            let tuft = Part::loft(
                &[
                    Sketch::circle(0.8)?
                        .placed_on(&tip.offset(-1.5).expect("finite plane placement"))
                        .expect("finite plane placement"),
                    Sketch::circle(3.)?
                        .placed_on(&tip.offset(SIDE_TUFT_L).expect("finite plane placement"))
                        .expect("finite plane placement"),
                ],
                golf_modelling_api::LoftMatching::Length,
            )?;
            hub.fuse(&arm)?;
            hub.fuse(&tuft)?;
            Ok(hub)
        })
        .map(|mut hub| {
            hub.set_name("side_brush").expect("the part can be named");
            hub
        })
}

/// The front bumper's shell, with a lip on top, ribs inside and pivot lugs.
fn bumper() -> Result<Part> {
    let (r0, r1) = (BUMPER_R_IN, BUMPER_R_IN + BUMPER_T);
    let profile = Sketch::polygon(&[
        p(r0, BUMPER_Z0),
        p(r1, BUMPER_Z0),
        p(r1, BUMPER_Z1 - 3.),
        p(r1 - 3., BUMPER_Z1),
        p(CHASSIS_R + 1., BUMPER_Z1),
        p(CHASSIS_R + 1., BUMPER_Z1 - 2.5),
        p(r0, BUMPER_Z1 - 2.5),
    ])?;
    let mut shell = profile
        .placed_on(&Plane::XZ)
        .expect("finite plane placement")
        .revolve(&Axis::Z, BUMPER_A1 - BUMPER_A0)?;
    shell.move_by(&turned(0., 0., BUMPER_A0))?;
    // The outside corners at the two ends rounded.
    let corners = shell
        .edges()
        .filter_by(&shell, &Filter::Parallel(Axis::Z))?
        .into_vec()
        .into_iter()
        .filter_map(|e| {
            e.centre(&shell)
                .map(|c| ((c.x.hypot(c.y) - r1).abs() < 0.01).then_some(e))
                .transpose()
        })
        .collect::<Result<Vec<_>>>()?;
    shell.fillet_cut(&corners, 1.)?;
    // Upright ribs inside.
    let rib_angles = (0..)
        .map(|k| BUMPER_A0 + 12. + 16. * f64::from(k))
        .take_while(|&angle| angle < BUMPER_A1 - 6.);
    for angle in rib_angles {
        let (x, y) = polar(r0 - 1., angle);
        shell.fuse(&Part::cuboid(
            2.2,
            1.2,
            BUMPER_Z1 - BUMPER_Z0 - 4.,
            Some(
                &(at(x, y, (BUMPER_Z0 + BUMPER_Z1) / 2. - 1.) * turned(0., 0., angle))
                    .expect("finite product"),
            ),
        )?)?;
    }
    // Pivot lugs with slotted holes over the chassis's pins.
    for angle in BUMPER_PIVOT_ANGLES {
        let (lx, ly) = polar((r0 + CHASSIS_R - 16.) / 2., angle);
        let mut lug = Part::cuboid(
            r0 - CHASSIS_R + 16. + 1.,
            12.,
            3.,
            Some(&(at(lx, ly, BUMPER_LUG_Z) * turned(0., 0., angle)).expect("finite product")),
        )?;
        let (cx, cy) = polar(CHASSIS_R - 10. + BUMPER_TRAVEL / 2. - 1., angle);
        let mut slot = Sketch::slot_overall(BUMPER_TRAVEL + 3.2, 3.2)?.extrude_both_ways(4.)?;
        slot.move_by(&(at(cx, cy, BUMPER_LUG_Z) * turned(0., 0., angle)).expect("finite product"))?;
        shell.fuse(&{
            lug.cut(&slot)?;
            lug
        })?;
    }
    shell.set_name("bumper")?;
    Ok(shell)
}

fn bumper_springs() -> Result<Vec<Part>> {
    let gap = BUMPER_R_IN - CHASSIS_R;
    BUMPER_SPRING_ANGLES
        .iter()
        .enumerate()
        .map(|(i, &angle)| {
            let (x, y) = polar(CHASSIS_R, angle);
            let mut part = coil_spring(5., 0.6, gap, 1.2)?;
            part.move_by(
                &((at(x, y, 40.) * turned(0., 0., angle - 90.)).expect("finite product")
                    * turned(-90., 0., 0.))
                .expect("finite product"),
            )?;
            part.set_name(format!("bumper_spring_{}", i + 1))?;
            Ok(part)
        })
        .collect()
}

/// The bin's plan: a box with its back corners cut on the robot's circle.
fn bin_outline() -> Result<Part> {
    let mut part = cuboid(-BIN_X, BIN_X, BIN_Y0, BIN_Y1, BIN_Z0, BIN_Z1)?;
    part.intersect(&zcyl(CHASSIS_R - 30., 0., 100., 0., 0.)?)?;
    Ok(part)
}

/// The bin's tub: shelled, with an inlet spout at the front, a filter window at the back, and
/// hinge knuckles for the lid.
fn dustbin() -> Result<Part> {
    let mut outer = bin_outline()?;
    outer.fillet(
        &outer
            .edges()
            .filter_by(&outer, &Filter::Parallel(Axis::Z))?,
        6.,
    )?;
    outer.fillet(&outer.edges().lowest(&outer, &Axis::Z)?, 3.)?;
    let mut tub = outer;
    tub.shell(BIN_WALL, &tub.faces().highest(&tub, &Axis::Z)?)?;
    tub.fuse(&cuboid(-34., 34., BIN_Y1 - 1., BIN_Y1 + 0.5, 22., 34.)?)?;
    tub.cut(&cuboid(-31., 31., BIN_Y1 - 5., BIN_Y1 + 1., 24.5, 31.5)?)?;
    tub.cut(&cuboid(
        -FILTER_W / 2.,
        FILTER_W / 2.,
        BIN_Y0 - 1.,
        BIN_Y0 + BIN_WALL + 1.,
        BIN_Z0 + 8.,
        BIN_Z0 + 8. + FILTER_H,
    )?)?;
    // Hinge knuckles at the back's top edge.
    for x in BIN_KNUCKLES_X {
        tub.fuse(&xcyl(HINGE_R, x - 5., x + 5., HINGE_Y, HINGE_Z)?)?;
        tub.fuse(&cuboid(
            x - 5.,
            x + 5.,
            HINGE_Y,
            BIN_Y0 + 1.,
            BIN_Z1 - 6.,
            BIN_Z1,
        )?)?;
    }
    // A finger grip on the front.
    let grip = Part::cylinder(
        8.,
        6.,
        Some(&(at(0., BIN_Y1, BIN_Z1 - 4.) * turned(90., 0., 0.)).expect("finite product")),
    )?;
    tub.cut(&xcyl(HINGE_PIN_R + 0.05, -60., 60., HINGE_Y, HINGE_Z)?)?;
    tub.cut(&grip)?;
    tub.set_name("dustbin")?;
    Ok(tub)
}

/// The frame, with a grid of ribs, that holds the pleated filter.
fn filter_frame() -> Result<Part> {
    let y0 = BIN_Y0 + BIN_WALL;
    let z0 = BIN_Z0 + 6.;
    let (w, h) = (FILTER_W + 6., FILTER_H + 4.);
    let plane = Plane::new(Point3::new(0., y0, z0 + h / 2.), Vector3::X, Vector3::Y)?;
    let mut frame = Sketch::rounded_rectangle(w, h, 2.)?
        .cut(&Sketch::rectangle(w - 6., h - 6.)?)?
        .fuse(
            &Sketch::rectangle(1.2, h - 6.)?
                .placed_at(&Location::grid((w - 6.) / 6., 0., 5, 1).expect("finite location"))?,
        )?
        .fuse(&Sketch::rectangle(w - 6., 1.2)?)?
        .placed_on(&plane)
        .expect("finite plane placement")
        .extrude(4.)?;
    let pins = Sketch::circle(1.4)?
        .placed_at(&Location::grid(w - 10., h - 8., 2, 2).expect("finite location"))?
        .placed_on(&plane.offset(4.).expect("finite plane placement"))
        .expect("finite plane placement")
        .extrude(2.)?;
    frame.fuse(&pins)?;
    frame.set_name("filter_frame")?;
    Ok(frame)
}

/// The pleated filter: a zigzag outline extruded across the frame.
fn filter_pleats() -> Result<Part> {
    let y0 = BIN_Y0 + BIN_WALL + 4. + 2.;
    let w = FILTER_W;
    let n = 14;
    let depth = 8.;
    let t = 0.6;
    let front = (0..=n)
        .map(|i| {
            let rise = match i % 2 {
                1 => depth,
                _ => 0.,
            };
            p(-w / 2. + w * f64::from(i) / f64::from(n), y0 + rise)
        })
        .collect::<Vec<_>>();
    let outline = front
        .iter()
        .copied()
        .chain(front.iter().rev().map(|q| p(q.x, q.y + t)))
        .collect::<Vec<_>>();
    let mut part = Sketch::polygon(&outline)?
        .moved(&at(0., 0., BIN_Z0 + 8.))
        .expect("finite placement")
        .extrude(FILTER_H)?;
    part.set_name("filter")?;
    Ok(part)
}

/// The lid, hinged at the bin's back, with a latch tongue at the front.
fn bin_lid() -> Result<Part> {
    let mut lid = bin_outline()?;
    lid.intersect(&cuboid(-200., 200., -200., 200., BIN_Z0, BIN_Z0 + 2.)?)?;
    lid.move_by(&at(0., 0., BIN_Z1 - BIN_Z0))?;
    lid.fillet(
        &lid.edges().filter_by(&lid, &Filter::Parallel(Axis::Z))?,
        5.,
    )?;
    lid.fuse(&cuboid(
        -30.,
        30.,
        BIN_Y1 + 0.1,
        BIN_Y1 + 2.,
        BIN_Z1 - 8.,
        BIN_Z1 + 2.,
    )?)?;
    lid.fuse(&cuboid(
        -30.,
        30.,
        BIN_Y1 - 1.,
        BIN_Y1 + 2.,
        BIN_Z1,
        BIN_Z1 + 2.,
    )?)?;
    // Hinge knuckles on tabs, between the bin's knuckles.
    for x in LID_KNUCKLES_X {
        lid.fuse(&xcyl(HINGE_R, x - 6., x + 6., HINGE_Y, HINGE_Z)?)?;
        lid.fuse(&cuboid(
            x - 6.,
            x + 6.,
            HINGE_Y,
            BIN_Y0 + 2.,
            BIN_Z1,
            BIN_Z1 + 2.,
        )?)?;
    }
    lid.cut(&xcyl(HINGE_PIN_R + 0.05, -60., 60., HINGE_Y, HINGE_Z)?)?;
    lid.set_name("bin_lid")?;
    Ok(lid)
}

fn hinge_pin() -> Result<Part> {
    let mut part = xcyl(HINGE_PIN_R, -56., 56., HINGE_Y, HINGE_Z)?;
    part.set_name("hinge_pin")?;
    Ok(part)
}

/// The volute's plan: a spline spiral round the impeller and the outlet duct, shrunk by `inset`
/// for the inside of the casing.
fn scroll_outline(inset: f64, duct: f64) -> Result<Sketch> {
    let r0 = IMPELLER_D / 2. + 3. - inset;
    let points = (0..13)
        .map(|k| {
            let k = f64::from(k);
            let (x, y) = polar(r0 + 12. * k / 12., -90. + 330. * k / 12.);
            p(BLOWER_X + x, BLOWER_Y + y)
        })
        .collect::<Vec<_>>();
    let (first, last) = (points[0], points[12]);
    let mouth = (first + last) / 2.;
    let out = (mouth - p(BLOWER_X, BLOWER_Y)).normalize() * duct;
    let scroll = Sketch::from_curves(&[
        SketchCurve::spline(&points, None)?,
        SketchCurve::Line {
            start: last,
            end: first,
        },
    ])?;
    scroll.fuse(&Sketch::polygon(&[first, first + out, last + out, last])?)
}

/// The volute's casing: walls of two spline spirals, an open outlet duct, and an inlet ring on
/// top. The inside is a spiral of its own, drawn smaller, not an offset of the outside's.
fn blower_housing() -> Result<Part> {
    let h = 28.;
    let mut part = scroll_outline(0., 10.)?
        .moved(&at(0., 0., FLOOR_TOP))
        .expect("finite placement")
        .extrude(h)?;
    part.cut(
        &scroll_outline(2., 14.)?
            .moved(&at(0., 0., FLOOR_TOP + 2.))
            .expect("finite placement")
            .extrude(h - 4.)?,
    )?;
    part.cut(&zcyl(
        16.,
        FLOOR_TOP + h - 3.,
        FLOOR_TOP + h + 1.,
        BLOWER_X,
        BLOWER_Y,
    )?)?;
    part.set_name("blower_housing")?;
    Ok(part)
}

/// A backward-curved centrifugal impeller: a hub disc with spline blades.
fn impeller() -> Result<Part> {
    let z0 = FLOOR_TOP + 4.;
    let mut disc = zcyl(IMPELLER_D / 2., z0, z0 + 1.5, BLOWER_X, BLOWER_Y)?;
    let points = [(8., 0.), (16., -18.), (IMPELLER_D / 2. - 1., -40.)].map(|(r, angle)| {
        let (x, y) = polar(r, angle);
        Point3::new(x, y, z0 + 1.5)
    });
    let path = Path::spline(&points, None)?;
    let blade = Sketch::rectangle(14., 1.)?
        .translated(7., 0.)?
        .placed_on(&across(&path, Vector3::Z)?)
        .expect("finite plane placement")
        .sweep(&path)?;
    let blades = (0..IMPELLER_BLADES)
        .map(|i| {
            let mut part = blade.fork().expect("the patterned copy forks");
            part.move_by(
                &(at(BLOWER_X, BLOWER_Y, 0.)
                    * turned(0., 0., 360. * f64::from(i) / f64::from(IMPELLER_BLADES)))
                .expect("finite product"),
            )
            .expect("the fixture operation accepts");
            part
        })
        .collect::<Vec<_>>();
    disc.fuse_all(&blades)?;
    disc.fuse(&zcyl(6., z0 + 1.5, z0 + 12., BLOWER_X, BLOWER_Y)?)?;
    disc.cut(&zcyl(1.5, z0 - 1., z0 + 13., BLOWER_X, BLOWER_Y)?)?;
    disc.set_name("impeller")?;
    Ok(disc)
}

fn blower_motor() -> Result<Part> {
    let mut part = zcyl(15., FLOOR_TOP + 30., FLOOR_TOP + 52., BLOWER_X, BLOWER_Y)?;
    part.fuse(&zcyl(
        1.5,
        FLOOR_TOP + 14.,
        FLOOR_TOP + 30.,
        BLOWER_X,
        BLOWER_Y,
    )?)?;
    part.set_name("blower_motor")?;
    Ok(part)
}

fn battery_pack() -> Result<Part> {
    let (bx, by) = BATTERY_POS;
    let (sx, sy, sz) = BATTERY_SIZE;
    let z0 = FLOOR_TOP + RIB_H + 0.5;
    let mut b = cuboid(
        bx - sx / 2.,
        bx + sx / 2.,
        by - sy / 2.,
        by + sy / 2.,
        z0,
        z0 + sz,
    )?;
    b.fillet(&b.edges().filter_by(&b, &Filter::Parallel(Axis::Z))?, 4.)?;
    b.set_name("battery_pack")?;
    Ok(b)
}

/// The cover flap's plan, grown by `grow`.
fn flap_outline(grow: f64) -> Result<Sketch> {
    let w = 2. * BIN_X + 4. + 2. * grow;
    let (y0, y1) = (BIN_Y0 + 2. - grow, BIN_Y1 - 2. + grow);
    Sketch::rounded_rectangle(w, y1 - y0, 12. + grow)?.translated(0., (y0 + y1) / 2.)
}

/// The domed top cover, with the bin's opening, the turret's mount and screw bosses.
fn top_cover() -> Result<Part> {
    let mut outer = revolve_profile(&[
        (0., WALL_TOP_Z),
        (COVER_R, WALL_TOP_Z),
        (COVER_R, 80.),
        (150., COVER_TOP_Z),
        (0., COVER_TOP_Z),
    ])?;
    let rim = outer
        .edges()
        .into_vec()
        .into_iter()
        .map(|e| {
            let keep = (e.centre(&outer)?.z - COVER_TOP_Z).abs() < 1e-3
                && e.radius(&outer)?.is_some_and(|r| r > 100.);
            Ok(keep.then_some(e))
        })
        .filter_map(Result::transpose)
        .collect::<Result<Vec<_>>>()?;
    outer.fillet(&rim, 20.)?;
    let mut cover = outer;
    let outer = cover.snapshot();
    cover.shell(COVER_T, &outer.faces().lowest(&outer, &Axis::Z)?)?;
    // Bosses that meet the chassis's bosses.
    for angle in COVER_SCREW_ANGLES {
        let (x, y) = polar(COVER_SCREW_R, angle);
        cover.fuse(&{
            let mut part = zcyl(BOSS_D / 2., WALL_TOP_Z, COVER_TOP_Z, x, y)?;
            part.intersect(&outer)?;
            part
        })?;
        cover.cut(&zcyl(
            PILOT_D / 2.,
            WALL_TOP_Z - 1.,
            WALL_TOP_Z + 14.,
            x,
            y,
        )?)?;
    }
    // The opening for the bin's flap, with a ledge for the flap to rest on.
    let opening = flap_outline(FLAP_GAP)?
        .moved(&at(0., 0., COVER_TOP_Z - 10.))
        .expect("finite placement")
        .extrude(20.)?;
    let mut ledge = flap_outline(4.)?
        .moved(&at(0., 0., COVER_TOP_Z - COVER_T - 2.))
        .expect("finite placement")
        .extrude(2.)?;
    ledge.cut(&flap_outline(-3.)?.extrude(200.)?)?;
    // The turret's mounting ring and cable hole, and the power button's recess.
    let mut ring = zcyl(
        TURRET_D / 2. - 4.,
        COVER_TOP_Z - 0.5,
        COVER_TOP_Z + 2.,
        0.,
        TURRET_Y,
    )?;
    ring.cut(&zcyl(TURRET_D / 2. - 7., 0., 200., 0., TURRET_Y)?)?;
    cover.fuse(&{
        ledge.intersect(&outer)?;
        ledge
    })?;
    cover.cut(&opening)?;
    cover.fuse(&ring)?;
    cover.cut(&zcyl(8., COVER_TOP_Z - 5., COVER_TOP_Z + 5., 0., TURRET_Y)?)?;
    cover.cut(
        &Sketch::slot_overall(24., 10.)?
            .moved(&at(0., 60., COVER_TOP_Z))
            .expect("finite placement")
            .extrude(-1.)?,
    )?;
    cover.set_name("top_cover")?;
    Ok(cover)
}

fn cover_flap() -> Result<Part> {
    let mut flap = flap_outline(0.)?
        .moved(&at(0., 0., COVER_TOP_Z - COVER_T))
        .expect("finite placement")
        .extrude(COVER_T)?;
    // A finger notch.
    let notch = Sketch::slot_overall(30., 8.)?
        .moved(&at(0., BIN_Y1 - 8., COVER_TOP_Z))
        .expect("finite placement")
        .extrude(-1.2)?;
    flap.fillet(&flap.edges().highest(&flap, &Axis::Z)?, 1.)?;
    flap.cut(&notch)?;
    flap.set_name("cover_flap")?;
    Ok(flap)
}

fn lidar_turret() -> Result<Part> {
    let mut housing = zcyl(
        TURRET_D / 2.,
        COVER_TOP_Z + 2.,
        COVER_TOP_Z + 22.,
        0.,
        TURRET_Y,
    )?;
    // A window band all round.
    let mut band = zcyl(
        TURRET_D / 2. + 1.,
        COVER_TOP_Z + 8.,
        COVER_TOP_Z + 14.,
        0.,
        TURRET_Y,
    )?;
    band.cut(&zcyl(TURRET_D / 2. - 1.5, 0., 200., 0., TURRET_Y)?)?;
    housing.fillet(&housing.edges().highest(&housing, &Axis::Z)?, 3.)?;
    housing.cut(&band)?;
    housing.set_name("lidar_turret")?;
    Ok(housing)
}

fn screws() -> Result<Vec<Part>> {
    COVER_SCREW_ANGLES
        .iter()
        .enumerate()
        .map(|(i, &angle)| {
            let (x, y) = polar(COVER_SCREW_R, angle);
            let z_head = FLOOR_Z + SCREW_CB_DEPTH;
            // The thread is shown at the pilot hole's size.
            let slot = Part::cuboid(
                0.6,
                3.,
                2.,
                Some(&(at(x, y, z_head - 1.8) * turned(0., 0., angle)).expect("finite product")),
            )?;
            let mut part = zcyl(SCREW_CB_D / 2. - 0.2, z_head - 1.8, z_head, x, y)?;
            part.fuse(&zcyl(PILOT_D / 2., z_head, WALL_TOP_Z + 10., x, y)?)?;
            part.cut(&slot)?;
            part.set_name(format!("cover_screw_{}", i + 1))?;
            Ok(part)
        })
        .collect()
}

fn body() -> Result<Group> {
    Ok(group(
        "body",
        [
            vec![chassis()?, top_cover()?, cover_flap()?, lidar_turret()?],
            screws()?,
        ]
        .into_iter()
        .flatten()
        .collect(),
    ))
}

fn drive() -> Result<Group> {
    Ok(Group {
        name: "drive".to_owned(),
        members: wheel_modules()?.into_iter().map(Member::Group).collect(),
    })
}

fn caster() -> Result<Group> {
    Ok(group(
        "caster",
        vec![
            caster_housing()?,
            caster_fork()?,
            caster_wheel()?,
            caster_axle()?,
        ],
    ))
}

fn main_brush() -> Result<Group> {
    Ok(group(
        "main_brush",
        vec![
            brush_housing()?,
            brush_core()?,
            brush_vane(0)?,
            brush_vane(1)?,
            brush_guard()?,
            brush_gearbox()?,
            brush_motor()?,
        ],
    ))
}

fn side_brush_unit() -> Result<Group> {
    Ok(group(
        "side_brush_unit",
        vec![side_gearbox()?, side_motor()?, side_brush()?],
    ))
}

fn bumper_assembly() -> Result<Group> {
    Ok(group(
        "bumper_assembly",
        [vec![bumper()?], bumper_springs()?]
            .into_iter()
            .flatten()
            .collect(),
    ))
}

fn dustbin_assembly() -> Result<Group> {
    Ok(group(
        "dustbin_assembly",
        vec![
            dustbin()?,
            filter_frame()?,
            filter_pleats()?,
            bin_lid()?,
            hinge_pin()?,
        ],
    ))
}

fn power_and_air() -> Result<Group> {
    Ok(group(
        "power_and_air",
        vec![
            blower_housing()?,
            impeller()?,
            blower_motor()?,
            battery_pack()?,
        ],
    ))
}

/// The model's assemblies, in order.
#[derive(Clone, Copy)]
enum Assembly {
    Body,
    Drive,
    Caster,
    MainBrush,
    SideBrushUnit,
    Bumper,
    Dustbin,
    PowerAndAir,
}

const ASSEMBLIES: [Assembly; 8] = [
    Assembly::Body,
    Assembly::Drive,
    Assembly::Caster,
    Assembly::MainBrush,
    Assembly::SideBrushUnit,
    Assembly::Bumper,
    Assembly::Dustbin,
    Assembly::PowerAndAir,
];

/// The assembly, built once for the test that checks it and the one that puts the model
/// together.
fn assembly(which: Assembly) -> &'static Group {
    static BUILT: [OnceLock<Group>; 8] = [const { OnceLock::new() }; 8];
    let build = match which {
        Assembly::Body => body,
        Assembly::Drive => drive,
        Assembly::Caster => caster,
        Assembly::MainBrush => main_brush,
        Assembly::SideBrushUnit => side_brush_unit,
        Assembly::Bumper => bumper_assembly,
        Assembly::Dustbin => dustbin_assembly,
        Assembly::PowerAndAir => power_and_air,
    };
    BUILT[which as usize].get_or_init(|| build().expect("the assembly builds"))
}

/// Checks each part of the assembly as the scripts' runner does.
fn check_assembly(which: Assembly) {
    let group = Group {
        name: "robot_vacuum".to_owned(),
        members: vec![Member::Group(assembly(which).clone())],
    };
    for (path, part) in parts(&group) {
        check_part(&path, part, 1);
    }
}

/// The model's parts, by their paths; each assembly's test checks its parts, so that the slowest
/// are checked side by side.
#[test]
#[ignore = "takes about a minute unoptimised"]
fn robot_vacuum() {
    let model = Group {
        name: "robot_vacuum".to_owned(),
        members: ASSEMBLIES
            .iter()
            .map(|&which| Member::Group(assembly(which).clone()))
            .collect(),
    };
    let names = parts(&model)
        .into_iter()
        .map(|(path, _)| path)
        .collect::<Vec<_>>();
    assert_eq!(names.len(), 52);
    for side in ["right", "left"] {
        assert!(names.contains(&format!("robot_vacuum/drive/{side}_wheel_module/swing_arm")));
    }
}

#[test]
#[ignore = "takes half a minute unoptimised"]
fn robot_vacuum_body() {
    check_assembly(Assembly::Body);
}

#[test]
fn robot_vacuum_drive() {
    check_assembly(Assembly::Drive);
}

#[test]
fn robot_vacuum_caster() {
    check_assembly(Assembly::Caster);
}

#[test]
fn robot_vacuum_main_brush() {
    check_assembly(Assembly::MainBrush);
}

#[test]
fn robot_vacuum_side_brush_unit() {
    check_assembly(Assembly::SideBrushUnit);
}

#[test]
fn robot_vacuum_bumper_assembly() {
    check_assembly(Assembly::Bumper);
}

#[test]
fn robot_vacuum_dustbin_assembly() {
    check_assembly(Assembly::Dustbin);
}

#[test]
fn robot_vacuum_power_and_air() {
    check_assembly(Assembly::PowerAndAir);
}
