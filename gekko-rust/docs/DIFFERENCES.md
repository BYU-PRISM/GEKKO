# Differences from Python GEKKO

`gekko-rust` writes the same APMonitor files as Python GEKKO and reads the same solution files. This page
lists what a user who knows the Python package has to do differently, and the places where the two do not
behave the same.

## Writing a model

| Python | Rust | Note |
|---|---|---|
| `m = GEKKO(remote=False)` | `let mut m = Gekko::new();` | Local is the default in Rust. Remote: `Gekko::builder().remote(true).build()?` |
| `GEKKO(name='tank', server=url)` | `Gekko::named("tank")`, `Gekko::builder().name("tank").server(url).build()?` | |
| `x = m.Var(1, lb=0, ub=5, integer=True, name='x')` | `let x = m.var(Init::value(1).lb(0).ub(5).integer().named("x"));` | `m.var(())` for no initial value, `m.var(2.5)` for a value only |
| `m.Var(fixed_initial=False)` | `Init::value(..).free_initial()` | |
| `m.Equation(x + y == 3)` | `m.equation((x + y).eq(3));` | Relations are methods: `.eq() .le() .ge() .lt() .gt()`. Rust's `==` cannot return an equation. |
| `m.Equation(x**2 <= 4)` | `m.equation(x.pow(2).le(4));` | |
| `m.sin(x)`, `m.exp(x)`, `m.abs(x)` ... | `x.sin()`, `x.exp()`, `x.abs()` ... | Functions are methods of every expression (`Operand` trait). `m.sigmoid(x)` is `x.sigmoid()`. |
| `2 * x`, `1 / x` | `2 * x`, `1.0 / x` | A number on the left must be an `f64` or an `i32` literal. On the right any number type works. |
| `x.dt()` | `x.dt()` | |
| `x.value`, `x.value[3]` | `m[x].value`, `m[x].value[3]` | Values live in the model. Handles (`Var`, `Param`, ...) are `Copy`. |
| `x.value = [1, 2, 3]` | `m[x].value.set(vec![1.0, 2.0, 3.0]);` | One element: `m[x].value.set_at(i, v)` |
| `u.STATUS = 1`, `y.SP = 40` | `m[u].status = Some(1);`, `m[y].sp = Some(40.0);` | Options are typed. `None` means "not sent", as an unset option in Python. |
| `x.LOWER = 0`, `x.UPPER = 5` | `m[x].lower = Some(0.into());`, `m[x].upper = Some(5.into());` | |
| `m.options.IMODE = 6` | `m.options.imode = 6;` | |
| `m.options.SOLVER = 1` or `'APOPT'` | `m.options.solver = Solver::Apopt;` | `Solver::from_number(1)?` and `Solver::from_name("apopt")?` return Python's error text for a solver that does not exist |
| `m.time = np.linspace(0, 1, 11)` | `m.set_time(linspace(0.0, 1.0, 11));` | `linspace` gives the same numbers as NumPy |
| `m.Array(m.Var, 4, lb=0)` | `m.array(4, \|m\| m.var(Init::new().lb(0)))` | `m.array2(rows, columns, ..)` for two dimensions |
| `m.Intermediate(x * 2, name='i')` | `m.intermediate(x * 2)`, `m.intermediate_named("i", x * 2)` | |
| `m.Obj(e)`, `m.Minimize(e)`, `m.Maximize(e)` | `m.obj(e)`, `m.minimize(e)`, `m.maximize(e)` | |
| `m.Connection(a, b, pos1=1, pos2='end')` | `m.connection(Connection::new(a).to(b).pos1(1).pos2(Pos::End))?` | |
| `m.fix(x, val=2, pos=3)`, `m.free(x)` | `m.fix(x, Some(2.into()), Some(Pos::At(3)))?`, `m.free(x, None)?` | also `fix_initial`, `fix_final`, `free_initial`, `free_final` |
| `y.MEAS = 2.6` / `y.meas(2.6)` | `m.meas(y, 2.6)?` | |
| `m.solve(disp=False)` | `m.solve(Disp::Off)?;` | `m.solve(SolveArgs { disp: false, debug: 0 })?` for a debug level |
| exceptions | `Result<_, GekkoError>` | The message text is Python's |
| `sum(list)` / `m.sum(list)` | `list.iter().sum::<Expr>()` / `m.sum(list)` | `m.sum` always builds the APMonitor `sum` object; the iterator sum writes one inline expression |
| `m.cov(x, y, ddof, name)` / `m.cov([x1, x2])` | `m.cov(x, y, ddof, name)?` / `m.cov_matrix(rows, ddof, name)?` | |
| `m.arx(p)`, `m.state_space(A, B, C, D, E, discrete, dense)`, `m.axb(..)`, `m.qobj(..)`, `m.bspline(..)` | `m.arx(&ArxModel {..})?`, `m.state_space(&StateSpace::new(a, b, c).d(d))?`, `m.axb(&Axb::dense(a, b))?`, `m.qobj(&Qobj::dense(b, a))?`, `m.bspline(x, y, z, &Bspline::data(xd, yd, zd))?` | Keyword arguments became small builder types |
| `m.sysid(t, u, y, na, nb, nk, shift, scale, diaglevel, pred, objf)` | `m.sysid(&t, &u, &y, &SysidOptions { na: 2, ..Default::default() })?` | Returns `Sysid { ypred, model, gain }` |
| `m.GUI()`, `m.solve(GUI=True)` | `m.gui(GuiOptions::default())?` or `Gui::open(&m, ..)?`, then `gui.update(&m)?` after each later solve | See "GUI" below |
| `m.open_folder()` | `m.open_folder()?` | |
| `m.cleanup()` | `m.cleanup();` | Files are kept until `cleanup()`, as in Python. `m.remove_files_on_drop(true)` removes them when the model goes out of scope. |
| `m.get_names()` | none | It reads the names of the script's variables, which a compiled program does not have. Use `Init::named(..)`. |
| `x.value = expression` (symbolic initial value) | none | Give a number. |

