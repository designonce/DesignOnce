/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md.

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Vector1;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

/// Unit squares along the diagonal, the `i`th from `(i, i)`.
fn diagonal(count: usize) -> Vec<Aabb<Vector2>> {
    (0..count)
        .map(|i| {
            let at = i as f64;
            Aabb {
                min: Point2::new(at, at),
                max: Point2::new(at + 1., at + 1.),
            }
        })
        .collect()
}

#[test]
fn overlapping_finds_exactly_the_boxes_a_query_meets() {
    let bvh = Bvh::new(&diagonal(100));
    let query = Aabb {
        min: Point2::new(10.5, 10.5),
        max: Point2::new(12.5, 12.5),
    };
    let mut found = Vec::new();
    bvh.overlapping(&query, |item| found.push(item));
    found.sort();
    assert_eq!(found, vec![10, 11, 12]);
}

#[test]
fn pairs_finds_every_box_and_item_that_overlap() {
    let boxes = diagonal(50);
    // The same squares moved half a unit along x: each meets its own and the next.
    let moved = Bvh::new(
        &diagonal(50)
            .into_iter()
            .map(|aabb| Aabb {
                min: aabb.min + Vector2::new(0.5, 0.),
                max: aabb.max + Vector2::new(0.5, 0.),
            })
            .collect::<Vec<_>>(),
    );
    let mut pairs = Vec::new();
    moved.pairs(&boxes, |i, j| pairs.push((i, j)));
    pairs.sort();
    // Every pair a brute-force check over all pairs finds.
    let expected = (0..boxes.len())
        .flat_map(|i| (0..moved.len()).map(move |j| (i, j)))
        .filter(|&(i, j)| boxes[i].overlaps(&moved.aabb(j)))
        .collect::<Vec<_>>();
    // Square i meets square i of the moved set, and square i - 1, which touches it along y.
    assert_eq!(pairs.len(), 99);
    assert_eq!(pairs, expected);
}

/// A box over the whole plane, an empty box and the unit square at `(5, 5)`.
fn infinite_empty_and_unit() -> Vec<Aabb<Vector2>> {
    vec![
        Aabb {
            min: Point2::splat(f64::NEG_INFINITY),
            max: Point2::splat(f64::INFINITY),
        },
        Aabb::around(std::iter::empty()),
        Aabb {
            min: Point2::new(5., 5.),
            max: Point2::new(6., 6.),
        },
    ]
}

#[test]
fn infinite_boxes_are_found_and_empty_boxes_never() {
    let boxes = infinite_empty_and_unit();
    let bvh = Bvh::new(&boxes);
    for i in [0, 2] {
        let stored = bvh.aabb(i);
        assert_eq!(stored.union(&boxes[i]), stored, "box {i}");
    }
    let query = Aabb {
        min: Point2::new(5.5, 5.5),
        max: Point2::new(7., 7.),
    };
    let mut found = Vec::new();
    bvh.overlapping(&query, |item| found.push(item));
    found.sort();
    assert_eq!(found, vec![0, 2]);
    let mut within = Vec::new();
    bvh.visit_within(&Point2::new(-100., 3.), 0., |item| within.push(item));
    assert_eq!(within, vec![0]);
    assert_eq!(bvh.nearest(&Point2::new(100., -100.)), Some(0));
}

#[test]
fn a_hierarchy_of_empty_boxes_has_no_nearest_item() {
    let bvh = Bvh::new(&[Aabb::<Vector2>::around(std::iter::empty()); 3]);
    assert_eq!(bvh.nearest(&Point2::new(1., 2.)), None);
    let mut found = Vec::new();
    bvh.visit_within(&Point2::new(1., 2.), 10., |item| found.push(item));
    assert_eq!(found, Vec::<usize>::new());
}

#[test]
fn nearest_by_passes_over_items_whose_distance_is_nan() {
    let boxes = diagonal(100);
    let bvh = Bvh::new(&boxes);
    let nan_for = |nan: usize, p: Point2| {
        bvh.nearest_by(&p, |item| match item == nan {
            true => f64::NAN,
            false => boxes[item].distance_squared(&p),
        })
    };
    assert_eq!(nan_for(0, Point2::new(-10., -10.)), Some(1));
    assert_eq!(nan_for(50, Point2::new(50.6, 50.6)), Some(51));
}

#[test]
fn find_stops_at_the_first_item_that_passes() {
    let bvh = Bvh::new(&diagonal(100));
    let mut tested = Vec::new();
    let found = bvh.find(
        |_| true,
        |item| {
            tested.push(item);
            item % 10 == 7
        },
    );
    let last = *tested.last().expect("an item was tested");
    assert_eq!(found, Some(last));
    assert_eq!(last % 10, 7);
    assert_eq!(tested.iter().filter(|&&item| item % 10 == 7).count(), 1);

    let mut tested = 0;
    let found = bvh.find(
        |aabb| aabb.max.x >= 50.,
        |_| {
            tested += 1;
            false
        },
    );
    assert_eq!(found, None);
    assert_eq!(tested, 51);
}

/// A xorshift generator, so that every run tests the same boxes.
struct Random(u64);

impl Random {
    /// A number from 0 up to 1.
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A point in the cube of side `scale` with its low corner at `offset` on every axis.
    fn point<V: Coords>(&mut self, scale: f64, offset: f64) -> V {
        V::from_fn(|_| offset + scale * self.next())
    }

