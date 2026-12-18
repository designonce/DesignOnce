/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reading STEP files (ISO 10303-21) into golf parts and assemblies, and writing them back.
//!
//! [`read`] builds a part for each solid (`MANIFOLD_SOLID_BREP`, `BREP_WITH_VOIDS`,
//! `SHELL_BASED_SURFACE_MODEL`) at level 0, placed in an [`Assembly`](golf_core::part::Assembly).
//! It returns a [`StepRead`]: the assembly, the product each node stands for, a [`ReadReport`]
//! and [`ReadWarning`]s. [`ReadOptions`] sets the default tolerance and the limits on sizes and
//! searches. [`read_data`] reads data that [`golf_step`] has already parsed.
//! Lengths come out in millimetres and angles in radians, whatever units the file uses; colours and
//! product names are kept.
//!
//! - Each edge is its own curve, cut to its vertices, and split at poles, apexes and corners. A
//!   NURBS edge that is a line, a circular arc, an elliptical arc or a helix becomes one.
//! - A surface of linear extrusion becomes the plane or cylinder it is, or else an extrusion
//!   without end. Surfaces of revolution, and spindle and horn tori, become NURBS. A NURBS surface
//!   that is a plane, cylinder, cone, sphere, torus or surface of revolution becomes one.
//! - The file's pcurves are not read. Pcurves are fitted when each part is built, as its faces'
//!   domains are made.
//! - Every record is made at [`PRECISE_TOLERANCE`], or its representation's length uncertainty
//!   where that is less, and raised by how far recognition or snapping moved its geometry and by
//!   the gaps measured between each edge and its vertices and faces. The uncertainty, no more than
//!   [`MAX_TOLERANCE`], decides what is recognised, split or left out. Away from poles and apexes,
//!   two points are one vertex only where they are within the tolerance the first is made at. An
//!   edge whose vertices are no further apart than the uncertainty, its vertices and its faces take
//!   a tenth of that distance where that is less.
//! - A strip no wider than its representation's uncertainty is collapsed to one of its long sides
//!   where that joins the faces beside it within the uncertainty, and otherwise kept at a tenth of
//!   its width; each with a warning.
//!
//! - Threads become thread notes on the faces read: from golf's own attribute, from AP242 hole
//!   callouts whose text names a thread, and from CATIA's thread cylinders on a coaxial hole.
//!   [`add_threads`] records threads that readers of other formats find, as a callout's are.
//!
//! Anything that can't be read is left out with a [`ReadWarning`], rather than failing the file.
//!
//! [`write`](fn@crate::write) writes an assembly as a STEP file (AP214), and [`write_reported`]
//! also gives a [`WriteReport`] of what it approximated. [`write_products`] writes a tree of
//! [`ProductDefinition`]s instead of an assembly. Each part's thread notes are written as an
//! attribute on their faces' shape aspect, which [`read`] reads back.
//!
//! # Examples
//!
//! Reading a square sheet, and writing it back:
//!
//! ```
//! use golf_step_io::{ReadOptions, WriteOptions, read, write};
//!
//! # const SQUARE: &str = "ISO-10303-21;
//! # HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');
//! # FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
//! # DATA;
//! # #1=CARTESIAN_POINT('',(0.,0.,0.));
//! # #2=CARTESIAN_POINT('',(10.,0.,0.));
//! # #3=CARTESIAN_POINT('',(10.,10.,0.));
//! # #4=CARTESIAN_POINT('',(0.,10.,0.));
//! # #5=VERTEX_POINT('',#1);
//! # #6=VERTEX_POINT('',#2);
//! # #7=VERTEX_POINT('',#3);
//! # #8=VERTEX_POINT('',#4);
//! # #9=DIRECTION('',(1.,0.,0.));
//! # #10=DIRECTION('',(0.,1.,0.));
//! # #11=VECTOR('',#9,1.);
//! # #12=VECTOR('',#10,1.);
//! # #13=LINE('',#1,#11);
//! # #14=LINE('',#2,#12);
//! # #15=LINE('',#4,#11);
//! # #16=LINE('',#1,#12);
//! # #17=EDGE_CURVE('',#5,#6,#13,.T.);
//! # #18=EDGE_CURVE('',#6,#7,#14,.T.);
//! # #19=EDGE_CURVE('',#8,#7,#15,.T.);
//! # #20=EDGE_CURVE('',#5,#8,#16,.T.);
//! # #21=ORIENTED_EDGE('',*,*,#17,.T.);
//! # #22=ORIENTED_EDGE('',*,*,#18,.T.);
//! # #23=ORIENTED_EDGE('',*,*,#19,.F.);
//! # #24=ORIENTED_EDGE('',*,*,#20,.F.);
//! # #25=EDGE_LOOP('',(#21,#22,#23,#24));
//! # #26=FACE_OUTER_BOUND('',#25,.T.);
//! # #27=DIRECTION('',(0.,0.,1.));
//! # #28=AXIS2_PLACEMENT_3D('',#1,#27,#9);
//! # #29=PLANE('',#28);
//! # #30=ADVANCED_FACE('',(#26),#29,.T.);
//! # #31=OPEN_SHELL('',(#30));
//! # #32=SHELL_BASED_SURFACE_MODEL('',(#31));
//! # #33=AXIS2_PLACEMENT_3D('',#1,$,$);
//! # #34=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
//! # #35=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#34))
//! # REPRESENTATION_CONTEXT('',''));
//! # #36=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#33,#32),#35);
//! # ENDSEC;
//! # END-ISO-10303-21;";
//! let file = read(SQUARE.as_bytes(), &ReadOptions::default())?;
//! assert!(file.warnings.is_empty());
//! let (_, part) = file.assembly.parts().next().expect("the sheet is read as a part");
//! assert_eq!(part.faces().count(), 1);
//! assert_eq!(part.edges().count(), 4);
//!
//! let text = write(&file.assembly, &WriteOptions::default())?;
//! let again = read(text.as_bytes(), &ReadOptions::default())?;
//! assert_eq!(again.assembly.parts().count(), 1);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod error;
mod faceted;
mod gaps;
mod geometry;
mod notes;
mod read;
mod shape;
mod shells;
mod slivers;
mod structure;
mod style;
mod threads;
mod trim_repair;
#[cfg(test)]
mod trim_repair_fixture;
mod units;
mod write;

pub use error::InstanceKind;
pub use error::Problem;
pub use error::ReadError;
pub use error::ReadWarning;
pub use read::MAX_LENGTH;
pub use read::MAX_TOLERANCE;
pub use read::NameSource;
pub use read::PRECISE_TOLERANCE;
pub use read::ProductOccurrence;
pub use read::ReadNames;
pub use read::ReadOptions;
pub use read::ReadReport;
pub use read::StepRead;
pub use read::read;
pub use read::read_data;
pub use threads::FoundThread;
pub use threads::SIZE_ROUNDING;
pub use threads::add_threads;
pub use threads::holes_on_axis;
pub use write::Missing;
pub use write::ProductDefinition;
pub use write::ProductUse;
pub use write::Unsupported;
pub use write::WriteError;
pub use write::WriteOptions;
pub use write::WriteReport;
pub use write::write;
pub use write::write_products;
pub use write::write_reported;
