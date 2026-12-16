/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A corpus of real-world CAD files for testing golf: mostly STEP files from
//! many exporters, plus an STL, SolidWorks parts and Parasolid XT files.
//!
//! `data/` has one folder per source, each with a `LICENCE.md` that gives the
//! files' source, author and licence. Each file has a static named after it in
//! upper snake case (e.g. `admix/torus_pocket.step` is [`TORUS_POCKET`]), and
//! [`ALL`] lists them all for sweeps over the whole corpus. The files are read
//! from disk when asked for, rather than compiled in, since the corpus is
//! several megabytes.
//!
//! A static's name is the file's name, without its folder, without a `.step`
//! or `.stp` extension, or with any other extension after a `_`, in upper case,
//! each run of other characters one `_`, and `S_` before a leading digit.
//! Adding a file to `data/` means adding its static and listing it in [`ALL`].
//!
//! [`sheet_annulus`] is a small Parasolid text file written in code, for tests
//! that change its nodes.

pub mod sheet_annulus;

use std::env;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;

/// The directory holding the corpus: `GOLF_TEST_DATA_DIR` if it is set (Buck
/// sets it for tests and examples), otherwise this crate's `data/`. Panics,
/// naming the variable, where that directory does not exist.
pub fn data_dir() -> PathBuf {
    existing(
        env::var_os("GOLF_TEST_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("data")),
    )
}

fn existing(dir: PathBuf) -> PathBuf {
    assert!(
        dir.is_dir(),
        "the corpus directory {} does not exist: set GOLF_TEST_DATA_DIR to golf_test_data's data/",
        dir.display()
    );
    dir
}

/// One file of the corpus.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TestData {
    /// The file's path in the corpus directory: its source's folder, then its name.
    pub file: &'static str,
    /// The file name without its extension.
    pub label: &'static str,
}

impl TestData {
    /// The path of the file, in [`data_dir`].
    pub fn path(&self) -> PathBuf {
        data_dir().join(self.file)
    }

    /// The file's extension, as written (e.g. `step`, `STEP` or `SLDPRT`).
    pub fn extension(&self) -> &'static str {
        Path::new(self.file)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
    }

    /// Whether the file is a STEP file (`.step` or `.stp`, in any case).
    pub fn is_step(&self) -> bool {
        let extension = self.extension();
        extension.eq_ignore_ascii_case("step") || extension.eq_ignore_ascii_case("stp")
    }

    /// Reads the file's contents.
    pub fn read(&self) -> io::Result<Vec<u8>> {
        fs::read(self.path())
    }

    /// Reads the file's contents, panicking if it can't be read.
    pub fn bytes(&self) -> Vec<u8> {
        self.read()
            .unwrap_or_else(|e| panic!("reading {}: {e}", self.path().display()))
    }
}

impl fmt::Debug for TestData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TestData")
            .field("label", &self.label)
            .field("file", &self.file)
            .finish()
    }
}

