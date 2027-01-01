"""Extraction of a GEKKO model into a ``raw-gekko/0`` dictionary.

This is the only Python module that knows GEKKO's private in-memory layout (see
``docs/compatibility/gekko-1.3.3-integration-contracts.md``). It:

* reads ``m._constants``, ``m._parameters``, ``m._variables``, ``m._intermediates`` /
  ``m._inter_equations``, ``m._equations``, ``m._objectives``, ``m._connections``,
  ``m._objects``, ``m._raw``, ``m._compounds``, ``m.time``, ``m.options``, entity options;
* converts them to plain Python data (str, float, list, dict) with no interpretation;
* never mutates the model and never calls ``_build_model``, ``_write_csv``, ``solve`` or any
  other part of GEKKO's APMonitor execution path;
* reads from ``m._path`` only the data files that GEKKO's own object methods wrote there and
  listed in ``m._extra_files`` (``state_space`` matrices, ADR-0009), by plain file name.

The solver adapter prepares discrete objects and filters options for other
solvers in a separate step, leaving the raw capture intact for inspection.
"""

from __future__ import annotations

import numbers
import os
import warnings
from typing import Any

RAW_SCHEMA_VERSION = "raw-gekko/0"
ADAPTER_VERSION = "0.0.1"
TESTED_GEKKO_VERSIONS = ("1.3.3", "1.4.0", "1.4.1", "2.0.0", "2.0.1")
ALLOW_UNTESTED_ENV = "GEKKO_RUST_ALLOW_UNTESTED_GEKKO"


class UnsupportedGekkoVersion(RuntimeError):
    """The installed GEKKO version has not been audited for this adapter (ADR-0002)."""


#: Attribute of a GEKKO model where the Rust path keeps IMODE 5 measurement windows between
#: solves (APMonitor keeps the same state on its side; A-26).
MEAS_WINDOWS_ATTR = "_gekko_rust_meas"
#: Attribute where it keeps, for each CV with TR_INIT = 1, where its reference trajectories
#: start on the next solve (A-28).
REF_STARTS_ATTR = "_gekko_rust_tr"
#: Attribute where it keeps each CV's default set point, frozen on the first solve (A-45).
CV_SET_POINTS_ATTR = "_gekko_rust_sp"
#: Attribute where :func:`set_cspline` records which cubic spline ``m.cspline`` builds (A-29).
CSPLINE_ATTR = "_gekko_rust_cspline"
#: Choices for :func:`set_cspline`.
CSPLINE_KINDS = ("apmonitor", "natural")


def set_cspline(m: Any, kind: str) -> None:
    """Choose the cubic spline that ``m.cspline`` objects of model ``m`` build on the Rust path.

    ``"apmonitor"`` (the default) is the spline APMonitor 1.0.3 builds, so that results match
    GEKKO's default backend. With unequally spaced data its first derivative jumps at the data
    points. ``"natural"`` is the textbook natural cubic spline (continuous first and second
    derivatives, second derivative zero at both ends), as GEKKO's docstring describes. The two
    are the same for equally spaced data. See docs/numerical/object-data.md (contracts A-29).
    """
    if kind not in CSPLINE_KINDS:
        raise ValueError(f"set_cspline: kind must be one of {CSPLINE_KINDS}, got {kind!r}")
    m.__dict__[CSPLINE_ATTR] = kind


def check_gekko_version() -> str:
    """Return the GEKKO version, raising if it is not a tested version (ADR-0002)."""
    import gekko

    version = getattr(gekko, "__version__", "unknown")
    if version not in TESTED_GEKKO_VERSIONS:
        msg = (
            f"EOPT was tested with GEKKO {', '.join(TESTED_GEKKO_VERSIONS)}, "
            f"but GEKKO {version} is installed."
        )
        if os.environ.get(ALLOW_UNTESTED_ENV) == "1":
            warnings.warn(msg + " Proceeding because " + ALLOW_UNTESTED_ENV + "=1.", stacklevel=3)
        else:
            raise UnsupportedGekkoVersion(
                msg + f" Set {ALLOW_UNTESTED_ENV}=1 to try anyway (unsupported)."
            )
    return version


