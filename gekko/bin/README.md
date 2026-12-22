The local executables are used when option `remote=False` when creating the Gekko model.

```python
m = GEKKO(remote=False)
```

Versions of the local executable include:

- Windows (64 bit): apm.exe
- Linux (64 bit): apm
- MacOS (64 bit): apm_mac
- Linux ARM (64-bit): apm_aarch64
- Linux ARM (32-bit): apm_arm

The Rust version of APMonitor contains the CPOPT solver. Gekko runs it when `m.options.SOLVER = 4` and runs the executables above for the other solvers:

- Windows (64 bit): apm_rust.exe
- Linux (64 bit): apm_rust
- MacOS 11 or newer (Intel and Apple silicon): apm_rust_mac
- Linux ARM (64-bit): apm_rust_aarch64
- Linux ARM (32-bit): apm_rust_arm

Set `chmod u+x` on Linux or MacOS to allow local execution, if there is a permission issue.

Solvers are selected with `m.options.SOLVER`:

| Value | Solver | Integer variables |
|-------|--------|-------------------|
| 1 | APOPT | Enforced |
| 2 | BPOPT | Relaxed |
| 3 | IPOPT (default) | Relaxed |
| 4 | CPOPT | Enforced |

Use `0` to try all available solvers. CPOPT (0.2.0-beta.17) is available only with `remote=False`. Solvers 5 to 8 are retired.

To run another `apm` executable for every solver, set the environment variable `GEKKO_APM_EXE` to its full path before `m.solve()`:

```python
import os
os.environ['GEKKO_APM_EXE'] = '/path/to/apm'
```

Only executables are distributed in this folder. The source code of APMonitor and of the solvers is not part of Gekko. See [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) for software that the Rust version includes.
