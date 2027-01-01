
.. _solver_extension:

.. toctree::
	:maxdepth: 2

Solver Extension
================
    GEKKO includes a limited interface to access more solvers. The solver extension module
    allows for converting the GEKKO model to other mathematical optimization libraries,
    opening up access to more solvers. It currently contains two converters, allowing the
    GEKKO model to be solved through AMPLPY or Pyomo, and :ref:`EOPT <eopt>`,
    an engine that solves the model inside the Python process.

Setup
-----

    To use the solver extension module with AMPLPY or Pyomo:

    -   Set the SOLVER_EXTENSION option to the converter you want to use (either ``AMPLPY`` or ``PYOMO``)

        - ``m.options.SOLVER_EXTENSION = <converter>``
        
    -   Set the SOLVER option to the solver you want to use (eg. ``ipopt``). Note that
        the string specifying the solver may be case sensitive. 

        - ``m.options.SOLVER = <solver>``

    -   The GEKKO model can be declared like normal. The results from the solve are placed 
        back into the GEKKO model variables.


Solver Options
^^^^^^^^^^^^^^

    Solver options are specified within m.solver_options as normal::

        # Use options relevant to the solver you are using.
        m.solver_options = ['max_iter 10', \
                            'tol 0.01', \
                            'outlev 1' \
                            # etc...
                            ]

AMPLPY
------

    The solver extension module supports converting to AMPL syntax, allowing access to various 
    supported solvers by making use of the AMPLPY library. Alternatively, a .mod file (AMPL model 
    file) can be output and solved by uploading to `NEOS <https://neos-server.org>`_.

    The base version of AMPL limits a model to 500 variables and 500 constraints (300 for
    nonlinear problems, and fewer for certain solvers). AMPL offers a free Community Edition
    license with no limitations on variables or constraints. Licensing and more details can
    be obtained from the `AMPL website <https://ampl.com>`_.

    The converter between the GEKKO model and AMPLPY is limited and does not support
    the full range of model building functions and options available in GEKKO. However,
    basic model building functions such as (but not limited to) variables, parameters, 
    constants, intermediates, constraints, and objectives are supported by the converter.
    Functions relating to dynamic optimization (time, derivatives, etc) are not supported
    by AMPLPY and cannot be used in the converter.

Setup
^^^^^

    The solver extension module requires AMPLPY to solve within GEKKO::

        $ pip install amplpy

    Solvers are installed through amplpy.modules. See https://dev.ampl.com/ampl/python/modules.html::

        $ python -m amplpy.modules install <solver>


AMPLPY Example
^^^^^^^^^^^^^^

    Example use of the solver extension module with the AMPLPY converter is shown below::

        from gekko import GEKKO
        m = GEKKO(remote=False)  # remote=True not supported
        x = m.Var()
        y = m.Var()
        m.Equations([3*x+2*y==1, x+2*y==0])
        # enable solver extension and use AMPLPY converter
        m.options.SOLVER_EXTENSION = "AMPLPY"
        m.options.SOLVER = "bonmin"  # use BONMIN solver
        m.solve()    # solve
        print(x.value,y.value)


Additional AMPLPY converter methods
^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

    The AMPLPY converter provides some utility methods to the GEKKO model object:

.. py:classmethod:: m.create_amplpy_object()

    Returns an amplpy model object::

        ampl = m.create_amplpy_object()
        # do some stuff with the amplpy object
        #...

    For more information view the `amplpy documentation <https://amplpy.readthedocs.io/>`_.


.. py:classmethod:: m.generate_ampl_file(filename="model.mod")

    Generates an ampl model (.mod) file in the current directory or as specified by ``filename``::

        m.generate_ampl_file()


