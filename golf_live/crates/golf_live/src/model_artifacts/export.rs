/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use golf::modelling_api as api;
use golf_live_protocol::Format;
use golf_live_protocol::ThreadOutput;
use golf_session::Run;
use golf_session::mesh_files;
use serde_json::Value;
use serde_json::json;

pub(crate) fn write(
    start: &Path,
    model: Option<&Path>,
    output: Option<&Path>,
    format: &str,
    parts: &[String],
    threads: Option<&str>,
) -> Result<Value> {
    let format: Format =
        serde_json::from_value(json!(format)).context("Expected step, transfer, glb or stl")?;
    let threads = threads
        .map(|threads| {
            serde_json::from_value::<ThreadOutput>(json!(threads))
                .context("Expected --threads cosmetic or modelled")
        })
        .transpose()?;
    let root = super::project_root(start)?;
    let artifact = super::SavedModel::read(&root, model)?;
    let name = super::logical_name(&root, &artifact.folder)?;
    let super::SavedModel {
        folder,
        fingerprint,
        group,
    } = artifact;
    let bytes = encode(&group, format, parts, threads)?;
    let destination = output.map_or_else(
        || {
            let name = folder.file_name().unwrap_or_default().to_string_lossy();
            root.join("build/exports")
                .join(format!("{name}.{}", format.extension()))
        },
        |file| root.join(file),
    );
    let parent = destination
        .parent()
        .context("Missing export destination directory")?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&bytes)?;
    file.persist(&destination)?;
    Ok(
        json!({"format":format,"file":destination,"bytes":bytes.len(),"artifact":name,"fingerprint":fingerprint}),
    )
}

