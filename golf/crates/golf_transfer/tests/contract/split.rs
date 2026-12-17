/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::sync::Arc;

use golf_core::part::Assembly;
use golf_core::part::BuildId;
use golf_core::part::Owner;
use golf_core::part::PlacedBody;
use golf_modelling_api as api;
use golf_transfer::AssemblyLayout;
use golf_transfer::Definition;
use golf_transfer::Error;
use golf_transfer::File;
use golf_transfer::Index;
use golf_transfer::Model;
use golf_transfer::Options;
use golf_transfer::PartRef;
use golf_transfer::PartRevision;
use golf_transfer::PlacementRecord;
use golf_transfer::SplitError;
use golf_transfer::TreeError;
use golf_transfer::geometry::Transform;
use golf_transfer::join;
use golf_transfer::split;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

const CHORD: f64 = 0.1;
const ANGLE: f64 = 15.0;

fn placement(target: Definition, location: api::Location, name: Option<&str>) -> PlacementRecord {
    PlacementRecord {
        occurrence_id: Default::default(),
        target,
        location: Transform::from_kernel(location.pose()),
        name: name.map(str::to_owned),
        colour: None,
        bodies: None,
    }
}

fn view_transfer(assembly: &api::AssemblyModel) -> Result<(Model, Vec<u8>)> {
    let mut bytes = Vec::new();
    assembly.write_view_transfer(&mut bytes, CHORD, ANGLE)?;
    let File::Model { model } = File::from_bytes(&bytes)? else {
        panic!("write_view_transfer writes File::Model");
    };
    Ok((*model, bytes))
}

fn part_with_vacant_slots() -> Result<api::Part> {
    // Fusing a raised block over the top face retires the original top face, leaving vacant slots.
    let mut base = api::Part::cuboid(20., 20., 6., None)?;
    let top = api::Part::cuboid(20., 20., 4., Some(&api::Location::translation(0., 0., 5.)?))?;
    base.fuse(&top)?;
    base.set_name("stack")?;
    base.set_colour(Some(golf_core::part::Colour {
        red: 0.2,
        green: 0.5,
        blue: 0.7,
        alpha: None,
    }))?;
    Ok(base)
}

fn part_with_mark_and_thread() -> Result<api::Part> {
    let mut plate = api::Part::cuboid(40., 30., 6., None)?;
    plate.tapped_hole(
        &[api::Location::translation(0., 0., 3.)?],
        "M4",
        None,
        None,
        None,
    )?;
    let tops = plate.faces().highest(&plate, &api::Axis::Z)?;
    let chain = api::Chain::polyline(&[api::Point2::new(-10., 8.), api::Point2::new(10., 8.)])?
        .moved(&api::Location::translation(0., 0., 3.)?)?;
    plate.add_mark(&tops[0], &chain)?;
    plate.set_name("plate")?;
    plate.set_colour(Some(golf_core::part::Colour {
        red: 0.8,
        green: 0.4,
        blue: 0.1,
        alpha: None,
    }))?;
    Ok(plate)
}

fn single_part_assembly(part: Arc<api::Part>, name: &str) -> api::AssemblyModel {
    api::AssemblyModel {
        parts: vec![part],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: name.into(),
            assemblies: Vec::new(),
            roots: vec![placement(
                Definition::Part(0),
                api::Location::IDENTITY,
                Some(name),
            )],
        },
    }
}

