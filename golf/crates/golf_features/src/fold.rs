/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_bvh::Aabb;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_visibility::MeshedBody;
use itertools::Itertools;

use crate::FlatPattern;
use crate::SheetMetal;
use crate::flat::Held;

/// How far apart, in radians, the angles a bend's stroke is checked at are.
pub const STROKE_STEP: f64 = 5. * PI / 180.;

/// The largest half angle, in radians, of a fold made in a V die.
pub const MAX_DIE_HALF_ANGLE: f64 = 1.4;

/// The angle, in radians, from which a fold is a hem, closed between platens.
pub const HEM_ANGLE: f64 = 2. * MAX_DIE_HALF_ANGLE;

/// The angle, in radians, a hem is bent to in a V die before the platens close it.
pub const PREBEND_ANGLE: f64 = 150. * PI / 180.;

/// How far past a right angle, in radians, the part may be turned between two bends without
/// being turned over.
const SQUARE_TOLERANCE: f64 = 1e-4;

/// How far, in mm, a tool and a triangle of the part must reach into each other to touch.
const TOUCH: f64 = 1e-9;

/// A tool that may stand in the part's way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tool {
    /// A press brake's upper tool, a [`Punch`], or a hem's upper platen.
    Punch,
    /// A press brake's lower tool, a [`Die`] and the bed under it, or a hem's lower platen.
    Die,
    /// A folder's beam, over the clamped flange.
    Clamp,
    /// A folder's table, under the clamped flange.
    Table,
}

/// How the part is held for one bend, and the tools it is made with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Setup {
    /// A punch pressed into a V die.
    PressBrake {
        /// The upper tool.
        punch: Punch,
        /// The lower tool.
        die: Die,
    },
    /// A hem: bent to [`PREBEND_ANGLE`] in a V die, then closed between platens.
    Hem {
        /// The upper tool of the first bend.
        punch: Punch,
        /// The lower tool of the first bend.
        die: Die,
    },
    /// One flange, by its place in [`SheetMetal::flanges`], clamped flat while the other swings.
    Folder {
        /// The place of the clamped flange in [`SheetMetal::flanges`].
        clamped: usize,
    },
}

/// One end of a bend's line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    /// The end the bend's axis points away from.
    Start,
    /// The end the bend's axis points towards.
    End,
}

/// Which stretch along a bend's line a tool's piece covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Span {
    /// Over the bend.
    Bend,
    /// Past one end, as far as the shortest tool covering the bend reaches when set to the other
    /// end.
    Reach(Side),
    /// Further past that end, out to the part's size, which only a longer tool reaches.
    Beyond(Side),
}

/// How a tool's length suits one bend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ToolWidth {
    /// Nothing stands past either end.
    Free,
    /// One end is clear the whole way out, so the tool is set to that end.
    Edge,
    /// Neither end is clear the whole way out, so the tool is made to the bend's length.
    Exact,
}

/// Whether a piece can be moved along the bend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Piece {
    /// Part of a tool, which can be set along the bend and made to length.
    Tool,
    /// The bed a die stands on, which runs the machine's length.
    Bed,
}

/// A piece of a tool: a prism, its first half of corners one end, wound round, and its second half
/// the other end, in the same order.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolBox {
    /// The tool the piece belongs to.
    pub tool: Tool,
    /// Whether the piece can be moved along the bend.
    pub piece: Piece,
    /// Which stretch along the bend's line the piece covers.
    pub span: Span,
    /// The prism's corners, in mm, with the part as modelled.
    pub corners: Vec<Point3>,
}

/// How wide a die's V opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DieOpening {
    /// This many times the stock's thickness.
    Thickness(f64),
    /// This many mm.
    Fixed(f64),
}

impl DieOpening {
    /// The V's width, in mm, for stock `thickness` mm thick.
    pub fn width(self, thickness: f64) -> f64 {
        match self {
            DieOpening::Thickness(factor) => factor * thickness,
            DieOpening::Fixed(width) => width,
        }
    }
}

/// Which side of the bend a gooseneck punch's throat faces, across the bend's line. The side is
/// as seen with the bend's [`axis`](crate::Bend::axis) pointing towards the viewer and the punch
/// above the sheet.
///
/// Each gooseneck is tried both ways round, so the hand a [`Punch`] is given with does not limit
/// which bends it can make.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Hand {
    /// The throat faces left.
    Left,
    /// The throat faces right.
    Right,
}

impl Hand {
    fn sign(self) -> f64 {
        match self {
            Hand::Left => -1.,
            Hand::Right => 1.,
        }
    }

    fn flipped(self) -> Hand {
        match self {
            Hand::Left => Hand::Right,
            Hand::Right => Hand::Left,
        }
    }
}

/// The shape of a punch above its wedge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PunchProfile {
    /// One width the whole way up.
    Straight,
    /// A neck narrower by `throat_depth`, flush with the side away from `hand`, for
    /// `throat_height` above the wedge, then the full width.
    Gooseneck {
        /// How much narrower the neck is than the punch, in mm.
        throat_depth: f64,
        /// How far above the wedge the neck reaches, in mm.
        throat_height: f64,
        /// Which side the throat faces.
        hand: Hand,
    },
}

/// An upper tool.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Punch {
    /// The shape above the wedge.
    pub profile: PunchProfile,
    /// The widest angle, in radians, the wedge opens to.
    pub max_angle: f64,
    /// The width above the wedge, in mm.
    pub width: f64,
    /// The least height above the bend, in mm.
    pub height: f64,
}

impl Punch {
    /// The punch, and for a gooseneck the punch turned round.
    fn hands(&self) -> Vec<Punch> {
        match self.profile {
            PunchProfile::Straight => vec![*self],
            PunchProfile::Gooseneck {
                throat_depth,
                throat_height,
                hand,
            } => vec![
                *self,
                Punch {
                    profile: PunchProfile::Gooseneck {
                        throat_depth,
                        throat_height,
                        hand: hand.flipped(),
                    },
                    ..*self
                },
            ],
        }
    }
}

/// A lower tool: two blocks either side of a V.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Die {
    /// How wide the V opens.
    pub opening: DieOpening,
    /// How far each block reaches past its side of the V, in mm.
    pub block_width: f64,
    /// The least depth of each block, in mm.
    pub block_depth: f64,
    /// How far below the blocks' tops the bed starts, in mm.
    pub height: f64,
}

