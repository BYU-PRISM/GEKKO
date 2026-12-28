"""Freeze reference files from Python GEKKO for the gekko-rust tests.

Development tool only. The Rust crate never runs it and the tests do not
need Python: the files it writes are committed under tests/fixtures.

    python tools/freeze_fixtures.py            # write input files only
    python tools/freeze_fixtures.py --solve    # also solve and keep the results

Each fixture is one function that builds a model. The input files that
GEKKO writes for it (.apm, .csv, .info, measurements.dbs, solver option
and object files) are copied to tests/fixtures/<name>/. Line endings are
stored as LF. With --solve the local apm executable is run and
results.json, options.json and expected.json (the values that the Python
variables hold after the solve) are stored as well.

The matching Rust models are in tests/golden.rs. Keep the two in step.
"""
import json
import os
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, REPO)          # use the GEKKO source of this repository

import numpy as np                 # noqa: E402
from gekko import GEKKO            # noqa: E402
import frozen_solver                # noqa: E402,F401  IPOPT unless a model selects a solver

OUT = os.path.join(os.path.dirname(HERE), 'tests', 'fixtures')
FIXTURES = {}


def fixture(solve=True):
    def register(fn):
        FIXTURES[fn.__name__] = (fn, solve)
        return fn
    return register


def empty_folder(folder):
    """Create the folder, or delete what is in it."""
    os.makedirs(folder, exist_ok=True)
    for item in os.listdir(folder):
        path = os.path.join(folder, item)
        if os.path.isdir(path):
            shutil.rmtree(path)
        else:
            os.remove(path)


# ---------------------------------------------------------------- models

@fixture()
def hs71():
    m = GEKKO(remote=False, name='hs71')
    eq = m.Param(value=40)
    x1 = m.Var(value=1, lb=1, ub=5)
    x2 = m.Var(value=5, lb=1, ub=5)
    x3 = m.Var(value=5, lb=1, ub=5)
    x4 = m.Var(value=1, lb=1, ub=5)
    m.Equation(x1 * x2 * x3 * x4 >= 25)
    m.Equation(x1 ** 2 + x2 ** 2 + x3 ** 2 + x4 ** 2 == eq)
    m.Minimize(x1 * x4 * (x1 + x2 + x3) + x3)
    m.options.IMODE = 3
    return m


@fixture(solve=False)
def expressions():
    m = GEKKO(remote=False, name='expressions')
    k = m.Const(2.5, name='k')
    c = m.Const(3)
    p = m.Param(value=1.5, name='Feed Rate')
    q = m.Param()
    x = m.Var(value=0.5, lb=-1, ub=1.0, name='x')
    y = m.Var(name='y')
    z = m.Var(value=2, integer=True)
    w = m.Var(value=1e-6, lb=-1e20, ub=1e16)
    i1 = m.Intermediate(x + y)
    i2 = m.Intermediate(k * x - c / y, name='Ratio 1')
    m.Equation(x + 2 == y - 3.5)
    m.Equation(2 + x <= 4 - y)
    m.Equation(2 * x * 3.0 >= y / 2)
    m.Equation(1 / x + 2.0 / y == x / y)
    m.Equation(x ** 2 + 2 ** y + (-2) ** x + x ** -2 + x ** y == 0)
    m.Equation(-x - (-y) + -(x + y) == abs(x))
    m.Equation(x + (-2) - (-3.5) + y * (-1) == 0)
    m.Equation(m.sin(x) + m.cos(y) + m.tan(x) + m.asin(x) + m.acos(x) + m.atan(x) == 0)
    m.Equation(m.sinh(x) + m.cosh(y) + m.tanh(x) + m.asinh(x) + m.acosh(y) + m.atanh(x) == 0)
    m.Equation(m.exp(x) + m.log(y) + m.log10(y) + m.sqrt(y) + m.abs(x) == 0)
    m.Equation(m.erf(x) + m.erfc(x) + m.sigmoid(x) == i1 + i2)
    m.Equation(x < 5)
    m.Equation(y > -5)
    m.Equation(sum([x, y, z]) == w + q + p)
    m.Equation(1e-6 * x + 1e16 * y + 1.5e-7 * z + 123456789.125 * w + 0.1 * x == 100000.0)
    m.Obj(x ** 2)
    m.Maximize(y)
    m.Raw('! a raw line')
    return m


