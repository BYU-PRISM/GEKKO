"""SENSITIVITY=1 on the Rust path: APMonitor's sensitivity files for a steady-state solve (A-44).

APMonitor 1.0.3 (``SENSITIVITY=1``, IMODE 1 or 3) writes to ``m.path``, besides its web page:

* ``apm_sens_fv.txt`` / ``apm_sens_mv.txt``: ``d variable_i / d input_j`` as ``i j value`` lines
  (Fortran ``2I16, E15.4``), column by column, zeros left out. ``j`` counts the FVs and MVs
  together in declaration order (plain parameters are not inputs), ``i`` counts the model's
  variables (``m.Var``, ``m.SV``, ``m.CV``) in declaration order;
* ``apm_sens_obj.txt``: ``d objective / d input_j`` (``E13.4``), one line per input;
* ``sensitivity.txt``: the same objective sensitivities in full precision.

Every FV and MV is held at its solved value, STATUS=1 included, so the sensitivity is that of the
square system of equations in the variables, ``dx/dp = −J_x⁻¹ J_p``; an inequality row has a
free slack in APMonitor and adds nothing. The objective sensitivity is the total derivative
``∂f/∂p + ∇_x f · dx/dp`` of the minimized objective (a maximized term counts negated, as in
OBJFCNVAL). Derived from the probe ``tools/reference/probes/sensitivity_probe.py``.

Not written: ``sensitivity.htm`` and ``apm_sens_A_matrix.txt`` (APMonitor's web page and its
internal Jacobian layout). Dynamic modes and IMODE 2 are rejected before solving, since
APMonitor numbers their rows by its own discretization.
"""

from __future__ import annotations

import copy
import math
import os
import warnings
from typing import Any

from . import _native

INPUT_CLASSES = ("FV", "MV")
VARIABLE_CLASSES = ("Var", "SV", "CV")


def _fortran_list(v: float) -> str:
    """One real as Intel Fortran list-directed output writes it: 15 significant digits, in a
    19-character fixed field plus 5 blanks for 0.1 <= |v| < 1e15, else a 24-character
    ``E+eee`` field (checked against APMonitor's sensitivity.txt)."""
    a = abs(v)
    if a == 0.0 or a < 0.1 or a >= 1e15:
        mant, exp = f"{v:.15E}".split("E")
        return f"{mant}E{int(exp):+04d}".rjust(24)
    decimals = 15 - (int(math.floor(math.log10(a))) + 1 if a >= 1 else 0)
    return f"{v:.{max(decimals, 0)}f}".rjust(19) + " " * 5


