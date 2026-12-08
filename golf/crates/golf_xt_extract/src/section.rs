/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::IssueKind;
use crate::Options;

/// What a section holds, from its name. The README's section table says how
/// sure each is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionKind {
    /// `Contents/Config-<n>-Partition`: the configuration's Parasolid
    /// partition, then its deltas.
    Partition,
    /// `Contents/Config-<n>-GhostPartition`: a small Parasolid partition.
    GhostPartition,
    /// `Contents/Config-<n>-ResolvedFeatures`: the feature tree, as tagged
    /// records, with bodies some features keep as XT.
    ResolvedFeatures,
    /// `Contents/Config-<n>`: the configuration's part object (`moPart_c`):
    /// units, materials, reference geometry, relations, and in older files
    /// feature bodies as XT.
    Configuration,
    /// `Contents/Config-<n>-LWDATA`: lightweight data (planes, materials).
    LightweightData,
    /// `Contents/Config-<n>-MatesList`: an assembly's mates.
    MatesList,
    /// A stream under `Config-<n>-FeatureBodies/`: bodies kept as XT.
    FeatureBodies,
    /// Solid Edge's `PARASOLID/STREAM<n>.P_B`, `.D_B` or `.X_B`: the model as
    /// a partition and its deltas, or as one part.
    SolidEdgeModel,
    /// Solid Edge's `PARASOLID/SKETCH.P_B`: the sketches as a partition.
    SolidEdgeSketch,
    /// `Contents/CMgr`: the configuration manager, with custom properties.
    ConfigurationManager,
    /// `Contents/CMgrHdr2`: each configuration's name, id and active flag.
    ConfigurationHeaders,
    /// `Contents/CnfgObjs`: per-configuration objects.
    ConfigurationObjects,
    /// `Contents/Definition`: document settings (line styles, journal).
    Definition,
    /// `Contents/DisplayLists`: tessellation kept for display.
    DisplayLists,
    /// `Header2`: the document header and the log of created and modified
    /// items.
    Header,
    /// `_MO_VERSION_<n>/History`: the versions the file was saved in.
    VersionHistory,
    /// `_MO_VERSION_<n>/Biography`: save history with paths and templates.
    Biography,
    /// `SWIFT/Config<n>-Schema<m>`: annotation and tolerance data that refers
    /// to faces and edges.
    Annotations,
    /// `ThirdPtyStore/VisualStates`: display states (colours per face).
    DisplayStates,
    /// `swXmlContents/KeyWords`: XML listing each feature's id, name, type and
    /// dimension values.
    FeatureList,
    /// `swXmlContents/Features`: XML listing the configurations and which was
    /// last active.
    ConfigurationList,
    /// Another `swXmlContents/` XML stream (tables, materials, components).
    Xml,
    /// Document and custom properties: `docProps/`, the OLE property sets,
    /// `Config-<n>-Properties`.
    Properties,
    /// Preview and model view images (PNG, BMP).
    Image,
    /// Add-in data under `ThirdPty/` or `ThirdPtyStore/`.
    ThirdParty,
    /// `[Content_Types].xml` and `_rels/.rels`.
    Package,
    /// Small stamps: `ModelStamps`, `_DL_VERSION_<n>/DLUpdateStamp`.
    Stamp,
    /// Any other name.
    Other,
}

impl SectionKind {
    pub(crate) fn of(name: &str) -> SectionKind {
        let leaf = name.rsplit('/').next().unwrap_or(name);
        let in_contents = name.starts_with("Contents/");
        let config_suffix = configuration_suffix(leaf);
        match (in_contents, config_suffix) {
            (true, Some("")) => return SectionKind::Configuration,
            (true, Some("-Partition")) => return SectionKind::Partition,
            (true, Some("-GhostPartition")) => return SectionKind::GhostPartition,
            (true, Some("-ResolvedFeatures")) => return SectionKind::ResolvedFeatures,
            (true, Some("-LWDATA")) => return SectionKind::LightweightData,
            (true, Some("-MatesList")) => return SectionKind::MatesList,
            (false, Some("-Properties" | "-Properties.xml")) => return SectionKind::Properties,
            (false, Some("-Preview" | "-PreviewPNG")) => return SectionKind::Image,
            _ => {}
        }
        let first = name.split('/').next().unwrap_or(name);
        if configuration_suffix(first) == Some("-FeatureBodies") {
            return SectionKind::FeatureBodies;
        }
        match name {
            "Contents/CMgr" => SectionKind::ConfigurationManager,
            "Contents/CMgrHdr2" | "Contents/CMgrHdr" => SectionKind::ConfigurationHeaders,
            "Contents/CnfgObjs" => SectionKind::ConfigurationObjects,
            "Contents/Definition" => SectionKind::Definition,
            "Contents/DisplayLists" => SectionKind::DisplayLists,
            "Header2" | "Header" => SectionKind::Header,
            "swXmlContents/KeyWords" => SectionKind::FeatureList,
            "swXmlContents/Features" => SectionKind::ConfigurationList,
            "Preview" | "PreviewPNG" => SectionKind::Image,
            "ModelStamps" => SectionKind::Stamp,
            "[Content_Types].xml" | "_rels/.rels" => SectionKind::Package,
            "\u{5}SummaryInformation"
            | "\u{5}DocumentSummaryInformation"
            | "ISolidWorksInformation" => SectionKind::Properties,
            _ if name.starts_with("_MO_VERSION_") && leaf == "History" => {
                SectionKind::VersionHistory
            }
            _ if name.starts_with("_MO_VERSION_") && leaf == "Biography" => SectionKind::Biography,
            _ if name.starts_with("_DL_VERSION_") => SectionKind::Stamp,
            _ if name.starts_with("SWIFT/") => SectionKind::Annotations,
            _ if name.starts_with("ThirdPtyStore/VisualStates") => SectionKind::DisplayStates,
            _ if name.starts_with("ThirdPty/") || name.starts_with("ThirdPtyStore/") => {
                SectionKind::ThirdParty
            }
            _ if name.starts_with("swXmlContents/") => SectionKind::Xml,
            _ if name.starts_with("docProps/") => SectionKind::Properties,
            _ if name.starts_with("ModelBasedImages/") => SectionKind::Image,
            _ if name.starts_with("PARASOLID/STREAM") => SectionKind::SolidEdgeModel,
            _ if name.starts_with("PARASOLID/SKETCH") => SectionKind::SolidEdgeSketch,
            _ => SectionKind::Other,
        }
    }
}

