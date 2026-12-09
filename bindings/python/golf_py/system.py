# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""`golf_py.system`: build a system model in Python, compile it once, and run it natively.

A `System` holds parameters, signals, states, clocks, events and a physical network, each with a
unit string and a path in the system's hierarchy. `System.compile()` writes the spec that
`golf_simulation::system` reads, checks it (units, single owners, algebraic loops) and returns a
`Model`. A `Run` of the model advances in native code; Python is not called during a step.

Values are given and read in each declaration's unit. A bare number in an expression is
dimensionless; write a quantity as `q(3, "mm")` or `(3, "mm")`. Each declaration records the file
and line of the user's call as its `source`, so errors name it.

golf_py loads this module when it is imported."""

import base64
import inspect
import json
import math
import os
import tempfile
import time as _time

import golf_py

__all__ = [
    "TIME",
    "Expr",
    "Var",
    "q",
    "ref",
    "sqrt",
    "exp",
    "ln",
    "sin",
    "cos",
    "tan",
    "tanh",
    "atan2",
    "hypot",
    "sign",
    "minimum",
    "maximum",
    "clamp",
    "select",
    "quantize",
    "lookup",
    "noise",
    "logical_and",
    "logical_or",
    "logical_not",
    "set_mode",
    "set_discrete",
    "set_input",
    "enable",
    "disable",
    "log",
    "stop",
    "library_file",
    "System",
    "Subsystem",
    "Component",
    "Port",
    "Node",
    "Element",
    "Table",
    "Clock",
    "Model",
    "Run",
    "Body",
    "Motion",
    "Scope",
    "ScopeSeries",
    "Limit",
    "Trace",
    "Exaggeration",
    "Experiment",
    "ExperimentResult",
    "Cancel",
    "Gain",
    "Sum",
    "Product",
    "Saturation",
    "DynamicSaturation",
    "Lookup",
    "Integrator",
    "Lag",
    "PID",
    "RateLimiter",
    "ZeroOrderHold",
    "Delay",
    "Quantizer",
    "Encoder",
    "Latch",
    "StateMachine",
    "Mass",
    "Inertia",
    "Spring",
    "Damper",
    "Dissipator",
    "Rope",
    "Transmission",
    "Friction",
    "Brake",
    "Stop",
    "Capacitor",
    "Resistor",
    "CurrentSource",
    "PowerSink",
    "Supply",
    "Motor",
    "DCMotor",
    "ThermalMass",
    "ThermalResistance",
    "ThermalAmbient",
    "HydraulicChamber",
    "Piston",
]

SCHEMA = 1

# ---------------------------------------------------------------------------------------------
# Source locations

_THIS_FILE = (lambda: None).__code__.co_filename
_LIBRARY_FILES = {_THIS_FILE}


def library_file(path):
    """Marks a file of components built on this module: a declaration made from it records the
    file and line of the call that reached it from outside the library files."""
    _LIBRARY_FILES.add(path)


def _caller():
    frame = inspect.currentframe()
    try:
        while frame is not None and frame.f_code.co_filename in _LIBRARY_FILES:
            frame = frame.f_back
        if frame is None:
            return None
        path = frame.f_code.co_filename
        try:
            relative = os.path.relpath(path)
            if not relative.startswith(".."):
                path = relative
        except ValueError:
            pass
        return f"{path}:{frame.f_lineno}"
    finally:
        del frame


# ---------------------------------------------------------------------------------------------
# Expressions


def _node(value):
    """The spec JSON of an expression operand."""
    if isinstance(value, Expr):
        return value.node
    if isinstance(value, bool):
        return 1.0 if value else 0.0
    if isinstance(value, (int, float)):
        if not math.isfinite(value):
            raise ValueError(f"expression constant {value} is not finite")
        return float(value)
    if isinstance(value, tuple) and len(value) == 2 and isinstance(value[1], str):
        return {"c": float(value[0]), "u": value[1]}
    raise TypeError(f"{value!r} is not an expression: use a number, q(value, unit), a variable or an Expr")


def _op(name, *args, **fields):
    node = {"op": name, "args": [_node(a) for a in args]}
    node.update({k: v for k, v in fields.items() if v is not None})
    return Expr(node)


class Expr:
    """An expression over the model's variables; Python operators build it. Comparisons give
    0 or 1, as do `&`, `|` and `~`."""

    __slots__ = ("node",)

    def __init__(self, node):
        self.node = node

    def __add__(self, other):
        return _op("add", self, other)

    def __radd__(self, other):
        return _op("add", other, self)

    def __sub__(self, other):
        return _op("sub", self, other)

    def __rsub__(self, other):
        return _op("sub", other, self)

    def __mul__(self, other):
        return _op("mul", self, other)

    def __rmul__(self, other):
        return _op("mul", other, self)

    def __truediv__(self, other):
        return _op("div", self, other)

    def __rtruediv__(self, other):
        return _op("div", other, self)

    def __neg__(self):
        return _op("neg", self)

    def __pos__(self):
        return self

    def __abs__(self):
        return _op("abs", self)

    def __pow__(self, other):
        return _op("pow", self, other)

    def __rpow__(self, other):
        return _op("pow", other, self)

    def __lt__(self, other):
        return _op("lt", self, other)

    def __le__(self, other):
        return _op("le", self, other)

    def __gt__(self, other):
        return _op("gt", self, other)

    def __ge__(self, other):
        return _op("ge", self, other)

    def __and__(self, other):
        return _op("and", self, other)

    def __rand__(self, other):
        return _op("and", other, self)

    def __or__(self, other):
        return _op("or", self, other)

    def __ror__(self, other):
        return _op("or", other, self)

    def __invert__(self):
        return _op("not", self)

    def __bool__(self):
        raise TypeError("an Expr has no truth value in Python; use select(), & and | to combine conditions")

    def __repr__(self):
        return f"Expr({json.dumps(self.node, ensure_ascii=False)})"


class Var(Expr):
    """A named variable of the model, by its id, with its declared unit where known."""

    __slots__ = ("id", "unit", "kind")

    def __init__(self, id, unit=None, kind=None):
        super().__init__({"ref": id})
        self.id = id
        self.unit = unit
        self.kind = kind

    def __repr__(self):
        return f"Var({self.id!r}, {self.unit!r})"

    # Variables are dictionary keys and set members.
    def __hash__(self):
        return hash(self.id)

    def __eq__(self, other):
        return isinstance(other, Var) and other.id == self.id


TIME = Var("time", "s", "time")


def q(value, unit):
    """A constant in `unit`."""
    return Expr({"c": float(value), "u": unit})


def ref(id, unit=None):
    """A variable by its id."""
    return Var(id, unit)


def sqrt(x):
    return _op("sqrt", x)


def exp(x):
    return _op("exp", x)


def ln(x):
    return _op("ln", x)


def sin(x):
    return _op("sin", x)


def cos(x):
    return _op("cos", x)


def tan(x):
    return _op("tan", x)


def tanh(x):
    return _op("tanh", x)


def atan2(y, x):
    return _op("atan2", y, x)


def hypot(x, y):
    return _op("hypot", x, y)


def sign(x):
    """-1, 0 or 1; `sign(0)` is 0."""
    return _op("sign", x)


def minimum(*args):
    return _fold("min", args)


def maximum(*args):
    return _fold("max", args)


def _fold(name, args):
    if not args:
        raise ValueError(f"{name} needs at least one argument")
    result = args[0] if isinstance(args[0], Expr) else Expr(_node(args[0]))
    for a in args[1:]:
        result = _op(name, result, a)
    return result


def clamp(x, lo, hi):
    return _op("clamp", x, lo, hi)


def select(condition, if_true, if_false):
    """`if_true` where `condition` is not 0, else `if_false`; both in one unit."""
    return _op("select", condition, if_true, if_false)


def quantize(x, step):
    return _op("quantize", x, step)


def lookup(table, x, abs=False, odd=False):
    """The table's y at `x`; with `abs`, at |x|, and with `odd` too, signed like x."""
    table_id = table.id if isinstance(table, Table) else table
    return _op("lookup", x, table=table_id, abs=True if abs else None, odd=True if odd else None)


def noise(stream, scale, dist="normal"):
    """Seeded noise of `scale` (standard deviation, or half-width for "uniform"); only in
    discrete updates and delay inputs. Each stream is independent of the others."""
    return _op("noise", scale, stream=stream, dist=dist)


def logical_and(*args):
    return _fold("and", args)


def logical_or(*args):
    return _fold("or", args)


def logical_not(x):
    return _op("not", x)


def _condition_guard(condition):
    """A guard that rises through zero when a 0/1 condition becomes true."""
    return _op("sub", condition, 0.5)


# ---------------------------------------------------------------------------------------------
# Actions


def _target(x):
    return x.id if isinstance(x, (Var, Element)) else x


# Each action takes `after`, a delay: seconds as a number, or a quantity or expression of time
# evaluated when the event fires, so a parameter changed during the run changes later delays. A
# delayed action is logged when it fires under `<event>.<name>`, or under the event's id without a
# `name`, with `scheduled_by` naming the event.


def _after(action, after, name):
    if after is not None:
        action["after"] = float(after) if isinstance(after, (int, float)) else _node(after)
    if name is not None:
        action["name"] = name
    return action


def set_mode(mode, value, after=None, name=None):
    return _after({"set_mode": _target(mode), "value": bool(value)}, after, name)


def set_discrete(variable, value, after=None, name=None):
    return _after({"set_discrete": _target(variable), "value": value}, after, name)


def set_input(variable, value, after=None, name=None):
    return _after({"set_input": _target(variable), "value": value}, after, name)


def enable(lock, after=None, name=None):
    return _after({"enable": _target(lock)}, after, name)


def disable(lock, after=None, name=None):
    return _after({"disable": _target(lock)}, after, name)


def log(message, after=None, name=None):
    return _after({"log": message}, after, name)


def stop(message, after=None, name=None):
    return _after({"stop": message}, after, name)


# ---------------------------------------------------------------------------------------------
# Named objects

_ACROSS_UNITS = {
    "translational": ("m/s", "m", "m/s²", "N"),
    "rotational": ("rad/s", "rad", "rad/s²", "N·m"),
    "electrical": ("V", None, None, "A"),
    "hydraulic": ("Pa", None, None, "m^3/s"),
    "thermal": ("K", None, None, "W"),
}
_MECHANICAL = ("translational", "rotational")
_REFERENCE_IDS = {
    "translational": "ground",
    "rotational": "frame",
    "electrical": "gnd",
    "hydraulic": "tank",
    "thermal": "absolute_zero",
}


