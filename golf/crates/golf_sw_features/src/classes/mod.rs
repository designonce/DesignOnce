/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Descriptions of the fields SolidWorks classes write, in order, and the readers made from them.
//!
//! Each description is a struct of the fields an object of the class writes after its tag. Its
//! `read` reads them with an [`archive::Reader`](crate::archive::Reader), and its `FIELDS` lists
//! them. Every SolidWorks class has schema 1 in every release, so a layout that changes follows
//! the writer's document version (`_MO_VERSION_<n>`), which the reader holds, or an earlier field.
//! [`describe`] gives the reader of each described class by name; [`CLASSES`] lists them.

use crate::archive::ReadBody;

pub mod annotations;
mod body;
mod component;
mod document;
mod face;
mod folders;
mod header;
mod hole;
mod marks;
mod origin;
mod part_tail;
mod planes;
mod profile;
mod settings;
mod sheet;
mod styles;
mod thread;
pub mod tolerances;
mod units;
mod views;
mod visual;

pub use body::BaseBody;
pub use body::BodyDetails;
pub use body::BodyFeature;
pub use body::BodySelection;
pub use component::CompFeature;
pub use component::Component;
pub use component::UnitComponent;
pub use document::Atom;
pub use document::DocumentSettings;
pub use face::CompFace;
pub use face::CompSolidBody;
pub use face::DerivedSurface;
pub use face::EndSurface;
pub use face::FaceHeader;
pub use face::FaceReference;
pub use face::FaceTail;
pub use face::FeatureReference;
pub use face::IndexedSurface;
pub use face::PatternSurface;
pub use face::SimpleSurface;
pub use face::SurfaceIdentity;
pub use folders::DetailCabinet;
pub use folders::FavoriteFolder;
pub use folders::Feature;
pub use folders::FeatureFolder;
pub use folders::Folder;
pub use folders::HistoryFeatItemData;
pub use folders::HistoryFolder;
pub use folders::MaterialFolder;
pub use folders::Named;
pub use folders::NotesAreaFolder;
pub use folders::SelectionSetFolder;
pub use folders::SolidBodyFolder;
pub use header::CStringArray;
pub use header::CStringHandle;
pub use header::ExtObject;
pub use header::ExtObjectList;
pub use header::Header;
pub use header::Logs;
pub use header::NodeName;
pub use header::ObList;
pub use header::ObjFileDef;
pub use header::Part;
pub use header::Stamp;
pub use hole::BodyIds;
pub use hole::FaceSelection;
pub use hole::HoleScope;
pub use hole::HoleWizardData;
pub use hole::PlaneSelection;
pub use hole::SingleFace;
pub use marks::BodyMarks;
pub use marks::MarkHeader;
pub use marks::MarkStamp;
pub use marks::MarkTail;
pub use marks::MarkedBody;
pub use marks::MarkedFace;
pub use marks::PMarkRecord;
pub use origin::OriginPoint;
pub use origin::OriginProfile;
pub use origin::OriginSketch;
pub use origin::PointHandle;
pub use part_tail::AnnotationView;
pub use part_tail::EmbeddedFeature;
pub use part_tail::ExplodedViews;
pub use part_tail::MarkEntry;
pub use part_tail::PartTail;
pub use part_tail::ThreadReferences;
pub use planes::DefaultRefPlnData;
pub use planes::RefPlane;
pub use profile::ExternalEntity;
pub use profile::LineHandle;
pub use profile::PointBackup;
pub use profile::ProfilePoint;
pub use profile::Sketch;
pub use profile::SketchEntityHandle;
pub use profile::SketchReference;
pub use settings::Curvature;
pub use settings::DensityParameter;
pub use settings::DisplaySettings;
pub use settings::Hatch;
pub use settings::Material;
pub use settings::MaterialDefaults;
pub use settings::MaterialSettings;
pub use settings::ModelData;
pub use settings::ModelDefaults;
pub use settings::PartSettings;
pub use settings::TransRefPlane;
pub use sheet::BendNoteFormat;
pub use sheet::StringMap;
pub use styles::DimensionStyle;
pub use styles::DrawingStandard;
pub use styles::RelationManager;
pub use styles::StandardSizes;
pub use styles::StyleFont;
pub use styles::UnitSymbols;
pub use thread::ThreadData;
pub use thread::ThreadHead;
pub use thread::ThreadText;
pub use units::AngleUnits;
pub use units::DensityUnits;
pub use units::LengthUnits;
pub use units::PercentUnits;
pub use units::UnitsTable;
pub use units::UserUnits;
pub use views::DirectionLight;
pub use views::FeatureColours;
pub use views::Light;
pub use views::SketchBlockManager;
pub use views::View;
pub use views::Views;
pub use visual::RenderMaterial;
pub use visual::Texture;
pub use visual::VisualProperties;

