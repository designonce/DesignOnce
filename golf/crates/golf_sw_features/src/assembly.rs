/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! An assembly's components, from `swXmlContents/COMPINSTANCETREE`.

use std::collections::BTreeMap;

use golf_xt_extract::Extracted;

use crate::xml;
use crate::xml::Element;

/// Deepest nesting of sub-assemblies followed.
const MAX_DEPTH: usize = 32;

/// Most components listed, counting each placement of a shared sub-assembly.
const MAX_COMPONENTS: usize = 100_000;

/// The component tree of an assembly.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Assembly {
    /// The name of the configuration whose tree this is.
    pub configuration: Option<String>,
    /// Every component, depth first, sub-assemblies before their contents.
    pub components: Vec<Component>,
    /// Whether a cycle or a limit cut the list.
    pub truncated: bool,
}

/// One placement of a part or sub-assembly in an [`Assembly`].
#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    /// The component's `swName`.
    pub name: String,
    /// The instance name SolidWorks shows: `<name>-<number>`, or the name when there is no
    /// number.
    pub instance: String,
    /// Index in [`Assembly::components`] of the sub-assembly holding this one.
    pub parent: Option<usize>,
    /// The referenced file's path as saved (the saving machine's path).
    pub path: String,
    /// `PART` or `ASSEMBLY`.
    pub doc_type: String,
    /// The name of the configuration of the referenced file that this component uses.
    pub configuration_name: Option<String>,
    /// The id of the configuration of the referenced file that this component uses.
    pub configuration_id: Option<i64>,
    /// Whether the component is suppressed.
    pub suppressed: bool,
    /// Whether the component is hidden.
    pub hidden: bool,
    /// Whether the component is virtual: stored inside the assembly file, not in its own file.
    pub virtual_component: bool,
    /// Whether the component is left out of the bill of materials.
    pub exclude_from_bom: bool,
    /// The placement relative to the parent: 16 numbers, a 4x4 matrix acting
    /// on row vectors, rotation in the first three rows, translation in metres
    /// in the fourth.
    pub transform: Option<[f64; 16]>,
    /// Whether a stored transform could not be read as 16 finite numbers.
    pub invalid_transform: bool,
}

/// The component tree of the configuration named `configuration` (in any case), or of the
/// configuration last active (else the first listed) when it is `None` or not found. `None` when
/// the file has no component tree that reads.
pub fn read_assembly(extracted: &Extracted, configuration: Option<&str>) -> Option<Assembly> {
    read_assembly_for_configuration(extracted, configuration, None).map(|(assembly, _)| assembly)
}

/// The component tree of the configuration with this `name` (in any case) or, without a name,
/// this `id`. With neither, or when none matches, the tree of the configuration last active, else
/// of the first listed.
///
/// The flag is `true` when a configuration was asked for and not found. `None` when the file has
/// no component tree that reads.
pub fn read_assembly_for_configuration(
    extracted: &Extracted,
    name: Option<&str>,
    id: Option<i64>,
) -> Option<(Assembly, bool)> {
    let data = extracted
        .sections
        .iter()
        .find(|s| {
            s.name
                .eq_ignore_ascii_case("swXmlContents/COMPINSTANCETREE")
        })?
        .data
        .as_deref()?;
    let text = String::from_utf8_lossy(data);
    let root = xml::parse(&text[text.find('<')?..])?;
    let files: BTreeMap<&str, &Element> = root
        .children_named("swHeader")
        .next()?
        .children_named("swFile")
        .filter_map(|f| Some((f.attribute("id")?, f)))
        .collect();
    let models: BTreeMap<&str, &Element> = root
        .children_named("swModelList")
        .next()?
        .children_named("swModel")
        .filter_map(|m| Some((m.attribute("id")?, m)))
        .collect();
    let configurations = || {
        root.children_named("swConfigurationList")
            .flat_map(|list| list.children_named("swConfiguration"))
            .filter(|c| {
                c.attribute("swModelRef")
                    .is_some_and(|id| models.contains_key(id))
            })
    };
    let requested = match (name, id) {
        (Some(name), _) => configurations().find(|c| {
            c.attribute("swName")
                .is_some_and(|s| s.eq_ignore_ascii_case(name))
        }),
        (None, Some(id)) => {
            configurations().find(|c| c.attribute("swID").and_then(|s| s.parse().ok()) == Some(id))
        }
        (None, None) => None,
    };
    let fell_back = requested.is_none() && (name.is_some() || id.is_some());
    let saved = requested
        .or_else(|| {
            configurations().find(|c| c.attribute("swMostRecentConfiguration") == Some("YES"))
        })
        .or_else(|| configurations().next())?;
    let mut out = Assembly {
        configuration: saved.attribute("swName").map(str::to_string),
        ..Assembly::default()
    };
    walk(
        saved.attribute("swModelRef")?,
        None,
        &models,
        &files,
        &mut Vec::new(),
        &mut out,
    );
    Some((out, fell_back))
}