/// The platens a hem is closed between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Platens {
    /// The least height of the upper platen, in mm.
    pub height: f64,
    /// The least depth of the lower platen, in mm.
    pub depth: f64,
}

/// A press brake and its tools.
#[derive(Clone, Debug, PartialEq)]
pub struct PressBrakeTooling {
    /// The first is the standard punch.
    pub punches: Vec<Punch>,
    /// The first is the standard die.
    pub dies: Vec<Die>,
    /// `None` where hems cannot be closed.
    pub platens: Option<Platens>,
    /// The shortest tool, in mm.
    pub min_tool_length: f64,
    /// How much narrower than the fold's opening, in radians, the punch's wedge is.
    pub punch_relief: f64,
    /// How wide the bed under the dies is, in mm; 0 for none.
    pub die_base_width: f64,
    /// How deep the bed under the dies is, in mm.
    pub die_base_depth: f64,
    /// How far, in mm, the dies stand off the part where it rests on them.
    pub die_standoff: f64,
}

impl Default for PressBrakeTooling {
    fn default() -> Self {
        Self {
            punches: vec![Punch {
                profile: PunchProfile::Straight,
                max_angle: FRAC_PI_2,
                width: 20.,
                height: 100.,
            }],
            dies: vec![Die {
                opening: DieOpening::Thickness(8.),
                block_width: 30.,
                block_depth: 60.,
                height: 20.,
            }],
            platens: None,
            min_tool_length: 0.,
            punch_relief: 2_f64.to_radians(),
            die_base_width: 0.,
            die_base_depth: 40.,
            die_standoff: 0.05,
        }
    }
}

impl PressBrakeTooling {
    /// A 10 mm punch with a 90 degree tip and no relief over a 40 mm V, in tools 300 mm long.
    pub fn fixed_opening() -> Self {
        Self {
            punches: vec![Punch {
                profile: PunchProfile::Straight,
                max_angle: FRAC_PI_2,
                width: 10.,
                height: 100.,
            }],
            dies: vec![Die {
                opening: DieOpening::Fixed(40.),
                block_width: 10.,
                block_depth: 60.,
                height: 160.,
            }],
            min_tool_length: 300.,
            punch_relief: 0.,
            die_base_width: 100.,
            ..Self::default()
        }
    }

    /// A standard punch, two goosenecks, a narrow acute punch, two V dies and hem platens.
    pub fn shop() -> Self {
        let standard = Punch {
            profile: PunchProfile::Straight,
            max_angle: 88_f64.to_radians(),
            width: 26.,
            height: 120.,
        };
        Self {
            punches: vec![
                standard,
                Punch {
                    profile: PunchProfile::Gooseneck {
                        throat_depth: 12.,
                        throat_height: 45.,
                        hand: Hand::Right,
                    },
                    ..standard
                },
                Punch {
                    profile: PunchProfile::Gooseneck {
                        throat_depth: 6.,
                        throat_height: 45.,
                        hand: Hand::Right,
                    },
                    width: 14.,
                    ..standard
                },
                Punch {
                    profile: PunchProfile::Straight,
                    max_angle: 26_f64.to_radians(),
                    width: 8.,
                    height: 120.,
                },
            ],
            dies: vec![
                Die {
                    opening: DieOpening::Thickness(8.),
                    block_width: 30.,
                    block_depth: 60.,
                    height: 120.,
                },
                Die {
                    opening: DieOpening::Thickness(6.),
                    block_width: 12.,
                    block_depth: 60.,
                    height: 120.,
                },
            ],
            platens: Some(Platens {
                height: 60.,
                depth: 60.,
            }),
            min_tool_length: 20.,
            die_base_width: 100.,
            ..Self::default()
        }
    }
}

/// A folding machine: one flange clamped flat between a beam and a table while the other swings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FolderTooling {
    /// The shortest beam, in mm.
    pub min_tool_length: f64,
    /// The least distance back over the clamped flange the beam and table reach, in mm.
    pub clamp_depth: f64,
    /// The least height of the beam above the clamped flange, in mm.
    pub clamp_height: f64,
    /// The least depth of the table below the clamped flange, in mm.
    pub table_depth: f64,
    /// How far, in mm, the beam and table stand off the flange they hold.
    pub clamp_standoff: f64,
}

impl Default for FolderTooling {
    fn default() -> Self {
        Self {
            min_tool_length: 0.,
            clamp_depth: 40.,
            clamp_height: 60.,
            table_depth: 60.,
            clamp_standoff: 0.05,
        }
    }
}

/// A machine a bend can be made on, with its tools.
#[derive(Clone, Debug, PartialEq)]
pub enum Tooling {
    /// A press brake, which can also close hems when it has platens.
    PressBrake(PressBrakeTooling),
    /// A folding machine.
    Folder(FolderTooling),
}

/// Why a bend cannot be made with a setup.
#[derive(Clone, Debug, PartialEq)]
pub enum Blockage {
    /// The tool runs into `faces` of the part, first at `angle`, in radians, through the bend's
    /// stroke.
    Fouls {
        /// The tool that runs into the part.
        tool: Tool,
        /// The faces it runs into, in key order.
        faces: Vec<FaceKey>,
        /// How far the bend is folded, in radians, when the tool first touches.
        angle: f64,
    },
    /// No tool of the setup makes a fold of the bend's angle.
    NoTool,
}

/// Whether a bend can be made with a setup.
#[derive(Clone, Debug, PartialEq)]
pub struct BendClearance {
    /// By its place in [`SheetMetal::bends`].
    pub bend: usize,
    /// How the part is held and the tools used.
    pub setup: Setup,
    /// What the setup asks of the shop; lower is plainer.
    pub cost: u8,
    /// Empty where the bend can be made.
    pub blocked_by: Vec<Blockage>,
    /// How each tool's length suits the bend, in order of the tools.
    pub widths: Vec<(Tool, ToolWidth)>,
}

impl BendClearance {
    /// Whether nothing blocks the bend, so it can be made with this setup.
    pub fn is_clear(&self) -> bool {
        self.blocked_by.is_empty()
    }

    /// The most any tool of the setup must be made to the bend.
    pub fn width(&self) -> ToolWidth {
        self.widths
            .iter()
            .map(|(_, w)| *w)
            .max()
            .unwrap_or(ToolWidth::Free)
    }
}

