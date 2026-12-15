/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The validation report: part checks, shells, mesh defects and structure. It stops at the first
//! layer that fails other than the mesh's, whose findings warn and leave the part valid.

use golf::modelling_api::EntityId;
use golf::modelling_api::IssueKind;
use golf::modelling_api::Location;
use golf::modelling_api::Mesh;
use golf::modelling_api::MeshIssueKind;
use golf::modelling_api::ModelError;
use golf::modelling_api::Part;
use serde::Serialize;
use serde::Serializer;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    /// The records of the part agree.
    Part,
    /// Each edge of a solid is used by two faces.
    Shells,
    /// The mesh of the faces is a closed surface. Its findings warn and leave the part valid.
    Mesh,
    /// The solids and sheets are those expected.
    Structure,
}

/// What kind of thing is wrong. It is written as the name of its kind, such as `VertexOff`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindingKind {
    /// One of the part's own checks.
    Part(IssueKind),
    /// An edge used by fewer than two faces.
    FreeEdge,
    /// An edge used by more than two faces.
    NonManifoldEdge,
    /// The part could not be meshed.
    NotMeshed,
    /// A defect of the mesh.
    Mesh(MeshIssueKind),
    /// Not the solids expected.
    Solids,
    /// Not the sheets expected.
    Sheets,
}

impl FindingKind {
    fn name(self) -> String {
        match self {
            FindingKind::Part(kind) => format!("{kind:?}"),
            FindingKind::Mesh(kind) => format!("{kind:?}"),
            other => format!("{other:?}"),
        }
    }
}

impl Serialize for FindingKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.name())
    }
}

/// One thing wrong, with the entities it is about and where it is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub kind: FindingKind,
    pub message: String,
    pub entities: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 3]>,
    /// An edge's start and end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<[[f64; 3]; 2]>,
}

impl Layer {
    fn makes_invalid(self) -> bool {
        self != Layer::Mesh
    }
}

/// The most findings of one kind a layer lists.
const LISTED: usize = 10;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LayerReport {
    pub layer: Layer,
    pub passed: bool,
    /// How many findings of each kind there are.
    #[serde(serialize_with = "kind_counts")]
    pub kinds: Vec<(FindingKind, usize)>,
    /// The first [`LISTED`] findings of each kind.
    pub findings: Vec<Finding>,
    /// How many findings are counted in `kinds` but not listed.
    #[serde(skip_serializing_if = "is_zero")]
    pub unlisted: usize,
}

impl LayerReport {
    fn new(layer: Layer, all: Vec<Finding>) -> Self {
        let total = all.len();
        let mut kinds = Vec::<(FindingKind, usize)>::new();
        let mut findings = Vec::new();
        for finding in all {
            let seen = match kinds.iter().position(|(k, _)| *k == finding.kind) {
                Some(i) => i,
                None => {
                    kinds.push((finding.kind, 0));
                    kinds.len() - 1
                }
            };
            kinds[seen].1 += 1;
            if kinds[seen].1 <= LISTED {
                findings.push(finding);
            }
        }
        LayerReport {
            layer,
            passed: total == 0,
            kinds,
            unlisted: total - findings.len(),
            findings,
        }
    }

