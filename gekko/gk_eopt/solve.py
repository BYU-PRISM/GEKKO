"""Solve a GEKKO model with the Rust backend and write the results back into it.

The result write-back mirrors GEKKO's own ``load_results`` + ``load_JSON`` (integration
contracts §9) without running APMonitor:

* every parameter, variable and intermediate gets ``VALUE`` as a Python list (length 1 in the
  steady-state modes, one value per ``m.time`` point in IMODE 4) and ``value.change = False``;
* the global outputs ``APPSTATUS``, ``SOLVESTATUS``, ``OBJFCNVAL``, ``ITERATIONS`` and
  ``SOLVETIME`` are written, and ``CYCLECOUNT`` is incremented, on success;
* on failure ``APPSTATUS`` and ``SOLVESTATUS`` are set to ``0`` (GEKKO's defaults read as
  success, so they are never left in place), input values are retained, and
  :class:`SolveError` is raised when ``debug >= 1`` (GEKKO raises on ``@error`` the same way);
* ``m._eopt_result`` holds the diagnostics, or None when compilation failed.
"""

from __future__ import annotations

import math
import numbers
import warnings
from time import perf_counter
from typing import Any

from . import _native, _reports
from ..gk_solver_extension import is_eopt
from ._native import GekkoRustError, ModelError
from .model_adapter import CV_SET_POINTS_ATTR, MEAS_WINDOWS_ATTR, REF_STARTS_ATTR, prepare

#: Iteration log columns (in the order the Rust solver reports them).
LOG_COLUMNS = (
    "iter",
    "objective",
    "inf_pr",
    "inf_du",
    "mu",
    "delta_w",
    "alpha_pr",
    "alpha_du",
    "ls_trials",
    "restoration",
)


class SolveError(GekkoRustError):
    """EOPT did not converge (raised by :func:`solve` when ``debug >= 1``).

    The full diagnostics are in ``.result`` (and in ``m._eopt_result``).
    """

    def __init__(self, message: str, result: EoptResult):
        super().__init__(message)
        self.result = result


