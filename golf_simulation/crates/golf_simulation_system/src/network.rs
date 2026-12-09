/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The lumped physical network. Ideal transformers and enabled locks join mechanical nodes into
//! groups that move as one coordinate. Electrical, hydraulic and thermal nodes with storage hold
//! their across value as a state; those without storage are solved by modified nodal analysis.

use std::collections::HashMap;
use std::collections::HashSet;

use serde::Deserialize;
use serde::Serialize;

use crate::Error;
use crate::ExprUnitsDetails;
use crate::ImplicitRelationDetails;
use crate::InvalidDetails;
use crate::Origin;
use crate::Problem;
use crate::Result;
use crate::UnknownDetails;
use crate::compile::Names;
use crate::compile::Owner;
use crate::compile::VarKind;
use crate::expr::ExprSite;
use crate::expr::Lowerer;
use crate::expr::ProgramBuilder;
use crate::expr::Reads;
use crate::linalg;
use crate::spec::Domain;
use crate::spec::ElementLaw;
use crate::spec::ElementSpec;
use crate::spec::Expr;
use crate::spec::ModelSpec;
use crate::spec::NetworkSpec;
use crate::units::Dim;
use crate::units::Unit;

/// A constraint loop is consistent when its coefficients cancel to this fraction of their size:
/// the design's tolerance, far above the rounding of a product of a few ratios.
const LOOP_TOLERANCE: f64 = 1e-12;

/// The energy balance of a run's physical network at its current time, each term in joules.
///
/// [`Run::energy`](crate::Run::energy) gives it. "Since reset" means since the run started or was
/// last reset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Energy {
    /// The run's time, in seconds.
    pub time: f64,
    /// Kinetic energy of the mechanical nodes, ½·m·v² or ½·J·ω².
    pub kinetic: f64,
    /// Springs and stops.
    pub spring: f64,
    /// Electrical capacitances, ½·C·u².
    pub capacitor: f64,
    /// Hydraulic capacitances, ½·C·p².
    pub hydraulic: f64,
    /// Inductors, ½·L·i².
    pub inductor: f64,
    /// Presliding friction, ½·k·z² with k = limit/z_max.
    pub friction: f64,
    /// Heat capacities, C·T above the temperatures at reset.
    pub heat: f64,
    /// The sum of the stored terms above, with `heat` above its value at reset.
    pub stored: f64,
    /// Work done on the network by sources since reset.
    pub external_work: f64,
    /// Energy dissipated by dampers, dissipators, friction, stops and resistors since reset, and
    /// heat that left through thermal references.
    pub dissipated: f64,
    /// Energy lost at lock events since reset.
    pub event_dissipation: f64,
    /// Change of spring, stop and friction energy from their stiffness, preload, stop limits or
    /// friction limits changing; exactly 0 while those stay constant.
    pub parametric_work: f64,
    /// Change in stored energy since reset, less external work, plus dissipation, less
    /// parametric work.
    pub residual: f64,
    /// States and couplings whose energy the network does not account for.
    pub unaccounted: Vec<String>,
}

/// Stored energy terms in J; `heat` is C·T from absolute zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Stored {
    pub kinetic: f64,
    pub spring: f64,
    pub capacitor: f64,
    pub hydraulic: f64,
    pub inductor: f64,
    pub friction: f64,
    pub heat: f64,
}

impl Stored {
    pub fn total(self) -> f64 {
        self.kinetic
            + self.spring
            + self.capacitor
            + self.hydraulic
            + self.inductor
            + self.friction
            + self.heat
    }
}

/// The evaluation stage that produces a network variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum NetStage {
    /// Through values of `spring_damper`, `damper` and `stop`: states and stage (a) signals.
    One,
    /// Through values of `source`, `friction` and `dissipator`: may read stage (c) signals.
    Two,
    /// Accelerations, reactions, inertial through values and the node equations.
    Solve,
}

fn is_mechanical(domain: Domain) -> bool {
    matches!(domain, Domain::Translational | Domain::Rotational)
}

fn position_dim(domain: Domain) -> Dim {
    match domain {
        Domain::Translational => Dim::LENGTH,
        _ => Dim::NONE,
    }
}

/// Across and through units of a domain.
fn domain_units(domain: Domain) -> (&'static str, &'static str) {
    match domain {
        Domain::Translational => ("m/s", "N"),
        Domain::Rotational => ("rad/s", "N·m"),
        Domain::Electrical => ("V", "A"),
        Domain::Hydraulic => ("Pa", "m^3/s"),
        Domain::Thermal => ("K", "W"),
    }
}

fn across_dim(domain: Domain) -> Dim {
    match domain {
        Domain::Translational => Dim([1, 0, -1, 0, 0]),
        Domain::Rotational => Dim([0, 0, -1, 0, 0]),
        Domain::Electrical => Dim([2, 1, -3, -1, 0]),
        Domain::Hydraulic => Dim([-1, 1, -2, 0, 0]),
        Domain::Thermal => Dim([0, 0, 0, 0, 1]),
    }
}

fn through_dim(domain: Domain) -> Dim {
    match domain {
        Domain::Translational => Dim::FORCE,
        Domain::Rotational => Dim::ENERGY,
        Domain::Electrical => Dim([0, 0, 0, 1, 0]),
        Domain::Hydraulic => Dim([3, 0, -1, 0, 0]),
        Domain::Thermal => Dim::POWER,
    }
}

fn through_text(dim: Dim) -> String {
    match dim {
        Dim::FORCE => "N".to_string(),
        Dim::ENERGY => "N·m".to_string(),
        other => other.to_string(),
    }
}