/// For a leaf name `Config-<digits><rest>`, returns `<rest>`.
fn configuration_suffix(leaf: &str) -> Option<&str> {
    let rest = leaf.strip_prefix("Config-")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0).then(|| &rest[digits..])
}

/// The configuration id in a name: `<n>` in a path component `Config-<n>` or
/// `Config-<n>-...`, or `Config<n>-...` under `SWIFT/`.
pub(crate) fn configuration_id(name: &str) -> Option<u32> {
    let swift = name.starts_with("SWIFT/");
    name.split('/').find_map(|component| {
        let rest = component
            .strip_prefix("Config-")
            .or_else(|| swift.then(|| component.strip_prefix("Config")).flatten())?;
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let after = &rest[digits..];
        if digits == 0 || !(after.is_empty() || after.starts_with('-')) {
            return None;
        }
        rest[..digits].parse().ok()
    })
}

/// Tracks the decompressed bytes kept for one file against the limits.
pub(crate) struct Budget {
    max_stream: u64,
    remaining: u64,
}

impl Budget {
    pub(crate) fn new(options: &Options) -> Budget {
        Budget {
            max_stream: options.max_stream_bytes as u64,
            remaining: options.max_total_bytes as u64,
        }
    }

    /// Reserves `size` bytes, or says which limit it is over.
    pub(crate) fn reserve(&mut self, size: u64) -> Result<usize, IssueKind> {
        let over = IssueKind::OverLimit { size };
        let fits = size <= self.max_stream && size <= self.remaining;
        let size_usize = usize::try_from(size).map_err(|_| over.clone())?;
        if !fits {
            return Err(over);
        }
        self.remaining -= size;
        Ok(size_usize)
    }

    /// The most one stream may still reserve.
    pub(crate) fn largest(&self) -> u64 {
        self.max_stream.min(self.remaining)
    }

    /// Gives back a reservation that was not used.
    pub(crate) fn release(&mut self, size: usize) {
        self.remaining = self.remaining.saturating_add(size as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_give_kinds_and_configurations() {
        let cases = [
            (
                "Contents/Config-0-Partition",
                SectionKind::Partition,
                Some(0),
            ),
            (
                "Contents/Config-809-GhostPartition",
                SectionKind::GhostPartition,
                Some(809),
            ),
            ("Contents/Config-2", SectionKind::Configuration, Some(2)),
            (
                "Contents/Config-0-ResolvedFeatures",
                SectionKind::ResolvedFeatures,
                Some(0),
            ),
            ("Contents/CMgr", SectionKind::ConfigurationManager, None),
            ("SWIFT/Config0-Schema1", SectionKind::Annotations, Some(0)),
            ("Config-2-PreviewPNG", SectionKind::Image, Some(2)),
            (
                "docProps/Config-0-Properties.xml",
                SectionKind::Properties,
                Some(0),
            ),
            (
                "_MO_VERSION_9000/History",
                SectionKind::VersionHistory,
                None,
            ),
            ("swXmlContents/KeyWords", SectionKind::FeatureList, None),
            ("Contents/Configuration", SectionKind::Other, None),
            ("PARASOLID/STREAM0.P_B", SectionKind::SolidEdgeModel, None),
            (
                "Config-0-FeatureBodies/LocalBodies",
                SectionKind::FeatureBodies,
                Some(0),
            ),
        ];
        for (name, kind, configuration) in cases {
            assert_eq!(
                (SectionKind::of(name), configuration_id(name)),
                (kind, configuration),
                "{name}"
            );
        }
    }
}