/// The file of the parts named, or of every part, with their threads as `threads` asks.
fn encode(
    group: &api::AssemblyModel,
    format: Format,
    parts: &[String],
    threads: Option<ThreadOutput>,
) -> Result<Vec<u8>> {
    let threads = golf_session::export_threads(format, threads)?;
    let options = api::StepOptions { threads };
    if parts.is_empty() {
        match format {
            Format::Step => return Ok(group.export_step_with(&options)?.into_bytes()),
            Format::Transfer => return Ok(super::public_transfer(group)?),
            _ => {}
        }
    }
    let run = Run::from_saved_model(group)?;
    let chosen = run
        .chosen((!parts.is_empty()).then_some(parts))
        .map_err(|error| anyhow::anyhow!("{}", error.message))?;
    if chosen.is_empty() {
        bail!("The selected model has no parts to export");
    }
    if format == Format::Transfer {
        use golf::transfer::AssemblyDefinition;
        use golf::transfer::Definition;
        use golf::transfer::PlacementRecord;

        fn retain<'a>(
            rows: &[PlacementRecord],
            definitions: &[AssemblyDefinition],
            paths: &[&'a [usize]],
            kept: &mut Vec<AssemblyDefinition>,
            indices: &mut std::collections::HashMap<(usize, Vec<&'a [usize]>), usize>,
        ) -> Result<Vec<PlacementRecord>> {
            paths
                .chunk_by(|a, b| a[0] == b[0])
                .map(|group| {
                    let mut row = rows
                        .get(group[0][0])
                        .cloned()
                        .context("missing occurrence placement")?;
                    if let Definition::Assembly(index) = row.target {
                        let tails = group.iter().map(|path| &path[1..]).collect::<Vec<_>>();
                        if tails.iter().any(|tail| tail.is_empty()) {
                            bail!("The selected path ends at an assembly");
                        }
                        let key = (index, tails);
                        let selected = if let Some(&selected) = indices.get(&key) {
                            selected
                        } else {
                            let definition = &definitions[index];
                            let children =
                                retain(&definition.children, definitions, &key.1, kept, indices)?;
                            let selected = kept.len();
                            kept.push(AssemblyDefinition {
                                children,
                                ..definition.clone()
                            });
                            indices.insert(key, selected);
                            selected
                        };
                        row.target = Definition::Assembly(selected);
                    }
                    Ok(row)
                })
                .collect()
        }

        let mut paths = chosen
            .iter()
            .map(|shown| {
                shown
                    .occurrence_path
                    .as_deref()
                    .context("missing saved occurrence path")
            })
            .collect::<Result<Vec<_>>>()?;
        paths.sort_unstable();
        let mut assemblies = Vec::new();
        let roots = retain(
            &group.layout.roots,
            &group.layout.assemblies,
            &paths,
            &mut assemblies,
            &mut std::collections::HashMap::new(),
        )?;
        let selected = api::AssemblyModel {
            parts: group.parts.clone(),
            layout: golf::transfer::AssemblyLayout {
                assemblies,
                roots,
                occurrence_id: group.layout.occurrence_id,
                name: group.layout.name.clone(),
            },
        };
        return Ok(selected.export_transfer(
            golf_session::scene_chord(chosen.iter().copied())?,
            golf_session::MESH_ANGLE,
            false,
        )?);
    }
    if format == Format::Step {
        let mut definitions = Vec::new();
        let mut indices = std::collections::HashMap::new();
        let mut assemblies = Vec::new();
        let roots = chosen
            .iter()
            .map(|shown| {
                let index = *indices
                    .entry(std::sync::Arc::as_ptr(&shown.part))
                    .or_insert_with(|| {
                        let index = definitions.len();
                        definitions.push(shown.part.clone());
                        index
                    });
                let placement = golf::transfer::PlacementRecord {
                    occurrence_id: Default::default(),
                    target: golf::transfer::Definition::Part(index),
                    name: Some(shown.name.clone()),
                    colour: shown.colour.map(Into::into),
                    location: golf::transfer::geometry::Transform::from_kernel(
                        shown.location.pose(),
                    ),
                    bodies: None,
                };
                let Some(fallback) = shown
                    .ancestor_colour
                    .filter(|_| shown.colour.is_none() && shown.part.colour().is_none())
                else {
                    return placement;
                };
                let index = assemblies.len();
                assemblies.push(golf::transfer::AssemblyDefinition {
                    occurrence_id: Default::default(),
                    name: String::new(),
                    children: vec![placement],
                });
                golf::transfer::PlacementRecord {
                    occurrence_id: Default::default(),
                    target: golf::transfer::Definition::Assembly(index),
                    name: None,
                    location: Default::default(),
                    colour: Some(fallback.into()),
                    bodies: None,
                }
            })
            .collect();
        let selected = api::AssemblyModel {
            parts: definitions,
            layout: golf::transfer::AssemblyLayout {
                assemblies,
                roots,
                ..Default::default()
            },
        };
        return Ok(selected.export_step_with(&options)?.into_bytes());
    }
    let meshes = chosen
        .iter()
        .map(|shown| {
            let modelled;
            let mesh = match threads {
                api::ThreadOutput::Modelled => {
                    modelled = shown.mesh_with_threads_modelled()?;
                    &modelled
                }
                api::ThreadOutput::Cosmetic => {
                    shown.mesh().map_err(|error| anyhow::anyhow!("{error}"))?
                }
            };
            if format == Format::Stl
                && let Some(issues) = mesh.counted_issues()
            {
                bail!("{} has an open mesh ({issues})", shown.name);
            }
            Ok(mesh.single_precision())
        })
        .collect::<Result<Vec<_>>>()?;
    if format == Format::Stl {
        return Ok(mesh_files::write_stl(&meshes.iter().collect::<Vec<_>>()));
    }
    let glb = chosen
        .iter()
        .zip(&meshes)
        .map(|(shown, mesh)| mesh_files::GlbPart {
            name: &shown.name,
            mesh,
            colour: shown.colour(),
            group: shown.group(),
        })
        .collect::<Vec<_>>();
    Ok(mesh_files::write_glb(&glb))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_artifacts::fixture;

    #[test]
    fn selected_step_keeps_definition_colours_separate_from_use_colours() -> Result<()> {
        use golf::transfer::AssemblyLayout;
        use golf::transfer::Definition;
        use golf::transfer::PlacementRecord;

        let mut part = api::Part::cuboid(1., 2., 3., None)?;
        let grey = api::Colour {
            red: 0.5,
            green: 0.5,
            blue: 0.5,
            alpha: None,
        };
        let red = api::Colour {
            red: 1.,
            green: 0.,
            blue: 0.,
            alpha: None,
        };
        part.set_colour(Some(grey))?;
        let face = part.faces().into_vec().remove(0);
        part.set_face_colour(&face, Some(red))?;

        let placement = |name: &str, colour: Option<api::Colour>| PlacementRecord {
            occurrence_id: Default::default(),
            target: Definition::Part(0),
            name: Some(name.into()),
            location: Default::default(),
            colour: colour.map(Into::into),
            bodies: None,
        };
        let model = api::AssemblyModel {
            parts: vec![std::sync::Arc::new(part)],
            layout: AssemblyLayout {
                occurrence_id: Default::default(),
                name: "model".into(),
                assemblies: Vec::new(),
                roots: vec![placement("plain", None), placement("overridden", Some(red))],
            },
        };
        let plain = String::from_utf8(encode(&model, Format::Step, &["plain".into()], None)?)?;
        assert_eq!(plain.matches("=STYLED_ITEM('color',").count(), 2);
        assert_eq!(plain.matches("=PRESENTATION_STYLE_BY_CONTEXT(").count(), 0);

        let overridden =
            String::from_utf8(encode(&model, Format::Step, &["overridden".into()], None)?)?;
        assert_eq!(overridden.matches("=STYLED_ITEM('color',").count(), 2);
        assert_eq!(
            overridden
                .matches("=PRESENTATION_STYLE_BY_CONTEXT(")
                .count(),
            1
        );
        Ok(())
    }

    #[test]
    fn selected_exports_keep_ancestor_colours_as_body_fallbacks() -> Result<()> {
        use golf::transfer::AssemblyDefinition;
        use golf::transfer::AssemblyLayout;
        use golf::transfer::Definition;
        use golf::transfer::PlacementRecord;
        use golf::transfer::geometry::Transform;

        let colour = |red, green, blue| api::Colour {
            red,
            green,
            blue,
            alpha: None,
        };
        let red = colour(1., 0., 0.);
        let green = colour(0., 1., 0.);
        let blue = colour(0., 0., 1.);
        let white = colour(1., 1., 1.);
        let mut part = api::Part::cuboid(2., 2., 2., None)?;
        let offset = api::Location::translation(8., 0., 0.)?;
        part.fuse(&api::Part::cuboid(1., 1., 1., Some(&offset))?)?;
        let (mut part, _) = part.part().fork()?;
        let uncoloured = part.owners().nth(1).context("expected a second body")?;
        let painted = part.owners().next().context("expected a first body")?;
        let painted_face = part
            .faces()
            .find(|(face, _)| {
                part.face_shells(*face)
                    .expect("the face exists")
                    .iter()
                    .any(|shell| {
                        part.shell_owner(*shell).expect("the shell exists") == Some(uncoloured)
                    })
            })
            .context("expected a face on the second body")?
            .0;
        part.edit(
            |operation| -> std::result::Result<_, golf::part::OperationError> {
                let mut batch = operation.batch()?;
                let owner = batch.owner(painted)?;
                let face = batch.face(painted_face)?;
                batch.set_owner_colour(owner, Some(red))?;
                batch.set_face_colour(face, Some(white))?;
                batch.materialize()?;
                Ok(())
            },
        )?;
        let placement = |target, name: &str, location: api::Location, tint: Option<api::Colour>| {
            PlacementRecord {
                occurrence_id: Default::default(),
                target,
                name: Some(name.into()),
                colour: tint.map(Into::into),
                location: Transform::from_kernel(location.pose()),
                bodies: None,
            }
        };
        let model = api::AssemblyModel {
            parts: vec![std::sync::Arc::new(api::Part::from_part(part)?)],
            layout: AssemblyLayout {
                occurrence_id: Default::default(),
                name: "model".into(),
                assemblies: vec![AssemblyDefinition {
                    occurrence_id: Default::default(),
                    name: "module".into(),
                    children: vec![placement(Definition::Part(0), "pair", offset, None)],
                }],
                roots: vec![
                    placement(
                        Definition::Assembly(0),
                        "left",
                        api::Location::IDENTITY,
                        Some(green),
                    ),
                    placement(Definition::Assembly(0), "right", offset, Some(blue)),
                ],
            },
        };
        let selected: Vec<_> = Run::from_saved_model(&model)?
            .chosen(None)
            .map_err(|error| anyhow::anyhow!("{}", error.message))?
            .iter()
            .map(|shown| shown.name.clone())
            .collect();
        let transfer = encode(&model, Format::Transfer, &selected, None)?;
        let golf::transfer::File::Model { model: wire } =
            golf::transfer::File::from_bytes(&transfer)?
        else {
            bail!("expected a complete model");
        };
        assert_eq!(wire.parts.len(), 1);
        let transfer = wire.read_assembly()?.assembly;

        let step = String::from_utf8(encode(&model, Format::Step, &selected, None)?)?;
        let read = api::AssemblyImport::from_step(step.as_bytes(), &Default::default())?;
        assert_eq!(read.model.parts.len(), 1);
        assert_eq!(read.model.parts[0].num_solids(), 2);
        assert_eq!(step.matches("=STYLED_ITEM('',").count(), 2);
        let step = golf::step_io::read(step.as_bytes(), &Default::default())?.assembly;

        for layout in [
            wire.layout.as_ref().context("expected authored layout")?,
            &read.model.layout,
        ] {
            let mut pending: Vec<_> = layout
                .roots
                .iter()
                .map(|row| (row, api::Location::IDENTITY.pose(), None))
                .collect();
            let mut placed_colours = Vec::new();
            while let Some((row, parent, inherited)) = pending.pop() {
                let pose = parent.compose(row.location.to_kernel()?)?;
                match row.target {
                    Definition::Part(_) => {
                        assert!(row.colour.is_none());
                        placed_colours.push((pose.translation().x, inherited));
                    }
                    Definition::Assembly(index) => pending.extend(
                        layout.assemblies[index]
                            .children
                            .iter()
                            .map(|child| (child, pose, row.colour.or(inherited))),
                    ),
                }
            }
            placed_colours.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert_eq!(
                placed_colours,
                [(8., Some(green.into())), (16., Some(blue.into()))]
            );
        }

        for assembly in [&transfer, &step] {
            let mut colours = Vec::new();
            for instance in assembly.body_instances() {
                let leaf = assembly.placed_body(instance.key)?;
                let part = assembly.part(leaf.part).context("expected placed part")?;
                for (face, _) in part.faces() {
                    let shells = part.face_shells(face)?;
                    if shells.iter().any(|shell| {
                        part.shell_owner(*shell).expect("the shell exists") == Some(leaf.owner)
                    }) {
                        colours.push(assembly.instance_face_colour(&instance, face)?);
                    }
                }
            }
            for (colour, count) in [(red, 12), (white, 2), (green, 5), (blue, 5)] {
                assert_eq!(
                    colours.iter().filter(|c| **c == Some(colour)).count(),
                    count
                );
            }
            assert_eq!(colours.len(), 24);
        }
        Ok(())
    }

    #[test]
    fn threads_are_notes_in_step_unless_asked_modelled_and_a_transfer_takes_no_choice() -> Result<()>
    {
        use golf::transfer::AssemblyLayout;
        use golf::transfer::Definition;
        use golf::transfer::PlacementRecord;

        let rod_model = |rod: api::Part| api::AssemblyModel {
            parts: vec![std::sync::Arc::new(rod)],
            layout: AssemblyLayout {
                occurrence_id: Default::default(),
                name: "model".into(),
                assemblies: Vec::new(),
                roots: vec![PlacementRecord {
                    occurrence_id: Default::default(),
                    target: Definition::Part(0),
                    name: Some("rod".into()),
                    location: Default::default(),
                    colour: None,
                    bodies: None,
                }],
            },
        };
        let rod = api::Part::threaded_rod("M6", 10., None, None)?;
        let cut_rod = rod.with_threads_modelled()?;
        let model = rod_model(rod);
        for parts in [Vec::new(), vec!["rod".to_owned()]] {
            let noted = |threads| -> Result<bool> {
                let step = String::from_utf8(encode(&model, Format::Step, &parts, threads)?)?;
                Ok(step.contains("SHAPE_ASPECT("))
            };
            assert!(noted(None)?);
            assert!(noted(Some(ThreadOutput::Cosmetic))?);
            assert!(!noted(Some(ThreadOutput::Modelled))?);
        }
        // A mesh with the threads modelled is the mesh of the rod with its thread cut.
        assert_eq!(
            encode(&model, Format::Stl, &[], Some(ThreadOutput::Modelled))?,
            encode(&rod_model(cut_rod), Format::Stl, &[], None)?
        );
        let refused = encode(&model, Format::Transfer, &[], Some(ThreadOutput::Modelled))
            .expect_err("a transfer file takes no thread choice");
        assert_eq!(
            refused.downcast_ref::<golf_session::TransferThreads>(),
            Some(&golf_session::TransferThreads)
        );
        Ok(())
    }

    #[test]
    fn step_and_transfer_export_restore_the_same_snapshot() {
        let root = tempfile::tempdir().expect("project");
        fixture::configure(root.path());
        let group = fixture::box_group("stand");
        let payload = root.path().join("build/stand");
        let fingerprint = fixture::save(&payload, &group, b"private");
        let transfer =
            write(root.path(), None, None, "transfer", &[], None).expect("export transfer");
        assert_eq!(transfer["artifact"], "stand");
        assert_eq!(transfer["fingerprint"], fingerprint);
        let dest = root.path().join("build/exports/stand.golf-transfer");
        assert_eq!(
            fs::read(dest).expect("read exported transfer"),
            fixture::expected_transfer(&group)
        );
        let result = write(root.path(), None, None, "step", &[], None).expect("export STEP");
        assert_eq!(result["fingerprint"], fingerprint);
        let dest = root.path().join("build/exports/stand.step");
        let step = fs::read(dest).expect("read exported STEP");
        let restored = api::import_step(&step, &Default::default()).expect("reopen STEP");
        assert_eq!(restored.num_parts(), 1);
        assert_eq!(
            fs::read_dir(payload.join("payloads"))
                .expect("payload files")
                .count(),
            1
        );
    }
}