#[test]
fn join_split_matches_write_view_transfer_byte_for_byte() -> Result {
    let plate = Arc::new(part_with_mark_and_thread()?);
    let stack = Arc::new(part_with_vacant_slots()?);
    let pin_a = Arc::new(api::Part::cylinder(2., 10., None)?);
    let pin_b = Arc::new(api::Part::cylinder(2., 10., None)?);
    let assembly = api::AssemblyModel {
        parts: vec![plate, stack, pin_a, pin_b],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "rig".into(),
            assemblies: Vec::new(),
            roots: vec![
                placement(Definition::Part(0), api::Location::IDENTITY, Some("plate")),
                placement(
                    Definition::Part(1),
                    api::Location::translation(50., 0., 0.)?,
                    Some("stack_a"),
                ),
                placement(
                    Definition::Part(1),
                    api::Location::translation(90., 0., 0.)?,
                    Some("stack_b"),
                ),
                placement(
                    Definition::Part(2),
                    api::Location::translation(0., 30., 0.)?,
                    Some("pin_a"),
                ),
                placement(
                    Definition::Part(3),
                    api::Location::translation(10., 30., 0.)?,
                    Some("pin_b"),
                ),
            ],
        },
    };
    let (expected_model, expected_bytes) = view_transfer(&assembly)?;
    assert!(
        expected_model
            .script_slots
            .as_ref()
            .expect("view export has script_slots")[1]
            .iter()
            .any(|v| !v.is_empty()),
        "stack should have non-empty vacant slots"
    );

    let (index, part_files) = split(expected_model.clone())?;
    assert_eq!(index.parts.len(), 4);
    assert_eq!(part_files.len(), 3, "pin_a and pin_b share one part file");
    assert_eq!(index.parts[2].sha256, index.parts[3].sha256);

    let index_bytes = File::Index {
        index: Box::new(index.clone()),
    }
    .to_bytes()?;
    let File::Index {
        index: decoded_index,
    } = File::from_bytes(&index_bytes)?
    else {
        panic!("index bytes should decode to File::Index");
    };
    assert_eq!(*decoded_index, index);

    let by_sha: HashMap<String, Vec<u8>> = part_files.into_iter().collect();
    let joined = join(&decoded_index, |sha| by_sha.get(sha))?;
    assert_eq!(joined, expected_model);
    let joined_bytes = File::Model {
        model: Box::new(joined),
    }
    .to_bytes()?;
    assert_eq!(joined_bytes, expected_bytes);
    Ok(())
}

#[test]
fn empty_view_assembly_and_model_without_slots_round_trip() -> Result {
    let empty = api::AssemblyModel {
        parts: Vec::new(),
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "empty".into(),
            assemblies: Vec::new(),
            roots: Vec::new(),
        },
    };
    let (expected_model, expected_bytes) = view_transfer(&empty)?;
    let (index, part_files) = split(expected_model.clone())?;
    assert!(index.parts.is_empty());
    assert!(part_files.is_empty());
    let joined = join(&index, |_| Option::<&[u8]>::None)?;
    assert_eq!(joined, expected_model);
    assert_eq!(
        File::Model {
            model: Box::new(joined)
        }
        .to_bytes()?,
        expected_bytes
    );

    // A kernel Model without script_uses or script_slots also round-trips through split and join.
    let cube = api::Part::cuboid(5., 6., 7., None)?;
    let mut kernel_assembly = Assembly::new();
    let part_key = kernel_assembly.store_part(cube.retained_part())?;
    let body = cube.part().bodies().next().expect("cube has a body").0;
    kernel_assembly.place_body(
        kernel_assembly.root_key(),
        PlacedBody {
            part: part_key,
            owner: Owner::Body(body),
            name: "cube".into(),
            colour: None,
            placement: golf_spaces::typed::Isometry::identity(),
        },
    )?;
    let model = Model::from_assembly(
        &kernel_assembly,
        &Options {
            meshes: Some(golf_core::mesh::Tolerance::new(CHORD, ANGLE.to_radians())),
        },
    )?;
    assert!(model.script_uses.is_none());
    assert!(model.script_slots.is_none());
    let (index, part_files) = split(model)?;
    let by_sha: HashMap<String, Vec<u8>> = part_files.into_iter().collect();
    let joined = join(&index, |sha| by_sha.get(sha))?;
    assert!(joined.script_uses.is_none());
    assert!(joined.script_slots.is_none());
    assert_eq!(joined.parts[0].ownership.part, PartRevision::file_local(1));
    assert_eq!(joined.assembly.leaves[0].part, PartRevision::file_local(1));
    let read = joined.read_assembly()?;
    assert_eq!(read.parts.len(), 1);
    assert_eq!(read.leaves.len(), 1);
    Ok(())
}

