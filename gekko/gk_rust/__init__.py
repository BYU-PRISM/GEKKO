"""gekko.gk_rust: GEKKO-RS, a Rust backend for GEKKO models that never runs APMonitor.

GEKKO-RS was created by Abe Martin (https://github.com/abe-mart/gekko-rust), one of the original
authors of GEKKO. These Python files are his ``gekko_rust`` package, version 0.0.1 at commit
a3762c8, with the compiled engine loaded from ``gekko/gk_rust/bin``. MIT OR Apache-2.0.

Use it with ``m.options.SOLVER_EXTENSION = "RUST"``. The first release is an NLP solver: use
the APMonitor executable with SOLVER = 1 (APOPT) or 4 (CPOPT) for mixed-integer problems.

**Pre-alpha.** Solves GEKKO 1.3.3 models in every mode (IMODE 1 to 9) with a Rust
interior-point solver and writes the results back into the GEKKO model, as ``m.solve()`` does.
Also: detection of unsupported features before solving, compilation to a Rust evaluation tape,
and exact sparse first and second derivatives by automatic differentiation.

User guide: ``docs/guide/README.md`` in the source repository.

Public API:

* :func:`inspect` -- the ``raw-gekko/0`` dictionary for a GEKKO model.
* :func:`check` -- list of diagnostics (empty = nothing unsupported or invalid found).
* :func:`compile_model` -- compile to a :class:`CompiledModel`.
* :func:`solve` -- solve ``m`` in Rust and write results back (like ``m.solve()``).
* :func:`set_cspline` -- choose APMonitor's (default) or the natural cubic spline for ``m.cspline``.
* :func:`install_extension` -- make ``m.solve()`` honour ``m.options.SOLVER_EXTENSION = "RUST"``.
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
from .model_adapter import UnsupportedGekkoVersion, extract, set_cspline
from .solve import (
    RustSolveResult,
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
    "RustSolveResult",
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
    return _native.check_raw(extract(m), purpose)


def compile_model(m: Any) -> CompiledModel:
    """Compile a GEKKO model into a Rust :class:`CompiledModel`.

    The returned object evaluates the actual GEKKO equations in Rust::

        compiled = compile_model(m)
        compiled.evaluate_constraints()     # residuals lhs - rhs at the model's current values

    Raises :class:`ModelError` (or a subclass) listing every problem found, before any
    evaluation. Never invokes APMonitor.
    """
    return _native.compile_raw(extract(m), "evaluate")