def sensitivities(raw: dict, values: dict) -> tuple[list, list, list, list] | None:
    """``(inputs, variables, dxdp, dfdp)`` at the solution, or None when there is no input.

    ``inputs`` and ``variables`` are lists of ``(name, class)``; ``dxdp[i][j]`` is
    ``d variables[i] / d inputs[j]`` and ``dfdp[j]`` the objective's total derivative.
    ``values`` maps every variable and parameter name of the solved model to its value.
    """
    import numpy as np

    inputs = [(p["name"], p["class"]) for p in raw["parameters"] if p["class"] in INPUT_CLASSES]
    if not inputs:
        return None
    variables = [
        (v["name"], v["class"]) for v in raw["variables"] if v["class"] in VARIABLE_CLASSES
    ]
    # The same model with every input a free variable at its solved value, so that the
    # Jacobian has its columns (never solved; only differentiated).
    raw2 = copy.deepcopy(raw)
    raw2["global_options"] = dict(raw2["global_options"], IMODE=3, SENSITIVITY=0)
    input_names = {n for n, _ in inputs}
    for p in raw2["parameters"]:
        if p["name"] in input_names:
            opts = dict(p.get("options") or {})
            opts["STATUS"] = 1
            opts.pop("DMAX", None)
            p["options"] = opts
            p["value"] = values.get(p["name"], p["value"])
            p["lower"] = None
            p["upper"] = None
            p["integer"] = False
    imode = int(float(raw["global_options"].get("IMODE", 3)))
    for v in raw2["variables"]:
        v["integer"] = False
        if imode == 1 and v["class"] == "CV":
            # IMODE 1: a CV is a plain variable (A-45). Its IMODE 3 set-point terms and slacks
            # are not part of the solved model, so they must not enter its Jacobian or objective.
            v["options"] = dict(v.get("options") or {}, STATUS=0)
    compiled = _native.compile_raw(raw2, "solve")
    names = list(compiled.variable_names)
    index = {n: k for k, n in enumerate(names)}
    missing = [n for n in names if n not in values]
    if missing:
        raise RuntimeError(f"sensitivity: no solved value for {missing[:3]}")
    x = [float(values[n]) for n in names]
    rows, cols = compiled.jacobian_structure()
    jac = compiled.evaluate_jacobian(x)
    bounds = compiled.constraint_bounds
    eq = [r for r, (lo, up) in enumerate(bounds) if lo == up]
    row_of = {r: k for k, r in enumerate(eq)}
    dense = np.zeros((len(eq), len(names)))
    for r, c, v in zip(rows, cols, jac):
        if r in row_of:
            dense[row_of[r], c] += v
    p_cols = [index[n] for n, _ in inputs]
    x_cols = [k for k in range(len(names)) if k not in set(p_cols)]
    jx, jp = dense[:, x_cols], dense[:, p_cols]
    if x_cols:
        s, _, rank, _ = np.linalg.lstsq(jx, -jp, rcond=None)
        if jx.shape[0] != jx.shape[1] or rank < len(x_cols):
            # Review S-17: the equations do not determine dx/dp (degrees of freedom left, or a
            # singular Jacobian). The minimum-norm values are written, with a warning, instead
            # of plausible-looking numbers without one.
            warnings.warn(
                "gekko_rust: SENSITIVITY: the equations do not determine the variables' "
                f"sensitivities ({jx.shape[0]} equations, {len(x_cols)} variables, rank {rank}); "
                "minimum-norm values are written",
                RuntimeWarning,
                stacklevel=3,
            )
    else:
        s = np.zeros((0, len(p_cols)))
    grad = np.asarray(compiled.evaluate_gradient(x))
    dfdp = grad[p_cols] + (grad[x_cols] @ s if x_cols else 0.0)
    pos = {names[c]: k for k, c in enumerate(x_cols)}
    aliases = dict(compiled.aliases)
    dxdp = []
    for n, _ in variables:
        k = pos.get(n, pos.get(aliases.get(n, "")))
        dxdp.append([float(v) for v in s[k]] if k is not None else [0.0] * len(inputs))
    return inputs, variables, dxdp, [float(v) for v in dfdp]


def write_files(path: str, inputs: list, dxdp: list, dfdp: list) -> None:
    """Write APMonitor's four sensitivity text files to ``path`` (module docstring)."""
    scale = max([1.0] + [abs(v) for row in dxdp for v in row])
    tiny = 1e-12 * scale

    def table(cls: str) -> str:
        lines = []
        for j, (_, c) in enumerate(inputs):
            if c != cls:
                continue
            for i, row in enumerate(dxdp):
                if abs(row[j]) > tiny:
                    lines.append(f"{i + 1:16d}{j + 1:16d}{row[j]:15.4E}")
        return "".join(line + "\n" for line in lines)

    files = {
        "apm_sens_fv.txt": table("FV"),
        "apm_sens_mv.txt": table("MV"),
        "apm_sens_obj.txt": "".join(f"{v:13.4E}\n" for v in dfdp),
        "sensitivity.txt": "".join(_fortran_list(v) + "\n" for v in dfdp),
    }
    for name, text in files.items():
        with open(os.path.join(path, name), "w", encoding="ascii") as f:
            f.write(text)


def write(m: Any, raw: dict, values: dict) -> None:
    """Compute and write the sensitivity files of a solved steady-state model into m.path."""
    out = sensitivities(raw, values)
    if out is None:
        return  # APMonitor writes no sensitivity files without an FV or MV
    inputs, _, dxdp, dfdp = out
    write_files(m._path, inputs, dxdp, dfdp)