class Table:
    def __init__(self, id, x_unit, y_unit):
        self.id = id
        self.x_unit = x_unit
        self.y_unit = y_unit

    def __call__(self, x, abs=False, odd=False):
        return lookup(self, x, abs=abs, odd=odd)


class Clock:
    def __init__(self, id, period):
        self.id = id
        self.period = period


class Node:
    """A node of the physical network. `across`, `position` (mechanical) and `accel` are its
    variables."""

    def __init__(self, system, id, domain, reference=False):
        self.system = system
        self.id = id
        self.domain = domain
        self.reference = reference

    def _var(self, suffix, index):
        return Var(f"{self.id}.{suffix}", _ACROSS_UNITS[self.domain][index], "network")

    @property
    def across(self):
        return self._var("across", 0)

    @property
    def position(self):
        if self.domain not in _MECHANICAL:
            raise ValueError(f"node {self.id} is {self.domain} and has no position")
        return self._var("position", 1)

    @property
    def accel(self):
        if self.domain not in _MECHANICAL:
            raise ValueError(f"node {self.id} is {self.domain} and has no acceleration")
        return self._var("accel", 2)

    def __repr__(self):
        return f"Node({self.id!r}, {self.domain!r})"


class Element:
    """An element of the physical network. `through` and `power` are its variables; a friction
    element also has `slip` and `z`, a stop `penetration`."""

    def __init__(self, id, kind, through_unit=None):
        self.id = id
        self.kind = kind
        self.through_unit = through_unit

    @property
    def through(self):
        return Var(f"{self.id}.through", self.through_unit, "network")

    @property
    def power(self):
        return Var(f"{self.id}.power", "W", "network")

    @property
    def slip(self):
        return Var(f"{self.id}.slip", "1", "network")

    @property
    def z(self):
        return Var(f"{self.id}.z", None, "network")

    @property
    def penetration(self):
        return Var(f"{self.id}.penetration", None, "network")

    def __repr__(self):
        return f"Element({self.id!r}, {self.kind!r})"


class Port:
    """A typed port of a component: `in` and `out` carry a signal, `physical` a network node."""

    def __init__(self, component, name, dir, var=None, node=None, unit=None):
        self.component = component
        self.name = name
        self.dir = dir
        self.var = var
        self.node = node
        self.unit = unit

    @property
    def path(self):
        return f"{self.component.path}.{self.name}"

    def __repr__(self):
        return f"Port({self.path!r}, {self.dir!r})"


# ---------------------------------------------------------------------------------------------
# Scopes


def _join(path, name):
    if not name or "." in name:
        raise ValueError(f"name {name!r} must be non-empty and contain no '.'")
    return f"{path}.{name}" if path else name


class _Scope:
    """What `System`, `Subsystem` and `Component` share: declarations under a path."""

    system: "System"
    path: str
    source: "str | None"

    def _origin(self, source=None):
        origin = {}
        if self.path:
            origin["component"] = self.path
        source = source or _caller() or self.source
        if source:
            origin["source"] = source
        return origin

    def _declare(self, collection, entry, source=None):
        entry.update(self._origin(source))
        self.system._spec[collection].append(entry)
        return entry

    def id(self, name):
        return _join(self.path, name)

    # Values

    def parameter(self, name, value, unit, change="live", provenance=None):
        """A named value in `unit`. `change` is "live" (takes effect at the next step),
        "reinitialize" (resets the run) or "rebuild" (needs a new model)."""
        if change not in ("live", "reinitialize", "rebuild"):
            raise ValueError(f"change class {change!r} is not live, reinitialize or rebuild")
        entry = {"id": self.id(name), "unit": unit, "value": float(value), "change": change}
        if provenance:
            entry["provenance"] = provenance
        self._declare("parameters", entry)
        return Var(entry["id"], unit, "parameter")

    def input(self, name, value, unit):
        """A value the host sets between advances; it holds until set again."""
        entry = self._declare("inputs", {"id": self.id(name), "unit": unit, "value": float(value)})
        return Var(entry["id"], unit, "input")

    def signal(self, name, expr, unit):
        entry = self._declare("signals", {"id": self.id(name), "unit": unit, "expr": _node(expr)})
        return Var(entry["id"], unit, "signal")

    def state(self, name, unit, initial, derivative, min=None, max=None):
        """A continuous state; `min` and `max` clamp it and stop its derivative outward."""
        entry = {"id": self.id(name), "unit": unit, "initial": _node(initial), "derivative": _node(derivative)}
        if min is not None:
            entry["min"] = _node(min)
        if max is not None:
            entry["max"] = _node(max)
        self._declare("states", entry)
        return Var(entry["id"], unit, "state")

    def clock(self, name, period, phase=0.0):
        """A clock ticking every `period` seconds from `phase`."""
        self.system._spec["clocks"].append({"id": self.id(name), "period": float(period), "phase": float(phase)})
        return Clock(self.id(name), float(period))

    def discrete(self, name, unit, initial, update=None, clock=None):
        """A value updated at each tick of `clock`, or, with neither, only by `set_discrete`."""
        if (update is None) != (clock is None):
            raise ValueError(f"{self.id(name)}: a discrete value needs both update and clock, or neither")
        entry = {"id": self.id(name), "unit": unit, "initial": _node(initial)}
        if update is not None:
            entry["update"] = _node(update)
            entry["clock"] = clock.id if isinstance(clock, Clock) else clock
        self._declare("discrete", entry)
        return Var(entry["id"], unit, "discrete")

    def delay(self, name, unit, input, samples, clock, initial):
        """`input` sampled at each tick of `clock`, `samples` ticks late."""
        entry = {
            "id": self.id(name),
            "unit": unit,
            "input": _node(input),
            "samples": int(samples),
            "clock": clock.id if isinstance(clock, Clock) else clock,
            "initial": _node(initial),
        }
        self._declare("delays", entry)
        return Var(entry["id"], unit, "delay")

    def mode(self, name, initial=False):
        """A 0/1 value that only event actions change."""
        entry = self._declare("modes", {"id": self.id(name), "initial": bool(initial)})
        return Var(entry["id"], "1", "mode")

    def table(self, name, x, y, x_unit, y_unit, extrapolate="clamp"):
        """A piecewise-linear table; `extrapolate` is "clamp", "linear", "constant_power" or
        "error"."""
        self.system._spec["tables"].append(
            {
                "id": self.id(name),
                "x_unit": x_unit,
                "y_unit": y_unit,
                "x": [float(v) for v in x],
                "y": [float(v) for v in y],
                "extrapolate": extrapolate,
            }
        )
        return Table(self.id(name), x_unit, y_unit)

    def trajectory(self, name, outputs, pieces):
        """Piecewise polynomials in `t - t0`: `outputs` is [(name, unit)], each piece
        `(t0, t1, [[c0, c1, ...] per output])`. Returns the output variables."""
        entry = {
            "id": self.id(name),
            "outputs": [{"id": self.id(f"{name}_{o}"), "unit": u} for o, u in outputs],
            "pieces": [{"t0": float(t0), "t1": float(t1), "coeffs": coeffs} for t0, t1, coeffs in pieces],
        }
        self._declare("trajectories", entry)
        return [Var(o["id"], o["unit"], "trajectory") for o in entry["outputs"]]

    # Events

    def event(self, name, guard, actions, direction="rising", hysteresis=0.0, priority=0):
        """Fires `actions` when `guard` crosses zero in `direction` ("rising", "falling" or
        "either"). `hysteresis` is in the SI unit of the guard."""
        entry = {
            "id": self.id(name),
            "guard": _node(guard),
            "direction": direction,
            "hysteresis": float(hysteresis),
            "priority": int(priority),
            "actions": [_action(a) for a in actions],
        }
        self._declare("events", entry)
        return entry["id"]

    def when(self, name, condition, actions, priority=0):
        """Fires `actions` when a 0/1 `condition` becomes true."""
        return self.event(name, _condition_guard(condition), actions, priority=priority)

    def at(self, name, time, actions):
        """Fires `actions` at `time` seconds."""
        entry = {"id": self.id(name), "time": float(time), "actions": [_action(a) for a in actions]}
        self._declare("timed_events", entry)
        return entry["id"]

    def monitor(self, name, kind, expr, when=None, window=None, direction=None, unit=None):
        """A value kept during the run: "max", "min", "window_mean_max" (needs `window`),
        "integral", "mean", "first_true_time", "last", "count_true_time" or "crossings"."""
        entry = {"id": self.id(name), "kind": kind, "expr": _node(expr)}
        if when is not None:
            entry["when"] = _node(when)
        if window is not None:
            entry["window"] = float(window)
        if direction is not None:
            entry["direction"] = direction
        if unit is not None:
            entry["unit"] = unit
        self._declare("monitors", entry)
        return entry["id"]

    # Network

    def node(self, name, domain, initial_across=None, initial_position=None):
        if domain not in _ACROSS_UNITS:
            raise ValueError(f"{self.id(name)}: domain {domain!r} is not one of {', '.join(_ACROSS_UNITS)}")
        entry = {"id": self.id(name), "domain": domain}
        if initial_across is not None:
            entry["initial_across"] = _node(initial_across)
        if initial_position is not None:
            entry["initial_position"] = _node(initial_position)
        self._declare("nodes", entry)
        node = Node(self.system, entry["id"], domain)
        self.system._nodes[node.id] = node
        return node

    def element(self, name, kind, a=None, b=None, terms=None, ra=None, rb=None, through_unit=None, **law):
        """A network element of `kind` between nodes `a` and `b`, or over `terms`
        [(node, ratio)] or [(node, ratio, reaction)]; `law` holds its kind's fields. A term with
        `reaction` False adds its node's velocity to the element's but takes none of its force;
        the network counts the work of that missing reaction as external work."""
        entry = {"id": self.id(name), "kind": kind}
        if a is not None:
            entry["a"] = _node_id(a)
        if b is not None:
            entry["b"] = _node_id(b)
        if terms is not None:
            entry["terms"] = [_term(*t) for t in terms]
        if ra is not None:
            entry["ra"] = _node(ra)
        if rb is not None:
            entry["rb"] = _node(rb)
        for key, value in law.items():
            if value is None:
                continue
            entry[key] = value if isinstance(value, (bool, str)) else _node(value)
        self._declare("elements", entry)
        return Element(entry["id"], kind, through_unit)

    def subsystem(self, name, label=None):
        return Subsystem(self, name, label)


def _term(node, ratio, reaction=True):
    term = {"node": _node_id(node), "ratio": _node(ratio)}
    if not reaction:
        term["reaction"] = False
    return term


