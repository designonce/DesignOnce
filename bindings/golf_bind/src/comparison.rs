/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::ShapeList;
use golf_bind_macro::class;

use crate::api;

/// Which faces, edges and vertices of two parts cover the same geometry, as
/// `before.compare_entities(after)` found it. It holds handles, not the parts: a lookup gives the
/// handles the comparison recorded, which `resolve(part)` follows to later versions.
#[class(wraps = api::EntityMatches)]
impl EntityMatches {
    /// The rigid transform that moved `after` into `before`'s frame for the comparison.
    fn transform(&self) -> api::Location {
        self.transform()
    }

    /// Whether the automatic alignment chose among transforms that fitted equally well.
    fn ambiguous(&self) -> bool {
        self.ambiguous()
    }

    /// Whether every lookup has a certain answer: no geometric evidence was left undecided.
    fn complete(&self) -> bool {
        self.complete()
    }

    /// What kept the comparison from being certain or exact, in order: none where there is
    /// nothing to report.
    fn issues(&self) -> Vec<api::MatchIssue> {
        self.issues().to_vec()
    }

    /// The faces of `after` that share positive area with the given faces of `before`, facing the
    /// same way. The error is `IncompleteMatch` where undecided geometry could change the result.
    fn forward_faces(&self, faces: Vec<api::Face>) -> api::Result<ShapeList<api::Face>> {
        self.forward_faces(&faces)
    }

    /// The edges of `after` that share positive length with the given edges of `before`, in
    /// either direction.
    fn forward_edges(&self, edges: Vec<api::Edge>) -> api::Result<ShapeList<api::Edge>> {
        self.forward_edges(&edges)
    }

    /// The vertices of `after` at the positions of the given vertices of `before`.
    fn forward_vertices(&self, vertices: Vec<api::Vertex>) -> api::Result<ShapeList<api::Vertex>> {
        self.forward_vertices(&vertices)
    }

    /// The faces of `before` that share positive area with the given faces of `after`.
    fn reverse_faces(&self, faces: Vec<api::Face>) -> api::Result<ShapeList<api::Face>> {
        self.reverse_faces(&faces)
    }

    /// The edges of `before` that share positive length with the given edges of `after`.
    fn reverse_edges(&self, edges: Vec<api::Edge>) -> api::Result<ShapeList<api::Edge>> {
        self.reverse_edges(&edges)
    }

    /// The vertices of `before` at the positions of the given vertices of `after`.
    fn reverse_vertices(&self, vertices: Vec<api::Vertex>) -> api::Result<ShapeList<api::Vertex>> {
        self.reverse_vertices(&vertices)
    }

    /// The compared entities of `before` that match nothing in `after`.
    fn unmatched_before(&self) -> api::UnmatchedEntities {
        self.unmatched_before()
    }

    /// The compared entities of `after` that match nothing in `before`.
    fn unmatched_after(&self) -> api::UnmatchedEntities {
        self.unmatched_after()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "EntityMatches(complete={}, ambiguous={}, issues={})",
            self.complete(),
            self.ambiguous(),
            self.issues().len()
        )
    }
}

/// The faces, edges and vertices of one side of a comparison that match nothing on the other,
/// where the search finished. Undecided entities are in the comparison's issues instead.
#[class(wraps = api::UnmatchedEntities)]
impl UnmatchedEntities {
    fn faces(&self) -> ShapeList<api::Face> {
        self.faces.clone()
    }

    fn edges(&self) -> ShapeList<api::Edge> {
        self.edges.clone()
    }

    fn vertices(&self) -> ShapeList<api::Vertex> {
        self.vertices.clone()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "UnmatchedEntities({} faces, {} edges, {} vertices)",
            self.faces.len(),
            self.edges.len(),
            self.vertices.len()
        )
    }
}

/// Something that kept a comparison from being certain or exact, and the entities of the side it
/// names that it affects: none where it concerns the whole comparison.
#[class(wraps = api::MatchIssue)]
impl MatchIssue {
    /// What kind of issue it is, such as `"ambiguous_alignment"` or `"unproven_support"`.
    fn code(&self) -> String {
        self.code.as_str().to_owned()
    }

    fn message(&self) -> String {
        self.message.clone()
    }

    /// The side its entities are on: `"before"`, `"after"` or `"both"`.
    fn side(&self) -> String {
        self.side.as_str().to_owned()
    }

    fn faces(&self) -> ShapeList<api::Face> {
        self.faces.clone()
    }

    fn edges(&self) -> ShapeList<api::Edge> {
        self.edges.clone()
    }

    fn vertices(&self) -> ShapeList<api::Vertex> {
        self.vertices.clone()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "MatchIssue({}, {}: {})",
            self.code.as_str(),
            self.side.as_str(),
            self.message
        )
    }
}
