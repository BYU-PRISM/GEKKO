"""gekko.gk_eopt: EOPT, the engine for embedded systems that never runs APMonitor.

EOPT is the name in GEKKO for GEKKO-RS combined with CPOPT routines.

GEKKO-RS was created by Abe Martin (https://github.com/abe-mart/gekko-rust), one of the original
authors of GEKKO. This package adapts his MIT OR Apache-2.0 code at a3762c8 and
links CPOPT numerical routines into the compiled engine in ``gekko/gk_eopt/bin``.

Set ``m.options.SOLVER_EXTENSION = "EOPT"`` for automatic LP, MILP, QP, MIQP, NLP
or MINLP selection. Inspect ``m.model_class``, ``m.solver_engine`` and
``m._eopt_result.termination``. Nonlinear solutions can be local.
Dynamic modes retain the GEKKO-RS transcription and solver.

Public API:

* :func:`inspect` -- the ``raw-gekko/0`` dictionary for a GEKKO model.
* :func:`check` -- list of diagnostics (empty = nothing unsupported or invalid found).
* :func:`compile_model` -- compile to a :class:`CompiledModel`.
* :func:`solve` -- solve ``m`` with EOPT and write results back (like ``m.solve()``).
* :func:`set_cspline` -- choose APMonitor's (default) or the natural cubic spline for ``m.cspline``.
* :func:`install_extension` -- make ``m.solve()`` honour ``m.options.SOLVER_EXTENSION = "EOPT"``.
"""

from __future__ import annotations

from typing import Any

from . import _native
from ._native import (
    CompiledModel,
    DomainEvaluationError,
    GekkoRustError,
    InternalError,
    ModelError,
    ParseError,
    UnsupportedFeatureError,
)
from .model_adapter import UnsupportedGekkoVersion, extract, prepare, set_cspline
from .solve import (
    EoptResult,
    SolveError,
    install_extension,
    solve,
    solver_options,
    uninstall_extension,
)

__version__ = _native.__version__

__all__ = [
    "CompiledModel",
    "DomainEvaluationError",
    "GekkoRustError",
    "InternalError",
    "ModelError",
    "ParseError",
    "EoptResult",
    "SolveError",
    "UnsupportedFeatureError",
    "UnsupportedGekkoVersion",
    "check",
    "compile_model",
    "inspect",
    "install_extension",
    "set_cspline",
    "solve",
    "solver_options",
    "uninstall_extension",
    "__version__",
]


def inspect(m: Any) -> dict:
    """Return the GEKKO model as a ``raw-gekko/0`` dictionary (no side effects on ``m``)."""
    return extract(m)


def check(m: Any, purpose: str = "evaluate") -> list:
    """Return all diagnostics for ``m`` (unsupported features, parse errors, invalid model).

    ``purpose`` is ``"evaluate"`` or ``"solve"``; solving is stricter. An empty list means no
    problem was found. Each item is a dict with ``kind``, ``message``, ``entity``, ``source``,
    ``span``, ``feature``, ``remediation`` and a formatted ``text``.
    """
    return _native.check_raw(prepare(m), purpose)


def compile_model(m: Any) -> CompiledModel:
    """Compile a GEKKO model into a Rust :class:`CompiledModel`.

    The returned object evaluates the actual GEKKO equations in Rust::

        compiled = compile_model(m)
        compiled.evaluate_constraints()     # residuals lhs - rhs at the model's current values

    Raises :class:`ModelError` (or a subclass) listing every problem found, before any
    evaluation. Never invokes APMonitor.
    """
    return _native.compile_raw(prepare(m), "evaluate")