class EoptResult:
    """Diagnostics of one EOPT solve, attached to the model as ``m._eopt_result``.

    Attributes: ``status``, ``success``, ``message``, ``objective``, ``iterations``,
    ``solve_time``, ``primal_infeasibility``, ``dual_infeasibility``, ``complementarity``,
    ``scaled_error``, ``x`` / ``variable_names``, ``parameters`` / ``parameter_names``,
    ``intermediates`` / ``intermediate_names`` (NaN for an intermediate that cannot be
    evaluated at the solution; ``intermediates_error`` then names the first such failure, else
    None), ``constraints``, ``constraint_labels``,
    ``lambda_`` (constraint multipliers), ``z_lower``, ``z_upper`` (bound multipliers),
    ``log`` (list of dicts with :data:`LOG_COLUMNS`), ``options`` (what the solver used).
    Dynamic models also have ``time`` and ``trajectories`` (GEKKO name → values on ``time``);
    their ``x``, ``parameters`` and ``intermediates`` belong to the transcribed model, one entry
    per variable, parameter or intermediate per collocation node (``name[k]``, ``name[k.j]``).
    """

    def __init__(self, report: dict, compiled: Any, p: list, options: dict):
        self.model_class = report.get("model_class")
        self.solver_engine = report.get("solver_engine", "gekko-rs")
        self.termination = report.get("termination", report["status"])
        self.status: str = report["status"]
        self.success: bool = bool(report["success"])
        self.message: str = report["message"]
        self.objective: float = report["objective"]
        self.iterations: int = report["iterations"]
        self.solve_time: float = report["solve_time"]
        self.primal_infeasibility: float = report["primal_infeasibility"]
        self.dual_infeasibility: float = report["dual_infeasibility"]
        self.complementarity: float = report["complementarity"]
        self.scaled_error: float = report["scaled_error"]
        self.x: list = list(report["x"])
        self.variable_names: list = list(compiled.variable_names)
        self.aliases: list = [tuple(a) for a in compiled.aliases]
        self.parameters: list = list(p)
        self.parameter_names: list = list(compiled.parameter_names)
        self.intermediates: list = list(report["intermediates"])
        self.intermediates_error: str | None = report.get("intermediates_error")
        self.intermediate_names: list = list(compiled.intermediate_names)
        self.constraints: list = list(report["constraints"])
        self.constraint_labels: list = list(compiled.constraint_labels)
        self.lambda_: list = list(report["lambda"])
        self.z_lower: list = list(report["z_lower"])
        self.z_upper: list = list(report["z_upper"])
        self.log: list = [dict(zip(LOG_COLUMNS, row)) for row in report["log"]]
        self.options: dict = dict(options)
        # Dynamic modes (IMODE 4): the time grid and each GEKKO entity's values on it.
        # COLDSTART = 2: (intervals solved one at a time, interval that failed), else None.
        self.cold_start = getattr(compiled, "cold_start", None)
        # Remarks of the transcription that do not change the problem, such as a tie between
        # two copies that are one variable, dropped (shooting-pins.md §3.3).
        self.notes: list = list(getattr(compiled, "notes", []))
        # IMODE 7 (shooting.md): method, integrator steps, rejected steps and Newton iterations
        # on the continuity conditions (multiple shooting); None for the other modes.
        self.integrator: dict | None = report.get("integrator")
        # IMODE 8/9 (shooting-pins.md §5): costates of the problem solved by shooting, GEKKO
        # name of each differential variable → values on t_0 … t_N; None for the other modes.
        self.costates: dict | None = report.get("costates")
        # Integer variables (ADR-0017): nodes, NLP solves, incumbent, best bound and why the
        # branch-and-bound search stopped; None for a model without integer variables.
        self.minlp: dict | None = report.get("minlp")
        # nlp_starts N > 1 (A-51): starts solved, how many converged, which one was kept (0 is
        # the user's) and each start's objective (None where it failed); None otherwise.
        self.multistart: dict | None = report.get("multistart")
        # IMODE 4 retry from the sequential start (A-31): the first attempt's status and
        # iterations, or None when there was no retry.
        self.retry: dict | None = None
        self.time: list | None = None
        self.trajectories: dict = {}
        time = compiled.time
        if time is not None:
            self.time = list(time)
            for name, ix in compiled.trajectory_variables:
                self.trajectories[name] = [self.x[i] for i in ix]
            for name, ix in compiled.trajectory_parameters:
                self.trajectories[name] = [self.parameters[i] for i in ix]
            for name, ix in compiled.trajectory_intermediates:
                self.trajectories[name] = [self.intermediates[i] for i in ix]
            # IMODE 6: an FV/MV chosen by the optimizer takes its values from the solution.
            for name, ix in compiled.trajectory_decisions:
                self.trajectories[name] = [self.x[i] for i in ix]

    def __repr__(self) -> str:
        return (
            f"EoptResult(status={self.status!r}, objective={self.objective:.10g}, "
            f"iterations={self.iterations}, solve_time={self.solve_time:.3g}s)"
        )


def _option_number(opts: dict, name: str, default: float) -> float:
    v = opts.get(name)
    if v is None:
        return default
    try:
        return float(v)
    except (TypeError, ValueError):
        raise ModelError(f"m.options.{name} must be a number, got {v!r}") from None


def solver_options(m: Any) -> dict:
    """The Rust solver settings derived from ``m.options`` (contracts §13 A-12).

    * ``tol = min(RTOL, OTOL)``: the scaled KKT error must be below both tolerances.
    * ``max_iter = MAX_ITER``; ``max_time = MAX_TIME`` (seconds).
    * ``SOLVER`` is ignored: the Rust backend chooses its method from the compiled model.
    """
    opts = m.options.__dict__
    rtol = _option_number(opts, "RTOL", 1e-6)
    otol = _option_number(opts, "OTOL", 1e-6)
    max_iter = _option_number(opts, "MAX_ITER", 250)
    max_time = _option_number(opts, "MAX_TIME", 1e20)
    tol = min(rtol, otol)
    if not (tol > 0 and math.isfinite(tol)):
        raise ModelError(f"RTOL and OTOL must be positive, got RTOL={rtol}, OTOL={otol}")
    if max_iter < 0 or max_iter != int(max_iter):
        raise ModelError(f"MAX_ITER must be a non-negative integer, got {max_iter}")
    if not max_time > 0:
        raise ModelError(f"MAX_TIME must be positive, got {max_time}")
    return {"tol": tol, "max_iter": int(max_iter), "max_time": max_time}


