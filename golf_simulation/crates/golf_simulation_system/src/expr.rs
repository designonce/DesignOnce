/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Expressions lowered to register bytecode over one flat value table.

use std::collections::HashMap;

use crate::DeclaredUnitDetails;
use crate::Error;
use crate::ExprProblem;
use crate::ExprUnitsDetails;
use crate::ExpressionDetails;
use crate::Origin;
use crate::Result;
use crate::UnknownDetails;
use crate::compile::Names;
use crate::compile::VarKind;
use crate::spec::Expr;
use crate::spec::Extrapolation;
use crate::spec::NoiseDist;
use crate::spec::OpExpr;
use crate::units::Dim;
use crate::units::Unit;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Code {
    Copy,
    Add,
    Sub,
    Mul,
    Div,
    Neg,
    Min,
    Max,
    Abs,
    Sign,
    Sqrt,
    Pow,
    Exp,
    Ln,
    Sin,
    Cos,
    Tan,
    Tanh,
    Atan2,
    Hypot,
    Clamp,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Not,
    Select,
    Quantize,
    Lookup { table: u32, abs: bool, odd: bool },
    Noise { stream: u32, normal: bool },
}

impl Code {
    fn is_pure(self) -> bool {
        !matches!(self, Code::Lookup { .. } | Code::Noise { .. })
    }
}

/// `values[dst] = code(values[a], values[b], values[c])`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ins {
    code: Code,
    dst: u32,
    a: u32,
    b: u32,
    c: u32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Program {
    ins: Vec<Ins>,
}

#[derive(Clone, Debug)]
pub(crate) struct Table {
    pub id: String,
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub extrapolate: Extrapolation,
    pub x_dim: Dim,
    pub y_dim: Dim,
}

impl Table {
    /// Returns `None` outside the table when its extrapolation is `error`.
    pub fn lookup(&self, x: f64) -> Option<f64> {
        let n = self.x.len();
        let (x0, xn) = (self.x[0], self.x[n - 1]);
        let segment = |i: usize| {
            let (xa, xb, ya, yb) = (self.x[i], self.x[i + 1], self.y[i], self.y[i + 1]);
            ya + (yb - ya) * (x - xa) / (xb - xa)
        };
        if x < x0 {
            return match self.extrapolate {
                Extrapolation::Clamp | Extrapolation::ConstantPower => Some(self.y[0]),
                Extrapolation::Linear => Some(segment(0)),
                Extrapolation::Error => None,
            };
        }
        if x > xn {
            return match self.extrapolate {
                Extrapolation::Clamp => Some(self.y[n - 1]),
                Extrapolation::Linear => Some(segment(n - 2)),
                Extrapolation::ConstantPower => Some(self.y[n - 1] * xn / x),
                Extrapolation::Error => None,
            };
        }
        if x.is_nan() {
            return Some(f64::NAN);
        }
        let i = self.x.partition_point(|&xi| xi <= x).clamp(1, n - 1) - 1;
        Some(segment(i))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct NoiseStream {
    pub key: u64,
    pub clock: u32,
}

/// A failure found while evaluating, reported by the run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Fault {
    TableRange { table: u32, x: f64 },
}

pub(crate) struct EvalCtx<'a> {
    pub tables: &'a [Table],
    pub noise: &'a [NoiseStream],
    pub ticks: &'a [u64],
    pub seed: u64,
    pub fault: Option<Fault>,
}

impl Program {
    pub fn run(&self, v: &mut [f64], cx: &mut EvalCtx) {
        for i in &self.ins {
            let a = v[i.a as usize];
            let r = match i.code {
                Code::Lookup { table, abs, odd } => {
                    let t = &cx.tables[table as usize];
                    let y = t.lookup(if abs { a.abs() } else { a }).unwrap_or_else(|| {
                        cx.fault.get_or_insert(Fault::TableRange { table, x: a });
                        f64::NAN
                    });
                    if odd && a < 0. { -y } else { y }
                }
                Code::Noise { stream, normal } => {
                    let s = &cx.noise[stream as usize];
                    noise(cx.seed, s.key, cx.ticks[s.clock as usize], normal) * a
                }
                code => pure_op(code, a, v[i.b as usize], v[i.c as usize]),
            };
            v[i.dst as usize] = r;
        }
    }
}

