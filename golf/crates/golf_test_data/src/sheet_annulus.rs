/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A small Parasolid text file written for golf's tests, with schema 12006: a
//! sheet body whose one face is an annulus in the plane z = 0, centred on
//! (1, 2, 0), with outer radius 3 and inner radius 1. Each boundary is one
//! ring edge on a circle. An `SDL/TYSA_COLOUR` attribute on the face gives the
//! colour (0.25, 0.75, 0.5).
//!
//! The nodes, by index: 1 body, 2 region, 3 shell, 4 face, 5 outer loop, 6 its
//! fin, 7 the outer edge's dummy fin, 8 outer edge, 9 outer circle, 10 plane,
//! 11 the body's attribute list, 12 its pointer block, 13 attribute,
//! 14 attribute name, 15 attribute definition, 16 colour values, 17 inner
//! loop, 18 inner edge, 19 inner circle, 20 the inner loop's fin, 21 the inner
//! edge's dummy fin. Attribute definitions in schema 12006 have 14 legal
//! owners.

/// A keyword header, ending with its `**END_OF_HEADER` line. A line break
/// splits the value of `OS_RELEASE`, which is `6.1`.
pub const HEADER: &str = "**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz***********
**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789************
**PART1;MC=x86_64;MC_MODEL=generic;MC_ID=golf;OS=Linux;OS_RELEASE=
6.1;FRU=golf_test_data;APPL=golf;SITE=admix;USER=test;FORMAT=text;
GUISE=transmit;DATE=7-dec-2026;
**PART2;SCH=SCH_1200000_12006;USFLD_SIZE=0;
**PART3;
**END_OF_HEADER***************************************************
";

/// The modeller version and schema that start the node data.
pub const TRANSMIT_LINE: &str =
    "T51 : TRANSMIT FILE created by modeller version 120000017 SCH_1200000_120060 ";

/// The body's topology and geometry and its attribute list, one node each.
pub const TOPOLOGY: &[&str] = &[
    "12 1 12 0 11 0 0 0 0 1e3 1e-8 0 0 0 1 0 3 1 3 10 9 0 2 8 0 ",
    "19 2 2 0 1 0 0 3 V",
    "13 3 3 0 1 0 4 0 0 2 4 ",
    "14 4 4 13 ?0 0 5 3 10 +0 0 0 0 3 ",
    "15 5 5 0 6 4 17 ",
    "17 6 0 5 6 6 0 7 8 0 0 +",
    "17 7 0 0 0 0 0 6 8 0 0 -",
    "16 8 6 0 ?6 0 18 9 0 0 1 ",
    "31 9 7 0 8 19 0 0 +1 2 0 0 0 1 1 0 0 3 ",
    "50 10 8 0 4 0 0 0 +1 2 0 0 0 1 1 0 0 ",
    "70 11 0 1 0 0 4 1 20 8 12 12 1 T",
    "74 20 12 1 0 13 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 ",
    "15 17 10 0 20 4 0 ",
    "16 18 11 0 ?20 8 0 19 0 0 1 ",
    "31 19 12 0 18 0 9 0 +1 2 0 0 0 1 1 0 0 1 ",
    "17 20 0 17 20 20 0 21 18 0 0 -",
    "17 21 0 0 0 0 0 20 18 0 0 +",
];

/// The face's colour attribute, one node each.
pub const COLOUR: &[&str] = &[
    "81 1 13 9 15 4 0 0 0 0 16 ",
    "79 15 14 SDL/TYSA_COLOUR",
    "80 1 15 0 14 8001 0 0 0 0 3 5 0 0 FFFFTFTFFFFFFF2 ",
    "83 3 16 0.25 0.75 0.5 ",
];

/// The terminator that ends the node data.
pub const TERMINATOR: &str = "1 0 ";

/// The node data without a header, on one line.
pub fn nodes() -> String {
    [
        TRANSMIT_LINE,
        &TOPOLOGY.concat(),
        &COLOUR.concat(),
        TERMINATOR,
    ]
    .concat()
}

/// The whole file: [`HEADER`], then [`nodes`].
pub fn text() -> String {
    [HEADER, &nodes()].concat()
}