def _number(v: Any) -> float:
    if isinstance(v, bool):
        return float(v)
    if isinstance(v, numbers.Real):
        return float(v)
    # numpy scalars and 0-d arrays
    try:
        return float(v)
    except (TypeError, ValueError) as exc:
        raise TypeError(f"expected a number, got {type(v).__name__}: {v!r}") from exc


def _value(raw_value: Any) -> Any:
    """GK_Value.value -> float | list[float] | str (symbolic)."""
    from gekko.gk_operators import GK_Operators

    if isinstance(raw_value, GK_Operators):
        return str(raw_value)
    if isinstance(raw_value, str):
        return raw_value
    if hasattr(raw_value, "tolist") and getattr(raw_value, "ndim", 0) > 0:
        return [_number(x) for x in raw_value.tolist()]
    if isinstance(raw_value, (list, tuple)):
        return [_number(x) for x in raw_value]
    return _number(raw_value)


def _constant(c: Any) -> dict:
    """GEKKO writes ``const.value`` to the model file. Assigning ``c.value = ...`` after
    ``m.Const`` stores a lower-case ``value`` attribute that shadows ``VALUE``; the value may also
    be an expression of other constants (contracts §3, A-17)."""
    v = c.__dict__["value"] if "value" in c.__dict__ else c.__dict__["VALUE"].value
    v = _value(v.value if hasattr(v, "value") and not hasattr(v, "NAME") else v)
    if isinstance(v, list):
        raise TypeError(f"constant {c.__dict__['NAME']} has an array value")
    return {"name": c.__dict__["NAME"], "value": v}


def _change(change: Any) -> Any:
    if change is True or change is False:
        return change
    if isinstance(change, list):
        return [int(i) for i in change]
    return bool(change)


def _option(v: Any) -> Any:
    if isinstance(v, (bool, str)):
        return v
    if isinstance(v, numbers.Integral):
        return int(v)
    if isinstance(v, numbers.Real):
        return float(v)
    if hasattr(v, "tolist"):
        v = v.tolist()
    if isinstance(v, (list, tuple)):
        try:
            return [_number(x) for x in v]
        except TypeError:
            return str(v)
    return str(v)


def _bound(v: Any) -> Any:
    if v is None:
        return None
    try:
        return _number(v)
    except TypeError:
        return float("nan")  # array/symbolic bounds: Rust rejects NaN bounds as invalid


def _entity(e: Any, is_parameter: bool) -> dict:
    from gekko.properties import parameter_options, variable_options

    d = e.__dict__
    gtype = d.get("type")
    table = parameter_options if is_parameter else variable_options
    names = [
        o
        for o in table[gtype]["inputs"] + table[gtype]["inout"]
        if o not in ("VALUE", "LOWER", "UPPER")
    ]
    options = {}
    for o in dict.fromkeys(names):  # properties.py lists LOWER/UPPER twice for FV/MV
        val = d.get(o)
        if val is not None:
            options[o] = _option(val)
    gk_value = d["VALUE"]
    name = d["NAME"]
    return {
        "name": name,
        "class": gtype if gtype is not None else ("Param" if is_parameter else "Var"),
        "integer": bool(d.get("integer", False)) or name.startswith("int_"),
        "value": _value(gk_value.value),
        "change": _change(gk_value.__dict__.get("change", False)),
        "lower": _bound(d.get("LOWER")),
        "upper": _bound(d.get("UPPER")),
        "options": options,
    }


def extract(m: Any) -> dict:
    """Read a GEKKO model into a ``raw-gekko/0`` dictionary without side effects."""
    from gekko.gk_global_options import global_options_inout, global_options_inputs

    version = check_gekko_version()
    opts = m.options.__dict__
    global_options = {
        k: _option(opts[k])
        for k in global_options_inputs + global_options_inout
        if k in opts and opts[k] is not None
    }
    solver_options = m.solver_options
    if isinstance(solver_options, dict):
        solver_options = [f"{k} {v}" for k, v in solver_options.items()]
    time = m.time
    return {
        "schema_version": RAW_SCHEMA_VERSION,
        "source": {
            "gekko_version": version,
            "adapter_version": ADAPTER_VERSION,
            "model_name": str(m._model_name),
        },
        "remote": bool(m._remote),
        "constants": [_constant(c) for c in m._constants],
        "parameters": [_entity(p, True) for p in m._parameters],
        "variables": [_entity(v, False) for v in m._variables],
        "intermediates": [
            {"name": i.__dict__["NAME"], "expr": str(eq)}
            for i, eq in zip(m._intermediates, m._inter_equations)
        ],
        "equations": [str(e.value) for e in m._equations],
        "objectives": [str(o) for o in m._objectives],
        "connections": [str(c) for c in m._connections],
        "objects": [str(o) for o in m._objects],
        "time": None if time is None else [_number(t) for t in list(time)],
        "raw_apm": [str(r) for r in m._raw],
        "compounds": [str(c) for c in m._compounds],
        "global_options": global_options,
        "solver_options": [str(s) for s in (solver_options or [])],
        "object_files": _object_files(m),
        **_measurement_windows(m),
        **_reference_starts(m),
        **_cv_set_points(m),
        **_cspline(m),
    }


