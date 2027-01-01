"""Optional GEKKO result files for in-process EOPT solves."""

import csv
import json
import math
from pathlib import Path

import numpy as np

from ..properties import parameter_options, variable_options


# Defaults used in the GEKKO-RS control and estimation objectives. Keep
# them in the report only, so an omitted input stays unset on the next solve.
_DEFAULTS = dict(COST=0., DCOST=1e-5, WMEAS=20., WMODEL=2., MEAS_GAP=1e-3,
                 WSP=20., WSPHI=20., WSPLO=20., TAU=1., TR_INIT=0, TR_OPEN=1.)
_REPORT_NAMES = {"apm_lam.txt", "options.json", "results.json", "results.csv",
                 "results_all.json", "results_all.csv"}


def _options(m):
    data = {"APM": {k: v for k, v in vars(m.options).items() if k.isupper()}}
    for entities, table in ((m._parameters, parameter_options), (m._variables, variable_options)):
        for e in entities:
            if e.type is None:
                continue
            entry = data[e.name] = {}
            for keys in table[e.type].values():
                for key in keys:
                    if key != "VALUE":
                        v = vars(e).get(key)
                        entry[key] = v if v is not None else _DEFAULTS.get(key)
    return data


def _collocation(m, res, grid):
    nodes = int(m.options.NODES)
    if nodes <= 2 or res.time is None or res.integrator is not None:
        return grid
    # The interior Gauss-Lobatto nodes are roots of P'_{nodes-1}.
    tau = (1 + np.polynomial.legendre.Legendre.basis(nodes - 1).deriv().roots()) / 2
    values = dict(zip(res.variable_names, res.x))
    aliases = dict(res.aliases)
    params = {p.name: p.type for p in m._parameters}
    all_nodes = {}
    for name, series in grid.items():
        row = [series[0]]
        for k in range(1, len(series)):
            a, b = series[k-1], series[k]
            if name == "time":
                row.extend(a + (b - a) * tau)
            elif name in params:
                # The transcription holds parameters between points, with
                # rounded interpolation fractions for MV_TYPE=1 only.
                if params[name] == "MV" and m.options.MV_TYPE == 1:
                    row.extend(a + (b - a) * tau.round(3))
                else:
                    row.extend([a] * len(tau))
            else:
                key = aliases.get(name, name)
                if f"{key}[{k}.1]" not in values:
                    # Intermediates are evaluated only at public grid points.
                    break
                row.extend(values[f"{key}[{k}.{j}]"] for j in range(1, nodes - 1))
            row.append(b)
        else:
            all_nodes[name] = row
    return all_nodes


def _results(path, stem, data):
    # An intermediate outside its domain is explicitly marked as missing.
    data = {k: [v if math.isfinite(v) else None for v in row] for k, row in data.items()}
    with (path / (stem + ".json")).open("w", encoding="utf-8") as f:
        json.dump(data, f, allow_nan=False)
    with (path / (stem + ".csv")).open("w", newline="", encoding="utf-8") as f:
        csv.writer(f).writerows([name, *row] for name, row in data.items())


def clear(m):
    """A failed solve must never appear to have produced a previous solution."""
    for name in _REPORT_NAMES.intersection(m.__dict__.pop("_eopt_reports", ())):
        (Path(m._path) / name).unlink(missing_ok=True)


def write(m, res):
    path = Path(m._path)
    files = []
    m._eopt_reports = files
    if m.options.DIAGLEVEL >= 2 and res.lambda_ and len(res.lambda_) == len(res.constraint_labels):
        if all(math.isfinite(v) for v in res.lambda_):
            files.append("apm_lam.txt")
            with (path / "apm_lam.txt").open("w", encoding="utf-8") as f:
                f.writelines(f"{v:.16e}\n" for v in res.lambda_)
    if not (m.options.CSV_WRITE == 2 or
            (m.options.CSV_WRITE == 1 and vars(m.options).get("_csv_write_requested"))):
        return
    grid = {"time": res.time or [0.]}
    for e in m._parameters + m._variables + m._intermediates:
        grid[e.name] = list(e.value)
    files.extend(("options.json", "results.json", "results.csv"))
    with (path / "options.json").open("w", encoding="utf-8") as f:
        json.dump(_options(m), f, default=lambda v: v.tolist())
    _results(path, "results", grid)
    if m.options.CSV_WRITE == 2:
        files.extend(("results_all.json", "results_all.csv"))
        _results(path, "results_all", _collocation(m, res, grid))
