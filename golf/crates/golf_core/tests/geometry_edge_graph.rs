/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Edges joined at the vertices they share, by ids alone, and points joined into vertices within
//! a tolerance.

use golf_core::geometry::edge_graph::EdgeGraph;
use golf_core::geometry::edge_graph::EdgeRun;
use golf_core::geometry::edge_graph::end_vertices;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

fn run<E>(edges: Vec<(E, bool)>, closed: bool) -> EdgeRun<E> {
    EdgeRun { edges, closed }
}

#[test]
fn a_loop_given_shuffled_and_reversed_is_one_closed_run_from_its_lowest_edge() {
    // The square a, b, c, d: edges 'p' = ab, 'q' = cb, 'r' = cd, 's' = ad.
    let graph = EdgeGraph::new([
        ('r', ['c', 'd']),
        ('q', ['c', 'b']),
        ('s', ['a', 'd']),
        ('p', ['a', 'b']),
    ]);
    assert_eq!(
        graph.chains(),
        [run(
            vec![('p', false), ('q', true), ('r', false), ('s', true)],
            true
        )]
    );
}

#[test]
fn an_open_run_runs_its_lowest_edge_forwards_from_one_free_end_to_the_other() {
    let graph = EdgeGraph::new([(1, [20, 10]), (0, [20, 30]), (2, [40, 30])]);
    assert_eq!(
        graph.chains(),
        [run(vec![(1, true), (0, false), (2, true)], false)]
    );
}

#[test]
fn a_lone_edge_is_an_open_run_of_one() {
    let graph = EdgeGraph::new([("e", [0, 1])]);
    assert_eq!(graph.chains(), [run(vec![("e", false)], false)]);
}

#[test]
fn an_edge_that_starts_and_ends_at_one_vertex_is_closed_alone_and_open_at_a_branch() {
    assert_eq!(
        EdgeGraph::new([(0, [7, 7])]).chains(),
        [run(vec![(0, false)], true)]
    );
    // With another edge at its vertex, three ends meet there.
    assert_eq!(
        EdgeGraph::new([(0, [7, 7]), (1, [7, 8])]).chains(),
        [run(vec![(0, false)], false), run(vec![(1, false)], false)]
    );
}

#[test]
fn runs_end_where_three_edges_meet() {
    let graph = EdgeGraph::new([(0, [0, 1]), (1, [2, 0]), (2, [0, 3]), (3, [3, 4])]);
    assert_eq!(
        graph.chains(),
        [
            run(vec![(0, false)], false),
            run(vec![(1, false)], false),
            run(vec![(2, false), (3, false)], false),
        ]
    );
}

#[test]
fn a_loop_through_a_vertex_other_edges_meet_is_open() {
    // Two loops through vertex 0: four ends meet there, so neither closes.
    let graph = EdgeGraph::new([(0, [0, 1]), (1, [1, 0]), (2, [0, 2]), (3, [2, 0])]);
    assert_eq!(
        graph.chains(),
        [
            run(vec![(0, false), (1, false)], false),
            run(vec![(2, false), (3, false)], false),
        ]
    );
}

#[test]
fn chains_among_counts_every_edge_at_a_vertex() {
    // Edge 2 is left out, but its end still makes three meet at vertex 1.
    let graph = EdgeGraph::new([(0, [0, 1]), (1, [1, 2]), (2, [1, 3])]);
    assert_eq!(
        graph.chains_among(|e| e != 2),
        [run(vec![(0, false)], false), run(vec![(1, false)], false)]
    );
}

#[test]
fn connected_sets_are_in_the_order_of_their_lowest_edges_each_in_id_order() {
    // 4 and 0 meet at 'a' and 0 and 3 at 'b'; 1 and 2 meet at 'x'; 5 is alone.
    let graph = EdgeGraph::new([
        (3, ['b', 'c']),
        (4, ['d', 'a']),
        (2, ['x', 'y']),
        (0, ['a', 'b']),
        (5, ['z', 'z']),
        (1, ['w', 'x']),
    ]);
    assert_eq!(graph.connected(), [vec![0, 3, 4], vec![1, 2], vec![5]]);
}

#[test]
fn an_id_given_twice_is_two_edges_in_one_connected_set() {
    let graph = EdgeGraph::new([(7, [0, 1]), (7, [1, 2]), (8, [5, 6])]);
    assert_eq!(graph.connected(), [vec![7, 7], vec![8]]);
}

#[test]
fn loops_follow_each_edge_with_the_lowest_one_starting_where_it_ends() {
    // Two triangles through vertex 0: from edge 0 the lowest edge leaving 1 is 2, then 3 back to
    // 0, which closes the first loop although edges 1 and 4 also leave 0.
    let graph = EdgeGraph::new([
        (0, [0, 1]),
        (1, [0, 2]),
        (2, [1, 3]),
        (3, [3, 0]),
        (4, [0, 4]),
        (5, [2, 0]),
        (6, [4, 0]),
        (7, [9, 9]),
    ]);
    assert_eq!(
        graph.loops(),
        Some(vec![vec![0, 2, 3], vec![1, 5], vec![4, 6], vec![7]])
    );
}

#[test]
fn loops_take_edges_as_they_run_and_are_none_where_one_does_not_close() {
    // 0 runs 0 to 1, and 1 also runs 0 to 1, so nothing leaves 1.
    assert_eq!(EdgeGraph::new([(0, [0, 1]), (1, [0, 1])]).loops(), None);
    assert_eq!(EdgeGraph::new([(0, [0, 1]), (1, [1, 2])]).loops(), None);
    assert_eq!(
        EdgeGraph::new([(0, [0, 1]), (1, [1, 0])]).loops(),
        Some(vec![vec![0, 1]])
    );
}

#[test]
fn points_share_a_vertex_within_the_tolerance_directly_or_through_others() {
    let tolerance = 0.25;
    for origin in [Point3::ZERO, Vector3::splat(1e6)] {
        let rounding = rounding::of(rounding::size_of([origin + Vector3::splat(2.)]));
        let x = |d: f64| origin + Vector3::new(d, 0., 0.);
        // 0, 1 and 2 are each within the tolerance of the next; 3 is just past it from 2.
        let points = [
            x(0.),
            x(tolerance - rounding),
            x(2. * (tolerance - rounding)),
            x(3. * tolerance),
        ];
        assert_eq!(end_vertices(&points, tolerance), [0, 0, 0, 1]);
    }
    let points = [
        Point2::new(1., 1.),
        Point2::new(0., 0.),
        Point2::new(1., 1.),
    ];
    assert_eq!(end_vertices(&points, 1e-9), [0, 1, 0]);
}