/// One bend of an order, with the setup it is made with.
#[derive(Clone, Debug, PartialEq)]
pub struct MadeBend {
    /// By its place in [`SheetMetal::bends`].
    pub bend: usize,
    /// How the part is held and the tools used.
    pub setup: Setup,
    /// How each tool's length suits the bend, in order of the tools.
    pub widths: Vec<(Tool, ToolWidth)>,
}

/// A bend no step of an order could make, with the setup that came nearest and what stopped it.
#[derive(Clone, Debug, PartialEq)]
pub struct StuckBend {
    /// By its place in [`SheetMetal::bends`].
    pub bend: usize,
    /// What blocks the nearest setup.
    pub blocked_by: Vec<Blockage>,
    /// `None` where no setup could be tried.
    pub setup: Option<Setup>,
}

/// An order to make a sheet's bends in.
#[derive(Clone, Debug, PartialEq)]
pub struct FoldOrder {
    /// First made first.
    pub made: Vec<MadeBend>,
    /// Empty where every bend is made.
    pub stuck: Vec<StuckBend>,
}

impl FoldOrder {
    /// Whether every bend is made.
    pub fn is_whole(&self) -> bool {
        self.stuck.is_empty()
    }

    /// The bends, first made first.
    pub fn order(&self) -> Vec<usize> {
        self.made.iter().map(|m| m.bend).collect()
    }
}

/// Which machine an order needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Machine {
    /// Every bend is made on a press brake.
    PressBrake,
    /// Every bend is made on a folder.
    Folder,
    /// The bends are shared between the two.
    Mixed,
}

/// A fold of the tree, in the blank's frame: where it lies flat and how it folds.
#[derive(Clone, Debug)]
struct Hinge {
    bend: usize,
    parent: usize,
    child: usize,
    /// The neutral layer at the parent's end of the bend, on the line square to the axis through
    /// the axis's own point.
    origin: Point3,
    /// From the parent into the bend, along the blank.
    into: Vector3,
    /// Square to the blank, towards the inside of the fold.
    inward: Vector3,
    along: Vector3,
    angle: f64,
    /// The radius the sheet keeps its length at, the inside radius, and the thickness.
    neutral: f64,
    inside: f64,
    thickness: f64,
    /// The bend's reach along its axis from `origin`.
    span: (f64, f64),
    /// The bend's own cylinders, which its tools meet by design.
    own: BTreeSet<FaceKey>,
}

impl Hinge {
    /// How long the bend lies flat.
    fn length(&self) -> f64 {
        self.angle * self.neutral
    }

    /// The radius its neutral layer takes folded to `angle`, keeping its length.
    fn radius_at(&self, angle: f64) -> f64 {
        self.length() / angle
    }

    /// Where a point of the bend, `q` in the blank's frame, lies with the bend folded to `angle`,
    /// in the parent's frame.
    fn arc(&self, angle: f64, q: Point3) -> Point3 {
        if angle == 0. {
            return q;
        }
        let r = q - self.origin;
        let (s, h, a) = (r.dot(self.into), r.dot(self.inward), r.dot(self.along));
        let radius = self.radius_at(angle);
        let turn = (s / radius).clamp(0., angle);
        let (sin, cos) = real::sin_cos(turn);
        let centre = self.origin + self.inward * radius;
        centre - self.inward * ((radius - h) * cos)
            + self.into * ((radius - h) * sin)
            + self.along * a
    }

    /// The child's motion, in the blank's frame, with the bend folded to `angle`.
    fn child(&self, angle: f64) -> Isometry3 {
        if angle == 0. {
            return Isometry3::IDENTITY;
        }
        let radius = self.radius_at(angle);
        let (sin, cos) = real::sin_cos(angle);
        let start = self.origin + self.into * self.length();
        let end = self.origin + self.inward * radius - self.inward * (radius * cos)
            + self.into * (radius * sin);
        let axis = self.into.cross(self.inward).normalize();
        let rotation = real::rotation3(axis, angle);
        Isometry3::from_parts(end - rotation * start, rotation)
    }

    /// The middle of the fold's inside at `angle`, the way from the fold's centre to it, and the
    /// way across the fold, in the parent's frame.
    fn middle(&self, angle: f64) -> (Point3, Vector3, Vector3) {
        // The inside lies this far from the neutral layer, towards the fold's centre.
        let inner = self.neutral - self.inside;
        let (sin, cos) = real::sin_cos(angle / 2.);
        let point = if angle == 0. {
            self.origin + self.inward * inner + self.into * (self.length() / 2.)
        } else {
            let radius = self.radius_at(angle);
            self.origin
                + self.inward * (radius - (radius - inner) * cos)
                + self.into * ((radius - inner) * sin)
        };
        let out = -self.inward * cos + self.into * sin;
        (point, out, self.along.cross(out))
    }
}

/// A part's mesh, posable with any of its folds at any angle.
#[derive(Clone, Debug)]
pub struct Folding {
    hinges: Vec<Hinge>,
    /// The flanges' places, root first, each after its parent, with the hinge reaching it.
    walk: Vec<(usize, Option<usize>)>,
    /// Each mesh point in the blank's frame, with the fold or flange holding it.
    points: Vec<(Held, Point3)>,
    /// Each triangle's corners, as places in `points`, and its face.
    triangles: Vec<([usize; 3], FaceKey)>,
    /// How many triangles of the mesh were left out, a corner of each held by no fold or flange.
    pub unplaced: usize,
    flanges: usize,
}

