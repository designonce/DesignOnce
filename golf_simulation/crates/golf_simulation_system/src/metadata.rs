/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use itertools::Itertools;
use serde::Deserialize;
use serde::Serialize;

use crate::Result;
use crate::compile::Model;
use crate::compile::Owner;
use crate::compile::VarKind;
use crate::expr::describe;
use crate::spec::ChangeClass;
use crate::spec::ComponentSpec;
use crate::spec::Direction;
use crate::spec::Domain;
use crate::spec::ElementLaw;
use crate::spec::ModelSpec;
use crate::spec::MonitorKind;
use crate::spec::Settings;

/// Two BLAKE3 digests of a [`ModelSpec`], in hex, that tell whether two models or two parameter
/// sets are the same.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Digests {
    /// The digest of the spec in JSON canonical form (JCS, RFC 8785), without parameter values.
    pub model: String,
    /// The digest of the parameter values, in their declared units, by id.
    pub parameters: String,
}

pub(crate) fn digests(spec: &ModelSpec) -> Result<Digests> {
    let mut value = serde_json::to_value(spec)?;
    if let Some(parameters) = value.get_mut("parameters").and_then(|p| p.as_array_mut()) {
        parameters
            .iter_mut()
            .filter_map(|p| p.as_object_mut())
            .for_each(|p| {
                p.remove("value");
            });
    }
    let model = blake3::hash(&serde_jcs::to_vec(&value)?)
        .to_hex()
        .to_string();
    let parameters = parameter_digest(spec.parameters.iter().map(|p| (p.id.as_str(), p.value)))?;
    Ok(Digests { model, parameters })
}

/// The digest of parameter values in their declared units.
pub(crate) fn parameter_digest<'a>(values: impl Iterator<Item = (&'a str, f64)>) -> Result<String> {
    let map = values.collect::<BTreeMap<_, _>>();
    Ok(blake3::hash(&serde_jcs::to_vec(&map)?).to_hex().to_string())
}

/// One named variable of a [`Metadata`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VariableMeta {
    /// The variable's id.
    pub id: String,
    /// What kind of variable it is.
    pub kind: VarKind,
    /// The unit its values are read and set in.
    pub unit: String,
    /// What computes or holds it.
    pub owner: Owner,
    /// The [`path`](ComponentSpec::path) of the component it belongs to.
    pub component: Option<String>,
    /// Where the host defined it, or its component's source.
    pub source: Option<String>,
    /// The defining expression, for signals, states (derivative), discrete updates and delays.
    pub expression: Option<String>,
    /// Signals only: `a` before the network, `c` after its first stage, `f` after the solve.
    pub stage: Option<String>,
    /// Ids of the signals, states, events, monitors and elements that read this variable.
    pub readers: Vec<String>,
}

/// One parameter of a [`Metadata`], as its spec gives it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParameterMeta {
    /// The parameter's id.
    pub id: String,
    /// The unit of `value`.
    pub unit: String,
    /// The spec's value, in `unit`.
    pub value: f64,
    /// How a change to the value applies during a run.
    pub change: ChangeClass,
    /// The [`path`](ComponentSpec::path) of the component it belongs to.
    pub component: Option<String>,
    /// Where the value comes from, such as a datasheet.
    pub provenance: Option<String>,
}

/// One node of the network in a [`Metadata`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NodeMeta {
    /// The node's id.
    pub id: String,
    /// The node's domain.
    pub domain: Domain,
    /// Whether the node is a reference, with across value and position 0.
    pub reference: bool,
}

/// One node an element acts on, in an [`ElementMeta`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TermMeta {
    /// The node's id.
    pub node: String,
    /// The term's ratio as text, such as `"1"` or `"-r"`.
    pub ratio: String,
    /// False when the element's force does not act on the node.
    pub reaction: bool,
}

/// One element of the network in a [`Metadata`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ElementMeta {
    /// The element's id.
    pub id: String,
    /// The element's law as its JSON `kind`, such as `"spring_damper"`.
    pub kind: String,
    /// The [`path`](ComponentSpec::path) of the component it belongs to.
    pub component: Option<String>,
    /// The nodes it acts on, with their ratios: `a` then `b` when the spec gives no `terms`.
    pub terms: Vec<TermMeta>,
}

/// One event of a [`Metadata`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventMeta {
    /// The event's id.
    pub id: String,
    /// The guard expression as text.
    pub guard: String,
    /// Which zero crossings of the guard fire the event.
    pub direction: Direction,
    /// The half-width of the band around zero the guard must pass, in the SI unit of the guard.
    pub hysteresis: f64,
    /// Events that fire at the same time apply in increasing priority, then by id.
    pub priority: i64,
}

