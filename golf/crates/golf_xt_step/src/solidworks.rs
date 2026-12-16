/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

use golf_sw_features::Assembly;
use golf_sw_features::Component;
use golf_xt::model::DEFAULT_PRECISION;
use golf_xt_extract::Extracted;

use crate::ConvertError;
use crate::Options;
use crate::Report;
use crate::SolidWorksReport;
use crate::convert;
use crate::writer::MM_PER_M;
use crate::writer::Placement;
use crate::writer::Product;
use crate::writer::Writer;

/// Limits expansion through independently saved sub-assembly files.
const MAX_DEPTH: usize = 32;
const MAX_COMPONENTS: usize = 100_000;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Source {
    path: PathBuf,
    embedded: Vec<String>,
}

type Configuration = (Option<String>, Option<i64>);
type Part = (Option<Product>, bool);

struct Resolver {
    root: PathBuf,
    by_name: Option<HashMap<String, Vec<PathBuf>>>,
}

impl Resolver {
    fn resolve(&mut self, folder: &Path, stored: &str) -> Option<PathBuf> {
        let normalized = stored.replace('\\', "/");
        let name = basename(&normalized);
        if name.is_empty() {
            return None;
        }
        let relative = !normalized.starts_with('/') && !normalized.split('/').next()?.contains(':');
        let in_tree = |candidate: &Path| {
            let path = candidate.canonicalize().ok()?;
            (path.starts_with(&self.root) && path.is_file()).then_some(path)
        };
        if relative && let Some(path) = in_tree(&folder.join(&normalized)) {
            return Some(path);
        }
        let files = self.by_name.get_or_insert_with(|| index_files(&self.root));
        let matches = files.get(&name.to_lowercase())?;
        let folded = normalized.to_lowercase();
        let matching_path = matches.iter().filter(|path| {
            relative
                && path
                    .strip_prefix(folder)
                    .ok()
                    .and_then(Path::to_str)
                    .is_some_and(|part| Path::new(&part.to_lowercase()) == Path::new(&folded))
        });
        matching_path
            .chain(matches.iter().filter(|path| path.starts_with(folder)))
            .chain(matches.iter().filter(|path| !path.starts_with(folder)))
            .find_map(|path| in_tree(path))
    }
}

fn index_files(root: &Path) -> HashMap<String, Vec<PathBuf>> {
    let mut paths = vec![root.to_owned()];
    let mut names = HashMap::<String, Vec<PathBuf>>::new();
    while let Some(folder) = paths.pop() {
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                paths.push(entry.path());
            } else if kind.is_file()
                && let Some(name) = entry.file_name().to_str()
            {
                names
                    .entry(name.to_lowercase())
                    .or_default()
                    .push(entry.path());
            }
        }
    }
    for paths in names.values_mut() {
        paths.sort_by(|a, b| {
            a.components()
                .count()
                .cmp(&b.components().count())
                .then(a.cmp(b))
        });
    }
    names
}

fn basename(stored: &str) -> &str {
    stored.rsplit(['\\', '/']).next().unwrap_or_default()
}

struct Tree<'a> {
    assembly: &'a Assembly,
    children: Vec<Vec<usize>>,
}

impl<'a> Tree<'a> {
    fn new(assembly: &'a Assembly) -> Self {
        let mut children = vec![Vec::new(); assembly.components.len() + 1];
        for (index, component) in assembly.components.iter().enumerate() {
            children[component.parent.map_or(0, |parent| parent + 1)].push(index);
        }
        Self { assembly, children }
    }
}

struct Loader {
    resolver: Resolver,
    writer: Writer,
    report: Report,
    diagnostics: SolidWorksReport,
    requests: HashMap<(Source, Configuration), Part>,
    products: HashMap<(Source, Vec<usize>), Option<Product>>,
    ancestors: Vec<Source>,
    visited: usize,
    fit_tolerance: f64,
}

pub(crate) fn convert_assembly(
    path: &Path,
    extracted: &Extracted,
    options: &Options,
) -> Result<crate::Converted, ConvertError> {
    let tree =
        golf_sw_features::read_assembly(extracted, None).ok_or(ConvertError::NoComponentTree)?;
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let root = folder.canonicalize().map_err(|source| ConvertError::File {
        path: folder.to_owned(),
        source,
    })?;
    let source = Source {
        path: path.canonicalize().map_err(|source| ConvertError::File {
            path: path.to_owned(),
            source,
        })?,
        embedded: Vec::new(),
    };
    let mut loader = Loader {
        resolver: Resolver {
            root,
            by_name: None,
        },
        writer: Writer::new(&options.name),
        report: Report::default(),
        diagnostics: SolidWorksReport::default(),
        requests: HashMap::new(),
        products: HashMap::new(),
        ancestors: vec![source],
        visited: 0,
        fit_tolerance: options.fit_tolerance,
    };
    loader.diagnostics.tree_truncated = tree.truncated;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    if loader
        .assembly(&Tree::new(&tree), 0, extracted, &name, 0)
        .is_none()
    {
        loader.report.solidworks_assembly = Some(loader.diagnostics);
        return Err(ConvertError::EmptyAssembly(Box::new(loader.report)));
    }
    loader.report.solidworks_assembly = Some(loader.diagnostics);
    Ok(crate::Converted {
        step: loader.writer.finish(),
        report: loader.report,
    })
}