def _print_log(res: EoptResult, compiled: Any) -> None:
    n_free = len(res.variable_names)
    print("-" * 74)
    print(f" EOPT: {res.model_class or 'dynamic'} with {res.solver_engine} ({res.termination})")
    print(f" Variables: {n_free}   Constraints: {compiled.num_constraints}")
    if res.time is not None:
        states = sum(lo != hi for lo, hi in compiled.variable_bounds)
        equalities = sum(lo == hi for lo, hi in compiled.constraint_bounds)
        print(f" Number of state variables: {states}")
        print(f" Number of total equations: {equalities}")
        print(f" Degrees of freedom       : {states - equalities}")
    print(f" Options: tol={res.options['tol']:g} max_iter={res.options['max_iter']}")
    cold = getattr(compiled, "cold_start", None)
    if cold is not None:
        n, failed = cold
        state = f"stopped at interval {failed}" if failed is not None else "all converged"
        print(f" COLDSTART=2: sequential start over {n} interval(s), {state}")
    for note in res.notes:
        print(f" Note: {note}")
    if res.integrator is not None:
        it = res.integrator
        if "imode" in it:
            print(
                f" IMODE {it['imode']}: solved by {it['method']} ({it['integrations']} horizon"
                f" integrations, {it['steps']} steps, {it['rejected']} rejected)"
            )
        else:
            print(
                f" IMODE 7: integrated by {it['method']} ({it['steps']} steps, {it['rejected']}"
                f" rejected, {it['newton_iterations']} Newton iterations on continuity)"
            )
    binary = res.solver_engine == "gekko-rs-binary"
    if binary and res.minlp is not None:
        print(f" Binary variables: {res.minlp['integers']}, local search with single-bit and variable-depth moves")
        print(f" Incumbent {res.minlp['incumbent']:.10g}, no global bound")
    elif res.minlp is not None:
        b = res.minlp
        inc = "none" if b["incumbent"] is None else f"{b['incumbent']:.10g}"
        bound = ("no global bound" if res.solver_engine == "gekko-rs-bnb"
                 else f"best bound {b['best_bound']:.10g}")
        print(
            f" Integer variables: {b['integers']}, branch and bound {b['stop']} after"
            f" {b['nodes']} node(s), {b['nlp_solves']} NLP solve(s); incumbent {inc},"
            f" {bound}"
        )
        if b["unresolved"]:
            print(f" {b['unresolved']} node(s) unresolved: the search is not exhaustive")
    if res.multistart is not None:
        ms = res.multistart
        print(
            f" nlp_starts: {ms['starts']} start(s), {ms['converged']} converged; kept start"
            f" {ms['chosen'] + 1}"
        )
    if res.retry is not None:
        rt = res.retry
        start = "solved" if rt["sequential_status"] == "converged" else rt["sequential_status"]
        print(
            f" IMODE 4: first solve ended {rt['first_status']} after {rt['first_iterations']}"
            f" iteration(s); retried once from the sequential start (A-31), start {start}"
        )
    print("-" * 74)
    if not binary:
        print(" iter    objective      inf_pr    inf_du   lg(mu)  lg(rg)  alpha_du  alpha_pr  ls")
    for r in res.log:
        lmu = math.log10(r["mu"]) if r["mu"] > 0 else float("-inf")
        lrg = f"{math.log10(r['delta_w']):6.1f}" if r["delta_w"] > 0 else "     -"
        mark = "r" if r["restoration"] else " "
        print(
            f" {r['iter']:4d}{mark} {r['objective']: .7e}  {r['inf_pr']:.2e}  {r['inf_du']:.2e}"
            f"  {lmu:6.1f}  {lrg}  {r['alpha_du']:.2e}  {r['alpha_pr']:.2e}  {r['ls_trials']:2d}"
        )
    print("-" * 74)
    print(f" Status:        {res.status} ({res.message})")
    if binary:
        print(f" Sweeps:        {res.iterations}")
    else:
        print(f" Iterations:    {res.iterations}")
    print(f" Objective:     {res.objective:.10e}")
    print(f" Primal infeas: {res.primal_infeasibility:.3e}")
    if not binary:
        print(f" Dual infeas:   {res.dual_infeasibility:.3e}")
    print(f" Solve time:    {res.solve_time:.4f} s")
    print("-" * 74)


def _set_output(m: Any, name: str, value: Any) -> None:
    # GEKKO's load_JSON writes outputs straight into m.options.__dict__ (contracts §9).
    m.options.__dict__[name] = value


