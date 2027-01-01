"""Express discrete GEKKO objects using EOPT equations and grid recurrences."""

import numpy as np

from ._native import ModelError


def _linear(coeff, names, constant=0.0):
    terms = [f"({float(a)})*{s}" for a, s in zip(coeff, names) if a]
    if constant or not terms:
        terms.append(f"({float(constant)})")
    return "+".join(terms)


def _matrix(text, shape, sparse=False):
    if sparse:
        result = np.zeros(shape)
        for line in text.splitlines():
            i, j, value = map(float, line.split())
            if not (i.is_integer() and j.is_integer() and i >= 1 and j >= 1):
                raise ValueError("invalid sparse matrix index")
            result[int(i) - 1, int(j) - 1] = value
        return result
    return np.array(text.replace(",", " ").split(), dtype=float).reshape(shape)


def _ports(raw, name):
    ports = {}
    for conn in raw["connections"][:]:
        value, _, port = conn.partition("=")
        if port.strip().startswith(name + "."):
            port = port.strip()[len(name) + 1:]
            if port in ports:
                raise ValueError(f"duplicate port {port}")
            ports[port] = value.strip()
            raw["connections"].remove(conn)

    def group(key, count):
        return [ports.pop(key if key in ports and count == 1 else f"{key}[{i+1}]")
                for i in range(count)]
    return group, ports


def past_values(entry, count):
    """Values 1, 2, ... count steps before t0. entry = (recent values, older value)."""
    recent, older = entry
    return (list(recent) + [older] * count)[:count]


def next_history(history, values, steps):
    """History of a signal after a horizon that moves by a number of steps.

    Without an earlier solve, the values before the first horizon are zero,
    as in the native recurrence.
    """
    recent, older = history or ((), 0.0)
    steps = min(max(int(steps), 0), len(values))
    return [float(v) for v in values[:steps]][::-1] + list(recent)[:1000], older


def _arx(raw, name, y, u, a, b, c):
    """Bind a multi-output recurrence to the native ARX transcription."""
    files = raw["object_files"]
    raw["objects"].append(f"{name} = arx")
    for port, values in (("u", u), ("y", y)):
        raw["connections"].extend(f"{s} = {name}.{port}[{i+1}]" for i, s in enumerate(values))
    files[name + ".txt"] = f"{len(u)}\n{len(y)}\n{b.shape[1]}\n{len(a)}\n"
    for key, matrix in (("alpha", a), ("beta", b.reshape(-1, len(u))), ("gamma", c[:, None])):
        files[f"{name}.{key}.txt"] = "".join(", ".join(map(str, row)) + "\n" for row in matrix)


def _add_history(raw, name, y, u, a, b, c, history):
    # The native ARX recurrence skips terms before t0. Supply only those
    # missing terms, as fixed lag-one inputs. The solver still selects any
    # free MVs, and an input change at t0 never changes the earlier history.
    n = len(raw["time"])
    extra = np.zeros((len(y), b.shape[1], len(y)))
    used = {e["name"] for k in ("variables", "parameters", "constants", "intermediates")
            for e in raw[k]}
    lags = max(len(a), b.shape[1])
    # row k-1 holds the values k steps before t0
    ypast = np.array([past_values(history[s], lags) for s in y]).T
    upast = np.array([past_values(history[s], lags) for s in u]).T
    for i in range(len(y)):
        hist = np.zeros(n)
        for t in range(1, min(n, lags - 1) + 1):
            # at step t, lag l > t is the value l-t steps before t0
            hist[t - 1] = (a[t:, i] @ ypast[:max(len(a) - t, 0), i]
                           + np.sum(b[i, t:] * upast[:max(b.shape[1] - t, 0)]))
        param = f"{name}_past{i+1}"
        while param in used:
            param += "_"
        raw["parameters"].append(dict(name=param, value=hist.tolist(), integer=False,
                                      change=True, lower=None, upper=None, options={},
                                      **{"class": "Param"}))
        u.append(param)
        extra[i, 0, i] = 1.0
    _arx(raw, name, y, u, a, np.concatenate([b, extra], axis=2), c)


def prepare_objects(raw, history):
    files = raw["object_files"]
    dynamic = int(raw["global_options"]["IMODE"]) >= 4
    for spec in raw["objects"][:]:
        name, _, kind = (p.strip() for p in spec.partition("="))
        config = files.get(name + ".txt", "").splitlines()
        if not config:
            continue  # Native validation reports missing object data.
        try:
            if kind == "arx":
                if dynamic and (not history or not raw["time"]):
                    continue
                nu, ny, nb, na = [int(line.split()[0]) for line in config]
                if dynamic and na == nb == 1:
                    continue
                group, ports = _ports(raw, name)
                y, u = group("y", ny), group("u", nu)
                if dynamic and not all(s in history for s in y + u):
                    raise ValueError("the history of " + ", ".join(s for s in y + u if s not in history) + " is not available")
                a = _matrix(files[name + ".alpha.txt"], (na, ny))
                b = _matrix(files[name + ".beta.txt"], (ny, nb, nu))
                gamma = files[name + ".gamma.txt"]
                c = _matrix(gamma, (ny,)) if gamma.strip() else np.zeros(ny)
                raw["objects"].remove(spec)
                if dynamic:
                    _add_history(raw, name, y, u, a, b, c, history)
                else:
                    # At equilibrium every lag equals the current signal.
                    for i, var in enumerate(y):
                        rhs = _linear([a[:, i].sum(), *b[i].sum(axis=0)], [var, *u], c[i])
                        raw["equations"].append(f"{var}={rhs}")
            elif kind == "lti" and "discrete" in config[0]:
                nu, nx, ny = [int(line.split()[0]) for line in config[1:]]
                group, ports = _ports(raw, name)
                x, u, y = group("x", nx), group("u", nu), group("y", ny)
                sparse = config[0].startswith("sparse")

                def read(key, rows, cols):
                    return _matrix(files[f"{name}.{key}.txt"], (rows, cols), sparse)

                # E x[k+1] = A x[k] + B u[k]. Using both x and u as
                # lagged inputs preserves cross-coupling between states.
                ab = np.hstack([read("a", nx, nx), read("b", nx, nu)])
                if name + ".e.txt" in files:
                    ab = np.linalg.solve(read("e", nx, nx), ab)
                raw["objects"].remove(spec)
                if dynamic:
                    _arx(raw, name, x, x + u, np.zeros((1, nx)), ab[:, None, :], np.zeros(nx))
                else:
                    for var, row in zip(x, ab):
                        raw["equations"].append(f"{var}=" + _linear(row, x + u))
                d = read("d", ny, nu) if name + ".d.txt" in files else np.zeros((ny, nu))
                for var, row in zip(y, np.hstack([read("c", ny, nx), d])):
                    raw["equations"].append(f"{var}=" + _linear(row, x + u))
            else:
                continue
            if ports:
                raise ValueError(f"unrecognized ports {list(ports)}")
        except (ValueError, IndexError, KeyError, np.linalg.LinAlgError) as exc:
            raise ModelError(f"Invalid {kind} object {name}: {exc}") from exc
