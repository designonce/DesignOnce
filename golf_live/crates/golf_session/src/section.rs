/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

#[cfg(not(target_arch = "wasm32"))]
use golf::modelling_api::Point3;
use golf::modelling_api::Vector3;

/// The maximum number of planes a section view accepts.
pub const MAX_SECTION_PLANES: usize = 3;

/// The planes of a section view, each `[nx, ny, nz, d]` with a unit normal, keeping the points
/// where n·p ≥ d.
#[derive(Clone, Debug)]
pub struct Section {
    planes: Vec<[f64; 4]>,
}

#[derive(Debug, thiserror::Error)]
#[error("section needs a finite nonzero normal and constant")]
pub struct SectionError;

impl Section {
    pub fn parse(planes: &[[f64; 4]]) -> Result<Self, SectionError> {
        if planes.len() > MAX_SECTION_PLANES {
            return Err(SectionError);
        }
        let planes = planes
            .iter()
            .map(|plane| {
                if !plane.iter().all(|value| value.is_finite()) {
                    return Err(SectionError);
                }
                let scale = plane[..3]
                    .iter()
                    .map(|value| value.abs())
                    .fold(0., f64::max);
                if scale == 0. {
                    return Err(SectionError);
                }
                let mut plane = plane.map(|value| value / scale);
                let length = Vector3::new(plane[0], plane[1], plane[2]).length();
                if !length.is_finite() || length == 0. {
                    return Err(SectionError);
                }
                plane.iter_mut().for_each(|value| *value /= length);
                if !plane.iter().all(|value| value.is_finite()) {
                    return Err(SectionError);
                }
                Ok(plane)
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { planes })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn planes(&self) -> &[[f64; 4]] {
        &self.planes
    }

    pub fn normal(&self) -> Option<Vector3> {
        self.planes
            .first()
            .map(|plane| Vector3::new(plane[0], plane[1], plane[2]))
    }

    /// Whether the planes remove some of the box enclosing `points`.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn clips(&self, points: &[Point3]) -> bool {
        if self.planes.is_empty() || points.is_empty() {
            return false;
        }
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for point in points {
            for k in 0..3 {
                min[k] = min[k].min(point[k]);
                max[k] = max[k].max(point[k]);
            }
        }
        let size = (max[0] - min[0])
            .hypot(max[1] - min[1])
            .hypot(max[2] - min[2]);
        // Match Cinema JS's box test, including its allowance for a box only touching a plane.
        const CUT_MARGIN: f64 = 1e-6;
        const INSIDE_MARGIN_SHARE: f64 = 1e-3;
        const PARALLEL_LIMIT: f64 = 1e-12;
        let margin = CUT_MARGIN * size.max(1.);
        let mut limits = Vec::with_capacity(6 + self.planes.len());
        for k in 0..3 {
            let mut axis = [0.; 3];
            axis[k] = 1.;
            limits.push((axis, max[k]));
            limits.push((axis.map(|v| -v), -min[k]));
        }
        limits.extend(
            self.planes
                .iter()
                .map(|p| ([p[0], p[1], p[2]], p[3] - margin)),
        );
        (0..limits.len()).any(|a| {
            (a + 1..limits.len()).any(|b| {
                (b + 1..limits.len()).any(|c| {
                    let (u, du) = limits[a];
                    let (v, dv) = limits[b];
                    let (w, dw) = limits[c];
                    let cross = |x: [f64; 3], y: [f64; 3]| {
                        [
                            x[1] * y[2] - x[2] * y[1],
                            x[2] * y[0] - x[0] * y[2],
                            x[0] * y[1] - x[1] * y[0],
                        ]
                    };
                    let vw = cross(v, w);
                    let wu = cross(w, u);
                    let uv = cross(u, v);
                    let det = (0..3).map(|k| u[k] * vw[k]).sum::<f64>();
                    if det.abs() < PARALLEL_LIMIT {
                        return false;
                    }
                    let p: [f64; 3] =
                        std::array::from_fn(|k| (du * vw[k] + dv * wu[k] + dw * uv[k]) / det);
                    limits.iter().all(|(n, d)| {
                        (0..3).map(|k| n[k] * p[k]).sum::<f64>() <= d + margin * INSIDE_MARGIN_SHARE
                    })
                })
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Section;

    #[test]
    fn parse_normalizes_scaled_planes() {
        let plane = [1., 0., 0., 1.];
        assert_eq!(Section::parse(&[plane]).expect("a plane").planes, [plane]);
        assert_eq!(
            Section::parse(&[[1e-200, 0., 0., 1e-200]])
                .expect("a scaled plane")
                .planes,
            [plane]
        );
        assert_eq!(
            Section::parse(&[[1e200, 0., 0., 1e200]])
                .expect("a scaled plane")
                .planes,
            [plane]
        );
    }

    #[test]
    fn two_planes_remove_a_slab_without_containing_any_mesh_vertex() {
        use golf::modelling_api::Point3;

        let points = [0., 1.]
            .into_iter()
            .flat_map(|x| {
                [0., 1.]
                    .into_iter()
                    .flat_map(move |y| [0., 1.].map(move |z| Point3::new(x, y, z)))
            })
            .collect::<Vec<_>>();
        let slab =
            Section::parse(&[[1., 0., 0., 0.75], [-1., 0., 0., -0.25]]).expect("valid slab planes");
        assert!(slab.clips(&points));
        let outside = Section::parse(&[[1., 0., 0., 1.75], [-1., 0., 0., -1.25]])
            .expect("valid planes outside the box");
        assert!(!outside.clips(&points));
    }

    #[test]
    fn parse_rejects_invalid_planes() {
        assert!(Section::parse(&[[0., 0., 0., 1.]]).is_err());
        assert!(Section::parse(&[[f64::NAN, 0., 0., 1.]]).is_err());
        assert_eq!(
            Section::parse(&[[1e-308, 0., 0., 1e308]])
                .expect_err("normalized constant overflows")
                .to_string(),
            "section needs a finite nonzero normal and constant"
        );
    }
}