Pyomo
-----

    The solver extension module supports converting to `Pyomo <https://www.pyomo.org/>`_, a python library
    for mathematical optimization. Pyomo supports a variety of solvers, including an interface with ASL 
    (AMPL Solver Library). One of the primary advantages of Pyomo is that it is entirely open source (BSD license), 
    and therefore has no constraints on model size and is free for commercial use.

    The converter to Pyomo supports the basic GEKKO model building functions such as variables, parameters,
    constants, intermediates, constraints, and objectives. In its current state, it does not support 
    dynamic optimization (time, derivatives, etc). However, this has the potential to be
    implemented in the future through use of Pyomo DAE (Differential Algebraic Equations) module.

Setup
^^^^^

    The solver extension module requires Pyomo to solve within GEKKO::

        $ pip install Pyomo

    Solvers should be installed by either compiling them from source or obtaining the relevant binaries.
    The location of the executable should then be added to PATH in order for Pyomo to recognise the solver.

    You can check if the solver has been installed correctly by running a version check, ie. ``<solver> -v``.


Pyomo Example
^^^^^^^^^^^^^

    Example use of the solver extension module with the Pyomo converter is shown below::

        from gekko import GEKKO
        m = GEKKO(remote=False)  # remote=True not supported
        x = m.Var()
        y = m.Var()
        m.Equations([3*x+2*y==1, x+2*y==0])
        # enable solver extension and use Pyomo converter
        m.options.SOLVER_EXTENSION = "PYOMO"
        m.options.SOLVER = "cbc"  # use CBC solver
        m.solve()    # solve
        print(x.value,y.value)


Additional Pyomo converter methods
^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

    The Pyomo converter provides some utility methods to the GEKKO model object:

.. py:classmethod:: m.create_pyomo_object()

    Returns an pyomo ConcreteModel object::

        pyomo_model = m.create_pyomo_object()
        # do some stuff with the pyomo ConcreteModel
        #...

    For more information view the `Pyomo documentation <https://pyomo.readthedocs.io/en/stable/>`_.


.. _eopt:

EOPT for Embedded Systems
-------------------------

    EOPT solves a GEKKO model inside the Python process. It does not start the
    APMonitor executable, write model files or contact a server. This suits embedded systems
    where a separate executable is not available or where process start-up is too slow for
    the control cycle. It is an option: the APMonitor executable remains part of
    GEKKO and is the default.

    EOPT is based on `GEKKO-RS <https://github.com/abe-mart/gekko-rust>`_, created by
    `Abe Martin <https://github.com/abe-mart>`_, one of the original authors of the GEKKO
    Optimization Suite. GEKKO combines its modeling and differentiation code
    with CPOPT numerical routines linked into the same library.

    The compiler examines the objective, constraints and integer declarations
    after substituting fixed data. Steady-state optimization uses these methods:

    * Affine objectives and rows give LP or MILP. The methods include sparse
      revised simplex and branch and cut.
    * A quadratic objective with affine rows gives QP or MIQP. Convex models use
      quadratic solvers with integer branching when needed. Indefinite models
      can use local nonlinear methods. Small QPs may use deterministic restarts.
    * Other nonlinearities, including quadratic constraints, give NLP or MINLP.
      The methods include sparse interior point, nonlinear branch and bound,
      outer approximation and spatial branching.

    Dynamic modes retain the GEKKO-RS transcription and solvers.

Setup
^^^^^

    No package is needed in addition to GEKKO. The compiled engine is included for
    Windows (64-bit), Linux (64-bit), Linux ARM (64-bit and 32-bit) and MacOS (Intel and Apple silicon).
    It needs CPython 3.9 or newer. On other platforms GEKKO can load an
    installed upstream ``gekko_rust`` package. The upstream build may lack the
    embedded CPOPT methods.