fn displacement_text(dim: Dim) -> String {
    match dim {
        Dim::LENGTH => "m".to_string(),
        Dim::NONE => "rad".to_string(),
        other => other.to_string(),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct NodeLayout {
    pub id: String,
    pub domain: Domain,
    pub reference: bool,
    pub absolute: bool,
    pub storage: bool,
    pub across: usize,
    /// Mechanical nodes only.
    pub position: Option<usize>,
    /// The acceleration variable of a mechanical node, or the slot of the across value's rate of
    /// a non-mechanical node with storage.
    pub rate: usize,
    pub origin: Origin,
    /// The total storage on the node, zero for a mechanical node without storage.
    pub mass_slot: u32,
    pub initial_across_slot: u32,
    pub initial_position_slot: u32,
    /// Index in [`NetworkLayout::states`] of the across state; a mechanical position follows it.
    pub state: Option<usize>,
    /// Row of a non-mechanical node without storage in the node equations.
    pub row: Option<usize>,
}

impl NodeLayout {
    /// A node whose across value is known before the node equations are solved.
    fn fixed(&self) -> bool {
        self.reference || self.storage
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Law {
    Storage {
        value: u32,
    },
    SpringDamper {
        k: u32,
        c: Option<u32>,
        preload: Option<u32>,
        tension_only: bool,
    },
    Damper {
        c: u32,
    },
    Source {
        value: u32,
    },
    Dissipator {
        value: u32,
    },
    Friction {
        limit: u32,
        z_max: u32,
        c: Option<u32>,
        viscous: Option<u32>,
        z: usize,
        rate: u32,
        slip: usize,
    },
    Stop {
        lo: u32,
        hi: u32,
        k: u32,
        c: u32,
        penetration: usize,
    },
    Lock {
        enabled: bool,
    },
    /// A mechanical ideal transformer; its ratio is folded into the first term.
    Transformer,
    /// A `source` between non-mechanical nodes.
    NetSource {
        value: u32,
    },
    Resistor {
        r: u32,
        heat: Option<usize>,
    },
    AcrossSource {
        value: u32,
    },
    Inductor {
        l: u32,
        rate: u32,
    },
    /// An ideal transformer between non-mechanical nodes: e_b = r·e_a.
    NetTransformer {
        ratio: u32,
    },
    /// An ideal transformer from a non-mechanical node `a` to a mechanical node `b`: the force on
    /// `b` is r·e_a and the through value leaving `a` is r·v_b.
    Piston {
        ratio: u32,
    },
    /// From a non-mechanical node `a` to a mechanical node `b`: e_a = k·v_b and the force on `b`
    /// is k times the through value leaving `a`.
    Gyrator {
        k: u32,
    },
}

/// One node of an element, with `ratio = sign · values[slot]`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Term {
    pub node: usize,
    pub slot: u32,
    pub sign: f64,
    /// False when the element's force does not act on the node.
    pub reaction: bool,
}

impl Term {
    fn alpha(&self, v: &[f64]) -> f64 {
        self.sign * v[self.slot as usize]
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ElementLayout {
    pub id: String,
    pub kind: &'static str,
    pub domain: Domain,
    /// The storage node of a `storage` element.
    pub node: Option<usize>,
    /// Terms of a mechanical element on non-reference nodes; reference terms are dropped.
    pub terms: Vec<Term>,
    /// Terminals of a non-mechanical or cross-domain element; `a` is the non-mechanical one.
    pub ends: [usize; 2],
    pub through: usize,
    pub power: usize,
    pub origin: Origin,
    pub law: Law,
    /// Row of the element's unknown through value in the node equations.
    pub row: Option<usize>,
    /// Index in [`NetworkLayout::states`] of an inductor's current or a friction's presliding
    /// state.
    pub state: Option<usize>,
}

impl ElementLayout {
    fn stage(&self) -> NetStage {
        match self.law {
            Law::SpringDamper { .. } | Law::Damper { .. } | Law::Stop { .. } => NetStage::One,
            Law::Source { .. }
            | Law::Dissipator { .. }
            | Law::Friction { .. }
            | Law::NetSource { .. } => NetStage::Two,
            _ => NetStage::Solve,
        }
    }

    /// Relative displacement and velocity.
    fn relative(&self, nodes: &[NodeLayout], v: &[f64]) -> (f64, f64) {
        self.terms.iter().fold((0., 0.), |(d, w), t| {
            let r = t.alpha(v);
            let n = &nodes[t.node];
            (d + r * n.position.map_or(0., |p| v[p]), w + r * v[n.across])
        })
    }

    fn velocity(&self, nodes: &[NodeLayout], v: &[f64]) -> f64 {
        self.terms
            .iter()
            .map(|t| t.alpha(v) * v[nodes[t.node].across])
            .sum()
    }
}

/// A continuous state the network owns.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NetworkState {
    /// The named variable, or `None` for the energy accumulators.
    pub var: Option<usize>,
    pub slot: u32,
    pub deriv_slot: u32,
    pub initial_slot: u32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct NetworkLayout {
    pub nodes: Vec<NodeLayout>,
    pub elements: Vec<ElementLayout>,
    /// Which stage computes each network output variable; states are absent.
    pub output_stage: HashMap<usize, NetStage>,
    /// In W; set when lowered.
    pub external_power_slot: u32,
    pub dissipated_power_slot: u32,
    /// Power that dissipators put into the network (F·w < 0), in W.
    pub generated_power_slot: u32,
    pub states: Vec<NetworkState>,
    /// Indices in `states` of the accumulators of external work and dissipation.
    pub external_work_state: usize,
    pub dissipated_state: usize,
    /// Element indices of `lock` elements.
    pub locks: Vec<usize>,
    transformers: Vec<usize>,
    frictions: Vec<usize>,
    /// `spring_damper`, `stop` and `friction` elements, in the order of [`ElasticSample`]s.
    pub elastic: Vec<usize>,
    /// Mechanical elements whose through value acts on their terms.
    force_elements: Vec<usize>,
    /// Non-mechanical and cross-domain elements, solved after the node equations.
    domain_elements: Vec<usize>,
    storage_elements: Vec<usize>,
    domain_storage_nodes: Vec<usize>,
    free_nodes: Vec<usize>,
    /// Unknowns of the node equations: free node across values, then element through values.
    mna_size: usize,
    /// Consistent constraint loops, found with every lock enabled.
    pub redundant: Vec<String>,
    /// Modelling statements about elements: regularizations and contact laws.
    pub notes: Vec<String>,
}

/// Network state that the run owns and checkpoints, beyond continuous states.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct NetworkRunState {
    pub locks: Vec<bool>,
    /// By node: position less ratio × the group's first node's position, recorded when the
    /// node's group last formed.
    pub offsets: Vec<f64>,
    pub event_dissipation: f64,
    pub parametric_work: f64,
    /// The elastic elements at the last update of `parametric_work`.
    pub elastic: Vec<ElasticSample>,
}

/// What the stored energy of a spring, stop or friction element depends on: its parameters
/// (stiffness and preload; stiffness and the two limits; limit and z_max) and its displacement
/// (relative displacement, or presliding displacement).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct ElasticSample {
    pub parameters: [f64; 3],
    pub displacement: f64,
}

/// Why the network cannot be solved with the current parameters.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NetFault {
    pub reason: String,
    pub variables: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
struct Link {
    element: usize,
    /// This node's coefficient in the constraint.
    alpha: f64,
    other: usize,
    other_alpha: f64,
}

#[derive(Clone, Debug)]
struct Member {
    node: usize,
    /// Velocity relative to the group's first member.
    c: f64,
    parent: Option<Link>,
}

/// Mechanical nodes that move as one coordinate, in breadth-first order from the first.
#[derive(Clone, Debug)]
struct Group {
    members: Vec<Member>,
    /// The index of the grounded member, the lock element and its coefficient.
    ground: Option<(usize, usize, f64)>,
    /// Σ m·c².
    mass: f64,
}

impl Group {
    fn single(&self) -> bool {
        self.members.len() == 1 && self.ground.is_none()
    }
}

struct Topology {
    groups: Vec<Group>,
    node_group: Vec<usize>,
    redundant: Vec<Vec<usize>>,
}

/// The run's network solve: groups and the factored node equations for the current locks and
/// parameters, and buffers.
#[derive(Clone, Debug, Default)]
pub(crate) struct NetSolve {
    pub state: NetworkRunState,
    /// Groups and factors must be rebuilt before the next solve.
    pub dirty: bool,
    pub fault: Option<NetFault>,
    groups: Vec<Group>,
    node_group: Vec<usize>,
    force: Vec<f64>,
    constraint: Vec<f64>,
    leaving: Vec<f64>,
    lu: Vec<f64>,
    perm: Vec<usize>,
    rhs: Vec<f64>,
    sol: Vec<f64>,
}

/// The ends of an element as (node id, ratio, sign, reaction).
fn element_terms(e: &ElementSpec) -> Vec<(&str, Option<&Expr>, f64, bool)> {
    match &e.terms {
        Some(terms) => terms
            .iter()
            .map(|t| (t.node.as_str(), t.ratio.as_ref(), 1., t.reaction))
            .collect(),
        None => {
            e.a.iter()
                .map(|a| (a.as_str(), e.ra.as_ref(), 1., true))
                .chain(e.b.iter().map(|b| (b.as_str(), e.rb.as_ref(), -1., true)))
                .collect()
        }
    }
}

/// Every variable id an expression reads, through the signals it reads, with the signals on the
/// way.
fn reads_through_signals<'a>(
    e: &'a Expr,
    signals: &HashMap<&'a str, &'a Expr>,
    via: &mut Vec<String>,
    seen: &mut HashSet<&'a str>,
    out: &mut Vec<(String, Vec<String>)>,
) {
    let mut refs = Vec::new();
    e.for_each_ref(&mut |id| refs.push(id));
    for id in refs {
        out.push((id.to_string(), via.clone()));
        if let Some(&expr) = signals.get(id)
            && seen.insert(id)
        {
            via.push(id.to_string());
            reads_through_signals(expr, signals, via, seen, out);
            via.pop();
        }
    }
}

impl NetworkLayout {
    /// Declares the network's variables and checks its topology. Mechanical through units are
    /// fixed by [`NetworkLayout::lower_ratios`].
    pub fn declare(
        spec: &NetworkSpec,
        names: &mut Names,
        origin_of: &dyn Fn(&Option<String>, &Option<String>) -> Origin,
    ) -> Result<NetworkLayout> {
        let mut nodes = spec
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let origin = origin_of(&n.component, &n.source);
                let path = format!("network.nodes[{i}]");
                if !is_mechanical(n.domain) && n.initial_position.is_some() {
                    return Err(Error::from(InvalidDetails {
                        path,
                        origin,
                        problem: Problem::NoPosition(n.id.clone()),
                    }));
                }
                let initial = [
                    ("an initial across value", n.initial_across.is_some()),
                    ("an initial position", n.initial_position.is_some()),
                ];
                if n.reference
                    && let Some((what, _)) = initial.iter().find(|(_, given)| *given)
                {
                    return Err(Error::from(InvalidDetails {
                        path,
                        origin,
                        problem: Problem::ReferenceNode(what.to_string()),
                    }));
                }
                let (across, _) = domain_units(n.domain);
                let mut declare = |suffix: &str, kind: VarKind, unit: &str| {
                    let id = format!("{}.{suffix}", n.id);
                    names.declare(&id, kind, unit, origin.clone(), &path, Owner::Network)
                };
                let across = declare("across", VarKind::NodeAcross, across)?;
                let (position, rate) = match n.domain {
                    Domain::Translational => (
                        Some(declare("position", VarKind::NodePosition, "m")?),
                        declare("accel", VarKind::NodeAccel, "m/s²")?,
                    ),
                    Domain::Rotational => (
                        Some(declare("position", VarKind::NodePosition, "rad")?),
                        declare("accel", VarKind::NodeAccel, "rad/s²")?,
                    ),
                    _ => (None, 0),
                };
                Ok(NodeLayout {
                    id: n.id.clone(),
                    domain: n.domain,
                    reference: n.reference,
                    absolute: n.absolute,
                    storage: false,
                    across,
                    position,
                    rate,
                    origin,
                    mass_slot: 0,
                    initial_across_slot: 0,
                    initial_position_slot: 0,
                    state: None,
                    row: None,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let node_index = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.as_str(), i))
            .collect::<HashMap<_, _>>();
        let mut elements = spec
            .elements
            .iter()
            .enumerate()
            .map(|(i, e)| Self::declare_element(i, e, &nodes, &node_index, names, origin_of))
            .collect::<Result<Vec<_>>>()?;
        elements.iter().for_each(|e| {
            if let Some(n) = e.node {
                nodes[n].storage = true;
            }
        });
        Self::check_terminals(&nodes, &elements, spec)?;

        let mut layout = NetworkLayout::default();
        let mut row = 0;
        for (i, n) in nodes.iter_mut().enumerate() {
            if !is_mechanical(n.domain) && !n.fixed() {
                n.row = Some(row);
                row += 1;
                layout.free_nodes.push(i);
            }
        }
        for e in &mut elements {
            if matches!(
                e.law,
                Law::AcrossSource { .. } | Law::NetTransformer { .. } | Law::Gyrator { .. }
            ) {
                e.row = Some(row);
                row += 1;
            }
        }
        layout.mna_size = row;
        for (i, e) in elements.iter().enumerate() {
            match e.law {
                Law::Lock { .. } => layout.locks.push(i),
                Law::Transformer => layout.transformers.push(i),
                Law::Storage { .. } => layout.storage_elements.push(i),
                _ => {}
            }
            if matches!(e.law, Law::Friction { .. }) {
                layout.frictions.push(i);
            }
            if matches!(
                e.law,
                Law::SpringDamper { .. } | Law::Stop { .. } | Law::Friction { .. }
            ) {
                layout.elastic.push(i);
            }
            match e.law {
                Law::SpringDamper { .. }
                | Law::Damper { .. }
                | Law::Source { .. }
                | Law::Dissipator { .. }
                | Law::Friction { .. }
                | Law::Stop { .. } => layout.force_elements.push(i),
                Law::NetSource { .. }
                | Law::Resistor { .. }
                | Law::AcrossSource { .. }
                | Law::Inductor { .. }
                | Law::NetTransformer { .. }
                | Law::Piston { .. }
                | Law::Gyrator { .. } => layout.domain_elements.push(i),
                _ => {}
            }
        }
        layout.domain_storage_nodes = (0..nodes.len())
            .filter(|&i| !is_mechanical(nodes[i].domain) && nodes[i].storage && !nodes[i].reference)
            .collect();
        layout.output_stage = nodes
            .iter()
            .filter(|n| is_mechanical(n.domain))
            .map(|n| (n.rate, NetStage::Solve))
            .chain(
                layout
                    .free_nodes
                    .iter()
                    .map(|&n| (nodes[n].across, NetStage::Solve)),
            )
            .chain(elements.iter().flat_map(|e| {
                let stage = e.stage();
                let through = match e.law {
                    Law::Inductor { .. } => None,
                    _ => Some((e.through, stage)),
                };
                let power = match e.law {
                    Law::NetSource { .. } => (e.power, NetStage::Solve),
                    _ => (e.power, stage),
                };
                let extra = match e.law {
                    Law::Friction { slip, .. } => Some((slip, stage)),
                    Law::Stop { penetration, .. } => Some((penetration, stage)),
                    _ => None,
                };
                through.into_iter().chain([power]).chain(extra)
            }))
            .collect();
        layout.notes = elements
            .iter()
            .zip(&spec.elements)
            .filter_map(|(e, es)| match (&e.law, &es.law) {
                (Law::Friction { .. }, _) => Some(format!(
                    "friction {}: the presliding stiffness limit/z_max is a regularization of static friction",
                    e.id
                )),
                (Law::Stop { .. }, ElementLaw::Stop { law, .. }) => {
                    Some(format!("stop {}: contact law {}", e.id, law.description()))
                }
                (Law::Lock { .. }, _) => Some(format!(
                    "lock {}: constrains velocity; position offsets between its nodes are recorded when it engages",
                    e.id
                )),
                _ => None,
            })
            .collect();
        layout.nodes = nodes;
        layout.elements = elements;
        Ok(layout)
    }

    fn declare_element(
        i: usize,
        e: &ElementSpec,
        nodes: &[NodeLayout],
        node_index: &HashMap<&str, usize>,
        names: &mut Names,
        origin_of: &dyn Fn(&Option<String>, &Option<String>) -> Origin,
    ) -> Result<ElementLayout> {
        let origin = origin_of(&e.component, &e.source);
        let path = format!("network.elements[{i}]");
        let kind = e.law.kind_name();
        let node_of = |id: &str| -> Result<usize> {
            node_index.get(id).copied().ok_or_else(|| {
                Error::from(UnknownDetails {
                    variable: e.id.clone(),
                    path: path.clone(),
                    origin: origin.clone(),
                    kind: "node",
                    id: id.to_string(),
                })
            })
        };
        let ends = element_terms(e)
            .into_iter()
            .map(|(id, ..)| node_of(id))
            .collect::<Result<Vec<_>>>()?;
        let terminals = |requirement: &'static str| {
            Error::from(InvalidDetails {
                path: path.clone(),
                origin: origin.clone(),
                problem: Problem::Terminals {
                    kind,
                    id: e.id.clone(),
                    requirement,
                },
            })
        };
        let mechanical = ends.iter().all(|&n| is_mechanical(nodes[n].domain));
        let ratios = e.terms.is_some() || e.ra.is_some() || e.rb.is_some();
        // Two terminals `a` and `b` without ratios; returns them non-mechanical first.
        let pair = || -> Result<[usize; 2]> {
            match ends.as_slice() {
                [a, b] if !ratios => Ok([*a, *b]),
                _ => Err(terminals("two terminals a and b without ratios")),
            }
        };
        let same_domain = |requirement: &'static str| -> Result<[usize; 2]> {
            let [a, b] = pair()?;
            let ok = nodes[a].domain == nodes[b].domain && !is_mechanical(nodes[a].domain);
            if ok {
                Ok([a, b])
            } else {
                Err(terminals(requirement))
            }
        };
        let cross = || -> Result<[usize; 2]> {
            let [a, b] = pair()?;
            match (
                is_mechanical(nodes[a].domain),
                is_mechanical(nodes[b].domain),
            ) {
                (false, true) => Ok([a, b]),
                (true, false) => Ok([b, a]),
                _ => Err(terminals("one non-mechanical and one mechanical node")),
            }
        };
        let mut declare = |suffix: &str, kind: VarKind, unit: &str| {
            let id = format!("{}.{suffix}", e.id);
            names.declare(&id, kind, unit, origin.clone(), &path, Owner::Network)
        };
        let mut node = None;
        let mut ends_out = [0, 0];
        let mut domain = ends
            .first()
            .map_or(Domain::Translational, |&n| nodes[n].domain);
        let mut through_unit = "1".to_string();
        let mech_only = |law: Law| -> Result<Law> {
            match mechanical && !ends.is_empty() {
                true => Ok(law),
                false => Err(terminals("mechanical nodes")),
            }
        };
        let law = match &e.law {
            ElementLaw::Storage { .. } => {
                let a = ends.first().copied().filter(|&n| !nodes[n].reference);
                let a = a.ok_or_else(|| {
                    Error::from(InvalidDetails {
                        path: path.clone(),
                        origin: origin.clone(),
                        problem: Problem::ReferenceNode(format!("storage {}", e.id)),
                    })
                })?;
                node = Some(a);
                domain = nodes[a].domain;
                through_unit = domain_units(domain).1.to_string();
                Law::Storage { value: 0 }
            }
            ElementLaw::SpringDamper { tension_only, .. } => mech_only(Law::SpringDamper {
                k: 0,
                c: None,
                preload: None,
                tension_only: *tension_only,
            })?,
            ElementLaw::Damper { .. } => mech_only(Law::Damper { c: 0 })?,
            ElementLaw::Dissipator { .. } => mech_only(Law::Dissipator { value: 0 })?,
            ElementLaw::Friction { .. } => mech_only(Law::Friction {
                limit: 0,
                z_max: 0,
                c: None,
                viscous: None,
                z: 0,
                rate: 0,
                slip: 0,
            })?,
            ElementLaw::Stop { .. } => mech_only(Law::Stop {
                lo: 0,
                hi: 0,
                k: 0,
                c: 0,
                penetration: 0,
            })?,
            ElementLaw::Lock { enabled } => {
                let law = mech_only(Law::Lock { enabled: *enabled })?;
                if ends.len() > 2 {
                    return Err(terminals("one or two terms"));
                }
                if ends.iter().all(|&n| nodes[n].reference) {
                    return Err(terminals("a node that is not a reference"));
                }
                law
            }
            ElementLaw::Source { .. } if mechanical && !ends.is_empty() => Law::Source { value: 0 },
            ElementLaw::Source { .. } => {
                ends_out =
                    same_domain("two nodes of one non-mechanical domain, or mechanical nodes")?;
                through_unit = domain_units(domain).1.to_string();
                Law::NetSource { value: 0 }
            }
            ElementLaw::Resistor { heat, .. } => {
                ends_out = same_domain(
                    "two nodes of one non-mechanical domain; use a damper between mechanical nodes",
                )?;
                through_unit = domain_units(domain).1.to_string();
                let heat = heat.as_deref().map(node_of).transpose()?;
                if let Some(h) = heat
                    && (nodes[h].domain != Domain::Thermal || nodes[h].reference)
                {
                    return Err(terminals("a thermal heat node that is not a reference"));
                }
                Law::Resistor { r: 0, heat }
            }
            ElementLaw::AcrossSource { .. } => {
                ends_out = same_domain("two nodes of one non-mechanical domain")?;
                through_unit = domain_units(domain).1.to_string();
                Law::AcrossSource { value: 0 }
            }
            ElementLaw::Inductor { .. } => {
                ends_out = same_domain("two electrical or hydraulic nodes")?;
                if domain == Domain::Thermal {
                    return Err(terminals("two electrical or hydraulic nodes"));
                }
                through_unit = domain_units(domain).1.to_string();
                Law::Inductor { l: 0, rate: 0 }
            }
            ElementLaw::IdealTransformer { .. } if mechanical => {
                if ends.len() != 2 || ends.iter().any(|&n| nodes[n].reference) {
                    return Err(terminals("two mechanical nodes that are not references"));
                }
                Law::Transformer
            }
            ElementLaw::IdealTransformer { .. } => {
                let [a, b] = pair()?;
                match (
                    is_mechanical(nodes[a].domain),
                    is_mechanical(nodes[b].domain),
                ) {
                    (false, false) => {
                        ends_out = [a, b];
                        domain = nodes[b].domain;
                        through_unit = domain_units(domain).1.to_string();
                        Law::NetTransformer { ratio: 0 }
                    }
                    _ => {
                        ends_out = cross()?;
                        if nodes[ends_out[1]].reference {
                            return Err(terminals("a mechanical node that is not a reference"));
                        }
                        domain = nodes[ends_out[0]].domain;
                        through_unit = domain_units(nodes[ends_out[1]].domain).1.to_string();
                        Law::Piston { ratio: 0 }
                    }
                }
            }
            ElementLaw::Gyrator { .. } => {
                ends_out = cross()?;
                let [a, b] = ends_out;
                if nodes[a].reference || nodes[b].reference {
                    return Err(terminals("nodes that are not references"));
                }
                domain = nodes[a].domain;
                through_unit = domain_units(domain).1.to_string();
                Law::Gyrator { k: 0 }
            }
        };
        let hydraulic = ends
            .iter()
            .filter(|&&n| nodes[n].domain == Domain::Hydraulic)
            .collect::<Vec<_>>();
        if hydraulic
            .iter()
            .any(|&&n| nodes[n].absolute != nodes[*hydraulic[0]].absolute)
        {
            return Err(Error::from(InvalidDetails {
                path: path.clone(),
                origin: origin.clone(),
                problem: Problem::PressureReference(e.id.clone()),
            }));
        }
        let through = declare("through", VarKind::ElementThrough, &through_unit)?;
        let power = declare("power", VarKind::ElementPower, "W")?;
        let law = match law {
            Law::Friction { .. } => Law::Friction {
                limit: 0,
                z_max: 0,
                c: None,
                viscous: None,
                slip: declare("slip", VarKind::ElementSlip, "1")?,
                z: declare("z", VarKind::ElementState, "1")?,
                rate: 0,
            },
            Law::Stop { .. } => Law::Stop {
                lo: 0,
                hi: 0,
                k: 0,
                c: 0,
                penetration: declare("penetration", VarKind::Penetration, "1")?,
            },
            other => other,
        };
        Ok(ElementLayout {
            id: e.id.clone(),
            kind,
            domain,
            node,
            terms: Vec::new(),
            ends: ends_out,
            through,
            power,
            origin,
            law,
            row: None,
            state: None,
        })
    }

    /// Checks massless mechanical nodes and elements that would fix the across value of a node
    /// with storage.
    fn check_terminals(
        nodes: &[NodeLayout],
        elements: &[ElementLayout],
        spec: &NetworkSpec,
    ) -> Result<()> {
        let mut root = (0..nodes.len()).collect::<Vec<_>>();
        fn find(root: &mut [usize], mut i: usize) -> usize {
            while root[i] != i {
                root[i] = root[root[i]];
                i = root[i];
            }
            i
        }
        for (e, es) in elements.iter().zip(&spec.elements) {
            if matches!(e.law, Law::Transformer) {
                let ends = element_terms(es)
                    .iter()
                    .filter_map(|(id, ..)| nodes.iter().position(|n| n.id == *id))
                    .collect::<Vec<_>>();
                if let [a, b] = ends.as_slice() {
                    let (ra, rb) = (find(&mut root, *a), find(&mut root, *b));
                    root[ra] = rb;
                }
            }
        }
        let mut stored = vec![false; nodes.len()];
        for (i, node) in nodes.iter().enumerate() {
            if node.storage {
                let r = find(&mut root, i);
                stored[r] = true;
            }
        }
        let massless = (0..nodes.len()).find(|&i| {
            let n = &nodes[i];
            is_mechanical(n.domain) && !n.reference && !stored[find(&mut root, i)]
        });
        if let Some(i) = massless {
            let n = &nodes[i];
            return Err(Error::from(InvalidDetails {
                path: format!("network node {}", n.id),
                origin: n.origin.clone(),
                problem: Problem::MasslessNode(n.id.clone()),
            }));
        }
        for (i, e) in elements.iter().enumerate() {
            let invalid = |problem| {
                Error::from(InvalidDetails {
                    path: format!("network.elements[{i}]"),
                    origin: e.origin.clone(),
                    problem,
                })
            };
            let [a, b] = e.ends;
            let causality = |n: usize| {
                invalid(Problem::DerivativeCausality(
                    e.id.clone(),
                    nodes[n].id.clone(),
                ))
            };
            match e.law {
                Law::AcrossSource { .. } => {
                    if let Some(&n) = [a, b].iter().find(|&&n| nodes[n].storage) {
                        return Err(causality(n));
                    }
                    if nodes[a].reference && nodes[b].reference {
                        return Err(invalid(Problem::Terminals {
                            kind: e.kind,
                            id: e.id.clone(),
                            requirement: "a node that is not a reference",
                        }));
                    }
                }
                Law::Gyrator { .. } if nodes[a].storage => return Err(causality(a)),
                Law::NetTransformer { .. } if nodes[a].fixed() && nodes[b].fixed() => {
                    return Err(causality(b));
                }
                Law::Resistor { heat: Some(h), .. } if !nodes[h].storage => {
                    return Err(invalid(Problem::Terminals {
                        kind: e.kind,
                        id: e.id.clone(),
                        requirement: "a heat node with storage",
                    }));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Rejects element expressions that read the across value of a node without storage, and
    /// returns the sources that signals drive from network variables of another domain.
    pub fn check_reads(&self, spec: &ModelSpec, names: &Names) -> Result<Vec<String>> {
        let signals = spec
            .signals
            .iter()
            .map(|s| (s.id.as_str(), &s.expr))
            .collect::<HashMap<_, _>>();
        let free_across = self
            .free_nodes
            .iter()
            .map(|&n| (self.nodes[n].across, n))
            .collect::<HashMap<_, _>>();
        let mut domain_of = HashMap::new();
        for n in &self.nodes {
            [
                Some(n.across),
                n.position,
                is_mechanical(n.domain).then_some(n.rate),
            ]
            .into_iter()
            .flatten()
            .for_each(|var| {
                domain_of.insert(var, n.domain);
            });
        }
        for e in &self.elements {
            let extra = match e.law {
                Law::Friction { z, slip, .. } => vec![z, slip],
                Law::Stop { penetration, .. } => vec![penetration],
                _ => vec![],
            };
            for var in [e.through, e.power].into_iter().chain(extra) {
                domain_of.insert(var, e.domain);
            }
        }
        let index = self
            .elements
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.as_str(), i))
            .collect::<HashMap<_, _>>();
        let mut couplings: Vec<String> = Vec::new();
        for (id, _, expr) in Self::continuous_exprs(&spec.network) {
            let Some(&ei) = index.get(id) else {
                continue;
            };
            let el = &self.elements[ei];
            let mut reads = Vec::new();
            reads_through_signals(
                expr,
                &signals,
                &mut Vec::new(),
                &mut HashSet::new(),
                &mut reads,
            );
            for (var_id, via) in &reads {
                let Some(var) = names.find(var_id) else {
                    continue;
                };
                if let Some(&n) = free_across.get(&var) {
                    return Err(Error::from(ImplicitRelationDetails {
                        element: el.id.clone(),
                        origin: el.origin.clone(),
                        node: self.nodes[n].id.clone(),
                        via: via.clone(),
                    }));
                }
            }
            if !matches!(
                el.law,
                Law::Source { .. } | Law::NetSource { .. } | Law::AcrossSource { .. }
            ) {
                continue;
            }
            let mut others = reads
                .iter()
                .filter_map(|(var_id, _)| names.find(var_id).and_then(|v| domain_of.get(&v)))
                .filter(|&&d| d != el.domain)
                .map(|d| format!("{d:?}").to_lowercase())
                .collect::<Vec<_>>();
            others.sort();
            others.dedup();
            if !others.is_empty() {
                let line = format!(
                    "{}: source driven through signals by {} network variables",
                    el.id,
                    others.join(" and ")
                );
                if !couplings.contains(&line) {
                    couplings.push(line);
                }
            }
        }
        Ok(couplings)
    }

    /// The expressions the network reads every evaluation, with the owning element and the stage
    /// that reads them. Ratios and storage values read parameters only and are left out.
    pub fn continuous_exprs(spec: &NetworkSpec) -> Vec<(&str, NetStage, &Expr)> {
        spec.elements
            .iter()
            .flat_map(|e| {
                let (stage, exprs): (NetStage, Vec<&Expr>) = match &e.law {
                    ElementLaw::Storage { .. } | ElementLaw::Lock { .. } => (NetStage::One, vec![]),
                    ElementLaw::SpringDamper {
                        stiffness,
                        damping,
                        preload,
                        ..
                    } => (
                        NetStage::One,
                        std::iter::once(stiffness)
                            .chain(damping)
                            .chain(preload)
                            .collect(),
                    ),
                    ElementLaw::Damper { damping } => (NetStage::One, vec![damping]),
                    ElementLaw::Stop { lo, hi, k, c, .. } => (NetStage::One, vec![lo, hi, k, c]),
                    ElementLaw::Source { value } | ElementLaw::Dissipator { value } => {
                        (NetStage::Two, vec![value])
                    }
                    ElementLaw::Friction {
                        limit,
                        z_max,
                        damping,
                        viscous,
                    } => (
                        NetStage::Two,
                        [limit, z_max]
                            .into_iter()
                            .chain(damping)
                            .chain(viscous)
                            .collect(),
                    ),
                    ElementLaw::AcrossSource { value } => (NetStage::Two, vec![value]),
                    ElementLaw::Resistor { r, .. } => (NetStage::One, vec![r]),
                    ElementLaw::IdealTransformer { ratio } => (NetStage::One, vec![ratio]),
                    ElementLaw::Gyrator { k } => (NetStage::One, vec![k]),
                    ElementLaw::Inductor { inductance, .. } => (NetStage::One, vec![inductance]),
                };
                exprs.into_iter().map(move |x| (e.id.as_str(), stage, x))
            })
            .collect()
    }

    /// Lowers the ratios (parameters only) of mechanical elements into `prog` and returns the
    /// units of their through, presliding and penetration variables.
    pub fn lower_ratios(
        &mut self,
        spec: &NetworkSpec,
        lw: &mut Lowerer,
        prog: &mut ProgramBuilder,
    ) -> Result<Vec<(usize, Unit, String)>> {
        let one = lw.slots.constant(1.);
        let nodes = &self.nodes;
        let mut patches = Vec::new();
        for (i, (el, es)) in self.elements.iter_mut().zip(&spec.elements).enumerate() {
            let mechanical = matches!(
                el.law,
                Law::SpringDamper { .. }
                    | Law::Damper { .. }
                    | Law::Source { .. }
                    | Law::Dissipator { .. }
                    | Law::Friction { .. }
                    | Law::Stop { .. }
                    | Law::Lock { .. }
                    | Law::Transformer
            );
            if !mechanical {
                continue;
            }
            let path = format!("network.elements[{i}]");
            let ends = element_terms(es);
            let mut lowered = ends
                .iter()
                .enumerate()
                .map(|(t, (id, ratio, sign, reaction))| {
                    let node = nodes.iter().position(|n| n.id == *id).unwrap_or(0);
                    let (slot, dim) = match ratio {
                        Some(e) => {
                            let site = ExprSite {
                                variable: &es.id,
                                path: format!("{path}.terms[{t}].ratio"),
                                origin: &el.origin,
                                noise_clock: None,
                                reads: Reads::ParametersOnly,
                            };
                            let val = lw.lower(prog, &site, e)?;
                            (val.slot, val.dim)
                        }
                        None => (one, Dim::NONE),
                    };
                    Ok((
                        node,
                        slot,
                        *sign,
                        dim * position_dim(nodes[node].domain),
                        *reaction,
                    ))
                })
                .collect::<Result<Vec<_>>>()?;
            if let (Law::Transformer, ElementLaw::IdealTransformer { ratio }) = (&el.law, &es.law)
                && let Some(first) = lowered.first_mut()
            {
                let site = ExprSite {
                    variable: &es.id,
                    path: format!("{path}.ratio"),
                    origin: &el.origin,
                    noise_clock: None,
                    reads: Reads::ParametersOnly,
                };
                let val = lw.lower(prog, &site, ratio)?;
                first.1 = lw.mul_slots(prog, val.slot, first.1);
                first.3 = first.3 * val.dim;
            }
            let d_dim = lowered.first().map_or(Dim::LENGTH, |t| t.3);
            if let Some(other) = lowered.iter().find(|t| t.3 != d_dim) {
                return Err(Error::from(ExprUnitsDetails {
                    variable: es.id.clone(),
                    path: format!("{path}.terms"),
                    origin: el.origin.clone(),
                    op: "ratio × position".to_string(),
                    requirement: "equal units for every term".to_string(),
                    found: format!("{d_dim} and {}", other.3),
                }));
            }
            let constraint = matches!(el.law, Law::Lock { .. } | Law::Transformer);
            if constraint && lowered.iter().any(|t| !t.4) {
                return Err(Error::from(InvalidDetails {
                    path: format!("{path}.terms"),
                    origin: el.origin.clone(),
                    problem: Problem::Terminals {
                        kind: el.kind,
                        id: es.id.clone(),
                        requirement: "a reaction on every term",
                    },
                }));
            }
            el.terms = lowered
                .iter()
                .filter(|t| !nodes[t.0].reference)
                .map(|&(node, slot, sign, _, reaction)| Term {
                    node,
                    slot,
                    sign,
                    reaction,
                })
                .collect();
            let through_dim = Dim::ENERGY / d_dim;
            patches.push((el.through, Unit::si(through_dim), through_text(through_dim)));
            match el.law {
                Law::Friction { z: var, .. }
                | Law::Stop {
                    penetration: var, ..
                } => {
                    patches.push((var, Unit::si(d_dim), displacement_text(d_dim)));
                }
                _ => {}
            }
        }
        Ok(patches)
    }

    /// Lowers element values into `stage_a` (stage one and parameter-only values) and `stage_c`
    /// (stage two), initial values into `initial`, and lays out the network's states.
    pub fn lower(
        &mut self,
        spec: &NetworkSpec,
        lw: &mut Lowerer,
        stage_a: &mut ProgramBuilder,
        stage_c: &mut ProgramBuilder,
        initial: &mut ProgramBuilder,
    ) -> Result<()> {
        let zero = lw.slots.constant(0.);
        let mut node_storage: Vec<Vec<u32>> = vec![Vec::new(); self.nodes.len()];
        let mut inductor_initial = HashMap::new();
        for (i, (el, es)) in self.elements.iter_mut().zip(&spec.elements).enumerate() {
            let path = format!("network.elements[{i}]");
            let f_dim = lw.names.vars[el.through].unit.dim;
            let d_dim = Dim::ENERGY / f_dim;
            let w_dim = d_dim / Dim::TIME;
            let nodes = &self.nodes;
            let [a, b] = el.ends.map(|n| nodes[n].domain);
            let origin = el.origin.clone();
            let mut lower =
                |prog: &mut ProgramBuilder, field: &str, e: &Expr, dim: Dim, reads: Reads| {
                    let site = ExprSite {
                        variable: &es.id,
                        path: format!("{path}.{field}"),
                        origin: &origin,
                        noise_clock: None,
                        reads,
                    };
                    lw.lower_declared(prog, &site, e, &Unit::si(dim), &dim.to_string())
                        .map(|v| v.slot)
                };
            let params = Reads::ParametersOnly;
            el.law = match (&es.law, el.law) {
                (ElementLaw::Storage { value }, _) => {
                    let node = el.node.unwrap_or(0);
                    let domain = nodes[node].domain;
                    let dim = match is_mechanical(domain) {
                        true => {
                            let pos = position_dim(domain);
                            Dim::ENERGY / pos / (pos / Dim::TIME.pow(2))
                        }
                        false => through_dim(domain) * Dim::TIME / across_dim(domain),
                    };
                    let slot = lower(stage_a, "value", value, dim, params)?;
                    node_storage[node].push(slot);
                    Law::Storage { value: slot }
                }
                (
                    ElementLaw::SpringDamper {
                        stiffness,
                        damping,
                        preload,
                        tension_only,
                    },
                    _,
                ) => Law::SpringDamper {
                    k: lower(stage_a, "stiffness", stiffness, f_dim / d_dim, Reads::Any)?,
                    c: damping
                        .as_ref()
                        .map(|e| lower(stage_a, "damping", e, f_dim / w_dim, Reads::Any))
                        .transpose()?,
                    preload: preload
                        .as_ref()
                        .map(|e| lower(stage_a, "preload", e, f_dim, Reads::Any))
                        .transpose()?,
                    tension_only: *tension_only,
                },
                (ElementLaw::Damper { damping }, _) => Law::Damper {
                    c: lower(stage_a, "damping", damping, f_dim / w_dim, Reads::Any)?,
                },
                (ElementLaw::Source { value }, Law::Source { .. }) => Law::Source {
                    value: lower(stage_c, "value", value, f_dim, Reads::Any)?,
                },
                (ElementLaw::Source { value }, _) => Law::NetSource {
                    value: lower(stage_c, "value", value, f_dim, Reads::Any)?,
                },
                (ElementLaw::Dissipator { value }, _) => Law::Dissipator {
                    value: lower(stage_c, "value", value, f_dim, Reads::Any)?,
                },
                (
                    ElementLaw::Friction {
                        limit,
                        z_max,
                        damping,
                        viscous,
                    },
                    Law::Friction { z, slip, .. },
                ) => Law::Friction {
                    limit: lower(stage_c, "limit", limit, f_dim, Reads::Any)?,
                    z_max: lower(stage_c, "z_max", z_max, d_dim, Reads::Any)?,
                    c: damping
                        .as_ref()
                        .map(|e| lower(stage_c, "damping", e, f_dim / w_dim, Reads::Any))
                        .transpose()?,
                    viscous: viscous
                        .as_ref()
                        .map(|e| lower(stage_c, "viscous", e, f_dim / w_dim, Reads::Any))
                        .transpose()?,
                    z,
                    rate: lw.slots.temp(),
                    slip,
                },
                (ElementLaw::Stop { lo, hi, k, c, .. }, Law::Stop { penetration, .. }) => {
                    Law::Stop {
                        lo: lower(stage_a, "lo", lo, d_dim, Reads::Any)?,
                        hi: lower(stage_a, "hi", hi, d_dim, Reads::Any)?,
                        k: lower(stage_a, "k", k, f_dim / d_dim, Reads::Any)?,
                        c: lower(stage_a, "c", c, f_dim / w_dim, Reads::Any)?,
                        penetration,
                    }
                }
                (ElementLaw::Resistor { r, .. }, Law::Resistor { heat, .. }) => Law::Resistor {
                    r: lower(stage_a, "r", r, across_dim(a) / through_dim(a), params)?,
                    heat,
                },
                (ElementLaw::AcrossSource { value }, _) => Law::AcrossSource {
                    value: lower(stage_c, "value", value, across_dim(a), Reads::Any)?,
                },
                (
                    ElementLaw::Inductor {
                        inductance,
                        initial: init,
                    },
                    _,
                ) => {
                    let dim = across_dim(a) * Dim::TIME / through_dim(a);
                    let l = lower(stage_a, "inductance", inductance, dim, params)?;
                    let start = match init {
                        Some(e) => lower(initial, "initial", e, through_dim(a), Reads::Initial)?,
                        None => zero,
                    };
                    inductor_initial.insert(i, start);
                    Law::Inductor {
                        l,
                        rate: lw.slots.temp(),
                    }
                }
                (ElementLaw::IdealTransformer { ratio }, Law::NetTransformer { .. }) => {
                    Law::NetTransformer {
                        ratio: lower(
                            stage_a,
                            "ratio",
                            ratio,
                            across_dim(b) / across_dim(a),
                            params,
                        )?,
                    }
                }
                (ElementLaw::IdealTransformer { ratio }, Law::Piston { .. }) => Law::Piston {
                    ratio: lower(
                        stage_a,
                        "ratio",
                        ratio,
                        through_dim(b) / across_dim(a),
                        params,
                    )?,
                },
                (ElementLaw::Gyrator { k }, _) => Law::Gyrator {
                    k: lower(stage_a, "k", k, across_dim(a) / across_dim(b), params)?,
                },
                (_, law) => law,
            };
        }
        for (i, (node, ns)) in self.nodes.iter_mut().zip(&spec.nodes).enumerate() {
            node.mass_slot = match node_storage[i].split_first() {
                Some((&first, rest)) => rest
                    .iter()
                    .fold(first, |acc, &slot| lw.add_slots(stage_a, acc, slot)),
                None => zero,
            };
            if !is_mechanical(node.domain) && node.storage && !node.reference {
                node.rate = lw.slots.temp() as usize;
            }
            let path = format!("network.nodes[{i}]");
            if ns.initial_across.is_some()
                && !is_mechanical(node.domain)
                && !node.storage
                && !node.reference
            {
                return Err(Error::from(InvalidDetails {
                    path,
                    origin: node.origin.clone(),
                    problem: Problem::Terminals {
                        kind: "node",
                        id: node.id.clone(),
                        requirement: "storage to take an initial across value",
                    },
                }));
            }
            let across_unit = domain_units(node.domain).0;
            let position_unit = match node.domain {
                Domain::Translational => "m",
                _ => "rad",
            };
            let mut initial_value = |field: &str, e: &Option<Expr>, unit: &str| -> Result<u32> {
                match e {
                    Some(e) => {
                        let site = ExprSite {
                            variable: &node.id,
                            path: format!("{path}.{field}"),
                            origin: &node.origin,
                            noise_clock: None,
                            reads: Reads::Initial,
                        };
                        let u = Unit::parse(unit).map_err(|source| Error::Unit {
                            path: site.path.clone(),
                            source,
                        })?;
                        Ok(lw
                            .lower_declared(initial, &site, e, &Unit::si(u.dim), unit)?
                            .slot)
                    }
                    None => Ok(zero),
                }
            };
            node.initial_across_slot =
                initial_value("initial_across", &ns.initial_across, across_unit)?;
            node.initial_position_slot =
                initial_value("initial_position", &ns.initial_position, position_unit)?;
        }
        self.external_power_slot = lw.slots.temp();
        self.dissipated_power_slot = lw.slots.temp();
        self.generated_power_slot = lw.slots.temp();
        let mut states = Vec::new();
        for node in self.nodes.iter_mut().filter(|n| !n.reference) {
            if let Some(position) = node.position {
                node.state = Some(states.len());
                states.push(NetworkState {
                    var: Some(node.across),
                    slot: node.across as u32,
                    deriv_slot: node.rate as u32,
                    initial_slot: node.initial_across_slot,
                });
                states.push(NetworkState {
                    var: Some(position),
                    slot: position as u32,
                    deriv_slot: node.across as u32,
                    initial_slot: node.initial_position_slot,
                });
            } else if node.storage {
                node.state = Some(states.len());
                states.push(NetworkState {
                    var: Some(node.across),
                    slot: node.across as u32,
                    deriv_slot: node.rate as u32,
                    initial_slot: node.initial_across_slot,
                });
            }
        }
        for (i, el) in self.elements.iter_mut().enumerate() {
            let (var, rate, start) = match el.law {
                Law::Inductor { rate, .. } => (
                    el.through,
                    rate,
                    inductor_initial.get(&i).copied().unwrap_or(zero),
                ),
                Law::Friction { z, rate, .. } => (z, rate, zero),
                _ => continue,
            };
            el.state = Some(states.len());
            states.push(NetworkState {
                var: Some(var),
                slot: var as u32,
                deriv_slot: rate,
                initial_slot: start,
            });
        }
        let mut accumulator = |deriv_slot: u32| {
            states.push(NetworkState {
                var: None,
                slot: lw.slots.temp(),
                deriv_slot,
                initial_slot: zero,
            });
            states.len() - 1
        };
        self.external_work_state = accumulator(self.external_power_slot);
        self.dissipated_state = accumulator(self.dissipated_power_slot);
        self.states = states;
        Ok(())
    }

    /// Ids of the friction presliding states.
    pub fn friction_states(&self) -> impl Iterator<Item = usize> + '_ {
        self.frictions
            .iter()
            .filter_map(|&i| match self.elements[i].law {
                Law::Friction { z, .. } => Some(z),
                _ => None,
            })
    }

    pub fn new_solve(&self) -> NetSolve {
        let n = self.nodes.len();
        let m = self.mna_size;
        NetSolve {
            state: NetworkRunState {
                locks: self
                    .locks
                    .iter()
                    .map(|&i| matches!(self.elements[i].law, Law::Lock { enabled: true }))
                    .collect(),
                offsets: vec![0.; n],
                event_dissipation: 0.,
                parametric_work: 0.,
                elastic: vec![ElasticSample::default(); self.elastic.len()],
            },
            dirty: true,
            fault: None,
            groups: Vec::new(),
            node_group: vec![0; n],
            force: vec![0.; n],
            constraint: vec![0.; n],
            leaving: vec![0.; n],
            lu: vec![0.; m * m],
            perm: vec![0; m],
            rhs: vec![0.; m],
            sol: vec![0.; m],
        }
    }

    pub fn lock_index(&self, id: &str) -> Option<usize> {
        self.locks.iter().position(|&e| self.elements[e].id == id)
    }

    /// Groups the mechanical nodes by the transformers and the enabled locks. Returns the
    /// elements of an inconsistent loop.
    fn topology(&self, v: &[f64], locks: &[bool]) -> std::result::Result<Topology, Vec<usize>> {
        let n = self.nodes.len();
        let mut adjacency: Vec<Vec<(usize, f64, usize, f64)>> = vec![Vec::new(); n];
        let mut ground: Vec<Option<(usize, f64)>> = vec![None; n];
        let active = self.transformers.iter().copied().chain(
            self.locks
                .iter()
                .zip(locks)
                .filter(|(_, on)| **on)
                .map(|(&i, _)| i),
        );
        for i in active {
            match self.elements[i].terms.as_slice() {
                [t] => {
                    ground[t.node].get_or_insert((i, t.alpha(v)));
                }
                [t, u] => {
                    adjacency[t.node].push((i, t.alpha(v), u.node, u.alpha(v)));
                    if t.node != u.node {
                        adjacency[u.node].push((i, u.alpha(v), t.node, t.alpha(v)));
                    }
                }
                _ => {}
            }
        }
        let mut c = vec![0.; n];
        let mut visited = vec![false; n];
        let mut parent: Vec<Option<Link>> = vec![None; n];
        let mut depth = vec![0usize; n];
        let mut seen = vec![false; self.elements.len()];
        let mut groups = Vec::new();
        let mut node_group = vec![0; n];
        let mut redundant = Vec::new();
        let loop_of = |parent: &[Option<Link>],
                       depth: &[usize],
                       mut i: usize,
                       mut j: usize,
                       closing: usize| {
            let (mut left, mut right) = (Vec::new(), Vec::new());
            while i != j {
                if depth[i] >= depth[j] {
                    let Some(l) = parent[i] else { break };
                    left.push(l.element);
                    i = l.other;
                } else {
                    let Some(l) = parent[j] else { break };
                    right.push(l.element);
                    j = l.other;
                }
            }
            left.into_iter()
                .chain(right.into_iter().rev())
                .chain([closing])
                .collect::<Vec<_>>()
        };
        for start in 0..n {
            let node = &self.nodes[start];
            if node.reference || !is_mechanical(node.domain) || visited[start] {
                continue;
            }
            visited[start] = true;
            c[start] = 1.;
            let mut order = vec![start];
            let mut k = 0;
            while k < order.len() {
                let i = order[k];
                k += 1;
                for &(e, ai, j, aj) in &adjacency[i] {
                    if seen[e] {
                        continue;
                    }
                    seen[e] = true;
                    if !visited[j] {
                        visited[j] = true;
                        c[j] = -ai * c[i] / aj;
                        parent[j] = Some(Link {
                            element: e,
                            alpha: aj,
                            other: i,
                            other_alpha: ai,
                        });
                        depth[j] = depth[i] + 1;
                        order.push(j);
                    } else {
                        let (x, y) = (ai * c[i], aj * c[j]);
                        let members = loop_of(&parent, &depth, i, j, e);
                        if (x + y).abs() <= LOOP_TOLERANCE * x.abs().max(y.abs()) {
                            redundant.push(members);
                        } else {
                            return Err(members);
                        }
                    }
                }
            }
            order.iter().for_each(|&i| node_group[i] = groups.len());
            let members = order
                .iter()
                .map(|&i| Member {
                    node: i,
                    c: c[i],
                    parent: parent[i],
                })
                .collect::<Vec<_>>();
            let mass = members
                .iter()
                .map(|m| v[self.nodes[m.node].mass_slot as usize] * m.c * m.c)
                .sum();
            let ground = order
                .iter()
                .enumerate()
                .find_map(|(m, &i)| ground[i].map(|(e, alpha)| (m, e, alpha)));
            groups.push(Group {
                members,
                ground,
                mass,
            });
        }
        Ok(Topology {
            groups,
            node_group,
            redundant,
        })
    }

    fn describe_loop(&self, elements: &[usize]) -> String {
        elements
            .iter()
            .map(|&e| self.elements[e].id.as_str())
            .collect::<Vec<_>>()
            .join(" -> ")
    }

    /// The node equations' matrix, row-major.
    fn assemble(&self, v: &[f64], a: &mut [f64]) {
        let n = self.mna_size;
        a.iter_mut().for_each(|x| *x = 0.);
        let row = |node: usize| self.nodes[node].row;
        for e in &self.elements {
            let (ra, rb) = (row(e.ends[0]), row(e.ends[1]));
            let k = e.row.unwrap_or(0);
            match e.law {
                Law::Resistor { r, .. } => {
                    let g = 1. / v[r as usize];
                    if let Some(i) = ra {
                        a[i * n + i] += g;
                    }
                    if let Some(j) = rb {
                        a[j * n + j] += g;
                    }
                    if let (Some(i), Some(j)) = (ra, rb) {
                        a[i * n + j] -= g;
                        a[j * n + i] -= g;
                    }
                }
                Law::AcrossSource { .. } | Law::Gyrator { .. } => {
                    if let Some(i) = ra {
                        a[i * n + k] += 1.;
                        a[k * n + i] += 1.;
                    }
                    if let Some(j) = rb.filter(|_| matches!(e.law, Law::AcrossSource { .. })) {
                        a[j * n + k] -= 1.;
                        a[k * n + j] -= 1.;
                    }
                }
                Law::NetTransformer { ratio } => {
                    let r = v[ratio as usize];
                    if let Some(i) = ra {
                        a[i * n + k] += r;
                        a[k * n + i] -= r;
                    }
                    if let Some(j) = rb {
                        a[j * n + k] -= 1.;
                        a[k * n + j] += 1.;
                    }
                }
                _ => {}
            }
        }
    }

    fn row_name(&self, row: usize) -> String {
        self.free_nodes
            .iter()
            .map(|&n| &self.nodes[n])
            .find(|n| n.row == Some(row))
            .map(|n| n.id.clone())
            .or_else(|| {
                self.elements
                    .iter()
                    .find(|e| e.row == Some(row))
                    .map(|e| e.id.clone())
            })
            .unwrap_or_default()
    }

    /// Checks the constraint loops with every lock enabled and the node equations, with the
    /// values of a parameter-only evaluation, and records the consistent loops.
    pub fn check(&mut self, v: &[f64]) -> Result<()> {
        let origin = |e: Option<&ElementLayout>| e.map(|e| e.origin.clone()).unwrap_or_default();
        let all = vec![true; self.locks.len()];
        let topology = self.topology(v, &all).map_err(|members| {
            Error::from(InvalidDetails {
                path: "network".to_string(),
                origin: origin(members.first().map(|&e| &self.elements[e])),
                problem: Problem::InconsistentLoop(self.describe_loop(&members)),
            })
        })?;
        self.redundant = topology
            .redundant
            .iter()
            .map(|l| self.describe_loop(l))
            .collect();
        let n = self.mna_size;
        if n > 0 {
            let mut a = vec![0.; n * n];
            let mut perm = vec![0; n];
            self.assemble(v, &mut a);
            if let Err(row) = linalg::factor(&mut a, n, &mut perm) {
                let name = self.row_name(row);
                return Err(Error::from(InvalidDetails {
                    path: "network".to_string(),
                    origin: origin(self.elements.iter().find(|e| e.id == name)),
                    problem: Problem::SingularNetwork(name),
                }));
            }
        }
        Ok(())
    }

    /// Rebuilds the groups and factors the node equations from the parameter-only values in `v`.
    pub fn rebuild(&self, v: &[f64], net: &mut NetSolve) {
        net.dirty = false;
        net.fault = None;
        match self.topology(v, &net.state.locks) {
            Ok(t) => {
                net.groups = t.groups;
                net.node_group = t.node_group;
            }
            Err(members) => {
                net.fault = Some(NetFault {
                    reason: format!(
                        "constraint loop {} is inconsistent",
                        self.describe_loop(&members)
                    ),
                    variables: members
                        .iter()
                        .map(|&e| self.elements[e].id.clone())
                        .collect(),
                });
            }
        }
        let n = self.mna_size;
        if n > 0 {
            self.assemble(v, &mut net.lu);
            if let Err(row) = linalg::factor(&mut net.lu, n, &mut net.perm) {
                let name = self.row_name(row);
                net.fault = Some(NetFault {
                    reason: format!("the node equations are singular at {name}"),
                    variables: vec![name],
                });
            }
        }
    }

    /// Stage (b): through values of the elements that read states and stage (a) values only.
    pub fn stage_one(&self, v: &mut [f64]) {
        let mut dissipated = 0.;
        for e in &self.elements {
            let (f, w) = match e.law {
                Law::SpringDamper {
                    k,
                    c,
                    preload,
                    tension_only,
                } => {
                    let (d, w) = e.relative(&self.nodes, v);
                    let elastic = v[k as usize] * d + preload.map_or(0., |p| v[p as usize]);
                    let total = elastic + c.map_or(0., |c| v[c as usize] * w);
                    let (total, elastic) = if tension_only {
                        (total.max(0.), elastic.max(0.))
                    } else {
                        (total, elastic)
                    };
                    dissipated += (total - elastic) * w;
                    (total, w)
                }
                Law::Damper { c } => {
                    let w = e.velocity(&self.nodes, v);
                    let f = v[c as usize] * w;
                    dissipated += f * w;
                    (f, w)
                }
                Law::Stop {
                    lo,
                    hi,
                    k,
                    c,
                    penetration,
                } => {
                    let (d, w) = e.relative(&self.nodes, v);
                    let (above, below) = (d - v[hi as usize], v[lo as usize] - d);
                    let (p, rate, sign) = match () {
                        _ if above > 0. => (above, w, 1.),
                        _ if below > 0. => (below, -w, -1.),
                        _ => (0., 0., 0.),
                    };
                    let k = v[k as usize];
                    let push = (k * p + v[c as usize] * rate).max(0.);
                    let f = sign * push;
                    // The stop's elastic share is taken out after each step.
                    dissipated += f * w;
                    v[penetration] = p;
                    (f, w)
                }
                _ => continue,
            };
            v[e.through] = f;
            v[e.power] = f * w;
        }
        v[self.dissipated_power_slot as usize] = dissipated;
    }

    /// Stage (d): through values of sources, dissipators and friction.
    pub fn stage_two(&self, v: &mut [f64]) {
        let mut external = 0.;
        let mut dissipated = 0.;
        let mut generated = 0.;
        for e in &self.elements {
            match e.law {
                Law::Source { value } | Law::Dissipator { value } => {
                    let w = e.velocity(&self.nodes, v);
                    let f = v[value as usize];
                    let power = f * w;
                    if matches!(e.law, Law::Source { .. }) {
                        external -= power;
                    } else {
                        dissipated += power;
                        generated += (-power).max(0.);
                    }
                    v[e.through] = f;
                    v[e.power] = power;
                }
                Law::NetSource { value } => v[e.through] = v[value as usize],
                Law::Friction {
                    limit,
                    z_max,
                    c,
                    viscous,
                    z,
                    rate,
                    slip,
                } => {
                    let w = e.velocity(&self.nodes, v);
                    let (limit, z_max, z) = (v[limit as usize], v[z_max as usize], v[z]);
                    let (f, dz, slipping) = if limit > 0. {
                        let k = limit / z_max;
                        let at_limit = z.abs() >= z_max;
                        let pre = match at_limit {
                            true => z.signum() * limit,
                            false => k * z + c.map_or(0., |c| v[c as usize] * w),
                        };
                        let dz = if at_limit && w * z > 0. { 0. } else { w };
                        (pre.max(-limit).min(limit), dz, at_limit)
                    } else {
                        (0., 0., true)
                    };
                    let total = f + viscous.map_or(0., |c| v[c as usize] * w);
                    // The presliding spring's elastic share is taken out after each step.
                    dissipated += total * w;
                    v[rate as usize] = dz;
                    v[slip] = if slipping { 1. } else { 0. };
                    v[e.through] = total;
                    v[e.power] = total * w;
                }
                _ => {}
            }
        }
        v[self.external_power_slot as usize] = external;
        v[self.dissipated_power_slot as usize] += dissipated;
        v[self.generated_power_slot as usize] = generated;
    }

    /// Stage (e): the node equations, accelerations, constraint reactions and the through values
    /// of storage and non-mechanical elements.
    pub fn solve(&self, v: &mut [f64], net: &mut NetSolve) {
        net.force.iter_mut().for_each(|f| *f = 0.);
        // A term without reaction leaves out the force -α·F on its node, so the outside does the
        // work α·F·v that it would have done.
        let mut unreacted = 0.;
        for &i in &self.force_elements {
            let e = &self.elements[i];
            let f = v[e.through];
            for t in &e.terms {
                match t.reaction {
                    true => net.force[t.node] -= t.alpha(v) * f,
                    false => unreacted += t.alpha(v) * f * v[self.nodes[t.node].across],
                }
            }
        }
        v[self.external_power_slot as usize] += unreacted;
        if !self.domain_elements.is_empty() {
            let (external, dissipated) = self.solve_domains(v, net);
            v[self.external_power_slot as usize] += external;
            v[self.dissipated_power_slot as usize] += dissipated;
        }
        let NetSolve {
            groups,
            force,
            constraint,
            ..
        } = net;
        let nodes = &self.nodes;
        for &i in self.transformers.iter().chain(&self.locks) {
            v[self.elements[i].through] = 0.;
        }
        for g in groups.iter() {
            if g.single() {
                let n = &nodes[g.members[0].node];
                v[n.rate] = force[g.members[0].node] / v[n.mass_slot as usize];
                continue;
            }
            let a_root = match g.ground {
                Some(_) => 0.,
                None => g.members.iter().map(|m| m.c * force[m.node]).sum::<f64>() / g.mass,
            };
            for m in &g.members {
                v[nodes[m.node].rate] = m.c * a_root;
                constraint[m.node] = 0.;
            }
            if let Some((member, e, alpha)) = g.ground {
                let total = g.members.iter().map(|m| m.c * force[m.node]).sum::<f64>();
                let m = &g.members[member];
                let reaction = total / (m.c * alpha);
                v[self.elements[e].through] = reaction;
                constraint[m.node] = alpha * reaction;
            }
            for m in g.members.iter().rev() {
                let n = &nodes[m.node];
                let unbalanced =
                    force[m.node] - constraint[m.node] - v[n.mass_slot as usize] * v[n.rate];
                if let Some(link) = m.parent {
                    let reaction = unbalanced / link.alpha;
                    v[self.elements[link.element].through] = reaction;
                    constraint[link.other] += link.other_alpha * reaction;
                }
            }
        }
        for &i in &self.storage_elements {
            let e = &self.elements[i];
            let (Law::Storage { value }, Some(node)) = (e.law, e.node) else {
                continue;
            };
            let n = &nodes[node];
            let through = v[value as usize] * v[n.rate];
            v[e.through] = through;
            v[e.power] = match n.domain {
                Domain::Thermal => through,
                _ => through * v[n.across],
            };
        }
    }

    /// Solves the node equations and the non-mechanical elements; adds the forces of cross-domain
    /// elements to `force`. Returns the external and dissipated power.
    fn solve_domains(&self, v: &mut [f64], net: &mut NetSolve) -> (f64, f64) {
        let NetSolve {
            force,
            leaving,
            lu,
            perm,
            rhs,
            sol,
            ..
        } = net;
        let nodes = &self.nodes;
        let n = self.mna_size;
        if n > 0 {
            rhs.iter_mut().for_each(|r| *r = 0.);
            let known = |v: &[f64], node: usize| match nodes[node].row {
                Some(_) => 0.,
                None => v[nodes[node].across],
            };
            for &i in &self.domain_elements {
                let e = &self.elements[i];
                let [a, b] = e.ends;
                let (ra, rb) = (nodes[a].row, nodes[b].row);
                let mut inject = |row: Option<usize>, amount: f64| {
                    if let Some(r) = row {
                        rhs[r] += amount;
                    }
                };
                match e.law {
                    Law::Resistor { r, .. } => {
                        let g = 1. / v[r as usize];
                        if rb.is_none() {
                            inject(ra, g * known(v, b));
                        }
                        if ra.is_none() {
                            inject(rb, g * known(v, a));
                        }
                    }
                    Law::NetSource { .. } | Law::Inductor { .. } => {
                        let f = v[e.through];
                        inject(ra, -f);
                        inject(rb, f);
                    }
                    Law::Piston { ratio } => inject(ra, -v[ratio as usize] * v[nodes[b].across]),
                    Law::AcrossSource { value } => {
                        inject(e.row, v[value as usize] - known(v, a) + known(v, b));
                    }
                    Law::NetTransformer { ratio } => {
                        inject(e.row, v[ratio as usize] * known(v, a) - known(v, b));
                    }
                    Law::Gyrator { k } => inject(e.row, v[k as usize] * v[nodes[b].across]),
                    _ => {}
                }
            }
            linalg::solve(lu, n, perm, rhs, sol);
            for &i in &self.free_nodes {
                if let Some(r) = nodes[i].row {
                    v[nodes[i].across] = sol[r];
                }
            }
        }
        leaving.iter_mut().for_each(|x| *x = 0.);
        let mut external = 0.;
        let mut dissipated = 0.;
        for &i in &self.domain_elements {
            let e = &self.elements[i];
            let [a, b] = e.ends;
            let (ea, eb) = (v[nodes[a].across], v[nodes[b].across]);
            let open = |node: usize| if nodes[node].reference { 0. } else { 1. };
            let absorbed = |f: f64| match nodes[a].domain {
                Domain::Thermal => f * (open(a) - open(b)),
                _ => f * (ea - eb),
            };
            let row_value = |sol: &[f64]| e.row.map_or(0., |r| sol[r]);
            let (through, power) = match e.law {
                Law::Resistor { r, heat } => {
                    let f = (ea - eb) / v[r as usize];
                    leaving[a] += f;
                    leaving[b] -= f;
                    let p = absorbed(f);
                    match heat {
                        Some(h) => leaving[h] -= p,
                        None => dissipated += p,
                    }
                    (f, p)
                }
                Law::NetSource { .. } => {
                    let f = v[e.through];
                    leaving[a] += f;
                    leaving[b] -= f;
                    let p = absorbed(f);
                    external -= p;
                    (f, p)
                }
                Law::Inductor { l, rate } => {
                    let f = v[e.through];
                    leaving[a] += f;
                    leaving[b] -= f;
                    v[rate as usize] = (ea - eb) / v[l as usize];
                    (f, absorbed(f))
                }
                Law::AcrossSource { .. } => {
                    let f = row_value(sol);
                    leaving[a] += f;
                    leaving[b] -= f;
                    let p = absorbed(f);
                    external -= p;
                    (f, p)
                }
                Law::NetTransformer { ratio } => {
                    let (f, r) = (row_value(sol), v[ratio as usize]);
                    leaving[a] += r * f;
                    leaving[b] -= f;
                    (f, r * f * ea - f * eb)
                }
                Law::Piston { ratio } => {
                    let (r, vb) = (v[ratio as usize], v[nodes[b].across]);
                    let f = r * ea;
                    leaving[a] += r * vb;
                    force[b] += f;
                    (f, r * vb * ea - f * vb)
                }
                Law::Gyrator { k } => {
                    let (j, k) = (row_value(sol), v[k as usize]);
                    leaving[a] += j;
                    force[b] += k * j;
                    (j, j * ea - k * j * v[nodes[b].across])
                }
                _ => continue,
            };
            v[e.through] = through;
            v[e.power] = power;
        }
        for &i in &self.domain_storage_nodes {
            let n = &nodes[i];
            v[n.rate] = -leaving[i] / v[n.mass_slot as usize];
        }
        (external, dissipated)
    }

    /// By node, the size of the terms in the rate of its across value: the sum of the magnitudes
    /// of the forces or flows on it divided by its storage. Reads an evaluation in `v`.
    pub fn rate_scales(&self, v: &[f64], net: &NetSolve) -> Vec<f64> {
        let nodes = &self.nodes;
        let mut size = vec![0.; nodes.len()];
        for &i in &self.force_elements {
            let e = &self.elements[i];
            let force = v[e.through].abs();
            e.terms
                .iter()
                .filter(|t| t.reaction)
                .for_each(|t| size[t.node] += t.alpha(v).abs() * force);
        }
        for &i in &self.domain_elements {
            let e = &self.elements[i];
            let [a, b] = e.ends;
            let f = v[e.through].abs();
            let (on_a, on_b) = match e.law {
                Law::NetTransformer { ratio } => (v[ratio as usize].abs() * f, f),
                Law::Piston { ratio } => (v[ratio as usize].abs() * v[nodes[b].across].abs(), f),
                Law::Gyrator { k } => (f, v[k as usize].abs() * f),
                Law::Resistor { heat: Some(h), .. } => {
                    size[h] += v[e.power].abs();
                    (f, f)
                }
                _ => (f, f),
            };
            size[a] += on_a;
            size[b] += on_b;
        }
        let mass = |node: usize| v[nodes[node].mass_slot as usize];
        let mut scales = vec![0.; nodes.len()];
        for &i in &self.domain_storage_nodes {
            scales[i] = size[i] / mass(i);
        }
        for g in &net.groups {
            if g.single() {
                let node = g.members[0].node;
                scales[node] = size[node] / mass(node);
            } else if g.ground.is_none() {
                let root = g
                    .members
                    .iter()
                    .map(|m| m.c.abs() * size[m.node])
                    .sum::<f64>()
                    / g.mass;
                g.members
                    .iter()
                    .for_each(|m| scales[m.node] = m.c.abs() * root);
            }
        }
        scales
    }

    /// Stored energy from the states and element values in `v`.
    pub fn stored(&self, v: &[f64]) -> Stored {
        let mut s = Stored::default();
        for n in self.nodes.iter().filter(|n| !n.reference) {
            let (m, e) = (v[n.mass_slot as usize], v[n.across]);
            match n.domain {
                Domain::Translational | Domain::Rotational => s.kinetic += 0.5 * m * e * e,
                Domain::Electrical if n.storage => s.capacitor += 0.5 * m * e * e,
                Domain::Hydraulic if n.storage => s.hydraulic += 0.5 * m * e * e,
                Domain::Thermal if n.storage => s.heat += m * e,
                _ => {}
            }
        }
        for (&i, sample) in self.elastic.iter().zip(self.elastic_samples(v)) {
            let energy = elastic_energy(&self.elements[i].law, &sample);
            match self.elements[i].law {
                Law::Friction { .. } => s.friction += energy,
                _ => s.spring += energy,
            }
        }
        for e in &self.elements {
            if let Law::Inductor { l, .. } = e.law {
                s.inductor += 0.5 * v[l as usize] * v[e.through] * v[e.through];
            }
        }
        s
    }

    /// The elastic elements' parameters and displacements in `v`.
    pub fn elastic_samples<'a>(&'a self, v: &'a [f64]) -> impl Iterator<Item = ElasticSample> + 'a {
        self.elastic.iter().map(|&i| {
            let e = &self.elements[i];
            let (parameters, displacement) = match e.law {
                Law::SpringDamper { k, preload, .. } => (
                    [v[k as usize], preload.map_or(0., |p| v[p as usize]), 0.],
                    e.relative(&self.nodes, v).0,
                ),
                Law::Stop { lo, hi, k, .. } => (
                    [v[k as usize], v[lo as usize], v[hi as usize]],
                    e.relative(&self.nodes, v).0,
                ),
                Law::Friction {
                    limit, z_max, z, ..
                } => ([v[limit as usize], v[z_max as usize], 0.], v[z]),
                _ => ([0.; 3], 0.),
            };
            ElasticSample {
                parameters,
                displacement,
            }
        })
    }

    /// The work that changing parameters did on the elastic elements between `before` and
    /// `after`, with each element's energy change from its parameters averaged over the two
    /// displacements. Elements whose parameters did not change contribute exactly 0.
    pub fn parametric_work(&self, before: &[ElasticSample], after: &[ElasticSample]) -> f64 {
        self.elastic
            .iter()
            .zip(before.iter().zip(after))
            .map(|(&i, (b, a))| element_parametric_work(&self.elements[i].law, b, a))
            .sum()
    }

    /// The change in the energy of friction and stop elements from `before` to `after` less the
    /// work their changing parameters did: what their forces stored. The dissipated energy is
    /// their forces' work on the nodes less this.
    pub fn stored_by_dissipators(&self, before: &[ElasticSample], after: &[ElasticSample]) -> f64 {
        self.elastic
            .iter()
            .zip(before.iter().zip(after))
            .filter(|(i, _)| {
                matches!(
                    self.elements[**i].law,
                    Law::Friction { .. } | Law::Stop { .. }
                )
            })
            .map(|(&i, (b, a))| {
                let law = &self.elements[i].law;
                (elastic_energy(law, a) - elastic_energy(law, b))
                    - element_parametric_work(law, b, a)
            })
            .sum()
    }

    /// As [`NetworkLayout::parametric_work`] over a step with samples at its start, middle and
    /// end, extrapolated from the whole step and its two halves to fourth order. Friction and stops
    /// take the whole step only: they change law within a step, where the extrapolation does
    /// not hold.
    pub fn parametric_work_fourth_order(
        &self,
        before: &[ElasticSample],
        middle: &[ElasticSample],
        after: &[ElasticSample],
    ) -> f64 {
        self.elastic
            .iter()
            .zip(before.iter().zip(middle.iter().zip(after)))
            .map(|(&i, (b, (m, a)))| {
                let law = &self.elements[i].law;
                let whole = element_parametric_work(law, b, a);
                match law {
                    Law::Friction { .. } | Law::Stop { .. } => whole,
                    _ => {
                        let halves =
                            element_parametric_work(law, b, m) + element_parametric_work(law, m, a);
                        (4. * halves - whole) / 3.
                    }
                }
            })
            .sum()
    }

    /// Appends the friction limits and presliding limits that projection uses during a step.
    pub fn capture_bounds(&self, v: &[f64], out: &mut Vec<f64>) {
        for &i in &self.frictions {
            if let Law::Friction { limit, z_max, .. } = self.elements[i].law {
                out.extend([v[limit as usize], v[z_max as usize]]);
            }
        }
    }

    /// Puts group members back on their constraints and clamps presliding states; `x` holds the
    /// network's states and `bounds` what [`NetworkLayout::capture_bounds`] appended.
    pub fn project(&self, bounds: &[f64], net: &NetSolve, x: &mut [f64]) {
        for g in net.groups.iter().filter(|g| !g.single()) {
            let Some(root) = self.nodes[g.members[0].node].state else {
                continue;
            };
            if g.ground.is_some() {
                x[root] = 0.;
            }
            let (vr, pr) = (x[root], x[root + 1]);
            for m in &g.members[1..] {
                if let Some(s) = self.nodes[m.node].state {
                    x[s] = m.c * vr;
                    x[s + 1] = m.c * pr + net.state.offsets[m.node];
                }
            }
        }
        for (f, &i) in self.frictions.iter().enumerate() {
            let Some(s) = self.elements[i].state else {
                continue;
            };
            let (limit, z_max) = (bounds[2 * f], bounds[2 * f + 1]);
            let z = x[s];
            let clamped = if limit > 0. {
                z.max(-z_max).min(z_max)
            } else {
                0.
            };
            x[s] = clamped;
        }
    }

    /// Projects the velocities of the groups that hold `only` (every group when `None`) onto
    /// their constraints, conserving momentum, records position offsets, and returns the kinetic
    /// energy lost.
    pub fn engage(&self, v: &[f64], net: &mut NetSolve, x: &mut [f64], only: Option<usize>) -> f64 {
        let NetSolve {
            groups,
            node_group,
            state,
            ..
        } = net;
        let mut lost = 0.;
        for (gi, g) in groups.iter().enumerate() {
            if g.single() || only.is_some_and(|n| node_group[n] != gi) {
                continue;
            }
            let slots = g
                .members
                .iter()
                .filter_map(|m| {
                    self.nodes[m.node]
                        .state
                        .map(|s| (m, s, v[self.nodes[m.node].mass_slot as usize]))
                })
                .collect::<Vec<_>>();
            let momentum: f64 = slots.iter().map(|&(m, s, mass)| mass * m.c * x[s]).sum();
            let before: f64 = slots
                .iter()
                .map(|&(_, s, mass)| 0.5 * mass * x[s] * x[s])
                .sum();
            let common = match g.ground {
                Some(_) => 0.,
                None => momentum / g.mass,
            };
            lost += before - 0.5 * g.mass * common * common;
            slots.iter().for_each(|&(m, s, _)| x[s] = m.c * common);
            if let Some(&(_, root, _)) = slots.first() {
                let pr = x[root + 1];
                slots
                    .iter()
                    .for_each(|&(m, s, _)| state.offsets[m.node] = x[s + 1] - m.c * pr);
            }
        }
        lost
    }

    /// Records position offsets without changing velocities.
    fn record_offsets(&self, net: &mut NetSolve, x: &[f64]) {
        for g in net.groups.iter().filter(|g| !g.single()) {
            let Some(root) = self.nodes[g.members[0].node].state else {
                continue;
            };
            let pr = x[root + 1];
            for m in &g.members {
                if let Some(s) = self.nodes[m.node].state {
                    net.state.offsets[m.node] = x[s + 1] - m.c * pr;
                }
            }
        }
    }

    /// Enables or disables a lock and returns the kinetic energy lost. Enabling projects the
    /// velocities of the new group by momentum; disabling keeps them.
    pub fn set_lock(
        &self,
        lock: usize,
        enabled: bool,
        v: &[f64],
        net: &mut NetSolve,
        x: &mut [f64],
    ) -> f64 {
        if net.state.locks[lock] == enabled {
            return 0.;
        }
        net.state.locks[lock] = enabled;
        self.rebuild(v, net);
        if !enabled {
            self.record_offsets(net, x);
            return 0.;
        }
        let node = self.elements[self.locks[lock]]
            .terms
            .first()
            .map(|t| t.node);
        match node {
            Some(n) => self.engage(v, net, x, Some(n)),
            None => 0.,
        }
    }
}

/// The energy an elastic element stores, from an [`ElasticSample`].
fn elastic_energy(law: &Law, sample: &ElasticSample) -> f64 {
    let [a, b, c] = sample.parameters;
    let d = sample.displacement;
    match *law {
        Law::SpringDamper {
            tension_only: true, ..
        } => {
            let force = a * d + b;
            if force > 0. {
                force * force / (2. * a)
            } else {
                0.
            }
        }
        Law::SpringDamper { .. } => 0.5 * a * d * d + b * d,
        Law::Stop { .. } => {
            let penetration = (d - c).max(b - d).max(0.);
            0.5 * a * penetration * penetration
        }
        Law::Friction { .. } if a > 0. => 0.5 * a / b * d * d,
        _ => 0.,
    }
}

/// The work that changing parameters did on one elastic element from `b` to `a`: 0 when its
/// parameters did not change.
fn element_parametric_work(law: &Law, b: &ElasticSample, a: &ElasticSample) -> f64 {
    if b.parameters == a.parameters {
        return 0.;
    }
    let energy = |parameters: [f64; 3], displacement: f64| {
        elastic_energy(
            law,
            &ElasticSample {
                parameters,
                displacement,
            },
        )
    };
    0.5 * ((energy(a.parameters, a.displacement) - energy(b.parameters, a.displacement))
        + (energy(a.parameters, b.displacement) - energy(b.parameters, b.displacement)))
}