## Files

* The model file, the data file, the info file, the solver option files and the files of the objects are
  byte-identical to Python's for the same model. This is tested against files frozen from Python
  (`tests/fixtures`, made by `tools/freeze_fixtures.py`).
* The fixtures are from Python GEKKO 2.0.0 with IPOPT (`SOLVER=5`), which was the default solver when the
  tests were written. `tools/frozen_solver.py` selects it for the tools and the tests select it with
  `with_solver(Solver::Ipopt)`.
* The distributed executable keeps nothing between solves. A repeated steady-state solve writes the values
  that did not change into the model file again, and a repeated regression (`IMODE=2`) writes the data that
  did not change into the data file again, as Python does. Python also restores estimator and simulation
  state after `clear_data()`. The crate does not: set the values again after `clear_data()`.
* A model with a feature that the distributed executable does not have gives the error
  `@error: Solution Not Found` with the name of the feature, as in Python. This applies to most flowsheet
  objects and many properties of `chemical`. A remote model solves them.
* Files are written with `\n` line endings on every platform. Python on Windows writes `\r\n`. APMonitor
  reads both.
* `measurements.dbs` is identical except for three lines on the first solve. Options are typed in Rust, so
  `APM.CTRL_TIME`, `APM.PRED_HOR` and `APM.FILTER` are written as `60.0`, `1` and `1.0` where Python's
  defaults print `60`, `1.0` and `1`. The numbers are the same.
* An option with a fractional type is always written as a float: `m[y].fstatus = Some(1.0)` writes
  `y.FSTATUS = 1.0`. Python writes what the user typed (`1` or `1.0`).

## Solving

* The `apm` executable is not part of the crate. It is looked for in this order: the path given with
  `m.set_apm_exe(..)`, the environment variable `GEKKO_APM_EXE` (a Rust version of `apm`), `APM_EXE`, the folder
  `gekko/bin` of a checkout of the GEKKO repository, the `bin` folder of an installed Python GEKKO, `PATH`.
* The time limit (`m.options.max_time`) stops the `apm` process and its children at every debug level and
  returns `GekkoError::Timeout`.