@fixture()
def mpc():
    m = GEKKO(remote=False, name='mpc')
    m.time = np.linspace(0, 20, 11)
    u = m.MV(value=0.0, lb=0.0, ub=100.0, name='u')
    u.STATUS = 1
    u.DCOST = 0.1
    u.DMAX = 20.0
    y = m.CV(value=0.0, name='y')
    y.STATUS = 1
    y.SP = 40.0
    y.TR_INIT = 1
    y.TAU = 2.0
    d = m.FV(value=0.8, lb=0.1, ub=2.0, name='gain')
    s = m.SV(value=0.0, name='s')
    m.Equation(5 * y.dt() == -y + d * u)
    m.Equation(s == y * 2)
    m.options.IMODE = 6
    m.options.CV_TYPE = 2
    m.options.NODES = 3
    return m


@fixture()
def estimation():
    m = GEKKO(remote=False, name='estimation')
    m.time = [0, 1, 2, 3, 4, 5]
    k = m.FV(value=1.0, lb=0.1, ub=10.0, name='k')
    k.STATUS = 1
    u = m.Param(value=[0, 1, 1, 1, 1, 1], name='u')
    y = m.CV(value=[0.0, 0.33, 0.55, 0.70, 0.80, 0.86], name='y')
    y.FSTATUS = 1.0
    y.MEAS_GAP = 0.01
    m.Equation(2.0 * y.dt() == -y + k * u)
    m.options.IMODE = 5
    m.options.EV_TYPE = 2
    return m


@fixture()
def connections():
    m = GEKKO(remote=False, name='connections')
    m.time = np.linspace(0, 1, 6)
    x = m.Var(value=1.0, name='x')
    y = m.Var(value=2.0, fixed_initial=False, name='y')
    z = m.Var(value=0.0, name='z')
    f = m.FV(value=0.5, name='f')
    f.STATUS = 1
    w = m.Var(value=3.0, name='w')
    u = m.MV(value=0.0, lb=-5.0, ub=5.0, name='u')
    u.STATUS = 1
    m.Equation(x.dt() == -x + u)
    m.Equation(y.dt() == -y + f)
    m.Equation(z.dt() == x - z)
    m.Equation(w.dt() == -w)
    m.fix(z, val=0.25, pos=3)
    m.fix_final(x, 0.5)
    m.free_initial(z)
    m.free_final(w)
    m.free(w, pos=2)
    m.fix_initial(w, 3)
    m.Connection(f, y, pos2='end')
    m.Minimize(u ** 2)
    m.options.IMODE = 6
    return m


@fixture()
def integer():
    m = GEKKO(remote=False, name='integer')
    x1 = m.Var(value=1, lb=1, ub=5)
    x2 = m.Var(value=5, lb=1, ub=5)
    x3 = m.Var(value=5, lb=1, ub=5, integer=True)
    x4 = m.Var(value=1, lb=1, ub=5, integer=True)
    b = m.Param(value=2, integer=True)
    m.Equation(x1 * x2 * x3 * x4 >= 25)
    m.Equation(x1 ** 2 + x2 ** 2 + x3 ** 2 + x4 ** 2 == 40)
    m.Minimize(x1 * x4 * (x1 + x2 + x3) + x3 + b)
    m.options.SOLVER = 1
    m.solver_options = ['minlp_maximum_iterations 500',
                        'minlp_gap_tol 0.01',
                        'nlp_maximum_iterations 50']
    return m


@fixture()
def simulation():
    m = GEKKO(remote=False, name='simulation')
    m.time = np.linspace(0, 5, 11)
    k = m.Param(value=0.3)
    step = np.zeros(11)
    step[4:] = 2.0
    u = m.Param(value=step, name='u')
    y = m.Var(value=5.0, name='y')
    m.Equation(y.dt() == -k * y + u)
    m.options.IMODE = 4
    return m