/// One field of a description.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    /// The field's name in the struct.
    pub name: &'static str,
    /// Its Rust type as written in the description.
    pub ty: &'static str,
    /// When the field is written: `since(<version>)` or `when(<condition on earlier fields>)`.
    pub condition: Option<&'static str>,
    /// The hand-written reader of the field, when it has one.
    pub with: Option<&'static str>,
    /// What the field holds.
    pub doc: &'static str,
}

/// A described class.
#[derive(Clone, Copy, Debug)]
pub struct Class {
    /// The class name, such as `moCThreadData_c`.
    pub name: &'static str,
    /// The description's base, when it has one, and its own fields.
    pub fields: &'static [Field],
    /// Reads an object's fields.
    pub read: ReadBody,
}

/// The type of a field: an `Option` when a condition says whether it is written.
macro_rules! field_type {
    ($ty:ty) => { $ty };
    ($ty:ty, $kind:ident) => { Option<$ty> };
}

/// Reads one field: with its hand-written reader when it has one, else as its type.
macro_rules! read_field {
    ($r:ident, $ty:ty) => {
        <$ty as $crate::archive::ArchiveRead>::read($r)?
    };
    ($r:ident, $ty:ty, $with:path) => {
        $with($r)?
    };
}

/// `Some` of the expression, or `None` without one.
macro_rules! optional {
    () => {
        None
    };
    ($e:expr) => {
        Some($e)
    };
}

/// Whether a conditional field is written.
macro_rules! condition {
    ($r:ident, since, $version:literal) => {
        $r.version() >= $version
    };
    ($r:ident, before, $version:literal) => {
        $r.version() < $version
    };
    ($r:ident, versions, $from:literal, $to:literal) => {
        ($from..$to).contains(&$r.version())
    };
    ($r:ident, when, $($cond:tt)*) => {
        $($cond)*
    };
}