EOPT Example
^^^^^^^^^^^^

    Example use of EOPT is shown below::

        from gekko import GEKKO
        m = GEKKO(remote=False)  # remote=True not supported
        x1,x2,x3,x4 = [m.Var(value=v,lb=1,ub=5) for v in (1,5,5,1)]
        m.Equation(x1*x2*x3*x4>=25)
        m.Equation(x1**2+x2**2+x3**2+x4**2==40)
        m.Minimize(x1*x4*(x1+x2+x3)+x3)
        # select EOPT (the same as m.options.SOLVER_EXTENSION = "EOPT")
        m.options.SOLVER = 4
        m.solve(disp=False)    # solve
        print(x1.value,x2.value,x3.value,x4.value)
        print(m.options.OBJFCNVAL)

    Results are written back to the GEKKO variables and options as with any other solve.
    EOPT chooses a method automatically. With ``m.options.SOLVER_EXTENSION = "EOPT"`` it ignores ``m.options.SOLVER``.
    EOPT solves in memory by default. Explicitly set ``m.options.CSV_WRITE = 1``
    to save ``results.csv``, ``results.json`` and ``options.json`` in ``m.path``.
    A value of 2 also saves ``results_all.csv`` and ``results_all.json`` with
    interior collocation points. EOPT evaluates Intermediates only on the public
    time grid, so those columns appear only in the grid files when there are
    interior nodes. With ``DIAGLEVEL >= 2``, EOPT writes ``apm_lam.txt`` when
    the solver supplies constraint multipliers.

    Discrete state-space models require ``NODES = 2`` for dynamic solves and a
    nonsingular descriptor matrix if E is supplied. A steady-state ARX solve
    initializes all input and output lags for the following dynamic solve.
    Later dynamic solves keep the history and move it by ``TIME_SHIFT`` steps.
    Recognized IPOPT options can stay in ``m.solver_options`` when switching
    to EOPT. EOPT ignores those options and checks its own settings.

    The continuous minimizer below is 1.7. The integer minimizer is 2::

        m = GEKKO(remote=False)
        m.options.SOLVER_EXTENSION = "EOPT"
        x = m.Var(value=1, lb=0, ub=3, integer=True)
        m.Minimize((x-1.7)**2)
        m.solve(disp=False)
        print(x.value, m.model_class, m.solver_engine)  # [2.0] MIQP cpopt-miqp
        print(m._eopt_result.termination)

    ``m.model_class`` describes the algebra. ``m.solver_engine`` identifies the routine
    that returned the point. The in-process methods share ``MAX_TIME``. Set a finite
    budget for difficult integer searches. ``MAX_ITER`` limits iterations per
    continuous attempt. With its default value the LP solver uses its own simplex
    pivot limit. Use ``minlp_maximum_iterations`` in ``m.solver_options`` for a
    branch-and-bound node limit. Nondefault search settings may select GEKKO-RS.

    Check ``m._eopt_result.termination`` before using the answer. An ``optimal``
    result met the method's optimality tests. A ``local`` result has no global
    guarantee. A ``feasible_limit`` result is an integer incumbent from an incomplete
    search. Both can have ``APPSTATUS=1``. Set ``minlp_as_nlp 1`` only to request a
    ``relaxed`` solution. Unavailable dual metrics can be NaN and multiplier
    arrays can be empty for integer solves.

Limitations
^^^^^^^^^^^

    - Pre-alpha software. Compare results with the APMonitor executable before the engine
      is used in an application.
    - ``gekko.chemical`` objects and ``GEKKO(remote=True)`` are not supported.
    - Unsupported features raise an error before the solve that names the feature. GEKKO does not
      switch to the APMonitor executable.

    List what the engine cannot solve in a model before a solve::

        from gekko import gk_eopt
        print(gk_eopt.check(m,"solve"))  # empty list when the model is supported

    The `user guide <https://github.com/abe-mart/gekko-rust/blob/main/docs/guide/README.md>`_ of
    GEKKO-RS describes the supported modes, options and differences from APMonitor. Where the
    guide uses the ``gekko_rust`` package, use ``gekko.gk_eopt``.

    The ``gekko-rust`` folder of the GEKKO repository is a different project: a Rust crate for
    writing models in Rust that are solved with the APMonitor executable.
