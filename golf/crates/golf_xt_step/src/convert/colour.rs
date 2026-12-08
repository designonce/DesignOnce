/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The colours of a body and its faces: the faces' `SDL/TYSA_COLOUR`, then SolidWorks' feature,
//! body and part appearances, with the body's `SDL/TYSA_COLOUR_2` at the body's level.

use std::collections::HashMap;
use std::collections::HashSet;

use golf_step::Id;
use golf_sw_features::Appearance;
use golf_sw_features::AppearanceTarget;
use golf_xt::model::BodyId;
use golf_xt::model::FaceId;
use golf_xt::model::Model;

/// Red, green and blue from 0 to 1.
pub(crate) type Rgb = [f64; 3];

const BODY_LEVEL: u8 = 2;
const FEATURE_LEVEL: u8 = 3;

/// A colour assigned at a level; `None` for an assignment whose target was not found, which
/// leaves every face without a colour from that level or a lower one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Candidate {
    level: u8,
    colour: Option<Rgb>,
}

/// The colour of the highest level, when every assignment at that level gives the same one.
fn resolve(candidates: &[Candidate]) -> Option<Rgb> {
    let top = candidates.iter().map(|c| c.level).max()?;
    let mut at_top = candidates
        .iter()
        .filter(|c| c.level == top)
        .map(|c| c.colour);
    let first = at_top.next().flatten()?;
    at_top.all(|c| c == Some(first)).then_some(first)
}

/// What to style for one body.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Styles {
    /// The colour of the body's solids or surface models.
    pub(crate) body: Option<Rgb>,
    /// The faces with a colour of their own, by their `ADVANCED_FACE`; every coloured face when
    /// the body has no colour.
    pub(crate) faces: Vec<(Id, Rgb)>,
}

/// The appearances of one stream, matched to its bodies and faces.
#[derive(Debug, Default)]
pub(crate) struct Colours {
    /// Assignments to every face.
    common: Vec<Candidate>,
    bodies: HashMap<BodyId, Vec<Candidate>>,
    /// Feature colours by feature id and time stamp.
    features: HashMap<(u32, u32), Vec<Rgb>>,
}

impl Colours {
    pub(crate) fn new(model: &Model, bodies: &[BodyId], appearances: &[Appearance]) -> Self {
        let mut colours = Self::default();
        if appearances.is_empty() {
            return colours;
        }
        let identities =
            bodies
                .iter()
                .fold(HashMap::<u32, Vec<BodyId>>::new(), |mut found, &body| {
                    if let Some(identity) = body_identity(model, body) {
                        found.entry(identity).or_default().push(body);
                    }
                    found
                });
        let made: HashSet<(u32, u32)> = bodies
            .iter()
            .filter_map(|&b| model.body(b))
            .flat_map(|b| &b.faces)
            .filter_map(|&f| feature_key(model, f))
            .collect();
        for appearance in appearances {
            let colour = appearance.colour.map(|c| f64::from(c) / 255.0);
            let unmatched = Candidate {
                level: appearance.target.level(),
                colour: None,
            };
            match appearance.target {
                AppearanceTarget::Part => colours.common.push(Candidate {
                    level: appearance.target.level(),
                    colour: Some(colour),
                }),
                AppearanceTarget::Body(Some(identity)) => {
                    match identities.get(&identity).map(Vec::as_slice) {
                        Some(&[body]) => colours.bodies.entry(body).or_default().push(Candidate {
                            level: BODY_LEVEL,
                            colour: Some(colour),
                        }),
                        _ => colours.common.push(unmatched),
                    }
                }
                AppearanceTarget::Feature { feature_id, stamp } => {
                    if made.contains(&(feature_id, stamp)) {
                        colours
                            .features
                            .entry((feature_id, stamp))
                            .or_default()
                            .push(colour);
                    } else {
                        colours.common.push(unmatched);
                    }
                }
                AppearanceTarget::Body(None) | AppearanceTarget::Face => {
                    colours.common.push(unmatched);
                }
            }
        }
        colours
    }