#[doc = "`block.x_b`"]
pub static BLOCK_X_B: TestData = TestData {
    file: "openswx/block.x_b",
    label: "block",
};
#[doc = "`Boiler 4.0.step`"]
pub static BOILER_4_0: TestData = TestData {
    file: "onshape-la-pavoni/Boiler 4.0.step",
    label: "Boiler 4.0",
};
#[doc = "`CHC.SLDPRT`"]
pub static CHC_SLDPRT: TestData = TestData {
    file: "arig/CHC.SLDPRT",
    label: "CHC",
};
#[doc = "`cone.step`"]
pub static CONE: TestData = TestData {
    file: "admix/cone.step",
    label: "cone",
};
#[doc = "`crystal_ball.step`"]
pub static CRYSTAL_BALL: TestData = TestData {
    file: "admix/crystal_ball.step",
    label: "crystal_ball",
};
#[doc = "`csink_thru.step`"]
pub static CSINK_THRU: TestData = TestData {
    file: "admix/csink_thru.step",
    label: "csink_thru",
};
#[doc = "`cube_block.step`"]
pub static CUBE_BLOCK: TestData = TestData {
    file: "admix/cube_block.step",
    label: "cube_block",
};
#[doc = "`cube.stl`"]
pub static CUBE_STL: TestData = TestData {
    file: "admix/cube.stl",
    label: "cube",
};
#[doc = "`double_floor_fillet_pocket.step`"]
pub static DOUBLE_FLOOR_FILLET_POCKET: TestData = TestData {
    file: "admix/double_floor_fillet_pocket.step",
    label: "double_floor_fillet_pocket",
};
#[doc = "`FeatDiff-Base.step`"]
pub static FEATDIFF_BASE: TestData = TestData {
    file: "admix/FeatDiff-Base.step",
    label: "FeatDiff-Base",
};
#[doc = "`FeatDiff-Mod.step`"]
pub static FEATDIFF_MOD: TestData = TestData {
    file: "admix/FeatDiff-Mod.step",
    label: "FeatDiff-Mod",
};
#[doc = "`FeatDiff-Swap.step`"]
pub static FEATDIFF_SWAP: TestData = TestData {
    file: "admix/FeatDiff-Swap.step",
    label: "FeatDiff-Swap",
};
#[doc = "`FeatDiff-Transform.step`"]
pub static FEATDIFF_TRANSFORM: TestData = TestData {
    file: "admix/FeatDiff-Transform.step",
    label: "FeatDiff-Transform",
};
#[doc = "`fillet-pocket.step`"]
pub static FILLET_POCKET: TestData = TestData {
    file: "admix/fillet-pocket.step",
    label: "fillet-pocket",
};
#[doc = "`Gear_Plate2.SLDPRT`"]
pub static GEAR_PLATE2_SLDPRT: TestData = TestData {
    file: "nist/Gear_Plate2.SLDPRT",
    label: "Gear_Plate2",
};
#[doc = "`Harness 2.3 - Harness 2.3.step`"]
pub static HARNESS_2_3_HARNESS_2_3: TestData = TestData {
    file: "onshape-la-pavoni/Harness 2.3 - Harness 2.3.step",
    label: "Harness 2.3 - Harness 2.3",
};
#[doc = "`IM01.step`"]
pub static IM01: TestData = TestData {
    file: "admix/IM01.step",
    label: "IM01",
};
#[doc = "`IM01_ROT.step`"]
pub static IM01_ROT: TestData = TestData {
    file: "admix/IM01_ROT.step",
    label: "IM01_ROT",
};
#[doc = "`multifeature.step`"]
pub static MULTIFEATURE: TestData = TestData {
    file: "admix/multifeature.step",
    label: "multifeature",
};
#[doc = "`multifeature2.step`"]
pub static MULTIFEATURE2: TestData = TestData {
    file: "admix/multifeature2.step",
    label: "multifeature2",
};
#[doc = "`nist_ctc_05_asme1_rd_sw1802.SLDPRT`"]
pub static NIST_CTC_05_ASME1_RD_SW1802_SLDPRT: TestData = TestData {
    file: "nist/nist_ctc_05_asme1_rd_sw1802.SLDPRT",
    label: "nist_ctc_05_asme1_rd_sw1802",
};
#[doc = "`nist_mtc_crada_polycarb-window.SLDPRT`"]
pub static NIST_MTC_CRADA_POLYCARB_WINDOW_SLDPRT: TestData = TestData {
    file: "nist/nist_mtc_crada_polycarb-window.SLDPRT",
    label: "nist_mtc_crada_polycarb-window",
};
#[doc = "`nurbs_chamfer.step`"]
pub static NURBS_CHAMFER: TestData = TestData {
    file: "admix/nurbs_chamfer.step",
    label: "nurbs_chamfer",
};
#[doc = "`nut.x_t`"]
pub static NUT_X_T: TestData = TestData {
    file: "nist/nut.x_t",
    label: "nut",
};
#[doc = "`project-v0.step`"]
pub static PROJECT_V0: TestData = TestData {
    file: "admix/project-v0.step",
    label: "project-v0",
};
#[doc = "`project-v3.step`"]
pub static PROJECT_V3: TestData = TestData {
    file: "admix/project-v3.step",
    label: "project-v3",
};
#[doc = "`rectangle-v2.0.step`"]
pub static RECTANGLE_V2_0: TestData = TestData {
    file: "admix/rectangle-v2.0.step",
    label: "rectangle-v2.0",
};
#[doc = "`semicircle_pocket.step`"]
pub static SEMICIRCLE_POCKET: TestData = TestData {
    file: "admix/semicircle_pocket.step",
    label: "semicircle_pocket",
};
#[doc = "`side_pockets_closed.step`"]
pub static SIDE_POCKETS_CLOSED: TestData = TestData {
    file: "admix/side_pockets_closed.step",
    label: "side_pockets_closed",
};
#[doc = "`side_pockets_open.step`"]
pub static SIDE_POCKETS_OPEN: TestData = TestData {
    file: "admix/side_pockets_open.step",
    label: "side_pockets_open",
};
#[doc = "`Spine_A_H_PLOS.x_b`"]
pub static SPINE_A_H_PLOS_X_B: TestData = TestData {
    file: "zenodo-19458700/Spine_A_H_PLOS.x_b",
    label: "Spine_A_H_PLOS",
};
#[doc = "`12-24 UNC - 2B.step`"]
pub static S_12_24_UNC_2B: TestData = TestData {
    file: "admix/12-24 UNC - 2B.step",
    label: "12-24 UNC - 2B",
};
#[doc = "`thru_chamfered.step`"]
pub static THRU_CHAMFERED: TestData = TestData {
    file: "admix/thru_chamfered.step",
    label: "thru_chamfered",
};
#[doc = "`thru_rounded.step`"]
pub static THRU_ROUNDED: TestData = TestData {
    file: "admix/thru_rounded.step",
    label: "thru_rounded",
};
#[doc = "`torus_holes.step`"]
pub static TORUS_HOLES: TestData = TestData {
    file: "admix/torus_holes.step",
    label: "torus_holes",
};
#[doc = "`torus_outer.step`"]
pub static TORUS_OUTER: TestData = TestData {
    file: "admix/torus_outer.step",
    label: "torus_outer",
};
#[doc = "`torus_pocket.step`"]
pub static TORUS_POCKET: TestData = TestData {
    file: "admix/torus_pocket.step",
    label: "torus_pocket",
};