#[test]
fn same_part_in_standalone_model_and_assembly_produces_identical_part_file() -> Result {
    let plate = Arc::new(part_with_mark_and_thread()?);
    let stack = Arc::new(part_with_vacant_slots()?);
    let standalone_plate = single_part_assembly(plate.clone(), "plate");
    let standalone_stack = single_part_assembly(stack.clone(), "stack");
    let combined = api::AssemblyModel {
        parts: vec![stack, plate],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "combined".into(),
            assemblies: Vec::new(),
            roots: vec![
                placement(Definition::Part(0), api::Location::IDENTITY, Some("stack")),
                placement(
                    Definition::Part(1),
                    api::Location::translation(50., 0., 0.)?,
                    Some("plate"),
                ),
            ],
        },
    };

    let (_, plate_alone) = split(view_transfer(&standalone_plate)?.0)?;
    let (_, stack_alone) = split(view_transfer(&standalone_stack)?.0)?;
    let (combined_index, combined_parts) = split(view_transfer(&combined)?.0)?;
    assert_eq!(combined_index.parts.len(), 2);
    assert_eq!(combined_parts[0], stack_alone[0]);
    assert_eq!(combined_parts[1], plate_alone[0]);
    Ok(())
}

#[test]
fn repeated_rows_shared_placements_and_reversed_row_order_join_correctly() -> Result {
    let a = Arc::new(api::Part::cuboid(4., 5., 6., None)?);
    let b = Arc::new(api::Part::cylinder(2., 8., None)?);
    let a_copy = Arc::new(api::Part::cuboid(4., 5., 6., None)?);

    // Two equal rows (a and a_copy), one row (b) placed twice.
    let forward = api::AssemblyModel {
        parts: vec![a.clone(), b.clone(), a_copy.clone()],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "forward".into(),
            assemblies: Vec::new(),
            roots: vec![
                placement(Definition::Part(0), api::Location::IDENTITY, Some("a0")),
                placement(
                    Definition::Part(1),
                    api::Location::translation(10., 0., 0.)?,
                    Some("b0"),
                ),
                placement(
                    Definition::Part(1),
                    api::Location::translation(20., 0., 0.)?,
                    Some("b1"),
                ),
                placement(
                    Definition::Part(2),
                    api::Location::translation(30., 0., 0.)?,
                    Some("a1"),
                ),
            ],
        },
    };
    // Rows in reverse order: [a_copy, b, a].
    let reversed = api::AssemblyModel {
        parts: vec![a_copy, b, a],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "reversed".into(),
            assemblies: Vec::new(),
            roots: vec![
                placement(Definition::Part(0), api::Location::IDENTITY, Some("a1")),
                placement(
                    Definition::Part(1),
                    api::Location::translation(10., 0., 0.)?,
                    Some("b0"),
                ),
                placement(
                    Definition::Part(2),
                    api::Location::translation(20., 0., 0.)?,
                    Some("a0"),
                ),
            ],
        },
    };

    let (forward_expected, forward_bytes) = view_transfer(&forward)?;
    let (reversed_expected, reversed_bytes) = view_transfer(&reversed)?;
    let (forward_index, forward_parts) = split(forward_expected.clone())?;
    let (reversed_index, reversed_parts) = split(reversed_expected.clone())?;

    assert_eq!(forward_parts.len(), 2);
    assert_eq!(reversed_parts.len(), 2);
    assert_eq!(forward_index.parts[0].sha256, forward_index.parts[2].sha256);
    assert_eq!(
        forward_index.parts[0].sha256,
        reversed_index.parts[0].sha256
    );
    assert_eq!(
        forward_index.parts[1].sha256,
        reversed_index.parts[1].sha256
    );

    // One shared part store joins both forward and reversed models cleanly.
    let by_sha: HashMap<String, Vec<u8>> = forward_parts.into_iter().collect();
    let joined_forward = join(&forward_index, |sha| by_sha.get(sha))?;
    let joined_reversed = join(&reversed_index, |sha| by_sha.get(sha))?;
    assert_eq!(joined_forward, forward_expected);
    assert_eq!(joined_reversed, reversed_expected);
    assert_eq!(
        joined_forward.parts[0].ownership.part,
        PartRevision::file_local(1)
    );
    assert_eq!(
        joined_forward.parts[1].ownership.part,
        PartRevision::file_local(2)
    );
    assert_eq!(
        joined_forward.parts[2].ownership.part,
        PartRevision::file_local(3)
    );
    assert_eq!(
        File::Model {
            model: Box::new(joined_forward)
        }
        .to_bytes()?,
        forward_bytes
    );
    assert_eq!(
        File::Model {
            model: Box::new(joined_reversed)
        }
        .to_bytes()?,
        reversed_bytes
    );
    Ok(())
}