fn nan_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if b < a {
        b
    } else {
        a
    }
}

fn nan_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if b > a {
        b
    } else {
        a
    }
}

fn truth(b: bool) -> f64 {
    if b { 1. } else { 0. }
}

#[inline(always)]
fn pure_op(code: Code, a: f64, b: f64, c: f64) -> f64 {
    match code {
        Code::Copy => a,
        Code::Add => a + b,
        Code::Sub => a - b,
        Code::Mul => a * b,
        Code::Div => a / b,
        Code::Neg => -a,
        Code::Min => nan_min(a, b),
        Code::Max => nan_max(a, b),
        Code::Abs => a.abs(),
        Code::Sign => {
            if a > 0. {
                1.
            } else if a < 0. {
                -1.
            } else if a == 0. {
                0.
            } else {
                f64::NAN
            }
        }
        Code::Sqrt => a.sqrt(),
        Code::Pow => a.powf(b),
        Code::Exp => a.exp(),
        Code::Ln => a.ln(),
        Code::Sin => a.sin(),
        Code::Cos => a.cos(),
        Code::Tan => a.tan(),
        Code::Tanh => a.tanh(),
        Code::Atan2 => a.atan2(b),
        Code::Hypot => a.hypot(b),
        Code::Clamp => nan_min(nan_max(a, b), c),
        Code::Lt => truth(a < b),
        Code::Le => truth(a <= b),
        Code::Gt => truth(a > b),
        Code::Ge => truth(a >= b),
        Code::And => truth(a != 0. && b != 0.),
        Code::Or => truth(a != 0. || b != 0.),
        Code::Not => truth(a == 0.),
        Code::Select => {
            if a.is_nan() {
                f64::NAN
            } else if a != 0. {
                b
            } else {
                c
            }
        }
        Code::Quantize => (a / b).round() * b,
        Code::Lookup { .. } | Code::Noise { .. } => f64::NAN,
    }
}

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn unit_interval(seed: u64, key: u64, tick: u64, lane: u64) -> f64 {
    let h = mix(mix(mix(mix(seed) ^ key) ^ tick) ^ lane);
    (h >> 11) as f64 * (1. / (1u64 << 53) as f64)
}

/// A standard normal value, or a uniform value in [-1, 1), from a hash of its arguments only.
fn noise(seed: u64, key: u64, tick: u64, normal: bool) -> f64 {
    if normal {
        let u1 = 1. - unit_interval(seed, key, tick, 0);
        let u2 = unit_interval(seed, key, tick, 1);
        (-2. * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    } else {
        2. * unit_interval(seed, key, tick, 0) - 1.
    }
}

pub(crate) fn stream_key(stream: &str) -> u64 {
    let hash = blake3::hash(stream.as_bytes());
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&hash.as_bytes()[..8]);
    u64::from_le_bytes(bytes)
}

/// Value slots beyond the named variables: constants and temporaries.
#[derive(Debug)]
pub(crate) struct Slots {
    pub next: u32,
    pub constants: Vec<(u32, f64)>,
    constant_index: HashMap<u64, u32>,
}

impl Slots {
    pub fn new(first: usize) -> Slots {
        Slots {
            next: first as u32,
            constants: Vec::new(),
            constant_index: HashMap::new(),
        }
    }

    pub fn temp(&mut self) -> u32 {
        let slot = self.next;
        self.next += 1;
        slot
    }

    pub fn constant(&mut self, value: f64) -> u32 {
        if let Some(&slot) = self.constant_index.get(&value.to_bits()) {
            return slot;
        }
        let slot = self.temp();
        self.constants.push((slot, value));
        self.constant_index.insert(value.to_bits(), slot);
        slot
    }
}