def _write_back(m: Any, res: EoptResult) -> None:
    if res.time is not None:
        _write_back_dynamic(m, res)
        return
    values = dict(zip(res.variable_names, res.x))
    values.update(zip(res.parameter_names, res.parameters))
    # A variable merged by Connection(a, b) takes its target's value (A-14).
    values.update({alias: values[target] for alias, target in res.aliases if target in values})
    for e in list(m._parameters) + list(m._variables):
        name = e.__dict__["NAME"]
        if name in values:
            e.VALUE = [values[name]]
            e.value.change = False
    inter = dict(zip(res.intermediate_names, res.intermediates))
    for i in m._intermediates:
        name = i.__dict__["NAME"]
        if name in inter:
            i.value.value = [inter[name]]
            i.value.change = False


def _write_back_dynamic(m: Any, res: EoptResult) -> None:
    # As load_JSON after a dynamic APMonitor solve: VALUE holds one value per time point.
    traj = dict(res.trajectories)
    traj.update({alias: traj[target] for alias, target in res.aliases if target in traj})
    for e in list(m._parameters) + list(m._variables):
        name = e.__dict__["NAME"]
        if name in traj:
            e.VALUE = list(traj[name])
            e.value.change = False
    for i in m._intermediates:
        name = i.__dict__["NAME"]
        if name in traj:
            i.value.value = list(traj[name])
            i.value.change = False


def _clear_dropped_meas(m: Any) -> None:
    # GEKKO's _write_csv clears MEAS on an entity whose values the user set, before
    # measurements.dbs is written, so APMonitor never sees that measurement (A-26).
    for v in list(m._parameters) + list(m._variables):
        if (
            v.__dict__.get("MEAS") is not None
            and v.value.__dict__.get("change", False) is not False
        ):
            v.__dict__["MEAS"] = None


def _control_outputs(m: Any, biases: dict | None = None) -> None:
    """Clear the previous plan before solving or publish a successful one."""
    mode = int(m.options.IMODE)
    if mode not in (5, 6, 8, 9):
        return
    for v in list(m._parameters) + list(m._variables):
        kind = v.__dict__.get("type")
        if mode in (5, 8):
            # The estimation horizon ends at the present time. Use the
            # entire trajectory, even when it exceeds the PRED limit.
            if kind in ("MV", "FV"):
                v.__dict__["NEWVAL"] = v.value[-1] if biases is not None else None
                if kind == "MV":
                    v.__dict__.update(NXTVAL=None, PRED=None, DPRED=None)
            elif kind in ("CV", "SV"):
                v.__dict__.update(MODEL=v.value[-1] if biases is not None else None, PRED=None)
            continue
        if kind not in ("MV", "CV", "SV"):
            continue
        # APMonitor exposes at most the first 11 public grid points.
        # The first point is the current input, followed by the next move.
        plan = list(v.value[:11]) if biases is not None else []
        if kind == "MV":
            if not plan:
                v.__dict__.update(NEWVAL=None, NXTVAL=None, PRED=None, DPRED=None)
                continue
            v.__dict__.update(PRED=plan, DPRED=[b - a for a, b in zip(plan, plan[1:])])
            if v.__dict__.get("STATUS") == 1 and len(plan) >= 2:
                v.__dict__.update(LSTVAL=plan[0], NEWVAL=plan[1], NXTVAL=plan[min(2, len(plan) - 1)])
        elif plan:
            bias = biases.get(v.__dict__["NAME"], 0.0)
            v.__dict__.update(MODEL=plan[0], PRED=[p + bias for p in plan])
        else:
            v.__dict__.update(PRED=None, MODEL=None)