impl Folding {
    /// The part `sheet` was found on, laid flat as `flat`, with the triangles of `mesh`, a mesh of
    /// that part.
    /// Triangles with a corner `flat` cannot place are left out, and counted in `unplaced`.
    pub fn new(sheet: &SheetMetal, flat: &FlatPattern, mesh: &MeshedBody) -> Self {
        let thickness = flat.thickness();
        let hinges = flat
            .folds
            .iter()
            .map(|fold| {
                let u = fold.unroll;
                // A fold is only made once its parent is placed.
                let at = flat.placements[fold.parent].unwrap_or(Isometry3::IDENTITY);
                let own = sheet.bends[fold.bend]
                    .segments
                    .iter()
                    .flat_map(|s| [s.inner, s.outer])
                    .filter_map(|e| match e {
                        Entity::Face(f) => Some(f),
                        _ => None,
                    })
                    .collect();
                let origin = u.origin + u.from * u.neutral;
                Hinge {
                    bend: fold.bend,
                    parent: fold.parent,
                    child: fold.child,
                    origin: at.transform_point(origin),
                    into: at.transform_vector(u.into),
                    inward: at.transform_vector(-u.from),
                    along: at.transform_vector(u.along),
                    angle: u.angle,
                    neutral: u.neutral,
                    inside: u.radii.0,
                    thickness,
                    span: (u.span.0, u.span.1),
                    own,
                }
            })
            .collect::<Vec<_>>();
        let mut walk = vec![(flat.root, None)];
        for (k, fold) in flat.folds.iter().enumerate() {
            walk.push((fold.child, Some(k)));
        }
        // A corner moves with the flange whose side its face is on, or the fold whose cylinder it
        // is; any other face's corners with what holds them where they lie. On the inside edge of a
        // sharp fold, where a flange's faces meet the axis, where a point lies cannot tell.
        let mut holder = BTreeMap::new();
        for (i, flange) in sheet.flanges.iter().enumerate() {
            for &face in flange.sides.iter().flatten() {
                holder.insert(face, Held::Flange(i));
            }
        }
        for (k, hinge) in hinges.iter().enumerate() {
            for &face in &hinge.own {
                holder.insert(face, Held::Fold(k));
            }
        }
        let lay = |face: FaceKey, p: Point3| match holder.get(&face) {
            Some(&Held::Flange(i)) => {
                flat.placements[i].map(|at| (Held::Flange(i), at.transform_point(p)))
            }
            Some(&Held::Fold(k)) => {
                let fold = &flat.folds[k];
                flat.placements[fold.parent]
                    .map(|at| (Held::Fold(k), at.transform_point(fold.unroll.unrolled(p))))
            }
            None => flat.held(p),
        };
        let mut points = Vec::new();
        let mut triangles = Vec::new();
        let mut unplaced = 0;
        for (face, corners) in mesh.triangles() {
            let held = corners.map(|p| lay(face, p));
            if held.iter().any(Option::is_none) {
                unplaced += 1;
                continue;
            }
            let start = points.len();
            points.extend(held.into_iter().flatten());
            triangles.push(([start, start + 1, start + 2], face));
        }
        Self {
            hinges,
            walk,
            points,
            triangles,
            unplaced,
            flanges: sheet.flanges.len(),
        }
    }

    /// Each flange's motion from the blank to `pose`.
    fn motions(&self, pose: &[f64]) -> Vec<Isometry3> {
        let mut at = vec![Isometry3::IDENTITY; self.flanges];
        for &(flange, hinge) in &self.walk {
            if let Some(k) = hinge {
                let h = &self.hinges[k];
                at[flange] = at[h.parent] * h.child(pose[k]);
            }
        }
        at
    }

    /// The mesh's points with each fold, by its place in [`FlatPattern::folds`], at its angle in
    /// `pose`.
    pub fn posed(&self, pose: &[f64]) -> Vec<Point3> {
        self.posed_with(pose, &self.motions(pose))
    }

    /// The mesh's points at `pose`, the flanges moved by `at`, the motions of that pose.
    fn posed_with(&self, pose: &[f64], at: &[Isometry3]) -> Vec<Point3> {
        self.points
            .iter()
            .map(|&(held, q)| match held {
                Held::Flange(i) => at[i].transform_point(q),
                Held::Fold(k) => {
                    let h = &self.hinges[k];
                    at[h.parent].transform_point(h.arc(pose[k], q))
                }
            })
            .collect()
    }

    /// Each fold's angle, by its place in [`FlatPattern::folds`], at its full angle.
    pub fn formed(&self) -> Vec<f64> {
        self.hinges.iter().map(|h| h.angle).collect()
    }

    fn hinge_of(&self, bend: usize) -> Option<usize> {
        self.hinges.iter().position(|h| h.bend == bend)
    }

    /// The bends of the tree, in key order of their places in [`SheetMetal::bends`].
    pub fn bends(&self) -> Vec<usize> {
        self.hinges.iter().map(|h| h.bend).sorted().collect()
    }

