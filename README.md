# GEKKO

[GEKKO](http://gekko.readthedocs.io/en/latest/) is a Python package for [machine learning and optimization](https://apmonitor.com/gekko), specializing in time series and differential algebraic equations (DAE) systems. GEKKO provides a user-friendly interface to the [APMonitor optimization suite](http://apmonitor.com/wiki/). It is coupled with large-scale solvers for linear, quadratic, nonlinear, and mixed integer programming (LP, QP, NLP, MILP, MINLP). Modes of operation include parameter regression, dynamic data reconciliation, real-time optimization, dynamic simulation, and nonlinear predictive control.

![Gekko Logo](/gekko.png)

### Installation

A pip package is available:

```sh
pip install gekko
```

The [most recent version is listed on PyPi](https://pypi.org/project/gekko/). You can upgrade from the command line with the upgrade flag:

```sh
pip install --upgrade gekko
```

GEKKO runs in remote mode (solved on high performance server) or on a local CPU when option ```remote=False``` such as ```m=GEKKO(remote=False)```. The pip package includes the APMonitor executable for Windows (apm_rust.exe), Linux (apm_rust), MacOS on Intel and Apple silicon (apm_rust_mac), and Linux ARM processors such as a Raspberry Pi (apm_rust_arm and apm_rust_aarch64). One executable runs all solvers. The earlier executables (apm.exe, apm, apm_mac, apm_arm and apm_aarch64) are no longer distributed. Gekko can be used with remote server access (default option) for all operating systems.

### Solvers

| `m.options.SOLVER` | Solver | Problem types |
|---|---|---|
| 1 | APOPT | LP, QP, NLP, MILP, MINLP |
| 2 | BPOPT | LP, QP, NLP. MILP and MINLP in steady state with `remote=False` |
| 3 | CPOPT (default, beta, `remote=False` only) | LP, QP, NLP, MILP, MIQP, MINLP |
| 4 | EOPT (`remote=False` only) | LP, QP, NLP, MILP, MIQP, MINLP |
| 5 | IPOPT | LP, QP, NLP |

The numbers changed in Gekko 2.0.0. Earlier versions used 3 for IPOPT and 4 for CPOPT, and IPOPT was the default. A script that sets `m.options.SOLVER=3` to select IPOPT now needs `m.options.SOLVER=5` or `m.options.SOLVER='IPOPT'`. A remote solve (`m=GEKKO()`) uses IPOPT until a solver is selected, because CPOPT and EOPT run only with `remote=False`.

### EOPT for embedded systems

EOPT is an optional engine that solves the model inside the Python process, without the APMonitor executable or model files:

```python
m = GEKKO(remote=False)
# ... model ...
m.options.SOLVER = 4   # or m.options.SOLVER_EXTENSION = "EOPT"
m.solve()
```

EOPT is based on [GEKKO-RS](https://github.com/abe-mart/gekko-rust), created by [Abe Martin](https://github.com/abe-mart), one of the original authors of GEKKO. EOPT classifies a model as LP, MILP, QP, MIQP, NLP or MINLP and selects a routine for that class. Inspect `m.model_class`, `m.solver_engine` and `m._eopt_result.termination` after solving. A local solution or an incumbent at a search limit may be suboptimal. The APMonitor executables remain the default. See the [documentation](https://gekko.readthedocs.io/en/latest/solver_extension.html) for the platforms and limitations.

## What does GEKKO do?

GEKKO is optimization software for machine learning and optimization of mixed-integer and differential algebraic equations. It is coupled with large-scale solvers for linear, quadratic, nonlinear, and mixed integer programming (LP, QP, NLP, MILP, MINLP). Modes of operation include data reconciliation, real-time optimization, dynamic simulation, and nonlinear predictive control. The client or server is freely available with interfaces in MATLAB, Python, or from a web browser.

GEKKO is a high-level abstraction of mathematical optimization problems. Values in the models are defined by Constants, Parameters, and Variables. The values are related to each other by Intermediates or Equations. Objective functions are defined to maximize or minimize certain values. Objects are built-in collections of values (constants, parameters, and variables) and relationships (intermediates, equations, and objective functions). Objects can build upon other objects with object-oriented relationships.

The APMonitor executable on the back-end compiles a model to byte-code and performs model reduction based on analysis of the sparsity structure (incidence of variables in equations or objective function) of the model. For differential and algebraic equation systems, orthogonal collocation on finite elements is used to transcribe the problem into a purely algebraic system of equations. APMonitor has several modes of operation, adjustable with the imode parameter. The core of all modes is the nonlinear model. Each mode interacts with the nonlinear model to receive or provide information. The 9 modes of operation are:

1. Steady-state simulation (SS)
2. Model parameter update (MPU)
3. Real-time optimization (RTO)
4. Dynamic simulation (SIM)
5. Moving horizon estimation (EST)
6. Nonlinear control / dynamic optimization (CTL)
7. Sequential dynamic simulation (SQS)
8. Sequential dynamic estimation (SQE)
9. Sequential dynamic optimization (SQO)

Modes 1-3 are steady state modes with all derivatives set equal to zero. Modes 4-6 are dynamic modes where the differential equations define how the variables change with time. Modes 7-9 are the same as 4-6 except the solution is performed with a sequential versus a simultaneous approach. Each mode for simulation, estimation, and optimization has a steady state and dynamic option.

APMonitor provides the following to a Nonlinear Programming Solver (APOPT, BPOPT, IPOPT, CPOPT) in sparse form:

* Variables with default values and constraints
* Objective function
* Equations
* Evaluation of equation residuals
* Sparsity structure
* Gradients (1st derivatives)
* Gradient of the equations
* Gradient of the objective function
* Hessian of the Lagrangian (2nd derivatives)
* 2nd Derivative of the equations
* 2nd Derivative of the objective function

Once the solution is complete, APMonitor writes the results in results.csv that is loaded back into the python variables by GEKKO

When the system of equations does not converge, APMonitor produces a convergence report in ‘infeasibilities.txt’. There are other levels of debugging that help expose the steps that APMonitor is taking to analyze or solve the problem. Setting APM.diaglevel to higher levels (0-10) gives more output to the user. Setting APM.coldstart to 2 decomposes the problem into irreducible sets of variables and equations to identify infeasible equations or properly initialize a model.

## Related Implementations

* [gekko-matlab](gekko-matlab): a MATLAB interface that writes APMonitor models and runs the same `apm` executable as the Python package, without Python.
* [gekko-rust](gekko-rust): a Rust crate with the modeling features of the Python package. It writes APMonitor models and runs the same `apm` executable, without Python.
* [abe-mart/gekko-rust](https://github.com/abe-mart/gekko-rust): GEKKO-RS by Abe Martin, the basis of EOPT: the Gekko Python front-end with a Rust backend implementation. The compiled engine is included in the Python package as `gekko.gk_eopt`.

## Open-Source Modeling

[Open-source modeling languages](https://apm.byu.edu/prism/index.php/Projects/OpenSourceModeling) are essential tools for data analysis and scientific computing. Gekko is a mathematical programming language for optimization problems with physics-based and data-driven models. The importance of a collaborative development effort in open-source modeling languages cannot be overstated. Collaboration allows developers to pool their resources and knowledge, leading to faster and more robust development. Additionally, collaboration fosters a culture of sharing and support, helping to ensure the longevity and continued improvement of these essential tools. Below are [select references to the Gekko Optimization Suite](https://apmonitor.com/wiki/index.php/Main/APMonitorReferences).

> Gunnell, L., Nicholson, B., Hedengren, J.D., [Equation-based and data-driven modeling: Open-source software current state and future directions](https://www.sciencedirect.com/science/article/abs/pii/S0098135414001306), Computers & Chemical Engineering, 2024, 108521, ISSN 0098-1354, DOI: 10.1016/j.compchemeng.2023.108521. [Preprint](https://apm.byu.edu/prism/uploads/Members/2023_Open_Source_Modeling.pdf)

> Hedengren, J. D. and Asgharzadeh Shishavan, R., Powell, K.M., and Edgar, T.F., [Nonlinear Modeling, Estimation and Predictive Control in APMonitor](https://www.sciencedirect.com/science/article/pii/S0098135414001306), Computers and Chemical Engineering, Volume 70, pg. 133–148, 2014, doi: 10.1016/j.compchemeng.2014.04.013. [Preprint](https://apmonitor.com/wiki/uploads/Main/APMonitor_2014.pdf)

> Beal, L.D.R., Hill, D., Martin, R.A., and Hedengren, J. D., [GEKKO Optimization Suite](https://www.mdpi.com/2227-9717/6/8/106), Processes, Volume 6, Number 8, 2018, doi: 10.3390/pr6080106. [Article (Open Access)](https://www.mdpi.com/2227-9717/6/8/106)

[![Star History Chart](https://star-history.dera.page/svg?repos=BYU-PRISM/GEKKO&type=Date)](https://star-history.dera.page/#BYU-PRISM/GEKKO&Date)