def _write_cycle_state(m: Any, compiled: Any, res: EoptResult) -> None:
    # Cycling (A-26): BIAS is an inout CV option that GEKKO's load_JSON refreshes after every
    # solve, and the IMODE 5 estimation windows (measurements, priors and the solution at every
    # collocation node, A-27) and the IMODE 6 reference trajectory starts (TR_INIT = 1, A-28) are
    # the state APMonitor keeps for the next one.
    biases = dict(compiled.cv_biases)
    for v in m._variables:
        name = v.__dict__["NAME"]
        if name in biases:
            v.__dict__["BIAS"] = biases[name]
    _control_outputs(m, biases)
    if any(o.endswith(" = arx") for o in m._objects):
        # Inputs and outputs before the next horizon, for the lags of an ARX model.
        from ._discrete import next_history
        signals = m._parameters + m._variables
        if res.time is None:
            m._eopt_arx_history = {e.name: ((), float(e.value[0])) for e in signals}
        else:
            old, n = m.__dict__.get("_eopt_arx_history", {}), len(res.time)
            m._eopt_arx_history = {
                e.name: next_history(old.get(e.name), v if len(v) > 1 else v * n, m.options.TIME_SHIFT)
                for e in signals for v in [list(e.value)]}
    else:
        m.__dict__.pop("_eopt_arx_history", None)
    windows = {
        name: {
            "measurements": list(meas),
            "prior": list(prior),
            "solution": [res.x[i] for i in ix],
        }
        for name, meas, prior, ix in compiled.measurement_windows
    }
    if windows:
        m.__dict__[MEAS_WINDOWS_ATTR] = windows
    else:
        m.__dict__.pop(MEAS_WINDOWS_ATTR, None)
    starts = {name: list(s) for name, s in compiled.reference_starts}
    if starts:
        m.__dict__[REF_STARTS_ATTR] = starts
    else:
        m.__dict__.pop(REF_STARTS_ATTR, None)


"""Two in-memory IMODE 6 compilations per live model, for repeated inputs."""
import json
import os
from threading import RLock
from weakref import WeakKeyDictionary

_controllers = WeakKeyDictionary()
_controller_lock = RLock()


class _ControllerHistory:
    def __init__(self):
        self.entries = {}
        self.misses = 0
        self.skip = 0


class _NumericController:
    """Per-call parameter vector. The shared compiled object is read-only."""
    def __init__(self, compiled, values):
        self._compiled = compiled
        self.parameter_values = values

    def solve(self, **kw):
        return self._compiled.solve(p=self.parameter_values, **kw)

    def __getattr__(self, name):
        return getattr(self._compiled, name)


def _numeric_view(raw, opts):
    if (opts.get("TIME_SHIFT") != 0 or opts.get("NODES") != 2
            or raw.get("connections") or raw.get("objects")
            or raw.get("raw_apm") or raw.get("solver_options")
            or os.environ.get("GEKKO_RUST_PARAM_REUSE") != "1"):
        return {}, None
    columns = {}
    fields = []
    for param in raw.get("parameters", []):
        value = param.get("value")
        if (param.get("class") == "Param" and type(value) is float
                and param.get("change") is True and not param.get("integer")
                and not param.get("options") and param.get("lower") is None
                and param.get("upper") is None and 0 < value < 1e6):
            columns[param["name"]] = value
            fields.append(dict(param, value=None))
        else:
            fields.append(param)
    return columns, fields


def _validated_binding(compiled, values, raw):
    # Only the immutable compiled model and its verified layout are shared.
    # The full signature includes the grid and ordered list of bound names.
    if not values:
        return None
    size = len(raw.get("time") or [])
    mapping = dict(compiled.trajectory_parameters)
    names = compiled.parameter_names
    base = tuple(compiled.parameter_values)
    columns = []
    if not size or len(base) != len(names):
        return None
    for name in values:
        indices = tuple(mapping.get(name, ()))
        if len(indices) != size:
            return None
        for k, idx in enumerate(indices):
            if not 0 <= idx < len(base) or names[idx] != f"{name}[{k}]":
                return None
        columns.append((name, indices))
    return base, tuple(columns)


def _bind_controller(entry, values, raw):
    compiled, binding = entry
    if not values:
        return compiled
    if binding is None:
        return _native.compile_raw(raw, "solve")
    base, columns = binding
    vector = list(base)
    for name, indices in columns:
        value = values[name]
        for idx in indices:
            vector[idx] = value
    return _NumericController(compiled, vector)