def _node_id(node):
    if isinstance(node, Port):
        if node.node is None:
            raise ValueError(f"port {node.path} is not physical")
        node = node.node
    return node.id if isinstance(node, Node) else node


def _action(action):
    action = dict(action)
    if "value" in action and not isinstance(action["value"], bool):
        action["value"] = _node(action["value"])
    return action


class System(_Scope):
    """The root of a model. Settings: `timestep` (s), `method` ("semi_implicit_euler", "rk4" or
    "implicit_trapezoid"), `seed`, and the event and Newton tolerances."""

    def __init__(self, name, timestep=1e-4, method="semi_implicit_euler", seed=0, **settings):
        self.system = self
        self.path = ""
        self.name = name
        self.source = _caller()
        self.settings = {"timestep": float(timestep), "method": method, "seed": int(seed), **settings}
        self._spec = {
            key: []
            for key in (
                "components",
                "parameters",
                "tables",
                "inputs",
                "signals",
                "states",
                "clocks",
                "discrete",
                "delays",
                "modes",
                "events",
                "timed_events",
                "trajectories",
                "nodes",
                "elements",
                "monitors",
            )
        }
        self._record = None
        self._components = {}
        self._nodes = {}
        self._grounds = {}
        self._alias = {}
        self._pending_inputs = []

    def ground(self, domain):
        """The reference node of `domain`: zero across value and position."""
        if domain not in self._grounds:
            if domain not in _REFERENCE_IDS:
                raise ValueError(f"domain {domain!r} is not one of {', '.join(_REFERENCE_IDS)}")
            id = _REFERENCE_IDS[domain]
            self._spec["nodes"].append({"id": id, "domain": domain, "reference": True})
            node = Node(self, id, domain, reference=True)
            self._nodes[id] = node
            self._grounds[domain] = node
        return self._grounds[domain]

    def record(self, vars=(), interval=0.01, full_rate=(), windows=()):
        """Records each of `vars` per `interval` seconds (min and max with their steps, and the
        last value) and each of `full_rate` at every step, or at every step inside `windows`, a list of
        `(start, end)` times in s. A variable given twice is recorded once."""
        self._record = {
            "vars": _unique(_target(v) for v in vars),
            "interval": float(interval),
            "full_rate": _unique(_target(v) for v in full_rate),
        }
        windows = [[float(start), float(end)] for start, end in windows]
        for start, end in windows:
            if not 0 <= start <= end < math.inf:
                raise ValueError(f"full-rate window ({start}, {end}) needs finite times with 0 <= start <= end")
        if windows:
            self._record["windows"] = windows

    def connect(self, source, destination):
        """Joins two ports. A signal `out` port, or any expression, feeds an `in` port; two
        physical ports, or nodes, of one domain become one node."""
        site = _caller()
        if isinstance(destination, Port) and destination.dir == "in":
            if destination.var is not None and destination.component._inputs.get(destination.name) is not None:
                raise ValueError(f"port {destination.path} is already connected ({site})")
            expr = source.var if isinstance(source, Port) else source
            if isinstance(source, Port) and source.dir == "in":
                raise ValueError(f"port {source.path} is an input and cannot feed {destination.path} ({site})")
            destination.component._inputs[destination.name] = (expr, site)
            return
        a, b = _physical(source, site), _physical(destination, site)
        if a.domain != b.domain:
            raise ValueError(f"cannot connect {a.domain} node {a.id} to {b.domain} node {b.id} ({site})")
        ra, rb = self._find(a.id), self._find(b.id)
        if ra == rb:
            return
        # A reference node stays itself; otherwise the source's node keeps its id.
        if self._nodes[rb].reference and not self._nodes[ra].reference:
            ra, rb = rb, ra
        if self._nodes[ra].reference and self._nodes[rb].reference:
            raise ValueError(f"cannot join two reference nodes {ra} and {rb} ({site})")
        self._alias[rb] = ra

    def _find(self, id):
        while id in self._alias:
            id = self._alias[id]
        return id

    def spec(self):
        """The model spec, as a dictionary of JSON values."""
        signals = list(self._spec["signals"])
        for component in self._components.values():
            signals.extend(component._finish())
        spec = {
            "schema": SCHEMA,
            "name": self.name,
            "settings": self.settings,
            **{k: v for k, v in self._spec.items() if k not in ("nodes", "elements")},
            "signals": signals,
            "network": {"nodes": self._spec["nodes"], "elements": self._spec["elements"]},
        }
        if self._record is not None:
            spec["record"] = self._record
        spec = json.loads(json.dumps(spec))
        if self._alias:
            spec = self._merge_nodes(spec)
        return spec

    def _merge_nodes(self, spec):
        merged = {id: self._find(id) for id in self._alias}
        nodes = []
        for node in spec["network"]["nodes"]:
            target = merged.get(node["id"])
            if target is None:
                nodes.append(node)
                continue
            keep = next(n for n in spec["network"]["nodes"] if n["id"] == target)
            for key in ("initial_across", "initial_position"):
                if key in node and keep.get("reference"):
                    raise ValueError(
                        f"node {node['id']} has {key} but is connected to reference node {target}, whose values are fixed"
                    )
                if key in node:
                    if key in keep and keep[key] != node[key]:
                        raise ValueError(f"connected nodes {node['id']} and {target} have different {key}")
                    keep[key] = node[key]
        spec["network"]["nodes"] = nodes
        variables = {f"{a}.{s}": f"{t}.{s}" for a, t in merged.items() for s in ("across", "position", "accel")}

        def rewrite(value):
            if isinstance(value, dict):
                if set(value) == {"ref"}:
                    return {"ref": variables.get(value["ref"], value["ref"])}
                return {k: rewrite(v) for k, v in value.items()}
            if isinstance(value, list):
                return [rewrite(v) for v in value]
            return value

        spec = rewrite(spec)
        for element in spec["network"]["elements"]:
            for key in ("a", "b"):
                if key in element:
                    element[key] = merged.get(element[key], element[key])
            for term in element.get("terms") or []:
                term["node"] = merged.get(term["node"], term["node"])
        for component in spec["components"]:
            for port in component["ports"]:
                port["var"] = variables.get(port["var"], port["var"])
        if "record" in spec:
            for key in ("vars", "full_rate"):
                spec["record"][key] = _unique(variables.get(v, v) for v in spec["record"][key])
        spec["aliases"] = variables
        return spec

    def to_json(self):
        spec = self.spec()
        spec.pop("aliases", None)
        return json.dumps(spec, ensure_ascii=False)

    def compile(self):
        """Checks the spec and compiles it. Raises `golf_py.InvalidArgumentError` naming the
        variable, its source and both units for a unit error, and the cycle for an algebraic
        loop."""
        spec = self.spec()
        aliases = spec.pop("aliases", {})
        native = golf_py.SystemModel.compile(json.dumps(spec, ensure_ascii=False))
        return Model(native, spec, aliases)


def _unique(ids):
    return list(dict.fromkeys(ids))


def _physical(x, site):
    if isinstance(x, Node):
        return x
    if isinstance(x, Port) and x.node is not None:
        return x.node
    raise ValueError(f"{x!r} is neither an input port, a physical port nor a node ({site})")


class Subsystem(_Scope):
    """A named group of declarations under `parent`."""

    kind = "subsystem"

    def __init__(self, parent, name, label=None):
        self.system = parent.system
        self.parent = parent
        self.path = parent.id(name)
        self.source = _caller()
        if self.path in self.system._components:
            raise ValueError(f"{self.path} is defined twice ({self.source})")
        self._ports = {}
        self._inputs = {}
        entry = {"path": self.path, "kind": self.kind, "ports": []}
        if label:
            entry["label"] = label
        if parent.path:
            entry["parent"] = parent.path
        if self.source:
            entry["source"] = self.source
        self._entry = entry
        self.system._spec["components"].append(entry)
        self.system._components[self.path] = self

    def port(self, name, dir, var=None, node=None, unit=None):
        """Declares a port: "in" (a signal the component reads, fed by `connect` or `var`),
        "out" (a signal it gives) or "physical" (a node)."""
        if dir not in ("in", "out", "physical"):
            raise ValueError(f"port direction {dir!r} is not in, out or physical")
        port = Port(self, name, dir, var=var, node=node, unit=unit)
        self._ports[name] = port
        if dir == "in":
            port.var = Var(self.id(name), unit, "signal")
            self._inputs.setdefault(name, None if var is None else (var, self.source))
        return port

    def __getitem__(self, name):
        return self._ports[name]

    @property
    def ports(self):
        return dict(self._ports)

    def _finish(self):
        """Lists the ports in the component's entry and returns the signals of its input ports."""
        signals = []
        for name, port in self._ports.items():
            if port.dir != "in":
                continue
            feed = self._inputs.get(name)
            if feed is None:
                raise ValueError(f"input port {port.path} ({self.source}) is not connected")
            expr, site = feed
            unit = port.unit or getattr(expr, "unit", None)
            if unit is None:
                raise ValueError(
                    f"input port {port.path} ({self.source}): give its unit, or feed it a variable with a known unit"
                )
            signal = {"id": port.var.id, "unit": unit, "expr": _node(expr), "component": self.path}
            if site:
                signal["source"] = site
            signals.append(signal)
        self._entry["ports"] = [
            {"name": p.name, "var": (p.node.across.id if p.node is not None else p.var.id), "dir": p.dir}
            for p in self._ports.values()
        ]
        return signals

    def __repr__(self):
        return f"{type(self).__name__}({self.path!r})"


class Component(Subsystem):
    """A subsystem with a kind; the library's components derive from it."""

    kind = "component"

    def __init__(self, parent, name, label=None):
        super().__init__(parent, name, label)
        self._entry["kind"] = type(self).__name__ if type(self) is not Component else self.kind


# ---------------------------------------------------------------------------------------------
# Parameter arguments


def _value(scope, name, value, change="live", provenance=None):
    """A component argument: `q(v, unit)` or `(v, unit)` becomes a parameter of the component;
    an expression or variable is used as it is; a bare number is dimensionless."""
    if isinstance(value, tuple) and len(value) == 2 and isinstance(value[1], str):
        return scope.parameter(name, value[0], value[1], change=change, provenance=provenance)
    if isinstance(value, Expr) and set(value.node) == {"c", "u"}:
        return scope.parameter(name, value.node["c"], value.node["u"], change=change, provenance=provenance)
    if isinstance(value, Expr):
        return value
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return scope.parameter(name, value, "1", change=change, provenance=provenance)
    raise TypeError(f"{scope.id(name)}: {value!r} is not a quantity or an expression")