/// One monitor of a [`Metadata`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MonitorMeta {
    /// The monitor's id.
    pub id: String,
    /// What the monitor measures.
    pub kind: MonitorKind,
    /// The unit of its result.
    pub unit: String,
    /// The expression it reads, as text.
    pub expression: String,
}

/// What joins the nodes of a [`GroupMeta`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    /// Joined by ideal transformers for the whole run.
    Transformer,
    /// Joined while the lock is enabled.
    Lock,
}

/// Mechanical nodes that move as one coordinate, and the elements that join them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupMeta {
    /// What joins the nodes.
    pub kind: GroupKind,
    /// Node ids, without reference nodes.
    pub members: Vec<String>,
    /// Ids of the transformers, or of the one lock, that join the nodes.
    pub elements: Vec<String>,
}

/// What a viewer needs to show the model: hierarchy, variables, connections and digests.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Metadata {
    /// The version of this crate that compiled the model.
    pub crate_version: String,
    /// The spec's [`name`](ModelSpec::name).
    pub name: String,
    /// The spec's [`Settings`].
    pub settings: Settings,
    /// The digests of the spec and its parameter values.
    pub digests: Digests,
    /// The spec's components, the host's hierarchy that variables refer to by path.
    pub components: Vec<ComponentSpec>,
    /// Every named variable, in value-slot order: its kind, unit, owner, expression and readers.
    pub variables: Vec<VariableMeta>,
    /// The spec's parameters with their values, units and [`ChangeClass`].
    pub parameters: Vec<ParameterMeta>,
    /// The network's nodes, with their domains and whether each is a reference.
    pub nodes: Vec<NodeMeta>,
    /// The network's elements, each with the nodes it acts on and the ratio on each.
    pub elements: Vec<ElementMeta>,
    /// The spec's events, with their guards as text.
    pub events: Vec<EventMeta>,
    /// The spec's monitors, with their units and expressions as text.
    pub monitors: Vec<MonitorMeta>,
    /// Mechanical nodes that move as one: one group for each set of nodes that ideal transformers
    /// join, then one for each lock.
    #[serde(default)]
    pub groups: Vec<GroupMeta>,
}