* With `Disp::On` the output of `apm` is shown as it is produced. It is also kept in `m.output()`.
* Warnings that Python prints are also collected in `m.warnings()`.
* Stale `results.json`, `options.json` and `results.csv` are removed before each solve, so a failed solve
  never leaves an earlier solution in the model.
* `m.write_files()` writes the input files without solving and `m.run(..)` solves what is in the folder;
  `m.solve(..)` is the two together.
* The solver numbers are those of Python GEKKO 2.0.0 (3 is CPOPT, 5 is IPOPT). Number 4, EOPT, is not
  part of the crate and `Solver::from_number(4)` returns an error. A remote model starts with
  `Solver::Ipopt`. In Python `m.options.SOLVER` stays 3 and the server solves with IPOPT.
* CPOPT (`Solver::Cpopt`, solver 3) needs a local model. One executable (`apm_rust*`) runs all solvers,
  as in Python.

## Remote solves

* `http://` server addresses work in every build. `https://` (the public server) needs the cargo feature
  `remote`, which adds the dependency `ureq`.
* The application on the server is cleared (`clear all`) at the first solve of a model, not when the model
  is created.
* The requests sent are the ones Python sends (tested against a stand-in server).

## GUI

* `Gui` serves the same `/data`, `/get_options` and `/poll` JSON as Python's Flask server, without Flask
  (tested against output recorded from Python).
* The browser front end is the one that ships with Python GEKKO (`gekko/static`). It is not part of the
  crate: it is found in a checkout of the GEKKO repository, in an installed Python GEKKO, or where
  `GEKKO_GUI_STATIC` points.
* Items are shown under the names they have in the model files. Python shows the names of the script's
  variables. Name the items with `Init::named(..)`.
* Python ends the program when the browser tab is closed. In Rust `gui.wait()` returns at that point.

## Thermodynamics and flowsheets (`gekko::chemical`)

* `Properties` and `Flowsheet` are small structs whose methods take the model as the first argument:
  `c.compound(&mut m, "water")?`, `f.stream(&mut m, false)?`. There are no default arguments, so `fixed`,
  `ni`, `no`, `opt`, `mass` and `stream_level` are always given.
* `c.thermo(&mut m, "mw")` uses 300 K as Python's default does; `c.thermo_at(&mut m, "lvp", t)` takes the
  temperature. The result is a `Thermo` struct (`vp["water"]`, `vp.units`), not a dictionary.
* The fields of the flowsheet objects are `AnyQuantity` handles, because the same field is a parameter in
  one call and a variable in another. They work in expressions, with `m[q].value`, `m.fix`, `m.free` and
  connections. Field names are snake case: `P` is `p`, `T` is `t`, `Qr` is `qr`, `tauI` is `tau_i`.
* Fields that Python leaves as `None` are `Option`.
* `vessel` returns a `VesselObj`. Python returns a `ReactorObj` from `vessel`.
* The `sn=` and `rn=` arguments take an object, a name, or `()` for a new stream or reserve. Python's
  preset `y` objects are the methods `mass_with`, `massflow_with`, `massflows_with`, `molarflows_with`.
* `set_phase` returns a `Phase` (`Solid`, `Liquid`, `Vapor`).
* An unknown property name is not an error before the solve, as in Python. `Properties::property_info`
  tells whether a name is known.
* Not compared by solving, because the executable that ships with GEKKO does not solve them from Python
  either: `flash_column` and `stage` with option 1 (the executable stops with an access violation).
  Their files are compared.

## Solver extensions (`gekko::extension`)

Python solves through the libraries amplpy or Pyomo. Rust has no such libraries, so the two paths run
programs instead:

* `m.options.solver_extension = SolverExtension::Ampl` writes the AMPL model (`<name>.mod`) and a run
  script and runs the `ampl` program.
* `m.options.solver_extension = SolverExtension::Nl` (the place of `PYOMO`) writes an `.nl` file, runs an
  AMPL-interface solver (`ipopt`, `bonmin`, `couenne`, `highs`, `scip`, ...) as `<solver> <name> -AMPL`, and
  reads its `.sol` file. This is what Pyomo does underneath.