def _unit_of(value, given=None):
    if given is not None:
        return given
    if isinstance(value, Var):
        return value.unit
    if isinstance(value, tuple) and len(value) == 2 and isinstance(value[1], str):
        return value[1]
    if isinstance(value, Expr) and set(value.node) == {"c", "u"}:
        return value.node["u"]
    return None


def _need_unit(component, unit, what="unit"):
    if unit is None:
        raise ValueError(f"{component.path} ({component.source}): give `{what}`; it cannot be read from the input")
    return unit


class _Block(Component):
    """A signal block with an `in` port and an `out` port."""

    def _input(self, input, unit, name="in"):
        port = self.port(name, "in", var=input, unit=_unit_of(input, unit))
        return port.var

    def _output(self, expr, unit, name="out"):
        var = self.signal(name, expr, unit)
        self.port(name, "out", var=var, unit=unit)
        return var


# ---------------------------------------------------------------------------------------------
# Signal blocks


class Gain(_Block):
    """out = k · in."""

    def __init__(self, parent, name, input=None, k=1.0, unit=None, input_unit=None):
        super().__init__(parent, name)
        u = self._input(input, input_unit)
        self.k = _value(self, "k", k)
        self.out = self._output(self.k * u, _need_unit(self, unit))


class Sum(_Block):
    """out = Σ sign_i · in_i, with `signs` such as "+-"."""

    def __init__(self, parent, name, inputs, signs=None, unit=None):
        super().__init__(parent, name)
        signs = signs or "+" * len(inputs)
        if len(signs) != len(inputs):
            raise ValueError(f"{self.path}: {len(inputs)} inputs but signs {signs!r}")
        unit = _need_unit(self, unit or next((_unit_of(i) for i in inputs if _unit_of(i)), None))
        terms = [self._input(x, unit, f"in{i}") for i, x in enumerate(inputs)]
        total = None
        for s, t in zip(signs, terms):
            term = t if s == "+" else -t
            total = term if total is None else total + term
        self.out = self._output(total, unit)


class Product(_Block):
    """out = Π in_i."""

    def __init__(self, parent, name, inputs, unit=None):
        super().__init__(parent, name)
        terms = [self._input(x, None, f"in{i}") for i, x in enumerate(inputs)]
        total = terms[0]
        for t in terms[1:]:
            total = total * t
        self.out = self._output(total, _need_unit(self, unit))


class Saturation(_Block):
    """out = clamp(in, lo, hi)."""

    def __init__(self, parent, name, input=None, lo=None, hi=None, unit=None):
        super().__init__(parent, name)
        unit = _need_unit(self, _unit_of(input, unit))
        u = self._input(input, unit)
        self.lo = _value(self, "lo", lo)
        self.hi = _value(self, "hi", hi)
        self.out = self._output(clamp(u, self.lo, self.hi), unit)


class DynamicSaturation(_Block):
    """out = clamp(in, lo, hi) with limits that are signals; `limit` alone gives ±limit."""

    def __init__(self, parent, name, input=None, limit=None, lo=None, hi=None, unit=None):
        super().__init__(parent, name)
        unit = _need_unit(self, _unit_of(input, unit))
        u = self._input(input, unit)
        if limit is not None:
            hi_port = self._input(limit, unit, "limit")
            lo_expr, hi_expr = -hi_port, hi_port
        else:
            lo_expr, hi_expr = self._input(lo, unit, "lo"), self._input(hi, unit, "hi")
        self.out = self._output(clamp(u, lo_expr, hi_expr), unit)


class Lookup(_Block):
    """out = table(in); with `abs`, table(|in|), and with `odd` too, signed like in."""

    def __init__(self, parent, name, input=None, table=None, abs=False, odd=False):
        super().__init__(parent, name)
        u = self._input(input, table.x_unit)
        self.out = self._output(lookup(table, u, abs=abs, odd=odd), table.y_unit)


class Integrator(_Block):
    """out' = in, from `initial`, held within [min, max] when they are given."""

    def __init__(self, parent, name, input=None, unit=None, initial=None, min=None, max=None, input_unit=None):
        super().__init__(parent, name)
        unit = _need_unit(self, unit)
        u = self._input(input, input_unit)
        lo = None if min is None else _value(self, "min", min)
        hi = None if max is None else _value(self, "max", max)
        self.out = self.state("out", unit, initial if initial is not None else q(0, unit), u, lo, hi)
        self.port("out", "out", var=self.out, unit=unit)


class Lag(_Block):
    """First order: out' = (in − out) / tau."""

    def __init__(self, parent, name, input=None, tau=None, unit=None, initial=None):
        super().__init__(parent, name)
        unit = _need_unit(self, _unit_of(input, unit))
        u = self._input(input, unit)
        self.tau = _value(self, "tau", tau)
        out = Var(self.id("out"), unit, "state")
        self.out = self.state("out", unit, initial if initial is not None else q(0, unit), (u - out) / self.tau)
        self.port("out", "out", var=self.out, unit=unit)


class PID(_Block):
    """out = kp·e + ki·∫e + kd·ė. `rate` gives ė; without it, ė is the filtered derivative with
    time constant `filter`. The integral starts at `initial` (in `integral_unit`, 0 when not
    given) and is held within ±`integral_limit`. Leave out a gain for none."""

    def __init__(
        self,
        parent,
        name,
        error=None,
        unit=None,
        kp=None,
        ki=None,
        kd=None,
        rate=None,
        filter=None,
        integral_unit=None,
        integral_limit=None,
        error_unit=None,
        initial=None,
    ):
        super().__init__(parent, name)
        unit = _need_unit(self, unit)
        e = self._input(error, error_unit)
        terms = []
        if kp is not None:
            self.kp = _value(self, "kp", kp)
            terms.append(self.kp * e)
        if ki is not None:
            self.ki = _value(self, "ki", ki)
            iu = _need_unit(self, integral_unit, "integral_unit")
            limit = None if integral_limit is None else _value(self, "integral_limit", integral_limit)
            start = initial if initial is not None else q(0, iu)
            self.integral = self.state("integral", iu, start, e, None if limit is None else -limit, limit)
            terms.append(self.ki * self.integral)
        elif initial is not None:
            raise ValueError(f"{self.path} ({self.source}): `initial` is the integral's start and needs ki")
        if kd is not None:
            self.kd = _value(self, "kd", kd)
            if rate is not None:
                de = self._input(rate, None, "rate")
            else:
                if filter is None:
                    raise ValueError(f"{self.path} ({self.source}): kd needs `rate` or a derivative `filter`")
                tau = _value(self, "filter", filter)
                eu = _need_unit(self, e.unit, "error_unit")
                follow = Var(self.id("follow"), eu, "state")
                de = (e - follow) / tau
                self.state("follow", eu, q(0, eu), de)
            terms.append(self.kd * de)
        if not terms:
            raise ValueError(f"{self.path} ({self.source}): give at least one of kp, ki and kd")
        total = terms[0]
        for t in terms[1:]:
            total = total + t
        self.out = self._output(total, unit)


class RateLimiter(_Block):
    """At each tick of `clock`, out moves toward in by at most `rate` · period."""

    def __init__(self, parent, name, input=None, rate=None, clock=None, unit=None, initial=None):
        super().__init__(parent, name)
        unit = _need_unit(self, _unit_of(input, unit))
        u = self._input(input, unit)
        self.rate = _value(self, "rate", rate)
        out = Var(self.id("out"), unit, "discrete")
        step = self.rate * q(clock.period, "s")
        self.out = self.discrete(
            "out", unit, initial if initial is not None else q(0, unit), out + clamp(u - out, -step, step), clock
        )
        self.port("out", "out", var=self.out, unit=unit)


class ZeroOrderHold(_Block):
    """out = in sampled at each tick of `clock`."""

    def __init__(self, parent, name, input=None, clock=None, unit=None, initial=None):
        super().__init__(parent, name)
        unit = _need_unit(self, _unit_of(input, unit))
        u = self._input(input, unit)
        self.out = self.discrete("out", unit, initial if initial is not None else q(0, unit), u, clock)
        self.port("out", "out", var=self.out, unit=unit)


class Delay(_Block):
    """out = in sampled at each tick of `clock`, `samples` ticks late."""

    def __init__(self, parent, name, input=None, samples=1, clock=None, unit=None, initial=None):
        super().__init__(parent, name)
        unit = _need_unit(self, _unit_of(input, unit))
        u = self._input(input, unit)
        self.out = self.delay("out", unit, u, samples, clock, initial if initial is not None else q(0, unit))
        self.port("out", "out", var=self.out, unit=unit)


class Quantizer(_Block):
    """out = in rounded to a multiple of `step`."""

    def __init__(self, parent, name, input=None, step=None, unit=None):
        super().__init__(parent, name)
        unit = _need_unit(self, _unit_of(input, unit))
        u = self._input(input, unit)
        self.step = _value(self, "step", step)
        self.out = self._output(quantize(u, self.step), unit)


class Encoder(_Block):
    """A position sensor read at each tick of `clock`: in plus seeded noise of standard deviation
    `noise`, rounded to `resolution`, and given `delay` ticks late. The noise stream is the
    encoder's path, so other streams do not change it."""

    def __init__(self, parent, name, input=None, resolution=None, clock=None, delay=0, noise=None, unit=None):
        super().__init__(parent, name)
        unit = _need_unit(self, _unit_of(input, unit))
        u = self._input(input, unit)
        self.resolution = _value(self, "resolution", resolution)
        reading = u
        if noise is not None:
            reading = reading + _op("noise", _value(self, "noise", noise), stream=self.path, dist="normal")
        reading = quantize(reading, self.resolution)
        if delay:
            self.out = self.delay("out", unit, reading, delay, clock, q(0, unit))
        else:
            self.out = self.discrete("out", unit, q(0, unit), reading, clock)
        self.port("out", "out", var=self.out, unit=unit)


# ---------------------------------------------------------------------------------------------
# Events and state machines


class Latch(Component):
    """A 0/1 mode (`on`) that conditions set and clear. Each `set_on` has a reason code; `reason`
    holds the code of the latest set and `time` its time, both changed only by events."""

    def __init__(self, parent, name, initial=False):
        super().__init__(parent, name)
        self.on = self.mode("on", initial)
        self.reason = self.discrete("reason", "1", 0)
        self.time = self.discrete("time", "s", q(-1, "s"))
        self.port("on", "out", var=self.on, unit="1")
        self._count = 0

    def set_on(self, condition, code=1, message=None, after=None, actions=(), name=None):
        """Sets the latch when the 0/1 `condition` becomes true, `after` seconds later if given."""
        self._count += 1
        acts = [
            set_mode(self.on, True, after),
            set_discrete(self.reason, float(code), after),
            set_discrete(self.time, TIME, after),
        ]
        if message:
            acts.append(log(message, after))
        acts.extend(actions)
        return self.when(name or f"set{self._count}", condition, acts)

    def clear_on(self, condition, after=None, actions=(), name=None):
        self._count += 1
        acts = [set_mode(self.on, False, after), set_discrete(self.reason, 0.0, after), *actions]
        return self.when(name or f"clear{self._count}", condition, acts)