impl Metadata {
    pub(crate) fn build(model: &Model, stages: [&Vec<usize>; 3]) -> Metadata {
        let spec = &model.spec;
        let readers_of = spec
            .signals
            .iter()
            .map(|s| (s.id.as_str(), &s.expr))
            .chain(spec.states.iter().map(|s| (s.id.as_str(), &s.derivative)))
            .chain(
                spec.discrete
                    .iter()
                    .filter_map(|d| d.update.as_ref().map(|u| (d.id.as_str(), u))),
            )
            .chain(spec.delays.iter().map(|d| (d.id.as_str(), &d.input)))
            .chain(spec.events.iter().map(|e| (e.id.as_str(), &e.guard)))
            .chain(spec.monitors.iter().map(|m| (m.id.as_str(), &m.expr)))
            .chain(
                crate::network::NetworkLayout::continuous_exprs(&spec.network)
                    .into_iter()
                    .map(|(id, _, e)| (id, e)),
            );
        let mut readers: HashMap<&str, Vec<String>> = HashMap::new();
        for (reader, e) in readers_of {
            e.for_each_ref(&mut |id| readers.entry(id).or_default().push(reader.to_string()));
        }
        let mut expressions: HashMap<&str, String> = HashMap::new();
        spec.signals.iter().for_each(|s| {
            expressions.insert(&s.id, describe(&s.expr));
        });
        spec.states.iter().for_each(|s| {
            expressions.insert(&s.id, describe(&s.derivative));
        });
        spec.discrete.iter().for_each(|d| {
            if let Some(update) = &d.update {
                expressions.insert(&d.id, describe(update));
            }
        });
        spec.delays.iter().for_each(|d| {
            expressions.insert(&d.id, describe(&d.input));
        });
        let stage_of = stages
            .iter()
            .zip(["a", "c", "f"])
            .flat_map(|(order, name)| {
                order
                    .iter()
                    .map(move |&i| (spec.signals[i].id.as_str(), name))
            })
            .collect::<HashMap<_, _>>();
        let variables = model
            .names
            .vars
            .iter()
            .map(|v| VariableMeta {
                id: v.id.clone(),
                kind: v.kind,
                unit: v.unit_text.clone(),
                owner: v.owner,
                component: v.origin.component.clone(),
                source: v.origin.source.clone(),
                expression: expressions.get(v.id.as_str()).cloned(),
                stage: stage_of.get(v.id.as_str()).map(|s| s.to_string()),
                readers: readers.remove(v.id.as_str()).unwrap_or_default(),
            })
            .collect();
        let elements: Vec<ElementMeta> = spec
            .network
            .elements
            .iter()
            .map(|e| {
                let terms = match &e.terms {
                    Some(terms) => terms
                        .iter()
                        .map(|t| TermMeta {
                            node: t.node.clone(),
                            ratio: t.ratio.as_ref().map_or("1".to_string(), describe),
                            reaction: t.reaction,
                        })
                        .collect(),
                    None => e
                        .a
                        .iter()
                        .map(|a| TermMeta {
                            node: a.clone(),
                            ratio: e.ra.as_ref().map_or("1".to_string(), describe),
                            reaction: true,
                        })
                        .chain(e.b.iter().map(|b| TermMeta {
                            node: b.clone(),
                            ratio: format!("-{}", e.rb.as_ref().map_or("1".to_string(), describe)),
                            reaction: true,
                        }))
                        .collect(),
                };
                ElementMeta {
                    id: e.id.clone(),
                    kind: e.law.kind_name().to_string(),
                    component: e.component.clone(),
                    terms,
                }
            })
            .collect();
        let groups = groups(spec, &elements);
        Metadata {
            crate_version: option_env!("CARGO_PKG_VERSION")
                .unwrap_or("0.1.0")
                .to_string(),
            name: spec.name.clone(),
            settings: spec.settings.clone(),
            digests: model.digests.clone(),
            components: spec.components.clone(),
            variables,
            parameters: spec
                .parameters
                .iter()
                .map(|p| ParameterMeta {
                    id: p.id.clone(),
                    unit: p.unit.clone(),
                    value: p.value,
                    change: p.change,
                    component: p.component.clone(),
                    provenance: p.provenance.clone(),
                })
                .collect(),
            nodes: spec
                .network
                .nodes
                .iter()
                .map(|n| NodeMeta {
                    id: n.id.clone(),
                    domain: n.domain,
                    reference: n.reference,
                })
                .collect(),
            elements,
            events: spec
                .events
                .iter()
                .map(|e| EventMeta {
                    id: e.id.clone(),
                    guard: describe(&e.guard),
                    direction: e.direction,
                    hysteresis: e.hysteresis,
                    priority: e.priority,
                })
                .collect(),
            monitors: spec
                .monitors
                .iter()
                .zip(&model.monitors)
                .map(|(m, info)| MonitorMeta {
                    id: m.id.clone(),
                    kind: m.kind,
                    unit: info.unit_text.clone(),
                    expression: describe(&m.expr),
                })
                .collect(),
            groups,
        }
    }
}

/// One group for each set of nodes that ideal transformers join, then one for each lock.
fn groups(spec: &ModelSpec, elements: &[ElementMeta]) -> Vec<GroupMeta> {
    let reference = spec
        .network
        .nodes
        .iter()
        .filter(|n| n.reference)
        .map(|n| n.id.as_str())
        .collect::<HashSet<_>>();
    let moving = |e: &'_ ElementMeta| {
        e.terms
            .iter()
            .map(|t| t.node.clone())
            .filter(|n| !reference.contains(n.as_str()))
            .unique()
            .collect_vec()
    };
    let laws = spec.network.elements.iter().map(|e| &e.law).zip(elements);
    let mut joined: Vec<GroupMeta> = Vec::new();
    for (_, e) in laws
        .clone()
        .filter(|(law, _)| matches!(law, ElementLaw::IdealTransformer { .. }))
    {
        let nodes = moving(e);
        let (touching, rest) = joined
            .into_iter()
            .partition::<Vec<_>, _>(|g| g.members.iter().any(|m| nodes.contains(m)));
        let mut group = touching.into_iter().fold(
            GroupMeta {
                kind: GroupKind::Transformer,
                members: Vec::new(),
                elements: Vec::new(),
            },
            |mut group, g| {
                group.members.extend(g.members);
                group.elements.extend(g.elements);
                group
            },
        );
        group.members = group.members.into_iter().chain(nodes).unique().collect();
        group.elements.push(e.id.clone());
        joined = rest;
        joined.push(group);
    }
    joined
        .into_iter()
        .chain(
            laws.filter(|(law, _)| matches!(law, ElementLaw::Lock { .. }))
                .map(|(_, e)| GroupMeta {
                    kind: GroupKind::Lock,
                    members: moving(e),
                    elements: vec![e.id.clone()],
                }),
        )
        .collect()
}