@fixture()
def logic2():
    m = GEKKO(remote=False, name='logic2')
    p = m.Param(value=-2.0)
    x = m.Var(value=1.5, name='x')
    m.Equation(x == 1.5)
    a = m.abs2(p)
    b = m.abs2(x - 4)
    s = m.sign2(p)
    hi = m.max2(x, 3.0 * p)
    lo = m.min2(x * 2, p)
    y = m.if2(x - 1, 10, 20)
    m.Minimize((a + b + s + hi + lo + y) ** 2)
    return m


@fixture()
def logic3():
    m = GEKKO(remote=False, name='logic3')
    p = m.Param(value=-2.0)
    x = m.Var(value=1.5, name='x')
    m.Equation(x == 1.5)
    a = m.abs3(p)
    b = m.abs3(x - 4)
    s = m.sign3(p)
    hi = m.max3(x, 3.0 * p)
    lo = m.min3(x * 2, p)
    y = m.if3(x - 1, 10, 20)
    pick = m.sos1([2, 5.5, 9])
    m.Equation(pick >= 4)
    m.Minimize(pick)
    m.Minimize((a + b + s + hi + lo + y) ** 2)
    return m


@fixture()
def splines():
    m = GEKKO(remote=False, name='splines')
    xd = [3.0, 1.0, 2.0, 4.0, 5.0]
    yd = [9.0, 1.0, 4.0, 16.0, 25.0]
    x1 = m.Param(value=2.5)
    y1 = m.Var()
    m.pwl(x1, y1, xd, yd)
    x2 = m.Var(value=2.0)
    y2 = m.Var()
    m.cspline(x2, y2, xd, yd, bound_x=True)
    m.Equation(x2 == 3.5)
    xb = [0.0, 1.0, 2.0, 3.0, 4.0]
    yb = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0]
    zb = [[i * i + 0.5 * j for j in yb] for i in xb]
    x3 = m.Param(value=1.5)
    y3 = m.Param(value=2.5)
    z3 = m.Var()
    m.bspline(x3, y3, z3, xb, yb, zb)
    return m


@fixture()
def arx():
    m = GEKKO(remote=False, name='arx')
    m.time = np.linspace(0, 9, 10)
    p = {'a': [[0.7], [0.1]], 'b': [[[0.2, 0.05], [0.1, 0.02]]], 'c': [0.3]}
    y, u = m.arx(p)
    u[0].value = np.ones(10)
    u[1].value = np.ones(10) * 2.0
    step = np.zeros(10)
    step[3:] = 1.0
    w = m.Param(value=step, name='w')
    d = m.Var(value=0.0, name='d')
    m.delay(w, d, 2)
    m.options.IMODE = 4
    return m


@fixture()
def statespace():
    m = GEKKO(remote=False, name='statespace')
    m.time = np.linspace(0, 5, 11)
    A = [[-0.5, 0.0], [0.2, -1.0]]
    B = [[1.0], [0.0]]
    C = [[0.0, 1.0]]
    D = [[0.0]]
    x, y, u = m.state_space(A, B, C, D)
    u[0].value = np.ones(11)
    xd, yd, ud = m.state_space(A, B, C, dense=True)
    ud[0].value = np.ones(11) * 2.0
    m.options.IMODE = 4
    return m


@fixture()
def linear():
    m = GEKKO(remote=False, name='linear')
    A = [[1.0, 2.0], [3.0, 4.0]]
    b = [5.0, 11.0]
    x = m.axb(A, b)
    z = [m.Var(lb=0.0), m.Var(lb=0.0), m.Var(lb=0.0)]
    As = [[1, 1, 2], [1, 3, 2], [1.0, 1.0, 1.0]]
    bs = [[1, 2], [4.0, 3.0]]
    m.axb(As, bs, x=z, etype='<=', sparse=True)
    q = m.qobj([-1.0, -2.0, -3.0], A=[[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]], x=z)
    w = m.qobj([[1, 2], [1.0, 1.0]], A=[[1, 2], [1, 2], [2.0, 2.0]], otype='max', sparse=True)
    m.Equation(w[0] <= 3)
    m.Equation(w[1] <= 2)
    return m


