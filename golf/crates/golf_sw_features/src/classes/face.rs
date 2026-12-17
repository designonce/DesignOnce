/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Face references and the identities of the surfaces that define them.

use crate::archive::Pointer;
use crate::archive::ReadError;
use crate::archive::Reader;
use crate::classes::Component;
use crate::classes::sw_class;

sw_class! {
    /// A reference to a selected solid body.
    pub struct CompSolidBody = "moCompSolidBody_c" : Component as reference {
        /// The face that identifies the body.
        face: Pointer,
    }
}

sw_class! {
    /// A face of a component.
    pub struct CompFace = "moCompFace_c" : Component as reference {
        /// Whether the reference includes a name.
        named: u8,
        /// The external name.
        name: String => when(named != 0),
        /// The face reference.
        face: Pointer,
    }
}

sw_class! {
    /// A face specified by a list of surface identities.
    pub struct FaceHeader {
        /// The reference type.
        kind: u32 = face_kind,
        /// The word before the count.
        flags: u32,
        /// The number of surface pointers, including nulls.
        count: u32,
        /// Two words before the pair of identifiers.
        options: [u32; 2],
        /// The two identifiers.
        identifiers: [u64; 2] = identifiers,
        /// A short before the first surface.
        state: u16,
    }
}

sw_class! {
    /// The fields after a face's list of identities.
    pub struct FaceTail {
        /// Two words after the list.
        after: [u32; 2],
        /// The version and state of a saved reference.
        saved: [u32; 2] => since(14000),
        /// An additional word.
        extra: u32 => since(10000),
    }
}

sw_class! {
    /// A face reference with its counted list of surface identities.
    pub struct FaceReference = "moFaceRef_c" : FaceHeader as header {
        /// Surface identities in stream order.
        surfaces: Vec<Pointer> = surfaces(header),
        /// The fields after the surfaces.
        tail: FaceTail,
    }
}

sw_class! {
    /// The feature part of an identity. The enclosing identity supplies the entity id.
    pub struct FeatureReference = "moFR_c" {
        /// A reference to the owning document.
        owner: Pointer,
        /// The same feature id as in the feature tree and XT face attributes.
        id: i32,
        /// The time stamp in the XT face attributes.
        stamp: u32,
    }
}

sw_class! {
    /// The common fields of a surface identity.
    pub struct SurfaceIdentity {
        /// A short before the feature.
        flags: u16,
        /// The feature that produced the face.
        feature: Pointer,
    }
}

sw_class! {
    /// A surface identified by one entity of a feature.
    pub struct SimpleSurface = "moSimpleSurfIdRep_c" : SurfaceIdentity as surface {
        /// The entity id.
        entity: i32,
    }
}

sw_class! {
    /// A surface with two indices.
    pub struct EndSurface = "moEndFaceSurfIdRep_c" : SurfaceIdentity as surface {
        /// The entity id.
        entity: i32,
        /// A second index.
        index: i32,
    }
}

sw_class! {
    /// A surface with three indices.
    pub struct IndexedSurface = "moEndFace3IntSurfIdRep_c" : SurfaceIdentity as surface {
        /// The entity id.
        entity: i32,
        /// The other two indices.
        indices: [i32; 2],
    }
}

sw_class! {
    /// A patterned surface points back to its seed.
    pub struct PatternSurface = "moLPatternSurfIdRep_c" : SurfaceIdentity as surface {
        /// The identity of the seed surface.
        seed: Pointer,
        /// The position in the pattern.
        indices: [i32; 2],
    }
}

sw_class! {
    /// A derived surface.
    pub struct DerivedSurface = "moDerivedSurfIdRep_c" : SurfaceIdentity as surface {
        /// The source surface.
        source: Pointer,
        /// The index of the copy.
        index: i32,
    }
}

/// The pair of identical identifiers in a face reference.
const FACE_ID: u64 = 0x54b2_49ad_2594_c37d;

fn identifiers(r: &mut Reader<'_>) -> Result<[u64; 2], ReadError> {
    let offset = r.pos();
    let ids = [r.u64()?, r.u64()?];
    if ids == [FACE_ID; 2] {
        Ok(ids)
    } else {
        Err(ReadError::Value {
            offset,
            field: "face identifiers",
        })
    }
}

fn face_kind(r: &mut Reader<'_>) -> Result<u32, ReadError> {
    let offset = r.pos();
    match r.u32()? {
        1 => Ok(1),
        _ => Err(ReadError::Value {
            offset,
            field: "face reference type",
        }),
    }
}

fn surfaces(r: &mut Reader<'_>, header: &FaceHeader) -> Result<Vec<Pointer>, ReadError> {
    (0..header.count).map(|_| r.object()).collect()
}

#[cfg(test)]
mod tests {
    use super::FaceReference;
    use crate::archive::ClassTable;
    use crate::archive::Pointer;
    use crate::archive::Reader;
    use crate::classes::describe;

    #[test]
    fn the_surface_count_includes_nulls_and_old_objects() {
        let mut table = ClassTable::new();
        table.set_class(1, "moFromSktEntSurfIdRep_c");
        table.set_class(2, "moFR_c");
        let mut bytes = 1_u32.to_le_bytes().to_vec();
        bytes.extend([0; 4]);
        bytes.extend(3_u32.to_le_bytes());
        bytes.extend([0; 8]);
        bytes.extend(super::FACE_ID.to_le_bytes().repeat(2));
        bytes.extend([0; 2]);
        bytes.extend(0x8001_u16.to_le_bytes());
        bytes.extend([0; 2]);
        bytes.extend(0x8002_u16.to_le_bytes());
        bytes.extend([0; 2]);
        bytes.extend(56_i32.to_le_bytes());
        bytes.extend(1234_u32.to_le_bytes());
        bytes.extend(7_i32.to_le_bytes());
        bytes.extend([0, 0, 3, 0]);
        bytes.extend([0; 12]);
        let mut r = Reader::new(&bytes, 0, 11000, table, describe);
        let face = FaceReference::read(&mut r).expect("face");
        assert_eq!(
            face.surfaces,
            [
                Pointer::New { index: 3, class: 1 },
                Pointer::Null,
                Pointer::Old(3),
            ]
        );
        assert_eq!(r.map().count(), 4);
        assert!(r.at_end());
    }
}