class StateMachine(Component):
    """A state index (`state`, 0-based in the order of `states`) that transitions change."""

    def __init__(self, parent, name, states, initial=None):
        super().__init__(parent, name)
        self.states = list(states)
        start = self.states.index(initial) if initial is not None else 0
        self.state = self.discrete("state", "1", float(start))
        self.port("state", "out", var=self.state, unit="1")
        self._count = 0

    def is_in(self, state):
        """1 while the machine is in `state`, else 0."""
        i = self.states.index(state)
        return (self.state > i - 0.5) & (self.state < i + 0.5)

    def transition(self, source, target, condition, after=None, actions=(), name=None):
        """Moves from `source` to `target` when the 0/1 `condition` becomes true in `source`."""
        self._count += 1
        acts = [set_discrete(self.state, float(self.states.index(target)), after), *actions]
        return self.when(name or f"{source}_to_{target}", self.is_in(source) & condition, acts)


# ---------------------------------------------------------------------------------------------
# Physical components


def _own_node(component, node, domain, name="node", initial_across=None, initial_position=None):
    if node is None:
        node = component.node(name, domain, initial_across, initial_position)
    elif isinstance(node, Port):
        node = node.node
    if node.domain != domain:
        raise ValueError(f"{component.path} ({component.source}): node {node.id} is {node.domain}, not {domain}")
    component.port(name, "physical", node=node)
    return node


def _other(component, node, domain, name):
    node = component.system.ground(domain) if node is None else node
    node = node.node if isinstance(node, Port) else node
    component.port(name, "physical", node=node)
    return node


class _Storage(Component):
    _domain = ""
    _value_name = ""

    def __init__(self, parent, name, value, node=None, initial_across=None, initial_position=None):
        super().__init__(parent, name)
        self.node = _own_node(self, node, self._domain, "node", initial_across, initial_position)
        setattr(self, self._value_name, _value(self, self._value_name, value))
        self.elem = self.element(
            "storage",
            "storage",
            a=self.node,
            value=getattr(self, self._value_name),
            through_unit=_ACROSS_UNITS[self._domain][3],
        )


class Mass(_Storage):
    """A mass on a translational node (made when `node` is not given)."""

    _domain = "translational"
    _value_name = "mass"

    def __init__(self, parent, name, mass, node=None, velocity=None, position=None):
        super().__init__(parent, name, mass, node, velocity, position)


class Inertia(_Storage):
    """An inertia on a rotational node."""

    _domain = "rotational"
    _value_name = "inertia"

    def __init__(self, parent, name, inertia, node=None, speed=None, angle=None):
        super().__init__(parent, name, inertia, node, speed, angle)


class Capacitor(_Storage):
    """A capacitance on an electrical node, from `voltage`."""

    _domain = "electrical"
    _value_name = "capacitance"

    def __init__(self, parent, name, capacitance, node=None, voltage=None):
        super().__init__(parent, name, capacitance, node, voltage)


class ThermalMass(_Storage):
    """A heat capacity on a thermal node, from `temperature` (K)."""

    _domain = "thermal"
    _value_name = "capacity"

    def __init__(self, parent, name, capacity, node=None, temperature=None):
        super().__init__(parent, name, capacity, node, temperature)


class HydraulicChamber(_Storage):
    """A hydraulic capacitance (m³/Pa) on a node, from `pressure`."""

    _domain = "hydraulic"
    _value_name = "capacitance"

    def __init__(self, parent, name, capacitance, node=None, pressure=None):
        super().__init__(parent, name, capacitance, node, pressure)


def _domain_of(a, b):
    for n in (a, b):
        n = n.node if isinstance(n, Port) else n
        if isinstance(n, Node):
            return n.domain
    raise ValueError("give at least one node")


class Spring(Component):
    """F = k·d + c·ḋ + preload with d = ra·pos_a − rb·pos_b (b is ground when not given); force
    +rb·F acts on b and −ra·F on a. `tension_only` gives max(0, F)."""

    def __init__(
        self, parent, name, a, b=None, stiffness=None, damping=None, preload=None, ra=None, rb=None, tension_only=False
    ):
        super().__init__(parent, name)
        domain = _domain_of(a, b)
        a = _other(self, a, domain, "a")
        b = _other(self, b, domain, "b")
        self.stiffness = _value(self, "stiffness", stiffness)
        self.damping = None if damping is None else _value(self, "damping", damping)
        self.preload = None if preload is None else _value(self, "preload", preload)
        self.elem = self.element(
            "spring",
            "spring_damper",
            a=a,
            b=b,
            ra=None if ra is None else _value(self, "ra", ra),
            rb=None if rb is None else _value(self, "rb", rb),
            stiffness=self.stiffness,
            damping=self.damping,
            preload=self.preload,
            tension_only=True if tension_only else None,
            through_unit=_ACROSS_UNITS[domain][3] if ra is None and rb is None else None,
        )


class Rope(Spring):
    """A spring that only pulls: F = max(0, k·d + c·ḋ + preload)."""

    def __init__(self, parent, name, a, b=None, stiffness=None, damping=None, ra=None, rb=None, preload=None):
        super().__init__(parent, name, a, b, stiffness, damping, preload, ra, rb, tension_only=True)


class Damper(Component):
    """F = c·(ra·v_a − rb·v_b)."""

    def __init__(self, parent, name, a, b=None, damping=None, ra=None, rb=None):
        super().__init__(parent, name)
        domain = _domain_of(a, b)
        a = _other(self, a, domain, "a")
        b = _other(self, b, domain, "b")
        self.damping = _value(self, "damping", damping)
        self.elem = self.element(
            "damper",
            "damper",
            a=a,
            b=b,
            ra=None if ra is None else _value(self, "ra", ra),
            rb=None if rb is None else _value(self, "rb", rb),
            damping=self.damping,
            through_unit=_ACROSS_UNITS[domain][3],
        )


class Dissipator(Component):
    """A force or torque F = `value` that only dissipates: its power F·w is booked as dissipation.
    `value` is an expression, or a function that takes the relative velocity
    w = ra·v_a − rb·v_b (`speed`) and returns one, such as `lambda w: c2 * w * abs(w)`. A step
    where F·w < 0 counts in the `dissipator_generated` diagnostics."""

    def __init__(self, parent, name, a, b=None, value=None, ra=None, rb=None, unit=None):
        super().__init__(parent, name)
        domain = _domain_of(a, b)
        a = _other(self, a, domain, "a")
        b = _other(self, b, domain, "b")
        ra = None if ra is None else _value(self, "ra", ra)
        rb = None if rb is None else _value(self, "rb", rb)
        speed = a.across if ra is None else ra * a.across
        if not b.reference:
            speed = speed - (b.across if rb is None else rb * b.across)
        self.speed = speed
        if callable(value):
            value = value(speed)
        if value is None:
            raise ValueError(f"{self.path} ({self.source}): give `value`, the force or torque")
        through_unit = unit or (_ACROSS_UNITS[domain][3] if ra is None and rb is None else None)
        self.value = _value(self, "value", value)
        self.elem = self.element(
            "dissipator", "dissipator", a=a, b=b, ra=ra, rb=rb, value=self.value, through_unit=through_unit
        )
        self.force = self.elem.through


_PRESLIDING = {"translational": (1e-6, "m"), "rotational": (1e-4, "rad")}


class Friction(Component):
    """Elasto-plastic friction between `a` and `b` (ground when not given): sticks below
    `limit`, slides at `limit`. `z_max` is the presliding displacement (a regularization),
    `damping` its damping and `viscous` a force proportional to the slip speed. With
    `reaction=False` the force acts on `a` only: `b`'s velocity sets the slip, and the work of the
    reaction `b` does not carry is external work."""

    def __init__(
        self,
        parent,
        name,
        a,
        b=None,
        limit=None,
        z_max=None,
        damping=None,
        viscous=None,
        ra=None,
        rb=None,
        reaction=True,
    ):
        super().__init__(parent, name)
        domain = _domain_of(a, b)
        a = _other(self, a, domain, "a")
        b = _other(self, b, domain, "b")
        self.limit = _value(self, "limit", limit)
        self.z_max = _value(self, "z_max", z_max if z_max is not None else _PRESLIDING[domain])
        ra = None if ra is None else _value(self, "ra", ra)
        rb = None if rb is None else _value(self, "rb", rb)
        ends = {"a": a, "b": b, "ra": ra, "rb": rb}
        if not reaction:
            if b.reference:
                raise ValueError(f"{self.path} ({self.source}): `reaction=False` needs a node `b` that moves")
            ends = {"terms": [(a, 1 if ra is None else ra), (b, -1 if rb is None else -rb, False)]}
        self.elem = self.element(
            "friction",
            "friction",
            **ends,
            limit=self.limit,
            z_max=self.z_max,
            damping=None if damping is None else _value(self, "damping", damping),
            viscous=None if viscous is None else _value(self, "viscous", viscous),
            through_unit=_ACROSS_UNITS[domain][3],
        )
        self.slip = self.elem.slip


