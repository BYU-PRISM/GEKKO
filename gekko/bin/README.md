The local executables are used when option `remote=False` when creating the Gekko model.

```python
m = GEKKO(remote=False)
```

One executable runs all solvers:

- Windows (64 bit): apm_rust.exe
- Linux (64 bit): apm_rust
- MacOS 11 or newer (Intel and Apple silicon): apm_rust_mac
- Linux ARM (64-bit): apm_rust_aarch64
- Linux ARM (32-bit): apm_rust_arm

The earlier executables (`apm.exe`, `apm`, `apm_mac`, `apm_aarch64` and `apm_arm`) solve the models that this one does not support, such as models with `gekko.chemical` objects. Gekko selects them automatically for solvers 0 to 3. Set the environment variable `GEKKO_APM_RUST=0` to use them for every model with those solvers.

Set `chmod u+x` on Linux or MacOS to allow local execution, if there is a permission issue.

Solvers are selected with `m.options.SOLVER`:

| Value | Solver | Integer variables |
|-------|--------|-------------------|
| 1 | APOPT | Enforced |
| 2 | BPOPT | Enforced in steady state (`IMODE=3`), relaxed in other modes |
| 3 | IPOPT (default) | Relaxed |
| 4 | CPOPT | Enforced |

Use `0` to compare all solvers. It prints a summary and ends with the message `Benchmark Complete`. CPOPT (0.2.0-beta.18) is available only with `remote=False`. Solvers 5 to 8 are retired.

To run another executable for every solver, set the environment variable `GEKKO_APM_EXE` to its full path before `m.solve()`:

```python
import os
os.environ['GEKKO_APM_EXE'] = '/path/to/apm'
```

Only executables are distributed in this folder. The source code of APMonitor and of the solvers is not part of Gekko.