    /// The colours of a body written with these faces. A face's own colour is styled on the face;
    /// a colour every face without its own shares is styled on the body.
    pub(crate) fn styles(&self, model: &Model, body: BodyId, faces: &[(FaceId, Id)]) -> Styles {
        let mut base = self.common.clone();
        base.extend(self.bodies.get(&body).into_iter().flatten());
        base.extend(xt_colour(model, body).map(|c| Candidate {
            level: BODY_LEVEL,
            colour: Some(c),
        }));
        let body_colour = resolve(&base);
        // Each face's colour, and whether it is its own rather than the body's.
        let colours: Vec<(Id, Option<Rgb>, bool)> = faces
            .iter()
            .map(|&(face, id)| {
                if let Some(own) = xt_colour(model, face) {
                    return (id, Some(own), true);
                }
                let features = feature_key(model, face)
                    .and_then(|key| self.features.get(&key))
                    .map_or(&[][..], Vec::as_slice);
                if features.is_empty() {
                    return (id, body_colour, false);
                }
                let mut candidates = base.clone();
                candidates.extend(features.iter().map(|&c| Candidate {
                    level: FEATURE_LEVEL,
                    colour: Some(c),
                }));
                (id, resolve(&candidates), true)
            })
            .collect();
        // A face left without a colour cannot sit in a coloured body: style each face instead.
        let each_face = body_colour.is_some() && colours.iter().any(|c| c.1.is_none());
        Styles {
            body: body_colour.filter(|_| !each_face),
            faces: colours
                .into_iter()
                .filter(|&(_, _, own)| own || each_face)
                .filter_map(|(id, colour, _)| Some((id, colour?)))
                .collect(),
        }
    }
}

/// The entity's `SDL/TYSA_COLOUR`, else its `SDL/TYSA_COLOUR_2`, when each value is from 0 to 1.
fn xt_colour(model: &Model, entity: impl Into<u32>) -> Option<Rgb> {
    model
        .colour(entity)
        .filter(|rgb| rgb.iter().all(|v| (0.0..=1.0).contains(v)))
}

/// The one integer of the body's `ATOM_ID_2001`.
fn body_identity(model: &Model, body: BodyId) -> Option<u32> {
    model
        .attributes_named(body, "ATOM_ID_2001")
        .iter()
        .find_map(|a| match a.ints()? {
            &[identity] => u32::try_from(identity).ok(),
            _ => None,
        })
}