fn walk<'a>(
    id: &'a str,
    parent: Option<usize>,
    models: &BTreeMap<&str, &'a Element>,
    files: &BTreeMap<&str, &Element>,
    ancestors: &mut Vec<&'a str>,
    out: &mut Assembly,
) {
    if ancestors.len() > MAX_DEPTH || ancestors.contains(&id) {
        out.truncated = true;
        return;
    }
    let Some(model) = models.get(id) else {
        return;
    };
    ancestors.push(id);
    for r in model.children_named("swReference") {
        if out.components.len() >= MAX_COMPONENTS {
            out.truncated = true;
            break;
        }
        let child = r.attribute("swModelRef");
        let child_model = child.and_then(|c| models.get(c));
        let file = child_model.and_then(|m| files.get(m.attribute("swFileRef")?));
        let doc_type = file
            .and_then(|f| f.attribute("swDocType"))
            .unwrap_or_default();
        let name = r.attribute("swName").unwrap_or_default().to_string();
        let yes = |a: &str| r.attribute(a) == Some("YES");
        let configuration = |a: &str| {
            r.attribute(a)
                .or_else(|| child_model.and_then(|m| m.attribute(a)))
        };
        let stored_transform = r.attribute("swTransform");
        let transform = stored_transform.and_then(transform);
        out.components.push(Component {
            instance: match r.attribute("swReferenceNumber") {
                Some(n) => format!("{name}-{n}"),
                None => name.clone(),
            },
            name,
            parent,
            path: file
                .and_then(|f| f.attribute("swPath"))
                .unwrap_or_default()
                .to_owned(),
            configuration_name: configuration("swConfigurationName").map(str::to_string),
            configuration_id: configuration("swConfigurationId").and_then(|v| v.parse().ok()),
            suppressed: yes("swSuppressed"),
            hidden: yes("swHidden"),
            virtual_component: yes("swIsVirtualComponent"),
            exclude_from_bom: yes("swExcludeFromBOM"),
            transform,
            invalid_transform: stored_transform.is_some() && transform.is_none(),
            doc_type: doc_type.to_owned(),
        });
        let index = out.components.len() - 1;
        if let Some(c) = child.filter(|_| doc_type.eq_ignore_ascii_case("ASSEMBLY")) {
            walk(c, Some(index), models, files, ancestors, out);
        }
    }
    ancestors.pop();
}

fn transform(text: &str) -> Option<[f64; 16]> {
    let mut words = text.split_whitespace();
    let mut values = [0.0_f64; 16];
    for value in &mut values {
        *value = words.next()?.parse().ok()?;
    }
    (words.next().is_none() && values.iter().all(|v| v.is_finite())).then_some(values)
}

impl Component {
    /// Whether the transform's 3x3 part is a rotation within `tolerance`
    /// (orthonormal, determinant +1) and its last column is (0, 0, 0, 1).
    /// `Some(false)` when the stored transform could not be read, and `None` when
    /// there is none.
    pub fn is_rigid(&self, tolerance: f64) -> Option<bool> {
        if self.invalid_transform {
            return Some(false);
        }
        let t = self.transform?;
        let row = |i: usize| [t[i * 4], t[i * 4 + 1], t[i * 4 + 2]];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let (a, b, c) = (row(0), row(1), row(2));
        let orthonormal = [
            (a, a, 1.0),
            (b, b, 1.0),
            (c, c, 1.0),
            (a, b, 0.0),
            (a, c, 0.0),
            (b, c, 0.0),
        ]
        .iter()
        .all(|(x, y, e)| (dot(*x, *y) - e).abs() <= tolerance);
        let cross = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let affine = t[3] == 0.0 && t[7] == 0.0 && t[11] == 0.0 && t[15] == 1.0;
        Some(orthonormal && dot(cross, c) > 0.0 && affine)
    }
}