def _controller_model(m: Any, raw: dict):
    """A cache hit requires the complete numeric and structural input."""
    opts = raw.get("global_options", {})
    count = opts.get("CYCLECOUNT", 0)
    if (opts.get("IMODE") != 6 or opts.get("COLDSTART", 0) != 0
            or type(count) is not int or count <= 0 or count > 2**31-1
            or os.environ.get("GEKKO_RUST_COMPILED_CACHE") != "1"):
        return _native.compile_raw(raw, "solve")
    # Keep native objects out of GEKKO's serializable state. Changing
    # measurements rarely repeat, so back off after consecutive misses.
    with _controller_lock:
        history = _controllers.get(m)
        if history is None:
            history = _controllers[m] = _ControllerHistory()
        skip = history.skip > 0
        if skip:
            history.skip -= 1
    if skip:
        return _native.compile_raw(raw, "solve")
    # The lowerer only distinguishes the first cycle. Python increments
    # the real count after every successful solve, including cache hits.
    view = dict(raw, global_options=dict(opts, CYCLECOUNT=1))
    values, fields = _numeric_view(raw, opts)
    if values:
        view["parameters"] = fields
        view["bound_parameters"] = list(values)
    try:
        signature = json.dumps(view, allow_nan=False, separators=(",", ":"))
    except (TypeError, ValueError, OverflowError):
        return _native.compile_raw(raw, "solve")
    if len(signature) > 262144:
        return _native.compile_raw(raw, "solve")
    with _controller_lock:
        if signature in history.entries:
            history.misses = 0
            hit = history.entries[signature]
            if values:
                history.entries.pop(signature)
                history.entries[signature] = hit
        else:
            hit = None
    if hit is not None:
        return _bind_controller(hit, values, raw)
    compiled = _native.compile_raw(raw, "solve")
    binding = _validated_binding(compiled, values, raw)
    with _controller_lock:
        entries = history.entries
        if signature not in entries and len(entries) >= 2:
            entries.pop(next(iter(entries)))
        entries[signature] = (compiled, binding)
        history.misses = min(8, history.misses + 1)
        if history.misses >= 4:
            history.skip = 1 << (history.misses - 3)
    return compiled



def _retain_values(m: Any) -> None:
    """Keep original inputs indexable after a failure handled by debug=0."""
    for e in m._parameters + m._variables + m._intermediates:
        if isinstance(e.value.value, numbers.Real):
            # Do not mark the initial guess as a new measurement.
            e.value.__dict__["value"] = [e.value.value]