@fixture()
def sums():
    m = GEKKO(remote=False, name='sums')
    m.time = np.linspace(0, 4, 5)
    xs = [m.Var(value=float(i), name='x%d' % i) for i in range(3)]
    for i, xi in enumerate(xs):
        m.Equation(xi.dt() == -xi + i)
    total = m.sum(xs + [xs[0] * 2])
    rate = m.Param(value=[0.0, 1.0, 2.0, 3.0, 4.0], name='rate')
    area = m.integral(rate * 2)
    u = m.MV(value=0.0, lb=-1.0, ub=1.0, name='u')
    u.STATUS = 1
    v = m.Var(value=1.0, name='v')
    m.Equation(v.dt() == u)
    m.periodic(v)
    m.Minimize((v - 2) ** 2)
    m.options.IMODE = 6
    return m


@fixture()
def vsum():
    # sum over the data direction, steady-state with data (IMODE 2)
    m = GEKKO(remote=False, name='vsum')
    x = m.Param(value=[1.0, 2.0, 3.0, 4.0], name='x')
    y = m.Var(name='y')
    m.Equation(y == x * 2)
    total = m.vsum(y)
    m.options.IMODE = 2
    return m


@fixture()
def bspline_knots():
    # a b-spline given by its knots and coefficients
    m = GEKKO(remote=False, name='bspline_knots')
    tx = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]
    ty = [0.0, 0.0, 0.0, 0.0, 2.0, 2.0, 2.0, 2.0]
    c = [0.5 * i + 0.25 * (i % 4) for i in range(16)]
    x = m.Param(value=0.3)
    y = m.Var(value=1.2)
    m.Equation(y == 1.2)
    z = m.Var()
    m.bspline(x, y, z, tx, ty, c, data=False, kx=3, ky=3, sf=0.5)
    return m


@fixture()
def cov():
    m = GEKKO(remote=False, name='cov')
    xs = [m.Param(value=v) for v in [1.0, 2.0, 4.0]]
    ys = [2.0, m.Param(value=3.0), 7]
    c = m.cov(xs, ys)
    C = m.cov([xs, [xs[0] * 2, xs[1] + 1, xs[2]]], ddof=0, name='c')
    return m


# ---------------------------------------- models of the Python e2e tests

@fixture()
def e2e_cruise():
    m = GEKKO(remote=False, name='e2e_cruise')
    m.time = np.linspace(0, 20, 41)
    mass = 500
    b = m.Param(value=50)
    K = m.Param(value=0.8)
    p = m.MV(value=0, lb=0, ub=100)
    v = m.CV(value=0)
    i = m.Intermediate(-v * b)
    m.Equation(mass * v.dt() == i + K * b * p)
    m.options.IMODE = 6
    p.STATUS = 1
    p.DCOST = 0.1
    p.DMAX = 20.0
    v.STATUS = 1
    m.options.CV_TYPE = 2
    v.SP = 40.0
    v.TR_INIT = 1
    v.TAU = 5.0
    return m


@fixture()
def e2e_fishing():
    m = GEKKO(remote=False, name='e2e_fishing')
    m.time = np.linspace(0, 10, 101)
    E = 1
    c = 17.5
    r = 0.71
    k = 80.5
    U_max = 20
    u = m.MV(lb=0, ub=1, value=1)
    u.STATUS = 1
    x = m.Var(value=70)
    m.Equation(x.dt() == r * x * (1 - x / k) - u * U_max)
    J = m.Var(value=0)
    Jf = m.FV()
    Jf.STATUS = 1
    m.Connection(Jf, J, pos2='end')
    m.Equation(J.dt() == (E - c / x) * u * U_max)
    m.Obj(-Jf)
    m.options.IMODE = 6
    m.options.NODES = 3
    m.options.SOLVER = 5
    return m


@fixture()
def e2e_benchmark2():
    m = GEKKO(remote=False, name='e2e_benchmark2')
    nt = 101
    m.time = np.linspace(0, 1, nt)
    u = m.MV(value=9, lb=-4, ub=10)
    u.STATUS = 1
    u.DCOST = 0.0
    t = m.Var(value=0)
    x1 = m.Var(value=0)
    x2 = m.Var(value=-1)
    x3 = m.Var(value=-np.sqrt(5))
    x4 = m.Var(value=0)
    p = np.zeros(nt)
    p[-1] = 1.0
    final = m.Param(value=p)
    m.Equation(t.dt() == 1)
    m.Equation(x1.dt() == x2)
    m.Equation(x2.dt() == -x3 * u + 16 * t - 8)
    m.Equation(x3.dt() == u)
    m.Equation(x4.dt() == x1 ** 2 + x2 ** 2 + 0.0005 * (x2 + 16 * t - 8 - 0.1 * x3 * (u ** 2)) ** 2)
    m.Obj(x4 * final)
    m.options.IMODE = 6
    m.options.NODES = 4
    m.options.MV_TYPE = 1
    m.options.SOLVER = 5
    return m