* The solver is named with `m.extension.solver = Some("ipopt".into())`. Python uses `m.options.SOLVER` for
  this; in Rust that option is the APMonitor solver. `m.extension.ampl` gives the path of `ampl`, and
  `m.extension.launcher` a program to start the solver through (for example `wsl`).
* `m.generate_ampl_file(path)` and `m.generate_nl_file(path)` write the files without solving.
* The AMPL text is Python's, byte for byte, for the models tested, with these exceptions: `sigmoid` in an
  objective is expanded (Python leaves `sigmd(...)`, which AMPL does not know); a one-element array value is
  written as its number; a statement AMPL cannot read (`erf`, `erfc`, array values) is refused before the
  file is written.
* The AMPL path keeps what Python does, for parity: an FV or MV is a fixed `param` whatever its `STATUS`,
  and `Connection`, `fix` and `free` are dropped.
* The NL path does not: an FV or MV with `STATUS = 1` is a decision variable, a fixed variable has equal
  bounds, a connection is an equality, and function names cannot be confused with variable names because
  the conversion is from the expression tree. It supports the objects `sum`, `abs`, `sign`, `max`, `min`
  and `pwl`.
* The NL path adds all objectives into one minimized objective, and `objfcnval` is that value (APMonitor's
  convention). The AMPL path keeps Python's sum of the objective values as written, so the sign of a
  maximized objective differs between the two.