def solve(
    m: Any,
    disp: bool = True,
    debug: int = 1,
    algorithm: str = "filter",
    linear_solver: str = "auto",
) -> EoptResult | None:
    """Solve the GEKKO model ``m`` with EOPT (IMODE 1 to 9) and write the results back.

    Equivalent in effect to ``m.solve(disp, debug)`` with ``m.options.SOLVER_EXTENSION =
    "EOPT"`` once :func:`install_extension` (or the GEKKO patch) is in place. Never runs
    APMonitor and never contacts a server. Explicit CSV_WRITE, DIAGLEVEL and
    SENSITIVITY settings can request files in ``m.path``.

    With ``debug >= 1``, raises :class:`ModelError` before solving for unsupported
    features and :class:`SolveError` when the solver does not converge.

    The default ``"filter"`` with automatic linear algebra enables structural
    dispatch. ``"interim"`` requests the original GEKKO-RS interim method.
    ``linear_solver`` is ``"auto"`` (dense up to n + m = 50, sparse above), ``"dense"``,
    ``"sparse"`` (with a threshold-pivoting fallback for zero and small pivots; ADR-0016) or
    ``"sparse-static"`` (the sparse factorization without pivoting).
    """
    m.model_class = m.solver_engine = None
    m._eopt_result = None
    _set_output(m, "APPSTATUS", 0)
    _set_output(m, "SOLVESTATUS", 0)
    _reports.clear(m)
    _control_outputs(m)
    try:
        error = m._equation_error() if hasattr(m, "_equation_error") else None
        if error:
            raise ModelError(error)
        raw = prepare(m)
        compiled = _controller_model(m, raw)
    except ModelError as exc:
        if disp:
            print(exc)
        if debug >= 1:
            raise
        _retain_values(m)
        return None
    _clear_dropped_meas(m)
    options = solver_options(m)
    options["algorithm"] = algorithm
    p = compiled.parameter_values
    # COLDSTART = 2 ran its interval solves inside compile_raw: their time counts against
    # MAX_TIME and is reported in SOLVETIME (review S-11). Their iterations are per interval,
    # each under MAX_ITER, and are not added to ITERATIONS (they would exceed MAX_ITER).
    _cold_iters, cold_secs = getattr(compiled, "cold_start_used", (0, 0.0))
    report = compiled.solve(
        tol=options["tol"],
        max_iter=options["max_iter"],
        max_time=max(options["max_time"] - cold_secs, 1e-9),
        log=True,
        algorithm=algorithm,
        linear_solver=linear_solver,
    )
    retry = None
    if algorithm == "filter" and not report["success"]:
        retried = _sequential_retry(raw, compiled, report, options, linear_solver)
        if retried is not None:
            report, retry = retried
    res = EoptResult(report, compiled, p, options)
    res.retry = retry
    res.solve_time += cold_secs
    if retry is not None:
        # ITERATIONS and SOLVETIME count every solve of the retry, not only the last.
        res.iterations += retry["extra_iterations"]
        res.solve_time += retry["extra_solve_time"]
    m._eopt_result = res
    m.model_class = res.model_class
    m.solver_engine = res.solver_engine
    if disp:
        _print_log(res, compiled)
    _set_output(m, "ITERATIONS", res.iterations)
    _set_output(m, "SOLVETIME", res.solve_time)
    if res.success and res.intermediates_error:
        # Review R-13: the failed intermediates are written back as NaN (never left stale) and
        # the failure is reported; the solve itself succeeded (drop-in.md, "Intermediates").
        warnings.warn(
            "EOPT: an intermediate could not be evaluated at the solution and is set to "
            f"NaN: {res.intermediates_error}",
            RuntimeWarning,
            stacklevel=2,
        )
    if res.success and res.solver_engine == "gekko-rs-binary" and res.termination == "feasible_limit":
        warnings.warn(
            "EOPT binary search returned an incumbent at the time limit",
            RuntimeWarning,
            stacklevel=2,
        )
    elif (
        res.success
        and res.minlp is not None
        and (res.minlp["unresolved"] or res.minlp["stop"] in ("node_limit", "time_limit"))
    ):
        # Review S-10: the incumbent is written back, but the search did not finish.
        warnings.warn(
            "EOPT: branch and bound stopped before the search was exhaustive "
            f"({res.minlp['stop']}, {res.minlp['unresolved']} unresolved node(s)); the integer "
            "solution may not be optimal",
            RuntimeWarning,
            stacklevel=2,
        )
    if res.success:
        _write_back(m, res)
        _write_cycle_state(m, compiled, res)
        if raw.get("cv_set_points"):
            m.__dict__[CV_SET_POINTS_ATTR] = dict(raw["cv_set_points"])
        if _global(raw, "SENSITIVITY", 0) != 0 and res.time is None:
            # APMonitor's sensitivity files in m.path (A-44); IMODE 1 and 3 only (the lowering
            # rejects the other modes before solving).
            from . import sensitivity

            values = dict(zip(res.variable_names, res.x))
            values.update(zip(res.parameter_names, res.parameters))
            sensitivity.write(m, raw, values)
        _set_output(m, "OBJFCNVAL", res.objective)
        _set_output(m, "APPSTATUS", 1)
        _set_output(m, "SOLVESTATUS", 1)
        _set_output(m, "CYCLECOUNT", int(m.options.__dict__.get("CYCLECOUNT") or 0) + 1)
        # APMonitor resets COLDSTART to 0 after a successful cold start (global.rst; A-25).
        if (m.options.__dict__.get("COLDSTART") or 0) >= 1:
            _set_output(m, "COLDSTART", 0)
        _reports.write(m, res)
        if disp:
            print(" Successful solution (EOPT)")
    else:
        _set_output(m, "APPSTATUS", 0)
        _set_output(m, "SOLVESTATUS", 0)
        if debug >= 1:
            after = " after one retry from the sequential start (A-31)" if retry else ""
            raise SolveError(
                f"@error: Solution Not Found (EOPT status '{res.status}': {res.message})"
                f"{after}",
                res,
            )
        _retain_values(m)
    return res


def _global(raw: dict, name: str, default: float) -> float:
    try:
        return float(raw.get("global_options", {}).get(name, default))
    except (TypeError, ValueError):
        return default