@fixture()
def e2e_benchmark3():
    m = GEKKO(remote=False, name='e2e_benchmark3')
    nt = 101
    m.time = np.linspace(0, 1, nt)
    x1 = m.Var(value=1)
    x2 = m.Var(value=0)
    u = m.Var(lb=0, ub=5)
    final = np.zeros(nt)
    final[-1] = 1
    final = m.Param(value=final)
    m.Equation(x1.dt() == -(u + 0.5 * u ** 2) * x1)
    m.Equation(x2.dt() == u * x1)
    m.Obj(-final * x2)
    m.options.IMODE = 6
    return m


@fixture()
def e2e_benchmark4():
    m = GEKKO(remote=False, name='e2e_benchmark4')
    nt = 101
    m.time = np.linspace(0, 1, nt)
    x1 = m.Var(value=1)
    x2 = m.Var(value=0)
    T = m.Var(value=380, lb=298, ub=398)
    final = np.zeros(nt)
    final[-1] = 1
    final = m.Param(value=final)
    k1 = m.Intermediate(4000 * m.exp(-2500 / T))
    k2 = m.Intermediate(6.2e5 * m.exp(-5000 / T))
    m.Equation(x1.dt() == -k1 * x1 ** 2)
    m.Equation(x2.dt() == k1 * x1 ** 2 - k2 * x2)
    m.Obj(final * x2)
    m.options.IMODE = 6
    return m


# ------------------------------------------------- models solved in cycles
#
# A cycle fixture returns the model and a list of steps. Each step changes
# the model, then the model is solved. The input files of every cycle are
# stored in tests/fixtures/<name>/cycle<N>/ as they were when apm started.

CYCLES = {}


def cycles(fn):
    CYCLES[fn.__name__] = fn
    return fn


@cycles
def cycle():
    m = GEKKO(remote=False, name='cycle')
    m.time = np.linspace(0, 10, 6)
    u = m.MV(value=1.0, lb=0.0, ub=10.0, name='u')
    u.STATUS = 1
    u.DCOST = 0.05
    y = m.CV(value=2.0, name='y')
    y.STATUS = 1
    y.SP = 5.0
    y.FSTATUS = 1.0
    k = m.FV(value=1.5, name='k')
    k.FSTATUS = 1.0
    d = m.Param(value=0.0, name='d')
    m.Equation(3 * y.dt() == -y + k * u + d)
    m.options.IMODE = 6
    m.options.CV_TYPE = 2

    def first():
        pass

    def measure():
        y.MEAS = 2.4
        k.MEAS = 1.6
        y.SP = 6.0

    def edit_values():
        u.value[2] = 3.0
        u.value[4] = 3.5
        d.value = np.ones(6) * 0.25
        y.meas(2.6)

    def nothing_changed():
        pass

    def scalar_again():
        d.value = 0.5
        m.options.TIME_SHIFT = 0

    return m, [first, measure, edit_values, nothing_changed, scalar_again], [u, y, k, d]


@cycles
def regression():
    # steady-state estimation with data (IMODE 2)
    m = GEKKO(remote=False, name='regression')
    xm = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0]
    ym = [0.1, 0.9, 2.2, 2.8, 4.1, 5.2]
    a = m.FV(value=0.5, lb=-10.0, ub=10.0, name='a')
    a.STATUS = 1
    b = m.FV(value=0.0, name='b')
    b.STATUS = 1
    x = m.Param(value=xm, name='x')
    y = m.CV(value=ym, name='y')
    y.FSTATUS = 1.0
    m.Equation(y == a * x + b)
    m.options.IMODE = 2
    m.options.EV_TYPE = 2

    def first():
        pass

    def new_data():
        y.value = [0.2, 1.1, 2.0, 3.1, 3.9, 4.9]

    return m, [first, new_data], [a, b, x, y]