#[doc = "`Upper_Control_Arm.step`"]
pub static UPPER_CONTROL_ARM: TestData = TestData {
    file: "admix/Upper_Control_Arm.step",
    label: "Upper_Control_Arm",
};
#[doc = "`wet3.step`"]
pub static WET3: TestData = TestData {
    file: "admix/wet3.step",
    label: "wet3",
};

/// Every file in the corpus, sorted by static name.
pub static ALL: &[&TestData] = &[
    &BLOCK_X_B,
    &BOILER_4_0,
    &CHC_SLDPRT,
    &CONE,
    &CRYSTAL_BALL,
    &CSINK_THRU,
    &CUBE_BLOCK,
    &CUBE_STL,
    &DOUBLE_FLOOR_FILLET_POCKET,
    &FEATDIFF_BASE,
    &FEATDIFF_MOD,
    &FEATDIFF_SWAP,
    &FEATDIFF_TRANSFORM,
    &FILLET_POCKET,
    &GEAR_PLATE2_SLDPRT,
    &HARNESS_2_3_HARNESS_2_3,
    &IM01,
    &IM01_ROT,
    &MULTIFEATURE,
    &MULTIFEATURE2,
    &NIST_CTC_05_ASME1_RD_SW1802_SLDPRT,
    &NIST_MTC_CRADA_POLYCARB_WINDOW_SLDPRT,
    &NURBS_CHAMFER,
    &NUT_X_T,
    &PROJECT_V0,
    &PROJECT_V3,
    &RECTANGLE_V2_0,
    &SEMICIRCLE_POCKET,
    &SIDE_POCKETS_CLOSED,
    &SIDE_POCKETS_OPEN,
    &SPINE_A_H_PLOS_X_B,
    &S_12_24_UNC_2B,
    &THRU_CHAMFERED,
    &THRU_ROUNDED,
    &TORUS_HOLES,
    &TORUS_OUTER,
    &TORUS_POCKET,
    &UPPER_CONTROL_ARM,
    &WET3,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "set GOLF_TEST_DATA_DIR")]
    fn a_corpus_directory_that_does_not_exist_names_the_variable() {
        existing(PathBuf::from("/a/folder/that/is/not/there"));
    }

    #[test]
    fn step_files_are_told_by_their_extension_in_any_case() {
        let lower = TestData {
            file: "part.stp",
            label: "part",
        };
        assert!(lower.is_step());
        assert!(BOILER_4_0.is_step());
        assert_eq!(CUBE_STL.extension(), "stl");
        assert!(!CUBE_STL.is_step());
        let upper = TestData {
            file: "PART.STP",
            label: "PART",
        };
        assert!(upper.is_step());
    }
}