    /// The counts of `kinds`, such as `1 FaceNotMeshed, 4 Side`.
    fn counted(&self) -> String {
        self.kinds
            .iter()
            .map(|(kind, n)| format!("{n} {}", kind.name()))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn kind_counts<S: Serializer>(kinds: &[(FindingKind, usize)], s: S) -> Result<S::Ok, S::Error> {
    s.collect_map(kinds.iter().map(|(k, n)| (k, n)))
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    /// Whether every layer passed but the mesh's, whose findings only warn.
    pub valid: bool,
    /// The first layer that failed, other than the mesh's; the layers after it were not checked.
    pub failed: Option<Layer>,
    pub layers: Vec<LayerReport>,
    /// What to try, for the layer that failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// What the mesh layer's findings mean and what to try, where it has any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// The solids, sheets, wireframes, faces, edges and vertices counted.
    pub counts: Counts,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Counts {
    pub solids: usize,
    pub sheets: usize,
    pub wireframes: usize,
    pub faces: usize,
    pub edges: usize,
    pub vertices: usize,
}

/// The numbers of solids and sheets a script said a part has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Expected {
    pub solids: Option<usize>,
    pub sheets: Option<usize>,
}

/// The report for a part, with its mesh (or why it could not be meshed) and the numbers of solids
/// and sheets the script said to expect.
pub(crate) fn report(
    part: &Part,
    at: Location,
    mesh: Result<&Mesh, &ModelError>,
    expected: Expected,
) -> Report {
    let counts = Counts {
        solids: part.num_solids(),
        sheets: part.num_sheets(),
        wireframes: part.num_wireframes(),
        faces: part.faces().len(),
        edges: part.edges().len(),
        vertices: part.vertices().len(),
    };
    let (issues, unchecked) = part.validate_with_warnings();
    let checks: [(Layer, &dyn Fn() -> Vec<Finding>); 4] = [
        (Layer::Part, &|| records(&issues)),
        (Layer::Shells, &|| shells(part, at)),
        (Layer::Mesh, &|| mesh_findings(mesh)),
        (Layer::Structure, &|| structure(&counts, expected)),
    ];
    let mut layers = Vec::new();
    for (layer, check) in checks {
        let report = LayerReport::new(layer, check());
        let stop = !report.passed && layer.makes_invalid();
        layers.push(report);
        if stop {
            break;
        }
    }
    let failed = layers.iter().find(|l| !l.passed && l.layer.makes_invalid());
    let fix = failed.map(|l| fix(l, &counts, expected));
    let mut warning = layers
        .iter()
        .find(|l| !l.passed && !l.layer.makes_invalid())
        .map(|l| mesh_advice(l, failed.is_none()));
    for text in unchecked {
        let message = warning.get_or_insert_with(String::new);
        if !message.is_empty() {
            message.push(' ');
        }
        message.push_str(&text);
    }
    Report {
        valid: failed.is_none(),
        failed: failed.map(|l| l.layer),
        layers,
        fix,
        warning,
        counts,
    }
}

/// The part's own checks, apart from edges not used twice, which the shells layer reports with
/// their positions.
fn records(issues: &[golf::modelling_api::Issue]) -> Vec<Finding> {
    issues
        .iter()
        .filter(|i| i.kind != IssueKind::EdgeUses)
        .map(|i| Finding {
            kind: FindingKind::Part(i.kind),
            message: i.message.clone(),
            entities: i
                .debug_record_keys
                .iter()
                .map(ToString::to_string)
                .collect(),
            position: None,
            ends: None,
        })
        .collect()
}

/// The edges of solids used other than twice. A sheet's free edges and a wireframe's edges are
/// left out.
fn shells(part: &Part, at: Location) -> Vec<Finding> {
    let kernel = part.part();
    let open = kernel
        .sheets()
        .map(|(_, sheet)| sheet.shell)
        .chain(kernel.wireframes().map(|(_, wireframe)| wireframe.shell))
        .filter_map(|shell| kernel.shell_record(shell).ok())
        .flat_map(|shell| shell.edge_keys().map(EntityId::from).collect::<Vec<_>>())
        .collect::<std::collections::HashSet<_>>();
    part.edges()
        .iter()
        .filter(|edge| !open.contains(&edge.id()))
        .filter_map(|edge| {
            // Uses, not faces: a seam is used twice by one face.
            let (kind, mut message) = match edge.uses(part) {
                Ok(2) => return None,
                Ok(n @ (0 | 1)) => (
                    FindingKind::FreeEdge,
                    format!(
                        "{} is used {n} times by the faces, so the part is open there",
                        edge.id()
                    ),
                ),
                Ok(n) => (
                    FindingKind::NonManifoldEdge,
                    format!("{} is used {n} times by the faces, not twice", edge.id()),
                ),
                Err(e) => (
                    FindingKind::FreeEdge,
                    format!("{}: its uses could not be counted: {e}", edge.id()),
                ),
            };
            let faces = edge.faces(part).unwrap_or_else(|e| {
                message.push_str(&format!("; its faces could not be listed: {e}"));
                Default::default()
            });
            Some(Finding {
                kind,
                message,
                entities: std::iter::once(edge.id())
                    .chain(faces.ids())
                    .map(|id| id.to_string())
                    .collect(),
                position: None,
                ends: edge
                    .ends(part)
                    .ok()
                    .map(|[a, b]| [at.point(a).to_array(), at.point(b).to_array()]),
            })
        })
        .collect()
}

fn mesh_findings(mesh: Result<&Mesh, &ModelError>) -> Vec<Finding> {
    match mesh {
        Err(e) => vec![Finding {
            kind: FindingKind::NotMeshed,
            message: e.to_string(),
            entities: e
                .debug_record_keys
                .iter()
                .map(ToString::to_string)
                .collect(),
            position: None,
            ends: None,
        }],
        Ok(mesh) => mesh
            .issues
            .iter()
            .map(|i| Finding {
                kind: FindingKind::Mesh(i.kind),
                message: i.message.clone(),
                entities: i
                    .debug_face_keys
                    .iter()
                    .chain(&i.debug_edge_keys)
                    .map(ToString::to_string)
                    .collect(),
                position: i.position.map(|p| p.to_array()),
                ends: None,
            })
            .collect(),
    }
}

fn structure(counts: &Counts, expected: Expected) -> Vec<Finding> {
    let finding = |kind, message: String| Finding {
        kind,
        message,
        entities: Vec::new(),
        position: None,
        ends: None,
    };
    let anything = counts.solids + counts.sheets + counts.wireframes > 0;
    let mut findings = match (counts.solids, expected.solids) {
        (0, None) if !anything => {
            vec![finding(
                FindingKind::Solids,
                "the part has no solid".to_owned(),
            )]
        }
        (n, Some(wanted)) if n != wanted => vec![finding(
            FindingKind::Solids,
            format!("the part has {n} solids, where the script expected {wanted}"),
        )],
        _ => Vec::new(),
    };
    if let Some(wanted) = expected.sheets
        && counts.sheets != wanted
    {
        findings.push(finding(
            FindingKind::Sheets,
            format!(
                "the part has {} sheets, where the script expected {wanted}",
                counts.sheets
            ),
        ));
    }
    findings
}

/// What to try for the first finding of the layer that failed.
fn fix(layer: &LayerReport, counts: &Counts, expected: Expected) -> String {
    let non_manifold = layer
        .findings
        .iter()
        .any(|f| f.kind == FindingKind::NonManifoldEdge);
    let kind = match layer.layer {
        Layer::Shells if non_manifold => Some(FindingKind::NonManifoldEdge),
        _ => layer.findings.first().map(|f| f.kind),
    };
    match (layer.layer, kind) {
        (Layer::Part, Some(FindingKind::Part(IssueKind::VertexOff))) => {
            "An edge's curve ends away from its vertex. This often comes \
            from Booleans between faces that touch or are tangent: change a size or position so \
            the solids overlap clearly or stay apart."
                .to_owned()
        }
        (Layer::Part, Some(FindingKind::Part(IssueKind::Flipped))) => {
            "Faces either side of an edge face opposite ways. Check that \
            sketches are closed and do not cross themselves, and that mirrored parts are fused, \
            not copied over each other."
                .to_owned()
        }
        (Layer::Part, _) => "The kernel made records that disagree. Try another order of \
            operations, such as filleting before a cut, or Booleans in another order, and report \
            the script if it persists."
            .to_owned(),
        (Layer::Shells, Some(FindingKind::NonManifoldEdge)) => {
            "Edges are shared by more than two faces: two \
            solids touch along an edge or face. Make them overlap before fusing, or show them as \
            separate parts."
                .to_owned()
        }
        (Layer::Shells, _) => "The part is open at these edges: an operation left a gap. Check \
            that cutting and fusing tools overlap the part rather than touch it, and that fillets \
            and chamfers fit the faces next to them."
            .to_owned(),
        (Layer::Mesh, _) => mesh_advice(layer, false),
        (Layer::Structure, Some(FindingKind::Sheets)) => format!(
            "The part has {} sheets, not {}: check which faces the operations kept, and \
             that a surface meant to be closed into a solid was closed.",
            counts.sheets,
            expected.sheets.unwrap_or_default()
        ),
        (Layer::Structure, _) => match (counts.solids, expected.solids) {
            (0, None) => "The part has no solid. Check that sketches are closed before extruding \
                and that cuts do not remove everything."
                .to_owned(),
            (n, Some(expected)) if n > expected => format!(
                "The part has {n} solids, not {expected}: solids that should be one do not \
                 overlap, or a cut split the part. Check the positions of the pieces fused."
            ),
            (n, _) => format!(
                "The part has {n} solids, fewer than expected: pieces meant to be separate \
                 overlap and were fused. Show them as separate parts."
            ),
        },
    }
}

/// What the mesh layer's findings mean, that the part is still valid where it is, and what to try.
fn mesh_advice(layer: &LayerReport, valid: bool) -> String {
    let left_out = layer.kinds.iter().any(|(kind, _)| {
        matches!(
            kind,
            FindingKind::NotMeshed
                | FindingKind::Mesh(MeshIssueKind::FaceNotMeshed | MeshIssueKind::PointNotJoined)
        )
    });
    let counted = layer.counted();
    let (limit, still) = match valid {
        true => (
            "The part is still valid: this is a limit",
            " The part is still valid.",
        ),
        false => ("This is a limit", ""),
    };
    match left_out {
        true => format!(
            "golf could not mesh all of this part ({counted}). {limit} of golf's mesher, not a \
             fault in the model. Images show the faces that meshed, with gaps where faces or \
             points are missing. STL export needs a closed mesh and refuses the part; STEP and \
             GLB are written. Run validate with another chord to try again, and render with \
             highlight set to the faces named to see where."
        ),
        false => format!(
            "The mesh of the faces is not a closed surface near the positions given \
             ({counted}).{still} STL export needs a closed mesh and refuses the part; STEP and GLB \
             are written. Run validate with a smaller chord; if it persists, look at those faces \
             with render and highlight."
        ),
    }
}

#[cfg(test)]
mod tests {
    use golf::modelling_api::MeshIssue;
    use golf::modelling_api::MeshIssueKind;

    use super::*;

    fn cuboid() -> Part {
        Part::cuboid(1., 2., 3., None).expect("a box of positive sizes")
    }

    #[test]
    fn a_mesh_defect_fails_the_mesh_layer_and_warns_but_leaves_the_part_valid() {
        let part = cuboid();
        let mut mesh = part.mesh(0.01, 15.).expect("a box meshes");
        mesh.issues.push(MeshIssue {
            debug_face_keys: vec![],
            debug_edge_keys: vec![],
            kind: MeshIssueKind::Side,
            message: "a side is used 2 times one way and 2 times the other".to_owned(),
            position: Some(golf::modelling_api::Point3::new(0.5, 0., 0.)),
            faces: Vec::new(),
            edges: Vec::new(),
        });
        let report = report(&part, Location::IDENTITY, Ok(&mesh), Expected::default());
        assert!(report.valid);
        assert_eq!(report.failed, None);
        assert_eq!(report.fix, None);
        assert_eq!(
            report.layers.iter().map(|l| l.passed).collect::<Vec<_>>(),
            vec![true, true, false, true]
        );
        assert_eq!(report.layers[2].findings[0].position, Some([0.5, 0., 0.]));
        assert_eq!(
            report.layers[2].kinds,
            vec![(FindingKind::Mesh(MeshIssueKind::Side), 1)]
        );
        assert_eq!(
            report.warning.as_deref(),
            Some(
                "The mesh of the faces is not a closed surface near the positions given (1 \
                 Side). The part is still valid. STL export needs a closed mesh and refuses the \
                 part; STEP and GLB are written. Run validate with a smaller chord; if it \
                 persists, look at those faces with render and highlight."
            )
        );
    }

    #[test]
    fn a_part_that_could_not_be_meshed_warns_that_golf_could_not_mesh_it() {
        let part = cuboid();
        let error = ModelError::new(
            golf::modelling_api::ErrorKind::Failed,
            "mesh",
            "a face has no width",
        );
        let report = report(&part, Location::IDENTITY, Err(&error), Expected::default());
        assert!(report.valid);
        assert_eq!(report.layers[2].findings[0].kind, FindingKind::NotMeshed);
        assert_eq!(
            report.warning.as_deref(),
            Some(
                "golf could not mesh all of this part (1 NotMeshed). The part is still valid: \
                 this is a limit of golf's mesher, not a fault in the model. Images show the \
                 faces that meshed, with gaps where faces or points are missing. STL export needs \
                 a closed mesh and refuses the part; STEP and GLB are written. Run validate with \
                 another chord to try again, and render with highlight set to the faces named to \
                 see where."
            )
        );
    }

    #[test]
    fn the_mesh_advice_says_the_part_is_still_valid_only_where_it_is() {
        let part = cuboid();
        let mut mesh = part.mesh(0.01, 15.).expect("a box meshes");
        mesh.issues.push(MeshIssue {
            debug_face_keys: vec![],
            debug_edge_keys: vec![],
            kind: MeshIssueKind::FaceNotMeshed,
            message: String::new(),
            position: None,
            faces: Vec::new(),
            edges: Vec::new(),
        });
        let advice = |solids| {
            let report = report(
                &part,
                Location::IDENTITY,
                Ok(&mesh),
                Expected {
                    solids,
                    sheets: None,
                },
            );
            (report.valid, report.warning)
        };
        let warning = |limit: &str| {
            format!(
                "golf could not mesh all of this part (1 FaceNotMeshed). {limit} of golf's \
                 mesher, not a fault in the model. Images show the faces that meshed, with gaps \
                 where faces or points are missing. STL export needs a closed mesh and refuses \
                 the part; STEP and GLB are written. Run validate with another chord to try \
                 again, and render with highlight set to the faces named to see where."
            )
        };
        assert_eq!(
            advice(None),
            (
                true,
                Some(warning("The part is still valid: this is a limit"))
            )
        );
        // A part of one solid where the script expected two fails the structure layer.
        assert_eq!(advice(Some(2)), (false, Some(warning("This is a limit"))));
    }

    #[test]
    fn a_layer_counts_each_kind_and_lists_the_first_of_each() {
        let finding = |kind, n: usize| Finding {
            kind,
            message: format!("{n}"),
            entities: Vec::new(),
            position: None,
            ends: None,
        };
        let side = FindingKind::Mesh(MeshIssueKind::Side);
        let fans = FindingKind::Mesh(MeshIssueKind::Fans);
        let all = (0..LISTED + 2)
            .map(|n| finding(side, n))
            .chain([finding(fans, 0)])
            .collect::<Vec<_>>();
        let layer = LayerReport::new(Layer::Mesh, all.clone());
        assert_eq!(layer.kinds, vec![(side, LISTED + 2), (fans, 1)]);
        let mut listed = all[..LISTED].to_vec();
        listed.push(all[LISTED + 2].clone());
        assert_eq!(layer.findings, listed);
        assert_eq!(layer.unlisted, 2);
        assert_eq!(
            serde_json::to_value(&layer).expect("a layer writes as JSON")["kinds"],
            serde_json::json!({"Side": LISTED + 2, "Fans": 1})
        );
    }

    #[test]
    fn vertices_off_and_flipped_faces_have_their_own_fixes_and_the_other_part_issues_one() {
        let counts = Counts {
            solids: 1,
            sheets: 0,
            wireframes: 0,
            faces: 6,
            edges: 12,
            vertices: 8,
        };
        let fix_for = |kind: IssueKind| {
            let layer = LayerReport::new(
                Layer::Part,
                vec![Finding {
                    kind: FindingKind::Part(kind),
                    message: String::new(),
                    entities: Vec::new(),
                    position: None,
                    ends: None,
                }],
            );
            fix(&layer, &counts, Expected::default())
        };
        let general = fix_for(IssueKind::MissingVertex);
        assert!(
            general.starts_with("The kernel made records that disagree."),
            "{general}"
        );
        assert!(
            fix_for(IssueKind::VertexOff).starts_with("An edge's curve ends away from its vertex.")
        );
        assert!(
            fix_for(IssueKind::Flipped)
                .starts_with("Faces either side of an edge face opposite ways.")
        );
        let others = [
            IssueKind::MissingEdge,
            IssueKind::MissingFace,
            IssueKind::EdgeRange,
            IssueKind::OpenLoop,
            IssueKind::EdgeIndex,
        ];
        assert_eq!(others.map(fix_for), others.map(|_| general.clone()));
    }

    #[test]
    fn a_kind_is_written_as_its_name() {
        let kinds = [
            FindingKind::Part(IssueKind::VertexOff),
            FindingKind::FreeEdge,
            FindingKind::Mesh(MeshIssueKind::Side),
            FindingKind::Solids,
        ];
        assert_eq!(
            serde_json::to_value(kinds).expect("kinds write as JSON"),
            serde_json::json!(["VertexOff", "FreeEdge", "Side", "Solids"])
        );
    }
}