def _sequential_retry(raw: dict, compiled: Any, report: dict, options: dict, linear_solver: str):
    """IMODE 4 only (assumption A-31): a simulation whose simultaneous solve ends
    ``locally_infeasible`` from GEKKO's starting point is solved once more, starting from the
    interval-by-interval solution that COLDSTART = 2 computes (``gekko_rs_solvers::sequential``).

    The problem is not changed: the sequential start comes from a COLDSTART = 2 compilation of
    the same raw model, and the final solve is the original compiled model's, started from that
    point. Returns ``(report, retry info)`` or None (no retry: other mode or status, COLDSTART
    already 2, or the COLDSTART = 2 compilation does not have the same variables).
    """
    if report["status"] != "locally_infeasible":
        return None
    if int(_global(raw, "IMODE", 3)) != 4 or _global(raw, "COLDSTART", 0) >= 2:
        return None
    # The retry shares the MAX_ITER / MAX_TIME budget with the first solve (review R-14): the
    # sequential start, its solve and the final solve together get what the first solve left.
    iters_left = options["max_iter"] - int(report["iterations"])
    time_left = options["max_time"] - float(report["solve_time"])
    if iters_left <= 0 or not time_left > 0:
        return None
    raw2 = dict(raw, global_options=dict(raw["global_options"], COLDSTART=2, MAX_TIME=time_left))
    t0 = perf_counter()
    seq = _native.compile_raw(raw2, "solve")  # runs the interval-by-interval solves
    seq_time = perf_counter() - t0
    time_left -= seq_time
    if list(seq.variable_names) != list(compiled.variable_names):
        return None
    retry = {
        "first_status": report["status"],
        "first_iterations": report["iterations"],
        "sequential": getattr(seq, "cold_start", None),
        "sequential_status": "time_limit",
        "extra_iterations": 0,
        "extra_solve_time": seq_time,
    }
    if not time_left > 0:
        return report, retry
    kw = dict(
        tol=options["tol"],
        max_iter=iters_left,
        max_time=time_left,
        linear_solver=linear_solver,
    )
    start = seq.solve(log=False, **kw)
    retry["sequential_status"] = start["status"]
    retry["extra_iterations"] = start["iterations"]
    retry["extra_solve_time"] += start["solve_time"]
    kw["max_iter"] = iters_left - int(start["iterations"])
    kw["max_time"] = time_left - float(start["solve_time"])
    if not start["success"] or kw["max_iter"] <= 0 or not kw["max_time"] > 0:
        # The retry failed or used up the budget: keep the first report and say so.
        return report, retry
    second = compiled.solve(x=list(start["x"]), log=True, **kw)
    retry["extra_iterations"] += report["iterations"]
    retry["extra_solve_time"] += report["solve_time"]
    return second, retry


# ---- SOLVER_EXTENSION = "EOPT" dispatch (ADR-0005) --------------------------------------------

_ORIGINAL: dict = {}


def _is_eopt(m: Any) -> bool:
    return is_eopt(m.options.__dict__.get("SOLVER_EXTENSION"))


def install_extension() -> None:
    """Route ``m.solve()`` to EOPT when ``m.options.SOLVER_EXTENSION = "EOPT"``.

    A runtime equivalent of ``patches/gekko-1.3.3-rust-extension.patch`` for users who cannot
    patch GEKKO. Idempotent. Models without ``SOLVER_EXTENSION = "EOPT"`` go through GEKKO's
    unchanged code; there is never a fallback from EOPT to APMonitor.
    """
    from gekko import GEKKO

    if _ORIGINAL:
        return
    _ORIGINAL["solve"] = GEKKO.solve
    _ORIGINAL["solver_extension"] = GEKKO.solver_extension
    orig_solve = GEKKO.solve
    orig_ext = GEKKO.solver_extension

    def solve_(self, disp=True, debug=1, GUI=False, **kwargs):
        if _is_eopt(self):
            # GEKKO.solve passes only `disp` to solver_extension; intercept here so that
            # `debug` keeps its meaning (the patch adds `debug=` to that call instead).
            solve(self, disp=disp, debug=debug)
            return None
        return orig_solve(self, disp=disp, debug=debug, GUI=GUI, **kwargs)

    def solver_extension_(self, disp=True, debug=1):
        if _is_eopt(self):
            solve(self, disp=disp, debug=debug)
            return None
        return orig_ext(self, disp=disp)

    solve_.__doc__ = orig_solve.__doc__
    solve_.__wrapped__ = orig_solve
    solver_extension_.__wrapped__ = orig_ext
    GEKKO.solve = solve_
    GEKKO.solver_extension = solver_extension_


def uninstall_extension() -> None:
    """Undo :func:`install_extension` (restores GEKKO's original methods)."""
    from gekko import GEKKO

    if _ORIGINAL:
        GEKKO.solve = _ORIGINAL.pop("solve")
        GEKKO.solver_extension = _ORIGINAL.pop("solver_extension")