impl Loader {
    fn assembly(
        &mut self,
        tree: &Tree<'_>,
        parent: usize,
        container: &Extracted,
        name: &str,
        depth: usize,
    ) -> Option<Product> {
        if depth > MAX_DEPTH {
            self.diagnostics.tree_truncated = true;
            return None;
        }
        let mut children = Vec::new();
        for &index in &tree.children[parent] {
            let component = &tree.assembly.components[index];
            if component.suppressed {
                continue;
            }
            if self.visited == MAX_COMPONENTS {
                self.diagnostics.tree_truncated = true;
                break;
            }
            self.visited += 1;
            match self.component(tree, index, container, depth) {
                Ok(child) => children.push(child),
                Err(error) => {
                    self.report.instances_not_placed += 1;
                    let file = basename(&component.path);
                    let instance = &component.instance;
                    *self
                        .diagnostics
                        .components_left_out
                        .entry(format!("{instance} ({file}): {error}"))
                        .or_default() += 1;
                }
            }
        }
        if children.is_empty() {
            return None;
        }
        Some(self.write_assembly(name, &children))
    }

    fn write_assembly(&mut self, name: &str, children: &[(Product, Placement)]) -> Product {
        self.report.assemblies_written += 1;
        self.report.instances_placed += children.len();
        self.writer.assembly(name, DEFAULT_PRECISION, children)
    }

    fn component(
        &mut self,
        tree: &Tree<'_>,
        index: usize,
        container: &Extracted,
        depth: usize,
    ) -> Result<(Product, Placement), ComponentError> {
        let component = &tree.assembly.components[index];
        let (source, embedded) = self.source(component, container).ok_or_else(|| {
            self.diagnostics.components_missing += 1;
            if component.virtual_component {
                ComponentError::VirtualMissing
            } else {
                ComponentError::Missing
            }
        })?;
        self.diagnostics.components_found += 1;
        let placement = placement(component).ok_or_else(|| {
            self.report.instances_not_rigid += 1;
            ComponentError::NonRigid
        })?;
        let is_assembly = component.doc_type.eq_ignore_ascii_case("ASSEMBLY")
            || Path::new(basename(&component.path))
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("sldasm"));
        let product = if is_assembly {
            if self.ancestors.contains(&source) {
                return Err(ComponentError::Cycle);
            }
            let child = extract(&source, embedded)?;
            self.ancestors.push(source);
            let product = if tree.children[index + 1].is_empty() {
                golf_sw_features::read_assembly_for_configuration(
                    &child,
                    component.configuration_name.as_deref(),
                    component.configuration_id,
                )
                .and_then(|(assembly, fell_back)| {
                    self.diagnostics.tree_truncated |= assembly.truncated;
                    if fell_back {
                        self.configuration_missing(component);
                    }
                    self.assembly(&Tree::new(&assembly), 0, &child, &component.name, depth + 1)
                })
            } else {
                self.assembly(tree, index + 1, &child, &component.name, depth + 1)
            };
            self.ancestors.pop();
            product
        } else {
            let (product, fallback) = self.part(component, source, embedded)?;
            if fallback {
                self.configuration_missing(component);
            }
            product
        };
        Ok((product.ok_or(ComponentError::NoGeometry)?, placement))
    }

    fn source<'a>(
        &mut self,
        component: &Component,
        container: &'a Extracted,
    ) -> Option<(Source, Option<&'a [u8]>)> {
        let owner = self.ancestors.last()?;
        if component.virtual_component {
            let name = Path::new(basename(&component.path)).file_stem()?.to_str()?;
            let base = name.split('^').next()?;
            let section = container.sections.iter().find(|section| {
                section
                    .name
                    .split_once('/')
                    .is_some_and(|(prefix, stored)| {
                        prefix.eq_ignore_ascii_case("VirtualComp")
                            && (stored.eq_ignore_ascii_case(base)
                                || stored.eq_ignore_ascii_case(name))
                    })
            })?;
            let mut source = owner.clone();
            source.embedded.push(section.name.clone());
            Some((source, Some(section.data.as_deref()?)))
        } else {
            let folder = owner
                .path
                .parent()
                .filter(|p| p.starts_with(&self.resolver.root))
                .unwrap_or(&self.resolver.root)
                .to_owned();
            let path = self.resolver.resolve(&folder, &component.path)?;
            Some((
                Source {
                    path,
                    embedded: Vec::new(),
                },
                None,
            ))
        }
    }

    fn part(
        &mut self,
        component: &Component,
        source: Source,
        embedded: Option<&[u8]>,
    ) -> Result<Part, ComponentError> {
        let config = (
            component.configuration_name.clone(),
            component.configuration_id,
        );
        let request = (source, config);
        if let Some(&part) = self.requests.get(&request) {
            return Ok(part);
        }
        let extracted = extract(&request.0, embedded)?;
        let (streams, fallback) = part_streams(&extracted, &request.1);
        let key = (request.0.clone(), streams);
        let product = if let Some(&product) = self.products.get(&key) {
            product
        } else {
            let parsed = key
                .1
                .iter()
                .map(|&index| crate::parse_stream(&extracted.streams[index]))
                .collect::<Result<Vec<_>, _>>()?;
            let start = self.report.bodies.len();
            // The display state describes the configuration last active, whose streams these are
            // only when they are the main ones.
            let (appearances, holes) = if key.1 == extracted.part.streams {
                (
                    golf_sw_features::appearances(&extracted),
                    golf_sw_features::threads(&extracted),
                )
            } else {
                (Vec::new(), golf_sw_features::PartThreads::default())
            };
            let mut threads = convert::Threads::new(&holes);
            for (file, cut_short) in parsed {
                self.report.streams_cut_short += usize::from(cut_short);
                let index = self.report.streams;
                convert::stream(
                    &file,
                    index,
                    self.fit_tolerance,
                    &appearances,
                    &mut threads,
                    &mut self.writer,
                    &mut self.report,
                );
            }
            threads.finish(&mut self.writer, &mut self.report);
            let bodies = self.report.bodies[start..].iter().map(|body| Product {
                definition: body.product_definition,
                representation: body.representation,
            });
            let product = match self.report.bodies.len() - start {
                0 => None,
                1 => bodies.into_iter().next(),
                _ => {
                    let children = bodies
                        .map(|body| (body, Placement::IDENTITY))
                        .collect::<Vec<_>>();
                    Some(self.write_assembly(&component.name, &children))
                }
            };
            self.products.insert(key, product);
            product
        };
        self.requests.insert(request, (product, fallback));
        Ok((product, fallback))
    }

    fn configuration_missing(&mut self, component: &Component) {
        let config = component
            .configuration_name
            .clone()
            .or_else(|| component.configuration_id.map(|id| id.to_string()))
            .unwrap_or_default();
        let file = basename(&component.path);
        *self
            .diagnostics
            .configurations_not_found
            .entry(format!("{file} ({config})"))
            .or_default() += 1;
    }
}