def prepare(m: Any) -> dict:
    """Adapt a fresh capture for both EOPT's diagnostics and its solver."""
    raw = extract(m)
    if raw["solver_options"]:
        from ._ipopt_options import IPOPT_OPTIONS
        raw["solver_options"] = [
            s for s in raw["solver_options"]
            if not s.strip() or s.split()[0].lower() not in IPOPT_OPTIONS
        ]
    if raw["objects"]:
        from ._discrete import prepare_objects
        prepare_objects(raw, m.__dict__.get("_eopt_arx_history", {}))
    return raw


def _cspline(m: Any) -> dict:
    # Left out unless set_cspline chose the natural spline, so default captures are unchanged.
    kind = m.__dict__.get(CSPLINE_ATTR)
    return {"cspline": kind} if kind == "natural" else {}


def _measurement_windows(m: Any) -> dict:
    # IMODE 5 cycling: the windows of the previous Rust solve of this model (A-26). The key is
    # left out when there are none, so first-solve captures are unchanged.
    w = m.__dict__.get(MEAS_WINDOWS_ATTR)
    if not w:
        return {}
    return {"measurement_windows": {k: {f: list(x) for f, x in v.items()} for k, v in w.items()}}


def _reference_starts(m: Any) -> dict:
    # IMODE 6 cycling with TR_INIT = 1 (A-28); left out when there are none.
    r = m.__dict__.get(REF_STARTS_ATTR)
    return {"reference_starts": {k: list(v) for k, v in r.items()}} if r else {}


def _cv_set_points(m: Any) -> dict:
    # APMonitor's default SP/SPHI/SPLO of a CV is the value its model file declares, which GEKKO
    # writes only for a scalar VALUE (else APMonitor's own default 1), and it keeps the value
    # from the first solve (A-45). Read-only here; solve() stores it after a successful solve.
    kept = m.__dict__.get(CV_SET_POINTS_ATTR) or {}
    out = {}
    for v in m._variables:
        d = v.__dict__
        if d.get("type") != "CV":
            continue
        name = d["NAME"]
        if name in kept:
            out[name] = kept[name]
            continue
        val = d["VALUE"].value
        if isinstance(val, (list, tuple)) or hasattr(val, "__len__"):
            out[name] = 1.0
        elif isinstance(val, numbers.Real):
            out[name] = float(val)
    return {"cv_set_points": out} if out else {}


#: Upper limit on the total size of captured object data files (bytes).
OBJECT_FILES_MAX_BYTES = 64 * 1024 * 1024


def _object_files(m: Any) -> dict:
    """Text of the files GEKKO's object methods listed in ``m._extra_files`` (ADR-0009).

    Only plain file names directly in ``m._path`` are read; anything else is skipped, and a
    file GEKKO listed but that no longer exists is left out (lowering then names it).
    """
    out: dict = {}
    total = 0
    base = os.path.realpath(str(m._path))
    for name in list(getattr(m, "_extra_files", None) or []):
        name = str(name)
        if not name or os.path.basename(name) != name or name in (".", ".."):
            continue
        path = os.path.join(base, name)
        if os.path.dirname(os.path.realpath(path)) != base or not os.path.isfile(path):
            continue
        total += os.path.getsize(path)
        if total > OBJECT_FILES_MAX_BYTES:
            raise ValueError(
                f"GEKKO object data files exceed {OBJECT_FILES_MAX_BYTES} bytes; not captured"
            )
        with open(path, encoding="utf-8") as f:
            out[name] = f.read()
    return out
