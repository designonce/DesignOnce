/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_transfer::Error;
use golf_transfer::File;
use golf_transfer::Id;
use golf_transfer::Model;

fn empty() -> File {
    File::Model {
        model: Box::new(Model::default()),
    }
}

fn header(version: u16) -> Vec<u8> {
    let mut bytes = b"GOLFTRNS".to_vec();
    bytes.extend(version.to_le_bytes());
    bytes
}

#[test]
fn header_and_version_are_written() {
    let bytes = empty().to_bytes().expect("encode");
    assert_eq!(bytes[..10], header(21));
}

#[test]
fn empty_model_round_trips() {
    let file = empty();
    let bytes = file.to_bytes().expect("encode");
    assert_eq!(File::from_bytes(&bytes).expect("decode"), file);
}

#[test]
fn older_versions_require_a_rerun() {
    for version in 2..=20 {
        let error = File::from_bytes(&header(version))
            .expect_err("old headers are refused before decoding");
        assert!(matches!(error, Error::OlderVersion(v) if v == version));
        assert_eq!(
            error.to_string(),
            format!(
                "transfer version {version} came from an older golf-live; \
                 rerun the script or re-export the model with the current tool"
            )
        );
    }
}

#[test]
fn unsupported_versions_are_rejected() {
    for version in [0, 1, 22, u16::MAX] {
        assert!(
            matches!(File::from_bytes(&header(version)), Err(Error::Version(v)) if v == version)
        );
    }
}

#[test]
fn truncated_file_is_rejected() {
    let bytes = empty().to_bytes().expect("encode");
    assert!(File::from_bytes(&bytes[..bytes.len() - 1]).is_err());
    assert!(File::from_bytes(&bytes[..5]).is_err());
}

#[test]
fn trailing_bytes_are_rejected() {
    let mut bytes = empty().to_bytes().expect("encode");
    bytes.push(0);
    assert!(matches!(
        File::from_bytes(&bytes),
        Err(Error::TrailingBytes)
    ));
}

#[test]
fn a_record_with_a_field_this_reader_does_not_know_is_rejected() {
    let model = Model {
        script_uses: Some(Vec::new()),
        script_slots: Some(Vec::new()),
        ..Model::default()
    };
    let fields = (
        &model.parts,
        &model.warnings,
        &model.display,
        &model.assembly,
        &model.script_uses,
        &model.script_slots,
        &model.layout,
    );
    let mut known = header(golf_transfer::VERSION);
    known.extend(rmp_serde::to_vec(&("model", fields)).expect("encode"));
    assert_eq!(
        File::from_bytes(&known).expect("a model with every field"),
        File::Model {
            model: Box::new(model.clone())
        }
    );
    let (parts, warnings, display, assembly, script_uses, script_slots, layout) = fields;
    let mut newer = header(golf_transfer::VERSION);
    newer.extend(
        rmp_serde::to_vec(&(
            "model",
            (
                parts,
                warnings,
                display,
                assembly,
                script_uses,
                script_slots,
                layout,
                7u32,
            ),
        ))
        .expect("encode"),
    );
    assert!(matches!(File::from_bytes(&newer), Err(Error::Decode(_))));
}

#[test]
fn script_slots_need_script_uses_and_one_row_per_part() {
    let refused = |model: Model| {
        let file = File::Model {
            model: Box::new(model),
        };
        assert!(matches!(
            file.to_bytes(),
            Err(Error::Tree(golf_transfer::TreeError::ScriptSlots))
        ));
    };
    refused(Model {
        script_slots: Some(Vec::new()),
        ..Model::default()
    });
    refused(Model {
        script_uses: Some(Vec::new()),
        script_slots: Some(vec![[Vec::new(), Vec::new(), Vec::new()]]),
        ..Model::default()
    });
    let model = Model {
        script_uses: Some(Vec::new()),
        script_slots: Some(Vec::new()),
        ..Model::default()
    };
    let bytes = File::Model {
        model: Box::new(model.clone()),
    }
    .to_bytes()
    .expect("encode slots");
    assert_eq!(
        File::from_bytes(&bytes).expect("decode slots"),
        File::Model {
            model: Box::new(model)
        }
    );
}