/// The feature id and time stamp of the face's `FACE_ID_2001`: its second and third integers,
/// as unsigned 32-bit words.
fn feature_key(model: &Model, face: FaceId) -> Option<(u32, u32)> {
    let word = |v: i64| {
        i32::try_from(v)
            .ok()
            .map(|v| u32::from_le_bytes(v.to_le_bytes()))
    };
    model
        .attributes_named(face, "FACE_ID_2001")
        .iter()
        .find_map(|a| match a.ints()? {
            &[_, feature, stamp, ..] => Some((word(feature)?, word(stamp)?)),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use golf_test_data::sheet_annulus;
    use golf_xt::XtFile;

    use super::*;

    const RED: Rgb = [1.0, 0.0, 0.0];
    const BLUE: Rgb = [0.0, 0.0, 1.0];
    const FEATURE: (u32, u32) = (12, 345);
    const BODY_IDENTITY: u32 = 77;

    fn at(level: u8, colour: Option<Rgb>) -> Candidate {
        Candidate { level, colour }
    }

    /// golf_test_data's sheet annulus, with `ATOM_ID_2001` on the body, and on the face
    /// `FACE_ID_2001` naming [`FEATURE`] and, when given, `SDL/TYSA_COLOUR`.
    fn sheet(face_colour: Option<Rgb>) -> String {
        let (next, colour) = match face_colour {
            Some([r, g, b]) => (
                40,
                format!(
                    "81 1 40 0 41 4 0 13 0 0 42 80 1 41 0 43 8001 0 0 0 0 3 5 0 0 \
                     FFFFTFTFFFFFFF2 83 3 42 {r:?} {g:?} {b:?} 79 15 43 SDL/TYSA_COLOUR"
                ),
            ),
            None => (0, String::new()),
        };
        let (feature, stamp) = FEATURE;
        let topology = sheet_annulus::TOPOLOGY
            .concat()
            .replace("12 1 12 0 11 ", "12 1 12 30 11 ");
        [
            sheet_annulus::TRANSMIT_LINE,
            &topology,
            &format!("81 1 13 9 14 4 {next} 0 0 0 15 "),
            "80 1 14 0 16 9000 0 0 0 0 3 5 0 0 FFFFTFTFFFFFFF1 ",
            &format!("82 5 15 40 {feature} {stamp} 0 7 "),
            "79 12 16 FACE_ID_2001",
            "81 2 30 0 31 1 0 0 0 0 0 32 ",
            "80 1 31 0 33 9000 0 0 0 0 3 5 0 0 FFFFFFFFFFFFFF1 ",
            &format!("82 1 32 {BODY_IDENTITY} "),
            "79 12 33 ATOM_ID_2001",
            &colour,
            sheet_annulus::TERMINATOR,
        ]
        .concat()
    }

    fn styles(text: &str, appearances: &[Appearance]) -> Styles {
        let file = XtFile::parse(text.as_bytes()).expect("the fixture reads to its terminator");
        let model = Model::build(&file);
        let body = BodyId(1);
        let faces: Vec<(FaceId, Id)> = model
            .body(body)
            .expect("the sheet body")
            .faces
            .iter()
            .map(|&f| (f, Id(100)))
            .collect();
        assert_eq!(faces.len(), 1);
        Colours::new(&model, &[body], appearances).styles(&model, body, &faces)
    }

    fn appearance(target: AppearanceTarget, colour: [u8; 3]) -> Appearance {
        Appearance { target, colour }
    }

    fn rgb(colour: [u8; 3]) -> Rgb {
        colour.map(|c| f64::from(c) / 255.0)
    }

    #[test]
    fn the_fixture_has_the_identities_the_appearances_name() {
        let text = sheet(None);
        let file = XtFile::parse(text.as_bytes()).expect("the fixture reads to its terminator");
        let model = Model::build(&file);
        assert_eq!(body_identity(&model, BodyId(1)), Some(BODY_IDENTITY));
        assert_eq!(feature_key(&model, FaceId(4)), Some(FEATURE));
    }

    #[test]
    fn a_feature_colour_beats_the_body_and_the_body_beats_the_part() {
        let (feature_id, stamp) = FEATURE;
        let found = styles(
            &sheet(None),
            &[
                appearance(AppearanceTarget::Part, [10, 20, 30]),
                appearance(AppearanceTarget::Body(Some(BODY_IDENTITY)), [40, 50, 60]),
                appearance(
                    AppearanceTarget::Feature { feature_id, stamp },
                    [70, 80, 90],
                ),
            ],
        );
        assert_eq!(
            found,
            Styles {
                body: Some(rgb([40, 50, 60])),
                faces: vec![(Id(100), rgb([70, 80, 90]))],
            }
        );
    }

    #[test]
    fn the_part_colour_is_the_bodys_when_nothing_else_is_assigned() {
        let found = styles(
            &sheet(None),
            &[appearance(AppearanceTarget::Part, [10, 20, 30])],
        );
        assert_eq!(
            found,
            Styles {
                body: Some(rgb([10, 20, 30])),
                faces: Vec::new(),
            }
        );
    }

    #[test]
    fn an_assignment_that_matches_nothing_leaves_only_the_faces_own_colours() {
        let (feature_id, _) = FEATURE;
        let unmatched = [
            AppearanceTarget::Feature {
                feature_id,
                stamp: 999,
            },
            AppearanceTarget::Body(Some(BODY_IDENTITY + 1)),
            AppearanceTarget::Face,
        ];
        for target in unmatched {
            let appearances = [
                appearance(AppearanceTarget::Part, [10, 20, 30]),
                appearance(target, [70, 80, 90]),
            ];
            assert_eq!(styles(&sheet(None), &appearances), Styles::default());
            assert_eq!(
                styles(&sheet(Some(BLUE)), &appearances),
                Styles {
                    body: None,
                    faces: vec![(Id(100), BLUE)],
                }
            );
        }
    }

    #[test]
    fn the_faces_own_colour_beats_every_appearance() {
        let (feature_id, stamp) = FEATURE;
        let found = styles(
            &sheet(Some(BLUE)),
            &[
                appearance(AppearanceTarget::Part, [10, 20, 30]),
                appearance(
                    AppearanceTarget::Feature { feature_id, stamp },
                    [70, 80, 90],
                ),
            ],
        );
        assert_eq!(
            found,
            Styles {
                body: Some(rgb([10, 20, 30])),
                faces: vec![(Id(100), BLUE)],
            }
        );
    }

    #[test]
    fn conflicting_feature_colours_style_each_face_instead_of_the_body() {
        let (feature_id, stamp) = FEATURE;
        let feature = AppearanceTarget::Feature { feature_id, stamp };
        let found = styles(
            &sheet(None),
            &[
                appearance(AppearanceTarget::Part, [10, 20, 30]),
                appearance(feature, [70, 80, 90]),
                appearance(feature, [1, 2, 3]),
            ],
        );
        assert_eq!(found, Styles::default());
    }

    #[test]
    fn the_highest_level_decides_and_a_conflict_there_gives_no_colour() {
        assert_eq!(resolve(&[at(1, Some(RED)), at(2, Some(BLUE))]), Some(BLUE));
        assert_eq!(resolve(&[at(1, Some(RED)), at(2, None)]), None);
        assert_eq!(
            resolve(&[at(1, Some(RED)), at(2, Some(BLUE)), at(2, Some(RED))]),
            None
        );
        assert_eq!(resolve(&[at(3, Some(RED)), at(3, Some(RED))]), Some(RED));
        assert_eq!(resolve(&[]), None);
    }
}
