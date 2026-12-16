# golf_test_data

Real CAD files for testing golf: thirty-one STEP files from several exporters, an STL, four
SolidWorks parts and three Parasolid XT files. `data/` has one folder per source. Each folder's
`LICENCE.md` gives the files' source, author, date and licence:

| Folder               | Files                                               | Licence                                             |
| -------------------- | --------------------------------------------------- | --------------------------------------------------- |
| `admix/`             | the parts Admix staff made, and `cube.stl`          | MIT OR Apache-2.0, as this repository               |
| `nist/`              | `nut.x_t` and three SolidWorks parts                | NIST's terms for its data                           |
| `zenodo-19458700/`   | `Spine_A_H_PLOS.x_b`                                | CC-BY-4.0                                           |
| `openswx/`           | `block.x_b`                                         | Apache-2.0, with its text in `LICENSE-APACHE`       |
| `onshape-la-pavoni/` | `Boiler 4.0.step`, `Harness 2.3 - Harness 2.3.step` | the Onshape Terms of Use grant for public documents |
| `arig/`              | `CHC.SLDPRT`                                        | MIT, with its text in `LICENCE.md`                  |

Each file has a `TestData` static named after it, and `ALL` lists them all. A static's `file` is its
path in `data/`, such as `admix/cone.step`. Tests read the files from `data/`, or from
`GOLF_TEST_DATA_DIR` where it is set, as Buck sets it; `data_dir` panics, naming the variable, where
the folder does not exist.

| Files                                                                                                                                                                                           | Used by                                                                                                                                                                   |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cone`, `crystal_ball`, `torus_pocket`                                                                                                                                                          | golf_step_io's contract tests, the kernel tests and golf_visibility's `rays` example; `cone` also golf_step's contract tests                                              |
| `torus_holes`, `torus_outer`                                                                                                                                                                    | the kernel tests and golf_visibility's `rays` example; `torus_holes` also golf_step's contract tests and Cinema JS's browser tests                                        |
| `Boiler 4.0`                                                                                                                                                                                    | golf_step's contract tests and Cinema JS's `boiler` benchmark scene                                                                                                       |
| `12-24 UNC - 2B`                                                                                                                                                                                | the kernel tests, golf_visibility's `rays` example, Cinema JS's replace measurement and `thread` benchmark scene                                                          |
| `multifeature2`                                                                                                                                                                                 | Cinema JS's replace measurement and `multifeature` benchmark scene                                                                                                        |
| `Harness 2.3`                                                                                                                                                                                   | the corpus sweeps only                                                                                                                                                    |
| `cube_block`, `semicircle_pocket`, `fillet-pocket`, `double_floor_fillet_pocket`, `thru_rounded`, `thru_chamfered`, `nurbs_chamfer`, `side_pockets_closed`, `side_pockets_open`, `multifeature` | golf_features' tests on parts                                                                                                                                             |
| `FeatDiff-Base`, `FeatDiff-Mod`, `FeatDiff-Swap`, `FeatDiff-Transform`, `csink_thru`, `IM01`, `IM01_ROT`, `Upper_Control_Arm`                                                                   | golf_features' tests of holes, corners and drafts against their designs                                                                                                   |
| `wet3`, `project-v0`, `project-v3`, `rectangle-v2.0`                                                                                                                                            | golf_features' tests of assemblies                                                                                                                                        |
| `cube.stl`                                                                                                                                                                                      | golf_modelling_api's file tests and Cinema JS's browser tests                                                                                                             |
| `nist_mtc_crada_polycarb-window.SLDPRT`                                                                                                                                                         | golf_xt_extract's, golf_xt_io's and golf_sw_features's contract tests                                                                                                     |
| `Gear_Plate2.SLDPRT`, `nist_ctc_05_asme1_rd_sw1802.SLDPRT`                                                                                                                                      | golf_sw_features's and golf_xt_io's contract tests and golf_xt_step's tests of tapped holes; golf_cadmpeg_io's contract tests of threads                                  |
| `CHC.SLDPRT`                                                                                                                                                                                    | golf_sw_features's, golf_xt_io's and golf_modelling_api's file tests of a cosmetic thread on a screw's shank, and golf_xt_step's thread tests                             |
| `nut.x_t`, `Spine_A_H_PLOS.x_b`, `block.x_b`                                                                                                                                                    | golf_xt's tests of real files and the contract tests of golf_xt_io and golf_xt_step; `nut.x_t` and `block.x_b` also golf_modelling_api's file tests and golf_live's tests |

The module `sheet_annulus` is not a file in `data/`: it is a small Parasolid text file written in
code, a sheet annulus with a colour attribute, for the tests of golf_xt, golf_xt_extract, golf_xt_io
and golf_xt_step that read it or change its nodes. golf_live's worker tests have a copy of it.

The corpus sweeps (`golf_kernel_tests`' `sweep`, `pcurve_fits` and `facet_booleans` examples) read
every STEP file.