@cycles
def e2e_hiv():
    # e2e/hw_HIV_test.py: simulate, then fit five parameters to data
    lkr = [3, np.log10(0.1), np.log10(2e-7), np.log10(0.5), np.log10(5), np.log10(100)]
    m = GEKKO(remote=False, name='e2e_hiv')
    m.time = np.linspace(0, 15, 61)
    lg10_kr = [m.FV(value=lkr[i]) for i in range(6)]
    kr = [m.Var() for i in range(6)]
    H = m.Var(value=1e6)
    I = m.Var(value=0)
    V = m.Var(value=1e2)
    LV = m.CV(value=2)
    m.Equations([10 ** lg10_kr[i] == kr[i] for i in range(6)])
    m.Equations([H.dt() == kr[0] - kr[1] * H - kr[2] * H * V,
                 I.dt() == kr[2] * H * V - kr[3] * I,
                 V.dt() == -kr[2] * H * V - kr[4] * V + kr[5] * I,
                 LV == m.log10(V)])
    m.options.IMODE = 5
    m.options.TIME_SHIFT = 0
    m.options.EV_TYPE = 2
    m.options.COLDSTART = 2
    m.options.SOLVER = 1
    m.options.MAX_ITER = 1000
    m.options.NODES = 2

    def simulate():
        pass

    def fit():
        for i in range(5):
            lg10_kr[i].STATUS = 1
            lg10_kr[i].DMAX = 2.0
            lg10_kr[i].LOWER = -10
            lg10_kr[i].UPPER = 10
        data = np.genfromtxt(os.path.join(HERE, '..', 'tests', 'data', 'hiv_data.csv'), delimiter=',')
        LV.FSTATUS = 1.0
        LV.STATUS = 1
        LV.value = data[:, 1]

    return m, [simulate, fit], lg10_kr + [H, I, V, LV]


def freeze_cycles(name, build, do_solve):
    gk = sys.modules['gekko.gekko']
    folder = os.path.join(OUT, name)
    empty_folder(folder)
    m, steps, watch = build()
    state = {'n': 0}
    real_popen = gk.subprocess.Popen

    def snapshot():
        dest = os.path.join(folder, 'cycle%d' % state['n'])
        os.makedirs(dest)
        for item in sorted(os.listdir(m._path)):
            keep = (item.endswith(('.apm', '.csv', '.info', '.opt'))
                    or item == 'measurements.dbs' or '.' not in item)
            if not keep or item == 'results.csv':
                continue
            with open(os.path.join(m._path, item), 'rb') as f:
                data = f.read().replace(b'\r\n', b'\n')
            with open(os.path.join(dest, item), 'wb') as f:
                f.write(data)
        return dest

    def popen(*args, **kwargs):
        snapshot()
        return real_popen(*args, **kwargs)

    expected = []
    for step in steps:
        state['n'] += 1
        step()
        if do_solve:
            gk.subprocess.Popen = popen
            try:
                m.solve(disp=False)
            finally:
                gk.subprocess.Popen = real_popen
            expected.append({v.name: [float(x) for x in np.array(v.value, dtype=float).flatten()]
                             for v in watch})
        else:
            m._build_model()
            m._write_csv()
            m._generate_dbs_file()
            m._write_solver_options()
            m._write_info()
            snapshot()
    if do_solve:
        with open(os.path.join(folder, 'expected.json'), 'w', newline='\n') as f:
            json.dump(expected, f, indent=1)
            f.write('\n')
    m.cleanup()
    return sorted(os.listdir(folder))


# ------------------------------------------------------- data-only fixtures