* `appstatus` and `appinfo` are set as well as `solvestatus` and `objfcnval`.
* Not carried over: `create_amplpy_object` and `create_pyomo_object` (they return objects of those
  libraries) and `OutputRedirector` (the solver's output is in `output.txt` and `m.output()`).
* **Not run against a real solver.** No `ampl` and no AMPL-interface solver was installed where this was
  written. The AMPL text is compared with Python's. The `.nl` writer, the `.sol` reader and both solve
  paths are tested with hand-checked files and stand-in programs only. Tests that use a real solver run
  when one is on `PATH`.

## Neural networks (`gekko::brain`)

* A `Brain` owns its model (`b.m`), as in Python. `Brain::new()`, `Brain::with_model(m)` or
  `Brain::builder().bfgs(false).explicit(false).seed(1).build()?`.
* `b.layer(Layer::new().tanh(3).linear(1))` replaces the keyword arguments of `layer`, and
  `b.learn(&inputs, &outputs, Learn::default())` those of `learn`.
* Data is one row per input or output (`&[Vec<f64>]`).
* Random starting weights and `shake` use a small generator in the crate, not NumPy's. The numbers differ
  from Python's for the same seed. `seed` makes a run repeatable and `set_weights` sets the weights.
* `FSTATUS` of the outputs is written as `0.0` or `1.0` where Python writes `0` or `1`.
* `prepare_learn` and `prepare_think` write the files without solving.
* Convolution and pool layers return the error Python raises: they are not implemented there either.

## Trained machine-learning models (`gekko::ml`)

Python's `ML` module reads trained scikit-learn, Keras and GPflow objects. Rust cannot, so a trained model
is given as plain data:

* Each Python class has a struct (`GekkoGpr`, `GekkoSvr`, `GekkoNnSklearn`, `GekkoNnTf`,
  `GekkoScaledModel`, `GekkoLinearRegression`, `GekkoDecisionTree`, `GekkoRandomForest`,
  `GekkoGradientBooster`, `GekkoLinearTree`, `Delta`, `Bootstrap`, `Conformist`) that is filled in directly
  or read from JSON (`from_json_str`, or `MlModel::from_json_str` for any type). The JSON schema
  (`"format": "gekko-ml", "version": 1`) is described in the module documentation.
* `tools/export_sklearn.py` writes that JSON from a trained model. **It has not been run with
  scikit-learn** (it was not installed where this was written): check the first export of each model type
  against Python GEKKO.
* The model is an argument: `gpr.predict(&mut m, &[x.into()])?`. `predict_std` returns the standard
  deviation where Python's `return_std=True` does.
* The equations written are those `ML.py` writes for the same numbers. This was tested by giving stand-in
  objects with the attributes of the trained models to Python's `ML.py`, not with real trained models.
* Two things `ML.py` does wrongly are kept, so the files match, and a warning is added to `m.warnings()`:
  a product of kernels that contains a sum is flattened into a different kernel
  (`Kernel::is_flattened_exactly` tells), and the scikit-learn activation `logistic` is used as identity.
* The number of inputs is checked. A tree without a split, a Matern kernel with `nu` other than 0.5, 1.5
  or 2.5, and an unknown SVR kernel are errors (Python prints a message and continues).
* `Delta` computes Student's t in the crate (`DeltaArgs::t` overrides it); it was not compared with SciPy.
* `Gekko_GPR.gpflow_to_sklearn` is not carried over: export the scikit-learn model it returns.

## Helpers for agents (`gekko::mcp`)

* The functions that read the files of a run (`parse_dbs_text`, `parse_info_text`,
  `extract_model_sections`, `get_options`, `summarize_results`, `get_degrees_of_freedom`,
  `diagnose_model`, `suggest_tuning_changes`, `list_runs`, ...) return what Python returns: 341 calls
  recorded from Python are replayed in the tests. Two findings of Python are kept as they are: a solved
  model is diagnosed as `missing_results`, and the degrees-of-freedom estimate counts the objective lines
  as equations.
* What a function analyses is a `Source`: `Source::model(&mut m)`, `Source::run(root, id)` or
  `Source::path(root, path)`.
* Python runs a model script inside its own process. A Rust model is a program, so:
  `run_model_program` (the place of `run_python_script`) and `execute_program` (of `execute_script`) start
  an executable or a cargo example and find its models from the `run_directory = <folder>` lines it prints;
  `check_rust_source` (of `check_python_syntax`) runs `cargo check`; `scaffold_model_script` writes Rust
  templates. The templates write the same model files as Python's templates.
* Files are written with LF line endings on every system. The source file in a bundle is `script.rs`.
* `create_model` uses the crate's default server (https); Python's uses `http://byu.apmonitor.com`.

## Reading APMonitor model files (`gekko::apm2gekko`)

* `Gekko::from_apm(path)`, `Gekko::from_apm_text(text)` and `m.load_apm_text(text)` build a model from an
  `.apm` file. Python has no such call: its tool writes a Python script.
  `apm2gekko::to_rust_source(text)` and `convert_apm(path)` write a Rust program, as Python's `convertAPM`
  writes a Python one.
* Every model file that Python GEKKO wrote for the tests of this crate (161 files) is read and written back
  the same to the byte.
* An `.apm` file does not say which parameters are FVs or MVs or which variables are SVs or CVs:
  everything is read as `Param` or `Var`.
* A line that cannot be read as an expression (an unknown function, nesting deeper than 256 levels) is
  kept as its text and named in `m.warnings()`. Connections, Objects and Compounds lines are kept as text.
* `maximize` stays `maximize` (Python negates the first term only). `acos`, `asin` and `atan` are read
  correctly (Python's tool rewrites the `cos(` inside `acos(`).
* Array declarations such as `x[1:3]` are an error.

## Support agent (`gekko::support`, cargo feature `support`)

* `Agent::new().ask("question")?` sends the question and the recent questions and answers to the GEKKO
  support server and returns the answer. `ask_streaming` gives each piece as it arrives.
* **The server's certificate is always checked.** Python tries again with the check turned off when the
  certificate cannot be verified. The crate returns the error.
* `with_context_size(0)` sends no earlier questions. Python sends the whole history in that case.
* As in Python, an answer ends with `[DONE]`, a closed connection or 3 s of silence, because the server
  keeps the connection open. The wait for the start of an answer is at most 120 s. A binary frame and an abnormal close are errors.
* No notebook display.
* The real server was not contacted in the tests: recorded conversations of Python's agent are replayed,
  and the WebSocket client is tested against servers the tests start on this computer.