/// A part with these faces, and no bodies, sheets or wireframes.
fn part_of(faces: Vec<golf_transfer::Face>) -> golf_transfer::Part {
    golf_transfer::Part {
        curves: Vec::new(),
        surfaces: Vec::new(),
        vertices: Vec::new(),
        edges: Vec::new(),
        faces,
        colour: None,
        name: None,
        ownership: golf_transfer::Ownership {
            part: golf_transfer::PartRevision::file_local(1),
            bodies: Vec::new(),
            sheets_and_wireframes: Vec::new(),
            product: None,
        },
        marks: Vec::new(),
        threads: Vec::new(),
        face_notes: Vec::new(),
        program: None,
    }
}

#[test]
fn triangle_indices_of_either_width_come_back_from_the_bytes() {
    for largest in [7, u32::from(u16::MAX) + 1] {
        let face = golf_transfer::Face {
            id: Id {
                index: 1,
                version: 1,
            },
            surface: golf_transfer::Reference::Index(0),
            placement: golf_transfer::geometry::Transform::default(),
            same_sense: true,
            loops: Vec::new(),
            tolerance: 1e-7,
            maximum: false,
            mesh_warning: None,
            colour: None,
            mesh: Some(golf_transfer::FaceMesh {
                triangles: vec![[0, 1, largest]],
                ..Default::default()
            }),
        };
        let file = File::Model {
            model: Box::new(Model {
                parts: vec![part_of(vec![face])],
                ..Default::default()
            }),
        };
        let bytes = file.to_bytes().expect("encode");
        assert_eq!(File::from_bytes(&bytes).expect("decode"), file, "{largest}");
    }
}

#[test]
fn malformed_packed_mesh_bytes_are_rejected() {
    let bin = |bytes: &[u8]| {
        let mut encoded = vec![0xc4, bytes.len() as u8];
        encoded.extend(bytes);
        encoded
    };
    for [positions, normals, triangles] in [
        [vec![0], vec![], vec![2]],
        [vec![], vec![0], vec![2]],
        [vec![], vec![], vec![]],
        [vec![], vec![], vec![3]],
        [vec![], vec![], vec![2, 0]],
        [vec![], vec![], vec![4, 0]],
    ] {
        let mut bytes = vec![0x94];
        bytes.extend(bin(&positions));
        bytes.extend(bin(&normals));
        bytes.extend(bin(&triangles));
        bytes.push(0xc0);
        assert!(rmp_serde::from_slice::<golf_transfer::FaceMesh>(&bytes).is_err());
    }
}

#[test]
fn part_revisions_keep_every_digit_and_refuse_other_spellings() {
    let revision = golf_core::part::PartKey::new(
        golf_core::part::PartStreamKey::new(
            golf_core::part::BuildId {
                epoch: 0x0123_4567_89ab_cdef_fedc_ba98_7654_3210,
                attempt: (1 << 53) + 1,
            },
            u64::MAX,
        ),
        0xfedc_ba98_7654_3211,
    );
    let mut part = part_of(Vec::new());
    part.ownership.part = revision.into();
    let file = File::Model {
        model: Box::new(Model {
            parts: vec![part],
            ..Default::default()
        }),
    };
    let bytes = file.to_bytes().expect("encode");
    let fields = [
        "0123456789abcdeffedcba98765432100020000000000001",
        "ffffffffffffffff",
        "fedcba9876543211",
    ];
    let at = |text: &str| {
        bytes
            .windows(text.len())
            .position(|window| window == text.as_bytes())
            .expect("the field is written as hex text")
    };
    fields.iter().for_each(|field| {
        at(field);
    });
    assert_eq!(File::from_bytes(&bytes).expect("decode"), file);
    let upper = at(fields[2]);
    let mut shouted = bytes.clone();
    shouted[upper..upper + 16].copy_from_slice(b"FEDCBA9876543211");
    assert!(matches!(File::from_bytes(&shouted), Err(Error::Decode(_))));
}