class Transmission(Component):
    """Joins `input` to `output` with v_out = ratio · v_in: an ideal constraint, or, with
    `stiffness`, a spring (and `damping`) on ratio·pos_in − pos_out. `efficiency` < 1 adds
    friction on the input of limit |F_out|·|ratio|·(1/η − 1), where F_out is the force or torque
    the transmission carries; an ideal transmission needs `load` for it, as its force is solved
    with the accelerations. `loss_damping` is that friction's presliding damping. With `base`, a
    node of the output's domain that carries the input's housing, the spring acts on
    ratio·pos_in − (pos_out − pos_base): +F on the output, −F on the base; it needs `stiffness`."""

    def __init__(
        self,
        parent,
        name,
        input,
        output,
        ratio,
        stiffness=None,
        damping=None,
        efficiency=None,
        load=None,
        z_max=None,
        loss_damping=None,
        base=None,
    ):
        super().__init__(parent, name)
        a = _other(self, input, _domain_of(input, None), "input")
        b = _other(self, output, _domain_of(output, None), "output")
        self.ratio = _value(self, "ratio", ratio)
        if base is not None:
            base = _other(self, base, b.domain, "base")
            if base.domain != b.domain:
                raise ValueError(f"{self.path} ({self.source}): base {base.id} is {base.domain}, not {b.domain}")
            if stiffness is None:
                raise ValueError(f"{self.path} ({self.source}): a transmission on a `base` needs `stiffness`")
        ends = {"a": a, "b": b, "ra": self.ratio}
        if base is not None:
            ends = {"terms": [(a, self.ratio), (b, -1), (base, 1)]}
        if stiffness is None:
            self.elem = self.element("ratio", "ideal_transformer", a=a, b=b, ratio=self.ratio)
        else:
            self.elem = self.element(
                "compliance",
                "spring_damper",
                **ends,
                stiffness=_value(self, "stiffness", stiffness),
                damping=None if damping is None else _value(self, "damping", damping),
                through_unit=_ACROSS_UNITS[b.domain][3],
            )
        self.force = self.elem.through
        if efficiency is not None:
            if load is None and stiffness is None:
                raise ValueError(
                    f"{self.path} ({self.source}): an ideal transmission with efficiency needs `load`, the force "
                    "it carries from earlier variables, or a stiffness"
                )
            self.efficiency = _value(self, "efficiency", efficiency)
            carried = load if load is not None else self.force
            self.loss = Friction(
                self,
                "loss",
                a,
                None,
                limit=abs(carried) * abs(self.ratio) * (1 / self.efficiency - 1),
                z_max=z_max,
                damping=None if loss_damping is None else _value(self, "loss_damping", loss_damping),
            )
        elif loss_damping is not None:
            raise ValueError(
                f"{self.path} ({self.source}): `loss_damping` damps the efficiency loss and needs `efficiency`"
            )


class Brake(Component):
    """A brake on `node` against `b` (ground when not given), engaged while `command` (0/1) is
    true, `delay` after it changes (and `release_delay` after it clears; `delay` when not given).
    A delay is seconds as a number, or a quantity (a live parameter of the brake) or expression of
    time, evaluated when the command changes. "friction" holds up to `torque` and slips above,
    with presliding displacement `z_max` and its `damping`; "lock" holds rigidly. `engaged` is the
    brake's mode. The delayed changes are logged as `<brake>.apply.engage` and
    `<brake>.release.disengage`. The brake follows changes of the command, so a command already
    true at time 0 does not apply it."""

    def __init__(
        self,
        parent,
        name,
        node,
        command,
        torque=None,
        b=None,
        delay=0.0,
        release_delay=None,
        kind="friction",
        z_max=None,
        damping=None,
    ):
        super().__init__(parent, name)
        domain = _domain_of(node, b)
        a = _other(self, node, domain, "node")
        b = _other(self, b, domain, "b")
        command = self._input_command(command)
        self.engaged = self.mode("engaged", False)
        after = self._delay("delay", delay)
        release = after if release_delay is None else self._delay("release_delay", release_delay)
        if kind == "friction":
            self.torque = _value(self, "torque", torque)
            zero = q(0, _unit_of(torque) or _ACROSS_UNITS[domain][3])
            self.friction = Friction(
                self,
                "friction",
                a,
                b,
                limit=select(self.engaged, self.torque, zero),
                z_max=z_max,
                damping=damping,
            )
            on = [set_mode(self.engaged, True, after, "engage")]
            off = [set_mode(self.engaged, False, release, "disengage")]
        elif kind == "lock":
            if damping is not None:
                raise ValueError(f"{self.path} ({self.source}): `damping` is the friction brake's presliding damping")
            self.lock = self.element("lock", "lock", a=a, b=b, enabled=False)
            on = [set_mode(self.engaged, True, after, "engage"), enable(self.lock, after, "engage")]
            off = [set_mode(self.engaged, False, release, "disengage"), disable(self.lock, release, "disengage")]
        else:
            raise ValueError(f"{self.path}: brake kind {kind!r} is not friction or lock")
        self.event("apply", _condition_guard(command), on, direction="rising")
        self.event("release", _condition_guard(command), off, direction="falling")

    def _input_command(self, command):
        port = self.port("command", "in", var=command, unit="1")
        return port.var

    def _delay(self, name, delay):
        """None for no delay, seconds for a number, else a time expression (a quantity becomes a
        parameter)."""
        if isinstance(delay, (int, float)) and not isinstance(delay, bool):
            return float(delay) if delay else None
        return _value(self, name, delay)


class Stop(Component):
    """An end stop on `node`'s position outside [lo, hi]: F = max(0, k·p + c·ṗ)."""

    def __init__(self, parent, name, node, lo, hi, k, c):
        super().__init__(parent, name)
        a = _other(self, node, _domain_of(node, None), "node")
        self.elem = self.element(
            "stop",
            "stop",
            a=a,
            lo=_value(self, "lo", lo),
            hi=_value(self, "hi", hi),
            k=_value(self, "k", k),
            c=_value(self, "c", c),
        )


class Resistor(Component):
    """i = (V_a − V_b)/r; with `heat`, a thermal node with storage, its loss heats that node.
    Between thermal nodes, r is a thermal resistance in K/W."""

    def __init__(self, parent, name, a, b=None, r=None, heat=None):
        super().__init__(parent, name)
        domain = _domain_of(a, b)
        a = _other(self, a, domain, "a")
        b = _other(self, b, domain, "b")
        self.r = _value(self, "r", r)
        self.elem = self.element(
            "resistor",
            "resistor",
            a=a,
            b=b,
            r=self.r,
            heat=None if heat is None else _node_id(heat),
            through_unit=_ACROSS_UNITS[domain][3],
        )


class ThermalResistance(Resistor):
    """Heat flow (T_a − T_b)/r, r in K/W."""


class ThermalAmbient(Component):
    """A thermal node held at `temperature` (K)."""

    def __init__(self, parent, name, temperature):
        super().__init__(parent, name)
        self.node = self.node("node", "thermal")
        self.port("node", "physical", node=self.node)
        self.temperature = _value(self, "temperature", temperature)
        self.elem = self.element(
            "hold", "across_source", a=self.node, b=self.system.ground("thermal"), value=self.temperature
        )


class CurrentSource(Component):
    """Drives `current` (an expression) from node `a` into node `b`; across any domain this is a
    through source (force, torque, current, flow or heat)."""

    def __init__(self, parent, name, b, value, a=None):
        super().__init__(parent, name)
        domain = _domain_of(b, a)
        a = _other(self, a, domain, "a")
        b = _other(self, b, domain, "b")
        self.value = _value(self, "value", value)
        self.elem = self.element("source", "source", a=a, b=b, value=self.value, through_unit=_ACROSS_UNITS[domain][3])


def _draw(power, volts, v_min):
    """i = P/V, and P·V/v_min² below v_min, so a load at low voltage acts as a resistor."""
    return power * volts / maximum(volts, v_min) ** 2


class PowerSink(Component):
    """Draws `power` (W, an expression; negative gives power back) from an electrical node with
    storage as i = P/V; below `v_min` it draws P·V/v_min², as a resistor."""

    def __init__(self, parent, name, node, power, v_min=(1.0, "V")):
        super().__init__(parent, name)
        a = _other(self, node, "electrical", "node")
        self.power = self.port("power", "in", var=power, unit="W").var
        self.v_min = _value(self, "v_min", v_min)
        self.current = self.signal("current", _draw(self.power, a.across, self.v_min), "A")
        self.elem = self.element(
            "draw", "source", a=a, b=self.system.ground("electrical"), value=self.current, through_unit="A"
        )


class Supply(Component):
    """A supply of `voltage` behind `resistance` that cannot sink current: i = max(0, (Vs − V)/R),
    at most `current_limit`. `on` is an input (0/1) a host or event can switch."""

    def __init__(self, parent, name, node, voltage, resistance, current_limit=None, on=1.0):
        super().__init__(parent, name)
        a = _other(self, node, "electrical", "node")
        self.voltage = _value(self, "voltage", voltage)
        self.resistance = _value(self, "resistance", resistance)
        self.on = self.input("on", on, "1")
        current = maximum(q(0, "A"), (self.voltage - a.across) / self.resistance)
        if current_limit is not None:
            self.current_limit = _value(self, "current_limit", current_limit)
            current = minimum(current, self.current_limit)
        self.current = self.signal("current", self.on * current, "A")
        self.port("current", "out", var=self.current, unit="A")
        self.elem = self.element(
            "feed", "source", a=self.system.ground("electrical"), b=a, value=self.current, through_unit="A"
        )


class Motor(Component):
    """A torque-commanded motor on rotor node `rotor`: torque = clamp(command, ±limit) while
    `enabled` (0/1). The limit is the least of `peak` (a quantity or expression), `curve` (a
    table of torque against speed, read at |ω|) and, on a `bus`, the voltage limit
    max(0, V − ke·|ω|)·kt/r of the winding. With a bus it draws its shaft power over
    `efficiency` from it (motoring) or returns the shaft power times `efficiency` (braking), as
    i = P/V (P·V/v_min² below `v_min`)."""

    def __init__(
        self,
        parent,
        name,
        rotor,
        command,
        peak=None,
        curve=None,
        bus=None,
        kt=None,
        ke=None,
        resistance=None,
        efficiency=None,
        enabled=None,
        v_min=(1.0, "V"),
        frame=None,
    ):
        super().__init__(parent, name)
        rotor = _other(self, rotor, "rotational", "rotor")
        frame = _other(self, frame, "rotational", "frame")
        self.command = self.port("command", "in", var=command, unit="N·m").var
        speed = rotor.across - frame.across if not frame.reference else rotor.across
        limits = []
        if peak is not None:
            self.peak = _value(self, "peak", peak)
            limits.append(self.peak)
        if curve is not None:
            limits.append(lookup(curve, speed, abs=True))
        if bus is not None:
            bus = _other(self, bus, "electrical", "bus")
            if kt is not None:
                self.kt = _value(self, "kt", kt)
                self.ke = _value(self, "ke", ke if ke is not None else kt)
                self.resistance = _value(self, "resistance", resistance)
                limits.append(maximum(q(0, "V"), bus.across - self.ke * abs(speed)) * self.kt / self.resistance)
        if not limits:
            raise ValueError(f"{self.path} ({self.source}): give peak, curve or a bus with kt")
        self.limit = self.signal("limit", minimum(*limits), "N·m")
        torque = clamp(self.command, -self.limit, self.limit)
        if enabled is not None:
            self.enabled = self.port("enabled", "in", var=enabled, unit="1").var
            torque = select(self.enabled, torque, q(0, "N·m"))
        self.torque = self.signal("torque", torque, "N·m")
        self.shaft_power = self.signal("shaft_power", self.torque * speed, "W")
        self.port("torque", "out", var=self.torque, unit="N·m")
        self.elem = self.element("drive", "source", a=frame, b=rotor, value=self.torque, through_unit="N·m")
        if bus is not None:
            p = self.shaft_power
            if efficiency is not None:
                self.efficiency = _value(self, "efficiency", efficiency)
                p = select(p > q(0, "W"), p / self.efficiency, p * self.efficiency)
            self.electrical_power = self.signal("electrical_power", p, "W")
            self.v_min = _value(self, "v_min", v_min)
            self.current = self.signal("current", _draw(self.electrical_power, bus.across, self.v_min), "A")
            self.draw = self.element(
                "draw", "source", a=bus, b=self.system.ground("electrical"), value=self.current, through_unit="A"
            )