def sysid_data():
    """Inputs and results of m.sysid for several settings."""
    rng = np.random.RandomState(7)
    n = 60
    t = np.linspace(0, 59, n)
    u = np.zeros((n, 2))
    u[5:, 0] = 1.0
    u[20:, 0] = 3.0
    u[35:, 0] = 0.5
    u[10:, 1] = 2.0
    u[40:, 1] = -1.0
    y = np.zeros((n, 2))
    for k in range(1, n):
        y[k, 0] = 0.8 * y[k - 1, 0] + 0.3 * u[k - 1, 0] + 0.1 * u[k - 1, 1] + 0.2
        y[k, 1] = 0.6 * y[k - 1, 1] + 0.05 * u[k - 1, 0] + 0.5 * u[k - 1, 1] - 0.1
    y = y + 0.01 * rng.randn(n, 2)
    cases = []
    settings = [
        dict(na=1, nb=1, pred='meas'),
        dict(na=2, nb=2, pred='meas', shift='init'),
        dict(na=2, nb=1, nk=1, pred='meas', shift='mean', scale=False),
        dict(na=1, nb=2, pred='meas', shift='none'),
        dict(na=1, nb=1, pred='model'),
        dict(na=2, nb=2, pred='model', shift='init'),
    ]
    for kw in settings:
        m = GEKKO(remote=False)
        ypred, p, K = m.sysid(t, u, y, **kw)
        m.cleanup()
        cases.append({
            'settings': kw,
            'ypred': np.array(ypred).tolist(),
            'a': np.array(p['a']).tolist(),
            'b': np.array(p['b']).tolist(),
            'c': np.array(p['c']).tolist(),
            'K': np.array(K).tolist(),
        })
    folder = os.path.join(OUT, 'sysid')
    empty_folder(folder)
    with open(os.path.join(folder, 'data.json'), 'w', newline='\n') as f:
        json.dump({'t': t.tolist(), 'u': u.tolist(), 'y': y.tolist(), 'cases': cases}, f)
        f.write('\n')
    return ['data.json']


DATA = {'sysid': sysid_data}


# ---------------------------------------------------------------- driver

def freeze(name, build, do_solve):
    m = build()
    folder = os.path.join(OUT, name)
    empty_folder(folder)
    m._build_model()
    m._write_csv()
    m._generate_dbs_file()
    m._write_solver_options()
    m._write_info()
    for item in sorted(os.listdir(m._path)):
        with open(os.path.join(m._path, item), 'rb') as f:
            data = f.read().replace(b'\r\n', b'\n')
        with open(os.path.join(folder, item), 'wb') as f:
            f.write(data)
    if do_solve:
        # a second model: the writers above changed value states of the first
        m.cleanup()
        m = build()
        m.solve(disp=False)
        for item in ('results.json', 'options.json'):
            with open(os.path.join(m._path, item), 'rb') as f:
                data = f.read().replace(b'\r\n', b'\n')
            with open(os.path.join(folder, item), 'wb') as f:
                f.write(data)
        expected = {
            'variables': {v.name: [float(x) for x in np.array(v.value, dtype=float).flatten()]
                          for v in m._variables},
            'parameters': {p.name: [float(x) for x in np.array(p.value, dtype=float).flatten()]
                           for p in m._parameters},
            'intermediates': {i.name: [float(x) for x in np.array(i.value, dtype=float).flatten()]
                              for i in m._intermediates},
            'objfcnval': m.options.OBJFCNVAL,
            'appstatus': m.options.APPSTATUS,
        }
        with open(os.path.join(folder, 'expected.json'), 'w', newline='\n') as f:
            json.dump(expected, f, indent=1)
            f.write('\n')
    m.cleanup()
    return sorted(os.listdir(folder))


def main():
    do_solve = '--solve' in sys.argv
    only = [a for a in sys.argv[1:] if not a.startswith('--')]
    for name, (build, solvable) in FIXTURES.items():
        if only and name not in only:
            continue
        files = freeze(name, build, do_solve and solvable)
        print('%-14s %s' % (name, ' '.join(files)))
    for name, build in DATA.items():
        if only and name not in only:
            continue
        if not do_solve:
            print('%-14s skipped: needs --solve' % name)
            continue
        print('%-14s %s' % (name, ' '.join(build())))
    for name, build in CYCLES.items():
        if only and name not in only:
            continue
        if not do_solve:
            print('%-14s skipped: cycles need --solve' % name)
            continue
        files = freeze_cycles(name, build, True)
        print('%-14s %s' % (name, ' '.join(files)))


if __name__ == '__main__':
    main()