#[test]
fn part_file_bytes_contain_no_part_key_occurrence_id_or_build_id() -> Result {
    const CHILD_ENV: &str = "GOLF_SPLIT_BUILD_CHILD";
    const OUT_ENV: &str = "GOLF_SPLIT_BUILD_OUT";
    const BUILD_A: BuildId = BuildId {
        epoch: 0x1111_2222_3333_4444_5555_6666_7777_8888,
        attempt: 0x0000_0000_0000_000a,
    };
    const BUILD_B: BuildId = BuildId {
        epoch: 0x9999_aaaa_bbbb_cccc_dddd_eeee_ffff_0123,
        attempt: 0x0000_0000_0000_000b,
    };

    if let Ok(which) = std::env::var(CHILD_ENV) {
        let build = match which.as_str() {
            "a" => BUILD_A,
            "b" => BUILD_B,
            other => panic!("unexpected child selector {other}"),
        };
        golf_core::part::install_build(build)?;
        let plate = Arc::new(part_with_mark_and_thread()?);
        let stack = Arc::new(part_with_vacant_slots()?);
        let assembly = api::AssemblyModel {
            parts: vec![plate, stack],
            layout: AssemblyLayout {
                occurrence_id: Default::default(),
                name: "proc".into(),
                assemblies: Vec::new(),
                roots: vec![
                    placement(Definition::Part(0), api::Location::IDENTITY, Some("plate")),
                    placement(
                        Definition::Part(1),
                        api::Location::translation(50., 0., 0.)?,
                        Some("stack"),
                    ),
                ],
            },
        };
        let (model, _) = view_transfer(&assembly)?;
        let (_, part_files) = split(model)?;
        let out_dir = std::path::PathBuf::from(std::env::var(OUT_ENV)?);
        for (i, (_, bytes)) in part_files.iter().enumerate() {
            std::fs::write(out_dir.join(format!("part-{i}.bin")), bytes)?;
        }
        return Ok(());
    }

    let base = std::env::temp_dir().join(format!("golf-split-proc-{}", std::process::id()));
    let dir_a = base.join("a");
    let dir_b = base.join("b");
    std::fs::create_dir_all(&dir_a)?;
    std::fs::create_dir_all(&dir_b)?;
    let run = |which: &str, dir: &std::path::Path| -> Result {
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "split::part_file_bytes_contain_no_part_key_occurrence_id_or_build_id",
                "--nocapture",
            ])
            .env(CHILD_ENV, which)
            .env(OUT_ENV, dir)
            .status()?;
        assert!(status.success(), "child {which} failed");
        Ok(())
    };
    let result = (|| -> Result {
        run("a", &dir_a)?;
        run("b", &dir_b)?;
        let build_a_hex = BUILD_A.to_string();
        let build_b_hex = BUILD_B.to_string();
        for i in 0..2 {
            let bytes_a = std::fs::read(dir_a.join(format!("part-{i}.bin")))?;
            let bytes_b = std::fs::read(dir_b.join(format!("part-{i}.bin")))?;
            assert_eq!(bytes_a, bytes_b, "part {i} differs between build processes");
            assert!(
                !bytes_a
                    .windows(build_a_hex.len())
                    .any(|w| w == build_a_hex.as_bytes()),
                "build A id leaked into part {i}"
            );
            assert!(
                !bytes_b
                    .windows(build_b_hex.len())
                    .any(|w| w == build_b_hex.as_bytes()),
                "build B id leaked into part {i}"
            );
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&base);
    result
}

#[test]
fn join_and_codec_refuse_invalid_split_inputs() -> Result {
    let a = Arc::new(api::Part::cuboid(3., 4., 5., None)?);
    let b = Arc::new(api::Part::cylinder(2., 6., None)?);
    let assembly = api::AssemblyModel {
        parts: vec![a, b],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "pair".into(),
            assemblies: Vec::new(),
            roots: vec![
                placement(Definition::Part(0), api::Location::IDENTITY, Some("a")),
                placement(
                    Definition::Part(1),
                    api::Location::translation(10., 0., 0.)?,
                    Some("b"),
                ),
            ],
        },
    };
    let (model, whole_bytes) = view_transfer(&assembly)?;
    let (index, part_files) = split(model)?;
    let by_sha: HashMap<String, Vec<u8>> = part_files.clone().into_iter().collect();

    // Missing part.
    let err = join(&index, |sha| {
        (sha != index.parts[0].sha256)
            .then(|| by_sha.get(sha))
            .flatten()
    })
    .expect_err("missing part must fail");
    assert!(matches!(
        err,
        Error::Split(SplitError::MissingPart { ref sha256 }) if sha256 == &index.parts[0].sha256
    ));

    // Digest mismatch.
    let mut bad_bytes = part_files[0].1.clone();
    let last = bad_bytes.len() - 1;
    bad_bytes[last] ^= 0xff;
    let err = join(&index, |sha| {
        if sha == index.parts[0].sha256 {
            Some(bad_bytes.as_slice())
        } else {
            by_sha.get(sha).map(Vec::as_slice)
        }
    })
    .expect_err("mutated part bytes must fail digest check");
    assert!(matches!(
        err,
        Error::Split(SplitError::DigestMismatch { ref expected, .. })
            if expected == &index.parts[0].sha256
    ));

    // Size mismatch.
    let mut wrong_size = index.clone();
    wrong_size.parts[0].size += 1;
    let err = join(&wrong_size, |sha| by_sha.get(sha)).expect_err("wrong size must fail");
    assert!(matches!(err, Error::Split(SplitError::SizeMismatch { .. })));

    // Non-part file supplied under its own SHA.
    let whole_sha = {
        let fake_sha = "0".repeat(64);
        let mut fake_index = index.clone();
        fake_index.parts[0] = PartRef {
            sha256: fake_sha.clone(),
            size: whole_bytes.len() as u64,
        };
        match join(&fake_index, |sha| {
            if sha == fake_sha {
                Some(whole_bytes.as_slice())
            } else {
                by_sha.get(sha).map(Vec::as_slice)
            }
        }) {
            Err(Error::Split(SplitError::DigestMismatch { actual, .. })) => actual,
            other => panic!("expected DigestMismatch to get digest, got {other:?}"),
        }
    };
    let mut non_part_index = index.clone();
    non_part_index.parts[0] = PartRef {
        sha256: whole_sha.clone(),
        size: whole_bytes.len() as u64,
    };
    let err = join(&non_part_index, |sha| {
        if sha == whole_sha {
            Some(whole_bytes.as_slice())
        } else {
            by_sha.get(sha).map(Vec::as_slice)
        }
    })
    .expect_err("File::Model in a part slot must fail");
    assert!(matches!(
        err,
        Error::Split(SplitError::NotAPart { ref sha256 }) if sha256 == &whole_sha
    ));

    // Mixed slots presence across parts.
    let File::Part { part: part0, .. } = File::from_bytes(&part_files[0].1)? else {
        panic!("expected File::Part");
    };
    let no_slots_bytes = File::Part {
        part: part0,
        slots: None,
    }
    .to_bytes()?;
    let no_slots_sha = {
        let fake_sha = "0".repeat(64);
        let mut fake_index = index.clone();
        fake_index.parts[0] = PartRef {
            sha256: fake_sha.clone(),
            size: no_slots_bytes.len() as u64,
        };
        match join(&fake_index, |sha| {
            if sha == fake_sha {
                Some(no_slots_bytes.as_slice())
            } else {
                by_sha.get(sha).map(Vec::as_slice)
            }
        }) {
            Err(Error::Split(SplitError::DigestMismatch { actual, .. })) => actual,
            other => panic!("expected DigestMismatch, got {other:?}"),
        }
    };
    let mut mixed_index = index.clone();
    mixed_index.parts[0] = PartRef {
        sha256: no_slots_sha.clone(),
        size: no_slots_bytes.len() as u64,
    };
    let err = join(&mixed_index, |sha| {
        if sha == no_slots_sha {
            Some(no_slots_bytes.as_slice())
        } else {
            by_sha.get(sha).map(Vec::as_slice)
        }
    })
    .expect_err("mixed slots presence must fail");
    assert!(matches!(err, Error::Split(SplitError::MixedSlots)));

    // File::Part with ownership.part != file_local(1) is rejected on encode.
    let File::Part {
        part: mut bad_part,
        slots,
    } = File::from_bytes(&part_files[0].1)?
    else {
        panic!("expected File::Part");
    };
    bad_part.ownership.part = PartRevision::file_local(2);
    let err = File::Part {
        part: bad_part,
        slots,
    }
    .to_bytes()
    .expect_err("part file with row 2 must be refused");
    assert!(matches!(err, Error::Split(SplitError::PartRevision)));

    // Invalid digest in File::Index is rejected on encode.
    let mut bad_digest_index = index.clone();
    bad_digest_index.parts[0].sha256 = "not-a-sha".into();
    assert!(matches!(
        File::Index {
            index: Box::new(bad_digest_index)
        }
        .to_bytes(),
        Err(Error::Split(SplitError::InvalidDigest))
    ));

    // Upper-case digest in File::Index is rejected.
    let mut upper_index = index.clone();
    upper_index.parts[0].sha256 = upper_index.parts[0].sha256.to_uppercase();
    assert!(matches!(
        File::Index {
            index: Box::new(upper_index)
        }
        .to_bytes(),
        Err(Error::Split(SplitError::InvalidDigest))
    ));

    // Index with a leaf pointing outside 1..=parts.len() is rejected.
    let mut oob_index = index.clone();
    oob_index.assembly.leaves[0].part = PartRevision::file_local(99);
    assert!(matches!(
        File::Index {
            index: Box::new(oob_index)
        }
        .to_bytes(),
        Err(Error::Tree(TreeError::MissingLeafPart))
    ));

    // Index and Part reject unknown trailing fields.
    let mut header = b"GOLFTRNS".to_vec();
    header.extend(golf_transfer::VERSION.to_le_bytes());
    let mut bad_index_wire = header.clone();
    bad_index_wire.extend(rmp_serde::to_vec(&(
        "index",
        (
            &index.parts,
            &index.warnings,
            &index.display,
            &index.assembly,
            &index.script_uses,
            &index.layout,
            7u32,
        ),
    ))?);
    assert!(matches!(
        File::from_bytes(&bad_index_wire),
        Err(Error::Decode(_))
    ));

    let File::Part { part, slots } = File::from_bytes(&part_files[0].1)? else {
        panic!("expected File::Part");
    };
    let mut bad_part_wire = header;
    bad_part_wire.extend(rmp_serde::to_vec(&("part", &*part, &slots, 7u32))?);
    assert!(matches!(
        File::from_bytes(&bad_part_wire),
        Err(Error::Decode(_))
    ));

    let _ = Index::clone(&index);
    Ok(())
}