class DCMotor(Component):
    """A DC motor as a circuit: winding `resistance` (and `inductance`) from `positive` to an
    internal terminal, and a gyrator of constant `kt` (V·s = N·m/A) to `rotor`."""

    def __init__(self, parent, name, positive, rotor, kt, resistance, inductance=None, negative=None):
        super().__init__(parent, name)
        positive = _other(self, positive, "electrical", "positive")
        rotor = _other(self, rotor, "rotational", "rotor")
        terminal = self.node("terminal", "electrical")
        self.kt = _value(self, "kt", kt)
        self.resistance = _value(self, "resistance", resistance)
        if inductance is not None:
            coil = self.node("coil", "electrical")
            self.element("winding", "resistor", a=positive, b=coil, r=self.resistance, through_unit="A")
            self.coil = self.element(
                "inductance",
                "inductor",
                a=coil,
                b=terminal,
                inductance=_value(self, "inductance", inductance),
                through_unit="A",
            )
            self.current = self.coil.through
        else:
            self.winding = self.element(
                "winding", "resistor", a=positive, b=terminal, r=self.resistance, through_unit="A"
            )
            self.current = self.winding.through
        self.elem = self.element("kt", "gyrator", a=terminal, b=rotor, k=self.kt, through_unit="A")


class Piston(Component):
    """A piston of `area` (m²) between a hydraulic `chamber` and a translational `rod`: force on
    the rod = area · pressure, flow out of the chamber = area · rod speed."""

    def __init__(self, parent, name, chamber, rod, area):
        super().__init__(parent, name)
        a = _other(self, chamber, "hydraulic", "chamber")
        b = _other(self, rod, "translational", "rod")
        self.area = _value(self, "area", area)
        self.elem = self.element("area", "ideal_transformer", a=a, b=b, ratio=self.area, through_unit="N")


# ---------------------------------------------------------------------------------------------
# Compiled models and runs


def _id_of(model, x):
    id = x.id if isinstance(x, (Var, Element)) else x
    return model.aliases.get(id, id)


class Model:
    """A compiled model. `run()` starts a run at its reset state."""

    def __init__(self, native, spec, aliases=None):
        self.native = native
        self.spec = spec
        self.aliases = aliases or {}
        self._metadata = None

    @property
    def metadata(self):
        """Hierarchy, variables, units, parameters, connections, owners and digests."""
        if self._metadata is None:
            self._metadata = json.loads(self.native.metadata_json())
        return self._metadata

    @property
    def model_digest(self):
        return self.native.model_digest()

    @property
    def parameter_digest(self):
        return self.native.parameter_digest()

    def run(self):
        return Run(self)


class Run:
    """A run of a `Model`. Values are read and set in each variable's declared unit; a `Var`
    stands for its id."""

    def __init__(self, model):
        self.model = model
        self.native = golf_py.SystemRun(model.native)

    def _id(self, x):
        return _id_of(self.model, x)

    def advance(self, seconds):
        """Advances by `seconds`; returns the progress: time, steps, complete, cancelled,
        stopped, end_cut."""
        return json.loads(self.native.advance(float(seconds)))

    def advance_steps(self, steps):
        return json.loads(self.native.advance_steps(int(steps)))

    def step(self):
        return json.loads(self.native.step())

    @property
    def time(self):
        return self.native.time()

    @property
    def steps(self):
        return self.native.steps()

    def value(self, variable):
        return self.native.value(self._id(variable))

    def values(self, variables):
        return self.native.values([self._id(v) for v in variables])

    def __getitem__(self, variable):
        return self.value(variable)

    def set_input(self, variable, value):
        self.native.set_input(self._id(variable), float(value))

    def set_parameter(self, variable, value):
        """Returns "live", or "reinitialized" when the parameter's change class reset the run."""
        return self.native.set_parameter(self._id(variable), float(value))

    def reset(self):
        self.native.reset()

    def checkpoint(self):
        return self.native.checkpoint()

    def restore(self, checkpoint):
        self.native.restore(checkpoint)

    def monitors(self):
        """Each monitor's result by id."""
        return {m["id"]: m for m in json.loads(self.native.monitors_json())}

    def recording(self):
        return json.loads(self.native.recording_json())

    def events(self):
        return json.loads(self.native.events_json())

    def export(self, path=None, parts=(), bodies=(), views=None, precision=None, compact=True):
        """The system recording file of the run so far, as JSON text, written to `path` (replaced
        whole) when given. `parts` are `(name, transfer)` pairs or dictionaries with `name` and
        one of `transfer` (the transfer file as bytes or base64 text) and `transfer_url` (a URL
        relative to the file); `bodies` are `Body` objects or dictionaries of their arguments;
        `views` has `scopes` (`Scope`), `measures`, `traces` (`Trace`) and `exaggeration`
        (`Exaggeration`), each object or a dictionary of its arguments. With `precision`, recorded
        values are rounded to that many significant figures. Version 2 uses lossless numeric
        blocks. `compact=False` writes version 1 with plain sample arrays."""
        spec = self.model.spec
        record = spec.get("record") or {}
        recorded = set(record.get("vars", ())) | set(record.get("full_rate", ()))
        units = {v["id"]: v["unit"] for v in self.model.metadata["variables"]}
        parts = [_part_entry(p) for p in parts]
        names = [p["name"] for p in parts]
        bodies = [b if isinstance(b, Body) else Body(**b) for b in bodies]
        views = dict(views or {})
        unknown = set(views) - {"scopes", "measures", "traces", "exaggeration"}
        if unknown:
            raise ValueError(f"views has unknown keys {sorted(unknown)}: use scopes, measures, traces, exaggeration")
        body_entries = [b._entry(self.model, units, recorded, names) for b in bodies]
        motions = {b["part"]: len(b["motions"]) for b in body_entries}
        context = (self.model, units, recorded)
        export = {
            "compact": compact,
            "parts": parts,
            "bodies": body_entries,
            "views": {
                "scopes": [_view(Scope, s)._entry(*context) for s in views.get("scopes", ())],
                "measures": [dict(m) for m in views.get("measures", ())],
                "traces": [_view(Trace, t)._entry(motions) for t in views.get("traces", ())],
                "exaggeration": [_view(Exaggeration, e)._entry(motions) for e in views.get("exaggeration", ())],
            },
        }
        if precision is not None:
            export["precision"] = int(precision)
        text = self.native.export_json(json.dumps(export, ensure_ascii=False))
        if path is not None:
            _write_atomically(path, text)
        return text

    def energy(self):
        return json.loads(self.native.energy_json())

    def diagnostics(self):
        return json.loads(self.native.diagnostics_json())

    def status(self):
        return json.loads(self.native.status_json())

    @property
    def parameter_digest(self):
        return self.native.parameter_digest()

    def operating_point(self, free, balance, hold=None, tolerance=1e-9, max_iterations=50):
        """Solves for the `free` states so the derivatives of the `balance` states are zero, with
        `hold` values set; the run is not changed. Returns the solution as a dictionary."""
        spec = {
            "free": [self._id(v) for v in free],
            "balance": [self._id(v) for v in balance],
            "hold": {self._id(k): float(v) for k, v in (hold or {}).items()},
            "tolerance": float(tolerance),
            "max_iterations": int(max_iterations),
        }
        return json.loads(self.native.operating_point(json.dumps(spec)))

    def apply_operating_point(self, point, initial=False):
        """Puts a point from `operating_point` into the run. Before the first step it is the
        start of the monitors, the recording and the energy balance. With `initial`, `reset()`
        puts it in again."""
        self.native.apply_operating_point(json.dumps(point), bool(initial))


# What `Motion` scales each kind of motion from, and the factor to the file's mm or rad.
_MOTION_UNITS = {"translate": ("m", 1000.0), "rotate": ("rad", 1.0)}


class Motion:
    """A translation along `axis`, or a rotation about it, by a recorded variable's value less
    `offset` (in the variable's unit). A translation reads a variable in m, a rotation one in rad;
    `axis` is in the parent body's frame and `origin_mm` is a point on a rotation's axis."""

    def __init__(self, kind, variable, axis, origin_mm=None, offset=0.0):
        if kind not in _MOTION_UNITS:
            raise ValueError(f"motion kind {kind!r} is not translate or rotate")
        if kind == "rotate" and origin_mm is None:
            origin_mm = (0.0, 0.0, 0.0)
        if kind == "translate" and origin_mm is not None:
            raise ValueError("a translation takes no origin_mm")
        self.kind = kind
        self.variable = variable
        self.axis = tuple(float(x) for x in axis)
        self.origin_mm = None if origin_mm is None else tuple(float(x) for x in origin_mm)
        self.offset = float(offset)

    @staticmethod
    def translate(variable, axis, offset=0.0):
        return Motion("translate", variable, axis, offset=offset)

    @staticmethod
    def rotate(variable, axis, origin_mm=(0.0, 0.0, 0.0), offset=0.0):
        return Motion("rotate", variable, axis, origin_mm=origin_mm, offset=offset)

    def _entry(self, model, units, recorded, body):
        id = _id_of(model, self.variable)
        if id not in recorded:
            raise ValueError(
                f"body {body} moves by {id}, which is not recorded: add it to System.record(vars=...) or full_rate"
            )
        unit, scale = _MOTION_UNITS[self.kind]
        if units.get(id) != unit:
            raise ValueError(
                f"a {self.kind} motion needs a variable in {unit}; {id} in body {body} is in {units.get(id)}"
            )
        entry = {"variable": id, "kind": self.kind, "axis": list(self.axis), "scale": scale, "offset": self.offset}
        if self.origin_mm is not None:
            entry["origin_mm"] = list(self.origin_mm)
        return entry