/// One program under construction, with its common subexpressions.
#[derive(Default)]
pub(crate) struct ProgramBuilder {
    ins: Vec<Ins>,
    shared: HashMap<(Code, u32, u32, u32), u32>,
}

impl ProgramBuilder {
    pub fn finish(self) -> Program {
        Program { ins: self.ins }
    }

    pub fn len(&self) -> usize {
        self.ins.len()
    }

    /// Makes `dst` hold the value of `val` after the program runs. `since` is the program's length
    /// before `val` was lowered; only an instruction added since then is written to `dst` directly.
    pub fn store(&mut self, val: Val, dst: u32, since: usize) {
        let fresh = self.ins.len() > since;
        if let Some(last) = self.ins.last_mut()
            && fresh
            && last.dst == val.slot
            && val.constant.is_none()
        {
            last.dst = dst;
            self.shared
                .values_mut()
                .filter(|s| **s == val.slot)
                .for_each(|s| *s = dst);
            return;
        }
        self.ins.push(Ins {
            code: Code::Copy,
            dst,
            a: val.slot,
            b: 0,
            c: 0,
        });
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Val {
    pub slot: u32,
    pub dim: Dim,
    pub constant: Option<f64>,
}

/// What an expression may read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reads {
    Any,
    /// Initial values: parameters, inputs, modes, time and trajectory outputs.
    Initial,
    ParametersOnly,
}

/// Where an expression comes from, for errors and for what it may contain.
pub(crate) struct ExprSite<'a> {
    pub variable: &'a str,
    pub path: String,
    pub origin: &'a Origin,
    /// The clock whose tick count drives noise; `None` where noise is not allowed.
    pub noise_clock: Option<u32>,
    pub reads: Reads,
}

impl ExprSite<'_> {
    fn problem(&self, problem: ExprProblem) -> Error {
        Error::from(ExpressionDetails {
            variable: self.variable.to_string(),
            path: self.path.clone(),
            origin: self.origin.clone(),
            problem,
        })
    }

    fn units(&self, op: &str, requirement: impl Into<String>, found: impl Into<String>) -> Error {
        Error::from(ExprUnitsDetails {
            variable: self.variable.to_string(),
            path: self.path.clone(),
            origin: self.origin.clone(),
            op: op.to_string(),
            requirement: requirement.into(),
            found: found.into(),
        })
    }
}

pub(crate) struct Lowerer<'a> {
    pub names: &'a Names,
    pub tables: &'a [Table],
    pub table_index: &'a HashMap<String, u32>,
    pub noise: &'a mut Vec<NoiseStream>,
    pub slots: &'a mut Slots,
}