    /// The faces of the posed part a tool piece runs into, less `own`.
    fn hits(&self, points: &[Point3], piece: &[Point3], own: &BTreeSet<FaceKey>) -> Vec<FaceKey> {
        let prism = Prism::new(piece);
        self.triangles
            .iter()
            .filter(|(_, face)| !own.contains(face))
            .filter(|&&([a, b, c], _)| prism.meets([points[a], points[b], points[c]]))
            .map(|&(_, face)| face)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// The box round the posed points.
    fn reach(points: &[Point3]) -> f64 {
        if points.is_empty() {
            return 0.;
        }
        let bounds = Aabb::around(points.iter().copied());
        (bounds.max - bounds.min).length()
    }

    /// Whether `bend` can be made with each setup of the cheapest group of `toolings` that can
    /// make it, with the bends of `made` formed and the others flat; every group's readings up to
    /// that one. Empty for a bend not in the tree.
    pub fn clearance(
        &self,
        made: &[usize],
        bend: usize,
        toolings: &[Tooling],
    ) -> Vec<BendClearance> {
        let Some(k) = self.hinge_of(bend) else {
            return Vec::new();
        };
        let mut readings = Vec::new();
        for (cost, group) in candidates(toolings, &self.hinges[k]) {
            readings.extend(self.measure(made, k, &group, cost));
            if readings.iter().any(BendClearance::is_clear) {
                break;
            }
        }
        readings
    }

    /// Each candidate's reading over the bend's stroke.
    fn measure(
        &self,
        made: &[usize],
        k: usize,
        candidates: &[(Setup, &Tooling)],
        cost: u8,
    ) -> Vec<BendClearance> {
        let hinge = &self.hinges[k];
        let mut pose = vec![0.; self.hinges.len()];
        for &bend in made {
            if let Some(j) = self.hinge_of(bend) {
                pose[j] = self.hinges[j].angle;
            }
        }
        let mut gathered = candidates
            .iter()
            .map(|_| (Vec::<Blockage>::new(), BTreeMap::<Tool, Overhang>::new()))
            .collect::<Vec<_>>();
        for angle in stroke(hinge.angle) {
            pose[k] = angle;
            let motions = self.motions(&pose);
            let points = self.posed_with(&pose, &motions);
            let at = motions[hinge.parent];
            let reach = Self::reach(&points);
            for (c, (setup, tooling)) in candidates.iter().enumerate() {
                let (blocked, overhang) = &mut gathered[c];
                let Some(pieces) = tool_boxes(hinge, angle, reach, setup, tooling) else {
                    record(blocked, Blockage::NoTool);
                    continue;
                };
                for piece in &pieces {
                    overhang.entry(piece.tool).or_default();
                }
                for piece in pieces {
                    let corners = piece
                        .corners
                        .iter()
                        .map(|&p| at.transform_point(p))
                        .collect::<Vec<_>>();
                    let faces = self.hits(&points, &corners, &hinge.own);
                    if faces.is_empty() {
                        continue;
                    }
                    let along = overhang.entry(piece.tool).or_default();
                    match (piece.piece, piece.span) {
                        (Piece::Bed, _) | (_, Span::Bend) => record(
                            blocked,
                            Blockage::Fouls {
                                tool: piece.tool,
                                faces,
                                angle,
                            },
                        ),
                        (Piece::Tool, Span::Reach(side)) => {
                            along.first.get_or_insert(angle);
                            along.reach[side as usize].extend(faces)
                        }
                        (Piece::Tool, Span::Beyond(side)) => along.beyond[side as usize] = true,
                    }
                }
            }
        }
        candidates
            .iter()
            .zip(gathered)
            .map(|(&(setup, _), (mut blocked, overhang))| {
                let widths = overhang
                    .into_iter()
                    .map(|(tool, along)| {
                        if along.reach.iter().all(|r| !r.is_empty()) {
                            record(
                                &mut blocked,
                                Blockage::Fouls {
                                    tool,
                                    faces: along
                                        .reach
                                        .iter()
                                        .flatten()
                                        .copied()
                                        .collect::<BTreeSet<_>>()
                                        .into_iter()
                                        .collect(),
                                    angle: along.first.unwrap_or(hinge.angle),
                                },
                            );
                        }
                        (tool, along.width())
                    })
                    .collect();
                BendClearance {
                    bend: hinge.bend,
                    setup,
                    cost,
                    blocked_by: blocked,
                    widths,
                }
            })
            .collect()
    }

    /// Each bend of `order`, first made first, with whether the setup that gets in the way least
    /// can make it once the bends before it are made; leaving out bends not in the tree.
    pub fn clearances(&self, order: &[usize], tooling: &Tooling) -> Vec<BendClearance> {
        (0..order.len())
            .filter_map(|step| {
                best(self.clearance(&order[..step], order[step], core::slice::from_ref(tooling)))
            })
            .collect()
    }

    /// An order to make the bends in with `tooling`: from the part as modelled, the first bend in
    /// key order, of those the part need not be turned over for and then the rest, that a setup
    /// can make with the others formed is the last made, and so on.
    pub fn order(&self, tooling: &Tooling) -> FoldOrder {
        self.solve(core::slice::from_ref(tooling))
    }

    /// The machine that makes every bend, the press brake first, or else both together where that
    /// leaves fewer bends stuck, or else whichever leaves the fewest, with its order.
    pub fn best_order(
        &self,
        brake: &PressBrakeTooling,
        folder: &FolderTooling,
    ) -> (Machine, FoldOrder) {
        let both = [Tooling::PressBrake(brake.clone()), Tooling::Folder(*folder)];
        let mut tried = Vec::new();
        for (machine, toolings) in [
            (Machine::PressBrake, &both[..1]),
            (Machine::Folder, &both[1..]),
        ] {
            let solved = self.solve(toolings);
            if solved.is_whole() {
                return (machine, solved);
            }
            tried.push((machine, solved));
        }
        tried.push((Machine::Mixed, self.solve(&both)));
        tried
            .into_iter()
            .min_by_key(|(_, solved)| solved.stuck.len())
            .expect("three orders were tried")
    }

    fn solve(&self, toolings: &[Tooling]) -> FoldOrder {
        let mut folded = self.bends();
        let mut unfolded: Vec<MadeBend> = Vec::new();
        let mut stuck = Vec::new();
        while !folded.is_empty() {
            let last = unfolded.last().map(|m| m.bend);
            let (settled, turned): (Vec<usize>, Vec<usize>) =
                folded.iter().copied().partition(|&bend| {
                    !last.is_some_and(|last| {
                        self.turn_between(&folded, bend, last)
                            .is_some_and(is_turnover)
                    })
                });
            let mut readings = Vec::new();
            let found = settled.iter().chain(&turned).find_map(|&bend| {
                let made = folded
                    .iter()
                    .copied()
                    .filter(|&b| b != bend)
                    .collect::<Vec<_>>();
                let reading = best(self.clearance(&made, bend, toolings))?;
                let taken = reading.is_clear().then(|| MadeBend {
                    bend,
                    setup: reading.setup,
                    widths: reading.widths.clone(),
                });
                readings.push(reading);
                taken
            });
            let Some(made) = found else {
                stuck = folded
                    .iter()
                    .map(|&bend| {
                        let nearest = readings.iter().find(|r| r.bend == bend);
                        StuckBend {
                            bend,
                            blocked_by: nearest.map_or_else(Vec::new, |r| r.blocked_by.clone()),
                            setup: nearest.map(|r| r.setup),
                        }
                    })
                    .collect();
                break;
            };
            folded.retain(|&b| b != made.bend);
            unfolded.push(made);
        }
        unfolded.reverse();
        FoldOrder {
            made: unfolded,
            stuck,
        }
    }

    /// How far, in radians, the part turns between each two bends of `order` in turn: between the
    /// way the punch stands at the end of the first and at the start of the second, the bends
    /// made so far formed. Pairs with a bend not in the tree are left out.
    pub fn reorientations(&self, order: &[usize]) -> Vec<f64> {
        (0..order.len().saturating_sub(1))
            .filter_map(|step| self.turn_between(&order[..=step], order[step], order[step + 1]))
            .collect()
    }

    /// Whether the part is turned over, more than a right angle, to make each bend of `order` from
    /// the one before; the first never is.
    pub fn turnovers(&self, order: &[usize]) -> Vec<bool> {
        (0..order.len())
            .map(|step| {
                step > 0
                    && self
                        .turn_between(&order[..step], order[step - 1], order[step])
                        .is_some_and(is_turnover)
            })
            .collect()
    }

    /// How far the part turns from making `before` to making `after`, with `made`, which holds
    /// `before`, formed and the rest flat.
    fn turn_between(&self, made: &[usize], before: usize, after: usize) -> Option<f64> {
        let (b, a) = (self.hinge_of(before)?, self.hinge_of(after)?);
        let mut pose = vec![0.; self.hinges.len()];
        for &bend in made {
            if let Some(j) = self.hinge_of(bend) {
                pose[j] = self.hinges[j].angle;
            }
        }
        pose[a] = 0.;
        let at = self.motions(&pose);
        let punch = |k: usize, angle: f64| {
            let (_, out, _) = self.hinges[k].middle(angle);
            at[self.hinges[k].parent].transform_vector(-out)
        };
        let standing = punch(b, self.hinges[b].angle);
        let starting = punch(a, 0.);
        Some(real::acos(standing.dot(starting).clamp(-1., 1.)))
    }

    /// The tool pieces each bend of the tree is made with, with the part as modelled: the setup
    /// `chosen` names for it, or else the plainest `tooling` offers it. Pieces past the shortest
    /// tool are left out.
    pub fn tool_shapes(
        &self,
        chosen: &BTreeMap<usize, Setup>,
        toolings: &[Tooling],
    ) -> Vec<(usize, Vec<ToolBox>)> {
        let pose = self.formed();
        let at = self.motions(&pose);
        let points = self.posed_with(&pose, &at);
        let reach = Self::reach(&points);
        self.hinges
            .iter()
            .filter_map(|hinge| {
                let all = candidates(toolings, hinge)
                    .into_iter()
                    .flat_map(|(_, group)| group)
                    .collect::<Vec<_>>();
                let (setup, tooling) = match chosen.get(&hinge.bend) {
                    Some(setup) => *all.iter().find(|(s, _)| s == setup)?,
                    None => *all.first()?,
                };
                let pieces = tool_boxes(hinge, hinge.angle, reach, &setup, tooling)?
                    .into_iter()
                    .filter(|p| !matches!(p.span, Span::Beyond(_)))
                    .map(|p| ToolBox {
                        corners: p
                            .corners
                            .iter()
                            .map(|&c| at[hinge.parent].transform_point(c))
                            .collect(),
                        ..p
                    })
                    .collect();
                Some((hinge.bend, pieces))
            })
            .collect()
    }
}

fn is_turnover(turn: f64) -> bool {
    turn > FRAC_PI_2 + SQUARE_TOLERANCE
}

/// The setup that gets in the way least: fewest blockages, then plainest, then least cut to size.
fn best(tried: Vec<BendClearance>) -> Option<BendClearance> {
    tried
        .into_iter()
        .min_by_key(|c| (c.blocked_by.len(), c.cost, c.width()))
}

/// Adds `found` to `kept`, joining it with a reading of the same tool.
fn record(kept: &mut Vec<Blockage>, found: Blockage) {
    let same = kept.iter_mut().find(|held| match (&**held, &found) {
        (Blockage::Fouls { tool: a, .. }, Blockage::Fouls { tool: b, .. }) => a == b,
        (Blockage::NoTool, Blockage::NoTool) => true,
        _ => false,
    });
    match (same, found) {
        (Some(Blockage::Fouls { faces: held, .. }), Blockage::Fouls { faces, .. }) => {
            held.extend(faces);
            held.sort();
            held.dedup();
        }
        (Some(_), _) => {}
        (None, found) => kept.push(found),
    }
}

/// What a tool would run into past each end of the bend.
#[derive(Clone, Debug, Default, PartialEq)]
struct Overhang {
    /// By [`Side`].
    reach: [BTreeSet<FaceKey>; 2],
    beyond: [bool; 2],
    /// The first angle anything was met past either end.
    first: Option<f64>,
}

impl Overhang {
    fn width(&self) -> ToolWidth {
        let clear = (0..2)
            .filter(|&s| self.reach[s].is_empty() && !self.beyond[s])
            .count();
        match clear {
            2 => ToolWidth::Free,
            1 => ToolWidth::Edge,
            _ => ToolWidth::Exact,
        }
    }
}

/// The angles a bend's stroke is checked at: every [`STROKE_STEP`] from flat, the prebend of a
/// hem, and its full angle, in order.
fn stroke(angle: f64) -> Vec<f64> {
    let steps = (angle / STROKE_STEP).floor() as usize;
    let mut angles = (0..=steps)
        .map(|k| k as f64 * STROKE_STEP)
        .collect::<Vec<_>>();
    if angle >= HEM_ANGLE {
        angles.push(PREBEND_ANGLE);
    }
    angles.push(angle);
    angles.sort_by(f64::total_cmp);
    angles.dedup();
    angles
}

/// What each setup costs the shop: the standard punch and die, or either way of clamping in a
/// folder; another die; another straight punch; a gooseneck; a hem's two setups.
const STANDARD: u8 = 0;
const ANOTHER_DIE: u8 = 1;
const ANOTHER_PUNCH: u8 = 2;
const GOOSENECK: u8 = 3;
const HEM: u8 = 4;

/// Every setup `toolings` offers for the bend, in groups by cost, cheapest first.
fn candidates<'a>(toolings: &'a [Tooling], hinge: &Hinge) -> Vec<(u8, Vec<(Setup, &'a Tooling)>)> {
    let mut groups = BTreeMap::<u8, Vec<(Setup, &Tooling)>>::new();
    for tooling in toolings {
        let Tooling::PressBrake(brake) = tooling else {
            groups.entry(STANDARD).or_default().extend(
                [hinge.parent, hinge.child].map(|clamped| (Setup::Folder { clamped }, tooling)),
            );
            continue;
        };
        let hem = hinge.angle >= HEM_ANGLE;
        for ((p, punch), (d, die)) in brake
            .punches
            .iter()
            .enumerate()
            .cartesian_product(brake.dies.iter().enumerate())
        {
            if hem {
                groups.entry(HEM).or_default().push((
                    Setup::Hem {
                        punch: *punch,
                        die: *die,
                    },
                    tooling,
                ));
                continue;
            }
            let cost = match (punch.profile, p, d) {
                (PunchProfile::Gooseneck { .. }, ..) => GOOSENECK,
                (PunchProfile::Straight, 0, 0) => STANDARD,
                (PunchProfile::Straight, 0, _) => ANOTHER_DIE,
                (PunchProfile::Straight, ..) => ANOTHER_PUNCH,
            };
            groups.entry(cost).or_default().extend(
                punch
                    .hands()
                    .into_iter()
                    .map(|punch| (Setup::PressBrake { punch, die: *die }, tooling)),
            );
        }
    }
    groups.into_iter().collect()
}

/// The stretches along the bend's line a tool covers, out to `reach` past the shortest tool.
fn spans(hinge: &Hinge, reach: f64, min_length: f64) -> Vec<(Span, (f64, f64))> {
    let (start, end) = hinge.span;
    let over = (min_length - (end - start)).max(0.);
    let mut spans = vec![(Span::Bend, (start, end))];
    if over > 0. {
        spans.push((Span::Reach(Side::Start), (start - over, start)));
        spans.push((Span::Reach(Side::End), (end, end + over)));
    }
    spans.push((
        Span::Beyond(Side::Start),
        (start - over - reach, start - over),
    ));
    spans.push((Span::Beyond(Side::End), (end + over, end + over + reach)));
    spans
}

/// The pieces of a setup's tools at `angle` of the bend's stroke, in the parent's frame; `None`
/// where no tool of the setup makes the fold.
fn tool_boxes(
    hinge: &Hinge,
    angle: f64,
    reach: f64,
    setup: &Setup,
    tooling: &Tooling,
) -> Option<Vec<ToolBox>> {
    match (setup, tooling) {
        (Setup::PressBrake { punch, die }, Tooling::PressBrake(brake)) => {
            press_brake(hinge, hinge.angle, angle, reach, punch, die, brake)
        }
        (Setup::Hem { punch, die }, Tooling::PressBrake(brake)) => {
            let platens = brake.platens?;
            if angle <= PREBEND_ANGLE {
                return press_brake(hinge, PREBEND_ANGLE, angle, reach, punch, die, brake);
            }
            Some(hem(hinge, angle, reach, &platens, brake))
        }
        (Setup::Folder { clamped }, Tooling::Folder(folder)) => {
            Some(folder_boxes(hinge, angle, reach, *clamped, folder))
        }
        _ => None,
    }
}

/// The punch and die pieces for a fold made to `last`, at `angle` of its stroke. The dies are
/// placed only at `last`.
fn press_brake(
    hinge: &Hinge,
    last: f64,
    angle: f64,
    reach: f64,
    punch: &Punch,
    die: &Die,
    brake: &PressBrakeTooling,
) -> Option<Vec<ToolBox>> {
    let wedge = punch.max_angle.min(PI - last - brake.punch_relief);
    if wedge <= 0. || angle / 2. >= MAX_DIE_HALF_ANGLE {
        return None;
    }
    let (origin, out, across) = hinge.middle(angle);
    let at = |u: f64, w: f64, a: f64| origin - out * u + across * w + hinge.along * a;
    let apex = hinge.inside;
    let half = punch.width / 2.;
    let shoulder = half / real::tan(wedge / 2.);
    let wedge_top = apex + shoulder;
    let top = apex + punch.height.max(reach);
    let die_depth = die.block_depth.max(reach);
    let half_v = die.opening.width(hinge.thickness) / 2. + brake.die_standoff;
    // The outside radius the bend has at `last`, keeping its flat length: the modelled one where
    // `last` is its full angle, and wider at a hem's prebend.
    let outside = hinge.radius_at(last) - (hinge.neutral - hinge.inside) + hinge.thickness;
    let (sin, cos) = real::sin_cos(last / 2.);
    let die_top =
        hinge.thickness + outside * (1. / cos - 1.) - half_v * sin / cos + brake.die_standoff;
    let mut pieces = Vec::new();
    for (span, (from, to)) in spans(hinge, reach, brake.min_tool_length) {
        let prism = |tool: Tool, piece: Piece, section: &[(f64, f64)]| ToolBox {
            tool,
            piece,
            span,
            corners: [from, to]
                .into_iter()
                .flat_map(|a| section.iter().map(move |&(u, w)| at(u, w, a)))
                .collect(),
        };
        pieces.push(prism(
            Tool::Punch,
            Piece::Tool,
            &[(apex, 0.), (wedge_top, -half), (wedge_top, half)],
        ));
        if top > wedge_top {
            match punch.profile {
                PunchProfile::Straight => pieces.push(prism(
                    Tool::Punch,
                    Piece::Tool,
                    &[
                        (wedge_top, -half),
                        (wedge_top, half),
                        (top, half),
                        (top, -half),
                    ],
                )),
                PunchProfile::Gooseneck {
                    throat_depth,
                    throat_height,
                    hand,
                } => {
                    let neck = punch.width - throat_depth;
                    let throat_top = (wedge_top + throat_height).min(top);
                    if neck > 0. {
                        let (a, b) = (-hand.sign() * half, hand.sign() * (neck - half));
                        pieces.push(prism(
                            Tool::Punch,
                            Piece::Tool,
                            &[
                                (wedge_top, a),
                                (wedge_top, b),
                                (throat_top, b),
                                (throat_top, a),
                            ],
                        ));
                    }
                    if top > throat_top {
                        pieces.push(prism(
                            Tool::Punch,
                            Piece::Tool,
                            &[
                                (throat_top, -half),
                                (throat_top, half),
                                (top, half),
                                (top, -half),
                            ],
                        ));
                    }
                }
            }
        }
        if angle != last {
            continue;
        }
        let base = brake.die_base_width / 2.;
        if base > 0. {
            let low = die_top + die.height;
            let deep = low + brake.die_base_depth;
            pieces.push(prism(
                Tool::Die,
                Piece::Bed,
                &[(-low, -base), (-low, base), (-deep, base), (-deep, -base)],
            ));
        }
        for side in [-1., 1.] {
            let (near, far) = (side * half_v, side * (half_v + die.block_width));
            let bottom = die_top + die_depth;
            pieces.push(prism(
                Tool::Die,
                Piece::Tool,
                &[
                    (-die_top, near),
                    (-die_top, far),
                    (-bottom, far),
                    (-bottom, near),
                ],
            ));
        }
    }
    Some(pieces)
}

/// A slab against a flange: over `over`, distances along the blank from the bend's start (from
/// the child's start where `child`), between heights `heights` towards the fold's inside from the
/// neutral layer, along `along`, placed with the child folded to `angle` where `child`.
fn slab(
    hinge: &Hinge,
    angle: f64,
    child: bool,
    over: (f64, f64),
    heights: (f64, f64),
    along: (f64, f64),
) -> Vec<Point3> {
    let (start, motion) = if child {
        (
            hinge.origin + hinge.into * hinge.length(),
            hinge.child(angle),
        )
    } else {
        (hinge.origin, Isometry3::IDENTITY)
    };
    let at = |s: f64, h: f64, a: f64| {
        motion.transform_point(start + hinge.into * s + hinge.inward * h + hinge.along * a)
    };
    [along.0, along.1]
        .into_iter()
        .flat_map(|a| {
            [
                at(over.0, heights.0, a),
                at(over.1, heights.0, a),
                at(over.1, heights.1, a),
                at(over.0, heights.1, a),
            ]
        })
        .collect()
}

/// The platens closing a hem at `angle`: each against the outside of one flange.
fn hem(
    hinge: &Hinge,
    angle: f64,
    reach: f64,
    platens: &Platens,
    brake: &PressBrakeTooling,
) -> Vec<ToolBox> {
    let outside = hinge.neutral - hinge.inside - hinge.thickness - brake.die_standoff;
    spans(hinge, reach, brake.min_tool_length)
        .into_iter()
        .flat_map(|(span, along)| {
            [
                ToolBox {
                    tool: Tool::Punch,
                    piece: Piece::Tool,
                    span,
                    corners: slab(
                        hinge,
                        angle,
                        true,
                        (0., reach),
                        (outside - platens.height.max(reach), outside),
                        along,
                    ),
                },
                ToolBox {
                    tool: Tool::Die,
                    piece: Piece::Tool,
                    span,
                    corners: slab(
                        hinge,
                        angle,
                        false,
                        (-reach, 0.),
                        (outside - platens.depth.max(reach), outside),
                        along,
                    ),
                },
            ]
        })
        .collect()
}

/// The beam over and the table under the clamped flange.
fn folder_boxes(
    hinge: &Hinge,
    angle: f64,
    reach: f64,
    clamped: usize,
    folder: &FolderTooling,
) -> Vec<ToolBox> {
    let depth = folder.clamp_depth.max(reach);
    let child = clamped == hinge.child;
    let over = if child { (0., depth) } else { (-depth, 0.) };
    let inside = hinge.neutral - hinge.inside;
    let off = folder.clamp_standoff;
    let beam = (inside + off, inside + off + folder.clamp_height.max(reach));
    let table = (
        inside - hinge.thickness - off - folder.table_depth.max(reach),
        inside - hinge.thickness - off,
    );
    spans(hinge, reach, folder.min_tool_length)
        .into_iter()
        .flat_map(|(span, along)| {
            [(Tool::Clamp, beam), (Tool::Table, table)].map(|(tool, heights)| ToolBox {
                tool,
                piece: Piece::Tool,
                span,
                corners: slab(hinge, angle, child, over, heights, along),
            })
        })
        .collect()
}

/// A convex prism: a convex polygon and the same polygon moved along.
struct Prism {
    corners: Vec<Point3>,
    /// The ways to look along for a gap: the faces' normals and the edges' directions.
    normals: Vec<Vector3>,
    edges: Vec<Vector3>,
    bounds: Aabb<Vector3>,
}

impl Prism {
    fn new(corners: &[Point3]) -> Self {
        let n = corners.len() / 2;
        let (near, far) = corners.split_at(n);
        let along = far[0] - near[0];
        let mut edges = vec![along];
        let mut normals = Vec::new();
        for i in 0..n {
            let side = near[(i + 1) % n] - near[i];
            edges.push(side);
            normals.push(side.cross(along));
        }
        if n >= 3 {
            normals.push((near[1] - near[0]).cross(near[2] - near[0]));
        }
        Self {
            corners: corners.to_vec(),
            normals,
            edges,
            bounds: Aabb::around(corners.iter().copied()),
        }
    }

    /// Whether the prism and the triangle reach into each other by more than [`TOUCH`].
    fn meets(&self, triangle: [Point3; 3]) -> bool {
        let boxed = Aabb::around(triangle.into_iter());
        if (0..3).any(|k| boxed.min[k] >= self.bounds.max[k] || self.bounds.min[k] >= boxed.max[k])
        {
            return false;
        }
        let sides = [
            triangle[1] - triangle[0],
            triangle[2] - triangle[1],
            triangle[0] - triangle[2],
        ];
        let normal = sides[0].cross(sides[1]);
        let axes = self.normals.iter().copied().chain([normal]).chain(
            self.edges
                .iter()
                .flat_map(|e| sides.iter().map(move |s| e.cross(*s))),
        );
        for axis in axes {
            let length = axis.length();
            if length <= 1e-12 {
                continue;
            }
            let axis = axis / length;
            let range = |points: &mut dyn Iterator<Item = Point3>| {
                points.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                    let t = p.dot(axis);
                    (lo.min(t), hi.max(t))
                })
            };
            let (a0, a1) = range(&mut self.corners.iter().copied());
            let (b0, b1) = range(&mut triangle.into_iter());
            if (a1 - b0).min(b1 - a0) <= TOUCH {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> Prism {
        let v = Vector3::new;
        Prism::new(&[
            v(0., 0., 0.),
            v(1., 0., 0.),
            v(1., 1., 0.),
            v(0., 1., 0.),
            v(0., 0., 1.),
            v(1., 0., 1.),
            v(1., 1., 1.),
            v(0., 1., 1.),
        ])
    }

    #[test]
    fn a_flat_triangle_through_a_prism_meets_it_and_one_beside_or_on_its_face_does_not() {
        let v = Vector3::new;
        let prism = cube();
        assert!(prism.meets([v(-1., 0.5, 0.5), v(2., 0.5, 0.5), v(0.5, 3., 0.5)]));
        assert!(prism.meets([v(0.2, 0.2, 0.5), v(0.8, 0.2, 0.5), v(0.5, 0.8, 0.5)]));
        assert!(!prism.meets([v(-1., 0.5, 2.5), v(2., 0.5, 2.5), v(0.5, 3., 2.5)]));
        // Lying on the prism's top touches it and no more.
        assert!(!prism.meets([v(0.2, 0.2, 1.), v(0.8, 0.2, 1.), v(0.5, 0.8, 1.)]));
        // Clear of it across a diagonal its faces' and the triangle's normals do not part.
        assert!(!prism.meets([v(2.2, 0., 0.5), v(0., 2.2, 0.5), v(2.2, 2.2, 2.)]));
    }

    #[test]
    fn a_stroke_steps_from_flat_to_its_angle_and_a_hem_s_holds_its_prebend() {
        assert_eq!(
            stroke(3. * STROKE_STEP),
            [0., 1., 2., 3.].map(|k| k * STROKE_STEP)
        );
        let hem = stroke(PI);
        assert!(hem.contains(&PREBEND_ANGLE));
        assert_eq!(hem.last(), Some(&PI));
        assert!(hem.is_sorted());
    }
}