class Body:
    """How recorded variables place the part named `part`: `motions` apply in order, after the
    placement of the `parent` body's part, which must come earlier in the list given to export."""

    def __init__(self, part, motions, parent=None):
        self.part = part
        self.motions = [m if isinstance(m, Motion) else Motion(**m) for m in motions]
        self.parent = parent

    def _entry(self, model, units, recorded, parts):
        if self.part not in parts:
            raise ValueError(f"body {self.part} names no part in parts ({', '.join(parts) or 'none'})")
        return {
            "part": self.part,
            "parent": self.parent,
            "motions": [m._entry(model, units, recorded, self.part) for m in self.motions],
        }


class ScopeSeries:
    """One line of a `Scope`: a recorded variable, its legend `label`, `style` "solid" or
    "dashed", and a CSS `colour` such as "#336699", "light-dark(#000, #fff)" or "var(--x)"."""

    def __init__(self, variable, label=None, style=None, colour=None):
        if style not in (None, "solid", "dashed"):
            raise ValueError(f"scope series style {style!r} is not solid or dashed")
        if colour is not None and (not isinstance(colour, str) or not colour or any(c in colour for c in ";{}")):
            raise ValueError(f"scope series colour {colour!r} is not a CSS colour: give non-empty text without ; {{ }}")
        self.variable = variable
        self.label = label
        self.style = style
        self.colour = colour


class Limit:
    """A horizontal line on a `Scope` at `value`, in the scope's unit."""

    def __init__(self, value, label=None):
        self.value = float(value)
        if not math.isfinite(self.value):
            raise ValueError(f"scope limit {label or ''} is not finite: {value}")
        self.label = label


class Scope:
    """A plot of recorded variables over time: `variables`, or `series` (`ScopeSeries`) with
    labels and styles, not both. `limits` (`Limit` or numbers) are in `unit`; when `unit` is not
    given, the variables' one unit."""

    def __init__(self, title, variables=(), series=(), unit=None, limits=()):
        variables, series = list(variables), list(series)
        if variables and series:
            raise ValueError(f"scope {title} gives both variables and series")
        self.title = title
        self.variables = variables
        self.series = [_view(ScopeSeries, x, bare=True) for x in series]
        self.unit = unit
        self.limits = [x if isinstance(x, Limit) else Limit(**x) if isinstance(x, dict) else Limit(x) for x in limits]

    def _entry(self, model, units, recorded):
        def checked(variable):
            id = _id_of(model, variable)
            if id not in recorded:
                raise ValueError(
                    f"scope {self.title} reads {id}, which is not recorded: add it to System.record(vars=...) or full_rate"
                )
            return id

        entry = {"title": self.title, "variables": [checked(v) for v in self.variables], "unit": self.unit}
        if self.series:
            entry["series"] = [
                {
                    "variable": checked(x.variable),
                    **{k: getattr(x, k) for k in ("label", "style", "colour") if getattr(x, k) is not None},
                }
                for x in self.series
            ]
        if self.limits:
            if self.unit is None:
                read = {units.get(id) for id in entry["variables"] + [x["variable"] for x in entry.get("series", ())]}
                if len(read) != 1:
                    raise ValueError(
                        f"scope {self.title} has limits but no unit, and its variables are in {sorted(map(str, read))}: give unit"
                    )
                entry["unit"] = read.pop()
            entry["limits"] = [
                {"value": x.value, **({"label": x.label} if x.label is not None else {})} for x in self.limits
            ]
        return entry


class Trace:
    """The path of the point `point_mm` (in the part's frame) of a body's `part`, drawn up to
    the playback time."""

    def __init__(self, part, point_mm=(0.0, 0.0, 0.0), label=None):
        self.part = part.part if isinstance(part, Body) else part
        self.point_mm = tuple(float(x) for x in point_mm)
        if len(self.point_mm) != 3 or not all(map(math.isfinite, self.point_mm)):
            raise ValueError(f"trace of {self.part} needs three finite coordinates, not {point_mm}")
        self.label = label

    def _entry(self, motions):
        if self.part not in motions:
            raise ValueError(f"trace of {self.part} names no body ({', '.join(motions) or 'none'})")
        entry = {"part": self.part, "point_mm": list(self.point_mm)}
        if self.label is not None:
            entry["label"] = self.label
        return entry


class Exaggeration:
    """Motions a viewer may scale, up to `factor`, to show small movements: `motions` are
    `(part, index)` pairs naming a body (or `Body`) and one of its motions. At factor `k` a
    motion shows `about + (value - about)·k`, then applies its own offset and scale. `about` is
    in each motion's variable unit, such as a spring's rest position; it is not the motion's
    offset, which only places the part."""

    def __init__(self, label, motions, factor, about=0.0):
        self.label = label
        self.motions = [(part.part if isinstance(part, Body) else part, int(index)) for part, index in motions]
        self.factor = float(factor)
        if not (self.factor > 0 and math.isfinite(self.factor)):
            raise ValueError(f"exaggeration {label} needs a positive finite factor, not {factor}")
        self.about = float(about)
        if not math.isfinite(self.about):
            raise ValueError(f"exaggeration {label} needs a finite about value, not {about}")

    def _entry(self, motions):
        for part, index in self.motions:
            if not 0 <= index < motions.get(part, 0):
                raise ValueError(
                    f"exaggeration {self.label} names motion {index} of body {part}, which has no such motion"
                )
        return {
            "label": self.label,
            "motions": [list(m) for m in self.motions],
            "factor": self.factor,
            "about": self.about,
        }


def _view(cls, value, bare=False):
    """`value` as a `cls`: itself, `cls(**value)` for a dictionary, or with `bare`, `cls(value)`."""
    if isinstance(value, cls):
        return value
    if isinstance(value, dict):
        return cls(**value)
    if bare:
        return cls(value)
    raise TypeError(f"expected a {cls.__name__} or a dictionary of its arguments, not {value!r}")


def _part_entry(part):
    if isinstance(part, dict):
        sources = [k for k in ("transfer", "transfer_url") if part.get(k)]
        if len(sources) != 1 or set(part) - {"name", "transfer", "transfer_url"}:
            raise ValueError(f"part {part.get('name')} needs a name and exactly one of transfer and transfer_url")
        name, key, value = part["name"], sources[0], part[sources[0]]
    else:
        (name, value), key = part, "transfer"
    if key == "transfer" and isinstance(value, (bytes, bytearray)):
        value = base64.b64encode(value).decode("ascii")
    return {"name": name, key: value}


def _write_atomically(path, text):
    path = os.fspath(path)
    folder = os.path.dirname(os.path.abspath(path))
    fd, temporary = tempfile.mkstemp(dir=folder, prefix=".", suffix=".tmp")
    try:
        # mkstemp makes the file readable by its owner only; keep an existing file's mode.
        os.chmod(temporary, os.stat(path).st_mode & 0o777 if os.path.exists(path) else 0o644)
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(text)
        os.replace(temporary, path)
    except BaseException:
        os.unlink(temporary)
        raise


class Cancel:
    """A flag a host sets to stop an `Experiment` at its next chunk boundary."""

    def __init__(self):
        self._set = False

    def set(self):
        self._set = True

    def is_set(self):
        return self._set


class ExperimentResult:
    """What an experiment gives: `complete` is false when it was cancelled, stopped or failed,
    and then its monitors and recording cover only part of the run."""

    def __init__(self, **fields):
        self.__dict__.update(fields)

    def as_dict(self):
        return dict(self.__dict__)

    def __repr__(self):
        return (
            f"ExperimentResult(name={self.name!r}, complete={self.complete}, time={self.time}, "
            f"status={self.status.get('state')!r})"
        )


class Experiment:
    """Runs a model for `duration` seconds in chunks of `chunk` seconds, with `inputs` and
    `parameters` set first. Between chunks it calls `progress(dict)` and stops when `cancel`
    (a `Cancel`, a `threading.Event` or a function) is set."""

    def __init__(self, model, duration, chunk=0.1, inputs=None, parameters=None, progress=None, cancel=None, name=None):
        if isinstance(model, System):
            model = model.compile()
        self.model = model
        self.duration = float(duration)
        self.chunk = float(chunk)
        if not math.isfinite(self.chunk) or self.chunk <= 0:
            raise ValueError("chunk must be positive and finite")
        if not math.isfinite(self.duration) or self.duration < 0:
            raise ValueError("duration must be non-negative and finite")
        self.inputs = dict(inputs or {})
        self.parameters = dict(parameters or {})
        self.progress = progress
        self.cancel = cancel
        self.name = name or model.spec.get("name")

    def _cancelled(self):
        c = self.cancel
        if c is None:
            return False
        if callable(c) and not hasattr(c, "is_set"):
            return bool(c())
        return bool(c.is_set())

    def run(self, run=None):
        run = run or self.model.run()
        for k, v in self.parameters.items():
            run.set_parameter(k, v)
        for k, v in self.inputs.items():
            run.set_input(k, v)
        start = run.time
        end = start + self.duration
        wall = _time.perf_counter()
        cancelled, error, steps, reached = False, None, 0, self.duration <= 0
        while not reached:
            if self._cancelled():
                cancelled = True
                break
            remaining = end - run.time
            try:
                progress = run.advance(min(self.chunk, remaining))
            except golf_py.GolfError as e:
                error = str(e)
                break
            steps += progress["steps"]
            if self.progress is not None:
                self.progress(
                    {
                        "time": run.time,
                        "fraction": (run.time - start) / self.duration,
                        "steps": steps,
                        "wall_seconds": _time.perf_counter() - wall,
                    }
                )
            if not progress["complete"]:
                break
            # The final chunk can be within the native solver's time snap.
            if progress["steps"] == 0 and self.chunk < remaining:
                error = "chunk is too short to advance the simulation"
                break
            reached = progress["steps"] == 0 or end - run.time <= 0
        status = run.status()
        meta = self.model.metadata
        return ExperimentResult(
            name=self.name,
            complete=reached and not cancelled and error is None and status["state"] == "running",
            cancelled=cancelled,
            error=error,
            status=status,
            time=run.time,
            steps=steps,
            wall_seconds=_time.perf_counter() - wall,
            monitors=run.monitors(),
            events=run.events(),
            energy=run.energy(),
            diagnostics=run.diagnostics(),
            recording=run.recording(),
            digests={"model": self.model.model_digest, "parameters": run.parameter_digest},
            versions={"golf_simulation_system": meta.get("crate_version"), "schema": SCHEMA},
            seed=meta["settings"]["seed"],
            settings=meta["settings"],
            inputs=dict((_id_of(self.model, k), v) for k, v in self.inputs.items()),
            parameters=dict((_id_of(self.model, k), v) for k, v in self.parameters.items()),
        )