/// Describes the fields of a class, or of a group of fields that several classes share, in the
/// order they are written. Generates the struct, `read` and `FIELDS`.
///
/// ```text
/// sw_class! {
///     /// What the class is.
///     pub struct Name = "moName_c" : Base as base {
///         /// What the field holds.
///         field: u32,
///         later: String => since(12000),
///         extra: [f64; 2] => when(field == 1),
///         checked: u32 = hook,
///     }
/// }
/// ```
///
/// `= "moName_c"` names the class, which makes `CLASS`. `: Base as base` reads a base
/// description first into the field `base`; conditions name it as `base`. A field is read as its
/// type ([`ArchiveRead`](crate::archive::ArchiveRead)), or with `= hook`, a function of the reader.
/// A hook written as `= hook(field)` also receives a reference to that earlier field or base.
/// `=> since(v)` reads it when the writer's document version is at least `v`, `=> before(v)` when
/// it is less, `=> versions(a, b)` when it is at least `a` and less than `b`, and `=> when(c)` when
/// `c`, an expression of earlier fields, holds; such a field is an `Option`. Every description is
/// also an [`ArchiveRead`](crate::archive::ArchiveRead), so it can be the type of a field.
macro_rules! sw_class {
    (
        $(#[doc = $doc:literal])*
        pub struct $name:ident $(= $class:literal)? $(: $base:ty as $base_name:ident)? {
            $(
                $(#[doc = $fdoc:literal])*
                $field:ident : $ty:ty $(= $with:ident $(($arg:ident))?)? $(=> $kind:ident ($($cond:tt)*))?
            ),* $(,)?
        }
    ) => {
        $(#[doc = $doc])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name {
            $(
                #[doc = "The fields of the base description."]
                pub $base_name: $base,
            )?
            $(
                $(#[doc = $fdoc])*
                pub $field: $crate::classes::field_type!($ty $(, $kind)?),
            )*
        }

        impl $name {
            $(
                #[doc = concat!("The class name, `", $class, "`.")]
                pub const CLASS: &'static str = $class;
            )?

            /// The fields in the order they are written, after those of the base.
            pub const FIELDS: &'static [$crate::classes::Field] = &[$(
                $crate::classes::Field {
                    name: stringify!($field),
                    ty: stringify!($ty),
                    condition: $crate::classes::optional!($(concat!(
                        stringify!($kind), "(", stringify!($($cond)*), ")"
                    ))?),
                    with: $crate::classes::optional!($(stringify!($with $(($arg))?))?),
                    doc: concat!("" $(, $fdoc)*),
                },
            )*];

            /// Reads the fields from the reader's position.
            ///
            /// # Errors
            ///
            /// The [`ReadError`](crate::archive::ReadError) of the first field that does not
            /// read.
            pub fn read(
                r: &mut $crate::archive::Reader<'_>,
            ) -> Result<Self, $crate::archive::ReadError> {
                $(let $base_name = <$base>::read(r)?;)?
                $(
                    let $field = $crate::classes::sw_class!(@field r, $ty $(, $with $(($arg))?)? $(; $kind ($($cond)*))?);
                )*
                Ok(Self {
                    $($base_name,)?
                    $($field,)*
                })
            }
        }

        impl $crate::archive::ArchiveRead for $name {
            fn read(
                r: &mut $crate::archive::Reader<'_>,
            ) -> Result<Self, $crate::archive::ReadError> {
                $name::read(r)
            }
        }
    };
    (@field $r:ident, $ty:ty, $with:ident ($arg:ident)) => {
        $with($r, &$arg)?
    };
    (@field $r:ident, $ty:ty $(, $with:path)?) => {
        $crate::classes::read_field!($r, $ty $(, $with)?)
    };
    (@field $r:ident, $ty:ty $(, $with:path)?; $kind:ident ($($cond:tt)*)) => {
        match $crate::classes::condition!($r, $kind, $($cond)*) {
            true => Some($crate::classes::read_field!($r, $ty $(, $with)?)),
            false => None,
        }
    };
}

pub(crate) use condition;
pub(crate) use field_type;
pub(crate) use optional;
pub(crate) use read_field;
pub(crate) use sw_class;

/// Lists described classes as [`Class`]es.
macro_rules! classes {
    ($($ty:ty),* $(,)?) => {
        &[$(Class {
            name: <$ty>::CLASS,
            fields: <$ty>::FIELDS,
            read: |r| <$ty>::read(r).map(drop),
        }),*]
    };
}

/// Every described class.
pub const CLASSES: &[Class] = classes![
    Part,
    SketchEntityHandle,
    PointBackup,
    Sketch,
    LineHandle,
    ExternalEntity,
    SketchReference,
    BendNoteFormat,
    StringMap,
    AnnotationView,
    ExplodedViews,
    ThreadReferences,
    View,
    Light,
    DirectionLight,
    FeatureColours,
    SketchBlockManager,
    RelationManager,
    Atom,
    Curvature,
    TransRefPlane,
    Hatch,
    Material,
    DensityParameter,
    ModelData,
    SingleFace,
    CompSolidBody,
    CompFace,
    FaceReference,
    FeatureReference,
    SimpleSurface,
    EndSurface,
    IndexedSurface,
    PatternSurface,
    DerivedSurface,
    BaseBody,
    PMarkRecord,
    OriginProfile,
    PointHandle,
    RefPlane,
    DefaultRefPlnData,
    HistoryFeatItemData,
    DetailCabinet,
    FeatureFolder,
    NotesAreaFolder,
    UnitComponent,
    CompFeature,
    Header,
    VisualProperties,
    AngleUnits,
    DensityUnits,
    LengthUnits,
    PercentUnits,
    UnitsTable,
    UserUnits,
    CStringHandle,
    ExtObject,
    ExtObjectList,
    ObjFileDef,
    CStringArray,
    ObList,
    Logs,
    Stamp,
    NodeName,
    Folder,
    FavoriteFolder,
    HistoryFolder,
    MaterialFolder,
    SelectionSetFolder,
    SolidBodyFolder,
    ThreadData,
];

/// Classes that write the same fields as a described class, with that class.
pub const ALIASES: [(&str, &str); 39] = [
    ("moInkMarkupFolder_c", Folder::CLASS),
    ("moMateReferenceGroupFolder_c", FeatureFolder::CLASS),
    ("moCompRefPlane_c", CompFeature::CLASS),
    ("moProfileFeature_c", OriginProfile::CLASS),
    ("moFromSktEntSurfIdRep_c", SimpleSurface::CLASS),
    ("moFilletSurfIdRep_c", SimpleSurface::CLASS),
    ("moThinOffsetSurfIdRep_c", SimpleSurface::CLASS),
    ("moThinClosingSurfIdRep_c", EndSurface::CLASS),
    ("moSweepSideSurfIdRep_c", EndSurface::CLASS),
    ("moWzdHoleSurfIdRep_c", EndSurface::CLASS),
    ("moFromSktEnt3IntSurfIdRep_c", IndexedSurface::CLASS),
    ("moCirPatternSurfIdRep_c", PatternSurface::CLASS),
    ("moCirPatternSurfIdRep2_c", PatternSurface::CLASS),
    ("moEnvFolder_c", Folder::CLASS),
    ("moLengthParameter_c", DensityParameter::CLASS),
    ("sgArcHandle", LineHandle::CLASS),
    ("moDocsFolder_c", Folder::CLASS),
    ("moEqnFolder_c", Folder::CLASS),
    ("moSensorFolder_c", Folder::CLASS),
    ("moRefAxisFtrFolder_c", Folder::CLASS),
    ("moConfigCommentsFolder_c", Folder::CLASS),
    ("moConfigTableFolder_c", Folder::CLASS),
    ("moTableFolder_c", Folder::CLASS),
    ("moMeshBodyFeatureFolder_c", Folder::CLASS),
    ("moSurfaceBodyFolder_c", SolidBodyFolder::CLASS),
    ("moFeatSolidBodyFolder_c", SolidBodyFolder::CLASS),
    ("moFeatSurfaceBodyFolder_c", SolidBodyFolder::CLASS),
    ("moUnitSysUnits_c", AngleUnits::CLASS),
    ("moForceUnits_c", AngleUnits::CLASS),
    ("moPowerUnits_c", AngleUnits::CLASS),
    ("moEnergyUnits_c", AngleUnits::CLASS),
    ("moTimeUnits_c", AngleUnits::CLASS),
    ("moFloatNumberUserUnits_c", UserUnits::CLASS),
    ("moSpringConstantUnits_c", UserUnits::CLASS),
    ("moStressUnits_c", UserUnits::CLASS),
    ("moGravityUnits_c", UserUnits::CLASS),
    ("moLinearMotorUnits_c", UserUnits::CLASS),
    ("moRotaryMotorUnits_c", UserUnits::CLASS),
    ("moFrequencyUserUnits_c", UserUnits::CLASS),
];

/// The reader of a described class's fields, or of a class in [`ALIASES`].
pub fn describe(class: &str) -> Option<ReadBody> {
    let class = ALIASES
        .iter()
        .find(|(alias, _)| *alias == class)
        .map_or(class, |(_, base)| base);
    CLASSES.iter().find(|c| c.name == class).map(|c| c.read)
}