impl Lowerer<'_> {
    /// Lowers `e` and checks that it is in `unit`'s dimension.
    pub fn lower_declared(
        &mut self,
        prog: &mut ProgramBuilder,
        site: &ExprSite,
        e: &Expr,
        unit: &Unit,
        unit_text: &str,
    ) -> Result<Val> {
        let val = self.lower(prog, site, e)?;
        if val.dim != unit.dim {
            return Err(Error::from(DeclaredUnitDetails {
                variable: site.variable.to_string(),
                path: site.path.clone(),
                origin: site.origin.clone(),
                declared: unit_text.to_string(),
                declared_dim: unit.dim,
                found: val.dim,
            }));
        }
        Ok(val)
    }

    pub fn lower(&mut self, prog: &mut ProgramBuilder, site: &ExprSite, e: &Expr) -> Result<Val> {
        match e {
            Expr::Number(v) => Ok(self.constant(*v, Dim::NONE)),
            Expr::Constant(c) => {
                let unit = Unit::parse(&c.u).map_err(|source| Error::Unit {
                    path: format!("{} ({})", site.path, site.variable),
                    source,
                })?;
                Ok(self.constant(unit.to_si(c.c), unit.dim))
            }
            Expr::Ref(r) => {
                let index = self.names.find(&r.id).ok_or_else(|| {
                    Error::from(UnknownDetails {
                        variable: site.variable.to_string(),
                        path: site.path.clone(),
                        origin: site.origin.clone(),
                        kind: "variable",
                        id: r.id.clone(),
                    })
                })?;
                let var = &self.names.vars[index];
                let allowed = match site.reads {
                    Reads::Any => true,
                    Reads::Initial => matches!(
                        var.kind,
                        VarKind::Parameter
                            | VarKind::Input
                            | VarKind::Mode
                            | VarKind::Time
                            | VarKind::TrajectoryOutput
                    ),
                    Reads::ParametersOnly => var.kind == VarKind::Parameter,
                };
                if !allowed {
                    return Err(site.problem(match site.reads {
                        Reads::Initial => ExprProblem::InitialReads(r.id.clone()),
                        _ => ExprProblem::ParametersOnly(site.variable.to_string()),
                    }));
                }
                Ok(Val {
                    slot: index as u32,
                    dim: var.unit.dim,
                    constant: None,
                })
            }
            Expr::Op(op) => self.lower_op(prog, site, op),
        }
    }

    fn constant(&mut self, value: f64, dim: Dim) -> Val {
        Val {
            slot: self.slots.constant(value),
            dim,
            constant: Some(value),
        }
    }

    pub fn add_slots(&mut self, prog: &mut ProgramBuilder, a: u32, b: u32) -> u32 {
        let val = |slot| Val {
            slot,
            dim: Dim::NONE,
            constant: None,
        };
        self.emit(prog, Code::Add, Dim::NONE, &[val(a), val(b)])
            .slot
    }

    pub fn mul_slots(&mut self, prog: &mut ProgramBuilder, a: u32, b: u32) -> u32 {
        let val = |slot| Val {
            slot,
            dim: Dim::NONE,
            constant: None,
        };
        self.emit(prog, Code::Mul, Dim::NONE, &[val(a), val(b)])
            .slot
    }

    fn emit(&mut self, prog: &mut ProgramBuilder, code: Code, dim: Dim, args: &[Val]) -> Val {
        let operand = |i: usize| args.get(i).copied();
        let slot_of = |i: usize| operand(i).map_or(0, |v| v.slot);
        let (a, b, c) = (slot_of(0), slot_of(1), slot_of(2));
        if code.is_pure() && args.iter().all(|v| v.constant.is_some()) {
            let value_of = |i: usize| operand(i).and_then(|v| v.constant).unwrap_or(0.);
            return self.constant(pure_op(code, value_of(0), value_of(1), value_of(2)), dim);
        }
        if let Some(&slot) = prog.shared.get(&(code, a, b, c)) {
            return Val {
                slot,
                dim,
                constant: None,
            };
        }
        let dst = self.slots.temp();
        prog.ins.push(Ins { code, dst, a, b, c });
        prog.shared.insert((code, a, b, c), dst);
        Val {
            slot: dst,
            dim,
            constant: None,
        }
    }

    fn lower_op(&mut self, prog: &mut ProgramBuilder, site: &ExprSite, op: &OpExpr) -> Result<Val> {
        let name = op.op.as_str();
        let args = op
            .args
            .iter()
            .map(|a| self.lower(prog, site, a))
            .collect::<Result<Vec<_>>>()?;
        let arity = |expected: &'static str, ok: bool| {
            if ok {
                Ok(())
            } else {
                Err(site.problem(ExprProblem::Arity {
                    op: name.to_string(),
                    expected,
                    found: args.len(),
                }))
            }
        };
        let same = |vals: &[Val]| -> Result<Dim> {
            let first = vals[0].dim;
            match vals.iter().find(|v| v.dim != first) {
                Some(other) => {
                    Err(site.units(name, "equal units", format!("{first} and {}", other.dim)))
                }
                None => Ok(first),
            }
        };
        let none = |vals: &[Val]| -> Result<()> {
            match vals.iter().find(|v| !v.dim.is_none()) {
                Some(v) => Err(site.units(name, "dimensionless arguments", v.dim.to_string())),
                None => Ok(()),
            }
        };
        match name {
            "add" | "min" | "max" => {
                arity("one or more", !args.is_empty())?;
                let dim = same(&args)?;
                let code = match name {
                    "add" => Code::Add,
                    "min" => Code::Min,
                    _ => Code::Max,
                };
                Ok(self.chain(prog, code, &args, |_, _| dim))
            }
            "mul" => {
                arity("one or more", !args.is_empty())?;
                Ok(self.chain(prog, Code::Mul, &args, |l, r| l * r))
            }
            "sub" => {
                arity("2", args.len() == 2)?;
                let dim = same(&args)?;
                Ok(self.emit(prog, Code::Sub, dim, &args))
            }
            "div" => {
                arity("2", args.len() == 2)?;
                Ok(self.emit(prog, Code::Div, args[0].dim / args[1].dim, &args))
            }
            "neg" | "abs" => {
                arity("1", args.len() == 1)?;
                let code = if name == "neg" { Code::Neg } else { Code::Abs };
                Ok(self.emit(prog, code, args[0].dim, &args))
            }
            "sign" => {
                arity("1", args.len() == 1)?;
                Ok(self.emit(prog, Code::Sign, Dim::NONE, &args))
            }
            "sqrt" => {
                arity("1", args.len() == 1)?;
                let dim = args[0]
                    .dim
                    .sqrt()
                    .ok_or_else(|| site.units(name, "even exponents", args[0].dim.to_string()))?;
                Ok(self.emit(prog, Code::Sqrt, dim, &args))
            }
            "pow" => {
                arity("2", args.len() == 2)?;
                none(&args[1..])?;
                let dim = if args[0].dim.is_none() {
                    Dim::NONE
                } else {
                    let exponent = args[1]
                        .constant
                        .filter(|e| e.fract() == 0. && e.abs() <= f64::from(i8::MAX))
                        .ok_or_else(|| {
                            site.problem(ExprProblem::PowExponent { base: args[0].dim })
                        })?;
                    args[0].dim.pow(exponent as i8)
                };
                Ok(self.emit(prog, Code::Pow, dim, &args))
            }
            "exp" | "ln" | "sin" | "cos" | "tan" | "tanh" => {
                arity("1", args.len() == 1)?;
                none(&args)?;
                let code = match name {
                    "exp" => Code::Exp,
                    "ln" => Code::Ln,
                    "sin" => Code::Sin,
                    "cos" => Code::Cos,
                    "tan" => Code::Tan,
                    _ => Code::Tanh,
                };
                Ok(self.emit(prog, code, Dim::NONE, &args))
            }
            "atan2" | "hypot" | "quantize" => {
                arity("2", args.len() == 2)?;
                let dim = same(&args)?;
                let (code, out) = match name {
                    "atan2" => (Code::Atan2, Dim::NONE),
                    "hypot" => (Code::Hypot, dim),
                    _ => (Code::Quantize, dim),
                };
                Ok(self.emit(prog, code, out, &args))
            }
            "lt" | "le" | "gt" | "ge" => {
                arity("2", args.len() == 2)?;
                same(&args)?;
                let code = match name {
                    "lt" => Code::Lt,
                    "le" => Code::Le,
                    "gt" => Code::Gt,
                    _ => Code::Ge,
                };
                Ok(self.emit(prog, code, Dim::NONE, &args))
            }
            "and" | "or" => {
                arity("2", args.len() == 2)?;
                none(&args)?;
                let code = if name == "and" { Code::And } else { Code::Or };
                Ok(self.emit(prog, code, Dim::NONE, &args))
            }
            "not" => {
                arity("1", args.len() == 1)?;
                none(&args)?;
                Ok(self.emit(prog, Code::Not, Dim::NONE, &args))
            }
            "clamp" => {
                arity("3", args.len() == 3)?;
                let dim = same(&args)?;
                Ok(self.emit(prog, Code::Clamp, dim, &args))
            }
            "select" => {
                arity("3", args.len() == 3)?;
                none(&args[..1])?;
                let dim = same(&args[1..])?;
                Ok(self.emit(prog, Code::Select, dim, &args))
            }
            "lookup" => {
                arity("1", args.len() == 1)?;
                let table_id = op.table.as_deref().ok_or_else(|| {
                    site.problem(ExprProblem::MissingField {
                        op: name.to_string(),
                        field: "table",
                    })
                })?;
                let table = *self.table_index.get(table_id).ok_or_else(|| {
                    Error::from(UnknownDetails {
                        variable: site.variable.to_string(),
                        path: site.path.clone(),
                        origin: site.origin.clone(),
                        kind: "table",
                        id: table_id.to_string(),
                    })
                })?;
                let t = &self.tables[table as usize];
                if args[0].dim != t.x_dim {
                    return Err(site.units(
                        "lookup",
                        format!("an argument in {}", t.x_dim),
                        args[0].dim.to_string(),
                    ));
                }
                let y_dim = t.y_dim;
                Ok(self.emit(
                    prog,
                    Code::Lookup {
                        table,
                        abs: op.abs,
                        odd: op.odd,
                    },
                    y_dim,
                    &args,
                ))
            }
            "noise" => {
                arity("1", args.len() == 1)?;
                let clock = site
                    .noise_clock
                    .ok_or_else(|| site.problem(ExprProblem::NoiseNotAllowed))?;
                let stream_id = op.stream.as_deref().ok_or_else(|| {
                    site.problem(ExprProblem::MissingField {
                        op: name.to_string(),
                        field: "stream",
                    })
                })?;
                let key = stream_key(stream_id);
                let stream = match self
                    .noise
                    .iter()
                    .position(|s| s.key == key && s.clock == clock)
                {
                    Some(i) => i,
                    None => {
                        self.noise.push(NoiseStream { key, clock });
                        self.noise.len() - 1
                    }
                } as u32;
                let normal = op.dist.unwrap_or(NoiseDist::Normal) == NoiseDist::Normal;
                Ok(self.emit(prog, Code::Noise { stream, normal }, args[0].dim, &args))
            }
            _ => Err(site.problem(ExprProblem::UnknownOp(name.to_string()))),
        }
    }

    fn chain(
        &mut self,
        prog: &mut ProgramBuilder,
        code: Code,
        args: &[Val],
        combine: impl Fn(Dim, Dim) -> Dim,
    ) -> Val {
        args[1..].iter().fold(args[0], |acc, next| {
            let dim = combine(acc.dim, next.dim);
            self.emit(prog, code, dim, &[acc, *next])
        })
    }
}

/// The expression in readable form, for metadata.
pub(crate) fn describe(e: &Expr) -> String {
    match e {
        Expr::Number(v) => format!("{v}"),
        Expr::Constant(c) => format!("{} {}", c.c, c.u),
        Expr::Ref(r) => r.id.clone(),
        Expr::Op(op) => {
            let args = op.args.iter().map(describe).collect::<Vec<_>>();
            let infix = match op.op.as_str() {
                "add" => Some(" + "),
                "sub" => Some(" - "),
                "mul" => Some(" * "),
                "div" => Some(" / "),
                _ => None,
            };
            match (infix, op.table.as_deref(), op.stream.as_deref()) {
                (Some(sep), _, _) => format!("({})", args.join(sep)),
                (None, Some(table), _) => format!("lookup[{table}]({})", args.join(", ")),
                (None, None, Some(stream)) => format!("noise[{stream}]({})", args.join(", ")),
                (None, None, None) => format!("{}({})", op.op, args.join(", ")),
            }
        }
    }
}
