# gekko-rust

`gekko-rust` is a Rust interface to the APMonitor optimization suite with the modeling features of
[Python GEKKO](https://github.com/BYU-PRISM/GEKKO). Models are written in Rust. The crate writes the
APMonitor model and data files, runs the `apm` executable (or sends the files to an APMonitor server) and
loads the solution back into the model. It does not need Python.

It is for the same problems as GEKKO: linear, quadratic, nonlinear and mixed-integer programs, and systems
of differential and algebraic equations for simulation, parameter and state estimation, and model
predictive control.

```rust
use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    // Hock-Schittkowski problem 71
    let mut m = Gekko::new();
    let x1 = m.var(Init::value(1).lb(1).ub(5));
    let x2 = m.var(Init::value(5).lb(1).ub(5));
    let x3 = m.var(Init::value(5).lb(1).ub(5));
    let x4 = m.var(Init::value(1).lb(1).ub(5));
    m.equation((x1 * x2 * x3 * x4).ge(25));
    m.equation((x1.pow(2) + x2.pow(2) + x3.pow(2) + x4.pow(2)).eq(40));
    m.minimize(x1 * x4 * (x1 + x2 + x3) + x3);
    m.solve(Disp::Off)?;
    println!("x = {} {} {} {}", m[x1].value[0], m[x2].value[0], m[x3].value[0], m[x4].value[0]);
    println!("objective = {}", m.options.objfcnval);
    m.cleanup();
    Ok(())
}
```

A dynamic model (model predictive control):

```rust
use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();
    m.set_time(linspace(0.0, 20.0, 41));
    let b = m.param(50);
    let k = m.param(0.8);
    let p = m.mv(Init::value(0).lb(0).ub(100)); // gas pedal
    let v = m.cv(0); // speed
    m.equation((500 * v.dt()).eq(-v * b + k * b * p));
    m.options.imode = 6; // control
    m[p].status = Some(1);
    m[p].dcost = Some(0.1);
    m[v].status = Some(1);
    m[v].sp = Some(40.0);
    m.options.cv_type = 2;
    m.solve(Disp::Off)?;
    println!("pedal: {:?}", &m[p].value[..5]);
    m.cleanup();
    Ok(())
}
```

## The `apm` executable

A local solve needs the `apm` executable. **It is not part of this crate**, and the crate contains no source
code of APMonitor or of its solvers. The executable is the one that ships with Python GEKKO. It is looked
for in this order:

1. the path given with `m.set_apm_exe(path)`
2. the environment variable `GEKKO_APM_EXE` (a Rust version of `apm`)
3. the environment variable `APM_EXE`
4. `gekko/bin` in a checkout of the GEKKO repository that contains this folder
5. the `bin` folder of an installed Python GEKKO (`pip install gekko`)
6. `PATH`

In steps 4 to 6 `Solver::Cpopt` uses the Rust version of the executable (`apm_rust.exe`, `apm_rust`,
`apm_rust_mac`, `apm_rust_aarch64` or `apm_rust_arm`). The other solvers use `apm`.

Without an executable, a model can be solved on an APMonitor server:
`Gekko::builder().remote(true).build()?`. The public server uses https, which needs the cargo feature
`remote`.

## Solvers

| `m.options.solver` | Number | Use |
|---|---|---|
| `Solver::All` | 0 | Try each solver |
| `Solver::Apopt` | 1 | Nonlinear and mixed-integer programs |
| `Solver::Bpopt` | 2 | Nonlinear programs |
| `Solver::Ipopt` | 3 | Nonlinear programs (the default) |
| `Solver::Cpopt` | 4 | Linear, quadratic, nonlinear and mixed-integer programs. Local only, with the Rust version of `apm` |

## What is covered

**Compared with Python GEKKO by files and by solutions.** For every model in the tests the files written
are byte-identical to the files Python writes, and the solved values agree.

| Area | Rust |
|---|---|
| Model items | `constant`, `param`, `fv`, `mv`, `var`, `sv`, `cv`, `intermediate`, `array`, `array2` |
| Equations and objectives | `equation`, `equations`, `obj`, `minimize`, `maximize`, `raw`, `connection`, `fix`, `free` |
| Functions | `abs sin cos tan asin acos atan sinh cosh tanh asinh acosh atanh exp log log10 sqrt erf erfc sigmoid pow` |
| Logic and switching | `abs2 abs3 sign2 sign3 max2 max3 min2 min3 if2 if3 sos1` |
| Data and sums | `pwl cspline bspline sum vsum integral cov periodic` |
| Linear systems | `axb`, `qobj`, `state_space`, `arx`, `delay`, `sysid` |
| Modes | all nine `imode` values, cycling with measurements (`meas`), time shift, warm start |
| Options | every global option and every option of `FV`, `MV`, `SV`, `CV`, read back after each solve |
| Solving | local, time limit, debug levels, solver option files, name and option checks |
| Thermodynamics and flowsheets | `gekko::chemical`: every property and every flowsheet object. `flash_column` and `stage` with option 1 are compared by files only: the executable does not solve them from Python either |
| Neural networks | `gekko::brain`: 19 networks, every activation. Random weights come from the crate's own generator, not NumPy's |
| Model files | `Gekko::from_apm` reads an `.apm` file into a model; `apm2gekko::to_rust_source` writes it as a Rust program. Every model file of the tests is read and written back the same |
| Helpers for agents | `gekko::mcp`: the functions that read the files of a run return what Python's return |

**Compared with Python GEKKO in part.** Read the note for each before relying on it.

| Area | Rust | What was and was not checked |
|---|---|---|
| Remote solve | `m.remote = true` | The requests sent are Python's, checked with a stand-in server. A solve on the public server did not succeed from the machine this was written on, for Python either |
| Browser display | `gekko::gui` | The data served equals what Python's server sends, and the page in `gekko/static` plots it. Opening the browser itself is not in the tests |
| Trained machine-learning models | `gekko::ml` | The equations equal those of `ML.py` for the same numbers. Models are given as plain data or JSON. `tools/export_sklearn.py`, which writes that JSON, was **not run with scikit-learn** |
| AMPL model file | `m.generate_ampl_file`, `SolverExtension::Ampl` | The text equals Python's. The solve runs the `ampl` program and was tested with a stand-in program only |
| `.nl` file and AMPL-interface solvers | `m.generate_nl_file`, `SolverExtension::Nl` | In the place of Python's Pyomo path. **Not run with a real solver**: tested with hand-checked files and a stand-in solver |
| Running model programs | `mcp::run_model_program`, `mcp::scaffold_model_script` | In the place of Python's script runner. The templates write Python's model files; the runner has no Python output to compare with and is tested on a small cargo package |
| Support agent | `gekko::support` (cargo feature `support`) | Recorded conversations of Python's agent are replayed. **The real server was not contacted** |
| The Rust `apm` and CPOPT | `Solver::Cpopt`, `GEKKO_APM_EXE` | The environment and error rules are tested with a scripted stand-in executable. CPOPT itself is run on one nonlinear and one mixed-integer model |

[docs/DIFFERENCES.md](docs/DIFFERENCES.md) lists how the Rust interface differs from Python's and what is
not carried over. [PARITY.toml](PARITY.toml) maps each Python name to its Rust name and to the test that
covers it.

## Cargo features

| Feature | Adds | Dependency |
|---|---|---|
| (none) | everything except the two below | none |
| `remote` | https for remote solves | `ureq` |
| `support` | the support agent client (WebSocket over TLS) | `tungstenite`, `ureq` |

## Examples

```text
cargo run --example hs71
cargo run --example cruise_control
cargo run --example fishing
cargo run --example regression
cargo run --example simulation
cargo run --example integer
cargo run --example spline
cargo run --example gui
cargo run --example chemical
cargo run --example brain_fit
cargo run --example ml_surrogate
cargo run --example solver_extension
cargo run --example mcp_mpc
cargo run --example apm2gekko_hs71
cargo run --example remote --features remote
```

## Tests

```text
cargo test
```

Tests that solve are skipped when no `apm` executable is found; the file comparisons always run. The
expected files in `tests/fixtures` were written by Python GEKKO with the tools in `tools/`
(`python tools/freeze_fixtures.py --solve`, and the other `tools/freeze_*.py`).

## License and acknowledgment

MIT, as GEKKO. The APMonitor executable has its own license.

The idea of a Rust crate for GEKKO was first explored in
[abe-mart/gekko-rust](https://github.com/abe-mart/gekko-rust). This crate is a separate implementation
written against Python GEKKO.