    /// A box with its low corner in that cube, up to a tenth of `scale` long on each axis.
    fn aabb<V: Coords>(&mut self, scale: f64, offset: f64) -> Aabb<V> {
        let min = self.point::<V>(scale, offset);
        let size = V::from_fn(|_| scale * 0.1 * self.next());
        Aabb {
            min,
            max: min + size,
        }
    }
}

/// Small, unit and large hierarchies, the large one far from the origin.
const SCALES: [(f64, f64); 3] = [(1e-3, 0.), (1., 0.), (1e3, 1e6)];

/// Hierarchies of 1 to 60 random boxes give what a check of every item gives.
fn agrees_with_every_item<V: Coords>(seed: u64) {
    let mut random = Random(seed);
    for trial in 0..300 {
        let count = trial % 60 + 1;
        let (scale, offset) = SCALES[trial % SCALES.len()];
        let boxes = (0..count)
            .map(|_| random.aabb::<V>(scale, offset))
            .collect::<Vec<_>>();
        let bvh = Bvh::new(&boxes);
        assert_eq!(bvh.len(), count);
        for (i, given) in boxes.iter().enumerate() {
            let stored = bvh.aabb(i);
            assert_eq!(stored.union(given), stored, "box {i} of {count}");
        }
        let items_where =
            |keep: &dyn Fn(usize) -> bool| (0..count).filter(|&i| keep(i)).collect::<Vec<_>>();
        for _ in 0..20 {
            let query = random.aabb::<V>(scale * 1.2, offset - scale * 0.1);
            let mut found = Vec::new();
            bvh.overlapping(&query, |item| found.push(item));
            found.sort();
            assert_eq!(found, items_where(&|i| bvh.aabb(i).overlaps(&query)));
            let meeting = items_where(&|i| boxes[i].overlaps(&query));
            assert!(
                meeting.iter().all(|i| found.contains(i)),
                "{meeting:?} {found:?}"
            );

            let p = random.point::<V>(scale * 1.2, offset - scale * 0.1);
            let slack = scale * 0.05 * random.next();
            let mut within = Vec::new();
            bvh.visit_within(&p, slack, |item| within.push(item));
            within.sort();
            assert_eq!(within, items_where(&|i| bvh.aabb(i).gap(&p) <= slack));

            let distance = |i: usize| boxes[i].distance_squared(&p);
            let nearest = bvh
                .nearest_by(&p, distance)
                .expect("the hierarchy has items");
            let least = (0..count).map(distance).fold(f64::INFINITY, f64::min);
            assert_eq!(distance(nearest), least);
        }
    }
}

#[test]
fn one_dimensional_hierarchies_agree_with_every_item() {
    agrees_with_every_item::<Vector1>(11);
}

#[test]
fn two_dimensional_hierarchies_agree_with_every_item() {
    agrees_with_every_item::<Vector2>(12);
}

#[test]
fn three_dimensional_hierarchies_agree_with_every_item() {
    agrees_with_every_item::<Vector3>(13);
}

#[test]
fn an_empty_hierarchy_reports_nothing() {
    for bvh in [Bvh::<Vector3>::default(), Bvh::new(&[])] {
        assert!(bvh.is_empty());
        let mut found = 0;
        bvh.visit(|_| true, |_| found += 1);
        bvh.visit_within(&Vector3::ZERO, f64::INFINITY, |_| found += 1);
        assert_eq!(found, 0);
        assert_eq!(bvh.find(|_| true, |_| true), None);
        assert_eq!(bvh.nearest(&Vector3::ZERO), None);
    }
}

#[test]
fn identical_boxes_and_boxes_of_no_size_are_each_reported() {
    let point = Aabb {
        min: Point2::new(1., 2.),
        max: Point2::new(1., 2.),
    };
    let bvh = Bvh::new(&[point; 9]);
    let mut found = Vec::new();
    bvh.visit_within(&Point2::new(1., 2.), 0., |item| found.push(item));
    found.sort();
    assert_eq!(found, (0..9).collect::<Vec<_>>());
    let mut found = Vec::new();
    bvh.overlapping(&point, |item| found.push(item));
    assert_eq!(found.len(), 9);
    assert_eq!(Bvh::new(&[point]).nearest(&Point2::new(4., 6.)), Some(0));
}

#[test]
fn the_intersection_of_two_boxes_holds_what_both_hold_and_is_none_where_they_do_not_overlap() {
    let square = |x: f64, y: f64, size: f64| Aabb {
        min: Point2::new(x, y),
        max: Point2::new(x + size, y + size),
    };
    let unit = square(0., 0., 1.);
    assert_eq!(
        unit.intersection(&square(0.5, -1., 2.)),
        Some(Aabb {
            min: Point2::new(0.5, 0.),
            max: Point2::new(1., 1.),
        })
    );
    assert_eq!(
        unit.intersection(&square(1., 1., 1.)),
        Some(square(1., 1., 0.))
    );
    assert_eq!(unit.intersection(&square(1.5, 0., 1.)), None);
    for other in [
        square(0.5, -1., 2.),
        square(1., 1., 1.),
        square(1.5, 0., 1.),
    ] {
        assert_eq!(unit.intersection(&other).is_some(), unit.overlaps(&other));
    }
}