fn extract(source: &Source, embedded: Option<&[u8]>) -> Result<Extracted, ComponentError> {
    let extracted = match embedded {
        Some(bytes) => golf_xt_extract::extract(bytes),
        None => {
            let bytes = fs::read(&source.path)?;
            golf_xt_extract::extract(&bytes)
        }
    }?;
    Ok(extracted)
}

fn part_streams(extracted: &Extracted, config: &Configuration) -> (Vec<usize>, bool) {
    let (name, id) = config;
    let wanted = name
        .as_deref()
        .and_then(|name| {
            extracted
                .configurations
                .iter()
                .find(|c| {
                    c.name
                        .as_deref()
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
                })
                .map(|c| c.id)
        })
        .or_else(|| {
            let id = u32::try_from((*id)?).ok()?;
            extracted
                .configurations
                .iter()
                .find(|c| c.id == id && (name.is_none() || c.name.is_none()))
                .map(|c| c.id)
        });
    let streams = wanted.map(|id| extracted.part_streams_for_configuration(id));
    match streams.filter(|streams| !streams.is_empty()) {
        Some(streams) => (streams, false),
        None => (
            extracted.part.streams.clone(),
            name.is_some() || id.is_some(),
        ),
    }
}

fn placement(component: &Component) -> Option<Placement> {
    if component.is_rigid(convert::RIGID_TOLERANCE) == Some(false) {
        return None;
    }
    let Some(t) = component.transform else {
        return Some(Placement::IDENTITY);
    };
    let origin = [t[12], t[13], t[14]];
    if !origin.iter().all(|x| (x * MM_PER_M).is_finite()) {
        return None;
    }
    // SolidWorks acts on row vectors, so its rows are STEP's transformed axes.
    Some(Placement {
        origin,
        axis: [t[8], t[9], t[10]],
        reference: [t[0], t[1], t[2]],
    })
}

#[derive(Debug, thiserror::Error)]
enum ComponentError {
    #[error("component file not found")]
    Missing,
    #[error("embedded virtual component not found or unreadable")]
    VirtualMissing,
    #[error("component transform is malformed or not rigid")]
    NonRigid,
    #[error("sub-assembly refers to an ancestor")]
    Cycle,
    #[error("component holds no writable geometry")]
    NoGeometry,
    #[error("could not read component file: {0}")]
    Read(#[from] std::io::Error),
    #[error("could not extract component file: {0}")]
    Extract(#[from] golf_xt_extract::ExtractError),
    #[error(transparent)]
    Convert(#[from] ConvertError),
}
