"""Freeze the AMPL text of Python GEKKO's solver extension for the tests.

Development tool only. The Rust crate never runs it.

    python tools/freeze_extension.py

Python's AMPLPY converter builds a list of AMPL statements and hands each
one to the amplpy library. amplpy is not needed to build the statements,
so a stand-in module with an `AMPL` class that accepts every statement is
put in its place. The statements are written with `m.generate_ampl_file`
to tests/fixtures/ext_ampl/<name>.mod (line endings LF), and the messages
of the models that Python refuses to tests/fixtures/ext_ampl/errors.json.

The stand-in accepts statements that the real AMPL refuses (the `erf`
function, an array as a value), so those are in the frozen text too.

The matching Rust models are in tests/extension.rs. Keep the two in step.
"""
import json
import os
import sys
import types

HERE = os.path.dirname(os.path.abspath(__file__))
# the GEKKO source: the folder named by GEKKO_REPO, or the repository this crate is in
for repo in (os.environ.get('GEKKO_REPO'), os.path.dirname(os.path.dirname(HERE))):
    if repo and os.path.isdir(os.path.join(repo, 'gekko')):
        sys.path.insert(0, repo)
        break


class AMPL:
    """Stand-in for amplpy.AMPL: keeps the statements, checks nothing."""

    def __init__(self):
        self.statements = []

    def eval(self, statement):
        self.statements.append(statement)


amplpy = types.ModuleType('amplpy')
amplpy.AMPL = AMPL
sys.modules['amplpy'] = amplpy

from gekko import GEKKO            # noqa: E402
import frozen_solver                # noqa: E402,F401  IPOPT unless a model selects a solver

OUT = os.path.join(os.path.dirname(HERE), 'tests', 'fixtures', 'ext_ampl')
MODELS = {}
REFUSED = {}


def model(fn):
    MODELS[fn.__name__] = fn
    return fn


def refused(fn):
    REFUSED[fn.__name__] = fn
    return fn


# ---------------------------------------------------------------- models

@model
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
    return m


@model
def linear():
    # the example of docs/solver_extension.rst
    m = GEKKO(remote=False)
    x = m.Var()
    y = m.Var()
    m.Equations([3 * x + 2 * y == 1, x + 2 * y == 0])
    return m


@model
def expressions():
    m = GEKKO(remote=False, name='expressions')
    k = m.Const(2.5, name='k')
    c = m.Const(3)
    p = m.Param(value=1.5, name='Feed Rate')
    q = m.Param()
    r = m.Param(value=5.0, lb=1, ub=9)
    f = m.FV(value=2.0, lb=0, ub=3)
    f.STATUS = 1
    u = m.MV(value=1, lb=0)
    u.STATUS = 1
    x = m.Var(value=0.5, lb=-1, ub=1.0, name='x')
    y = m.Var(name='y')
    z = m.Var(value=2, integer=True)
    w = m.Var(value=1e-6, lb=-1e20, ub=1e16)
    s = m.SV(value=1.5)
    cv = m.CV(value=2.5, ub=10)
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
    m.Equation(m.sigmoid(x + y) + m.sigmoid(m.exp(x) * 2) == f * u + s + cv + r)
    m.Equation(x < 5)
    m.Equation(y > -5)
    m.Equation(sum([x, y, z]) == w + q + p)
    m.Equation(1e-6 * x + 1e16 * y + 1.5e-7 * z + 123456789.125 * w + 0.1 * x == 100000.0)
    m.Obj(x ** 2)
    m.Maximize(y)
    return m


@model
def signs():
    m = GEKKO(remote=False, name='signs')
    x = m.Var(value=1, name='x')
    y = m.Var(value=2, name='y')
    m.Equation(m.sigmoid(-x) + m.sigmoid(-2.5 * x) + m.sigmoid(x) * m.sigmoid(x)
               + m.sigmoid(m.sigmoid(y)) >= x - -y)
    m.Equation(x + -2 - (-3) + -y == -x)
    m.Equation(-(x) + (-2) * y - 1e-5 == 0)
    m.Equation(x > y)
    m.Equation(x < y)
    m.Equation(3 > x)
    m.Equation(x >= 0)
    m.Equation(2 <= x)
    m.Equation(x == y)
    m.Equation(1 == y)
    # Python writes an objective as the model file has it: signs are not joined
    m.Minimize(x + -2 - (-3) + y ** 2)
    m.Maximize(-x)
    m.Obj(5)
    m.Obj(-(-x))
    return m


@model
def objects():
    m = GEKKO(remote=False, name='objects')
    x = m.Var(value=-2.0, name='x')
    y = m.Var(value=3, name='y')
    p = m.Param(value=1.5)
    a = m.abs2(x)
    sg = m.sign2(x)
    mx = m.max2(x, y)
    mn = m.min2(x * 2, p)
    s = m.sum([x, y, p, x * y])
    z = m.Var()
    m.pwl(y, z, [0, 1, 2.5, 4], [1, 3, 2, 6])
    i2 = m.if2(x, y, p)
    m.Equation(z + a + sg + mx + mn + s + i2 == 0)
    m.Minimize((x - 1) ** 2)
    return m


@model
def integer():
    m = GEKKO(remote=False, name='integer')
    x = m.Var(value=1.3, lb=0, ub=10, integer=True)
    b = m.Var(value=0, lb=0, ub=1, integer=True, name='pick')
    y = m.Var(value=2.5, lb=0)
    n = m.Param(value=3, integer=True)
    m.Equation(x + 2 * y <= 8.5)
    m.Equation(y <= 6 * b)
    m.Equation(x * y >= n)
    m.Maximize(x + y - 4 * b)
    return m


@model
def dropped():
    # Python's converter writes an FV or MV as a param whatever its STATUS,
    # and leaves out connections, fix and free
    m = GEKKO(remote=False, name='dropped')
    f = m.FV(value=3.3, lb=1, ub=5)
    f.STATUS = 1
    u = m.MV(value=4.4, fixed_initial=False)
    u.STATUS = 1
    q = m.Param(value=5.0)
    x = m.Var(value=1.0, lb=0, ub=2)
    g = m.Var(value=2, fixed_initial=False)
    h = m.Var(value=7)
    x.LOWER = -3
    x.UPPER = 7.5
    m.fix(x, 2.0)
    m.fix(h)
    m.free(q)
    m.Connection(g, x)
    m.Equation(x + g + h == f * u + q)
    m.Minimize((g - 1) ** 2)
    return m


# ------------------------------------------------- models Python refuses

@refused
def time_set():
    m = GEKKO(remote=False)
    m.time = [0, 1]
    x = m.Var()
    m.Equation(x.dt() == 1)
    return m


@refused
def derivative():
    m = GEKKO(remote=False)
    x = m.Var()
    m.Equation(x.dt() == 1)
    return m


@refused
def raw():
    m = GEKKO(remote=False)
    m.Var()
    m.Raw('x = 1')
    return m


@refused
def vsum():
    m = GEKKO(remote=False)
    x = m.Var()
    m.vsum(x)
    return m


@refused
def cspline():
    m = GEKKO(remote=False)
    x = m.Var()
    y = m.Var()
    m.cspline(x, y, [1, 2, 3, 4], [1, 4, 9, 16])
    return m


@refused
def pwl_two_points():
    m = GEKKO(remote=False)
    x = m.Var()
    y = m.Var()
    m.pwl(x, y, [1, 2], [1, 4])
    return m


@refused
def compounds():
    from gekko import chemical
    m = GEKKO(remote=False)
    c = chemical.Properties(m)
    c.compound('water')
    return m


def main():
    os.makedirs(OUT, exist_ok=True)
    for name, build in MODELS.items():
        m = build()
        path = os.path.join(OUT, name + '.mod')
        m.generate_ampl_file(path)
        m.cleanup()
        with open(path, 'rb') as f:
            data = f.read().replace(b'\r\n', b'\n')
        with open(path, 'wb') as f:
            f.write(data)
        print('froze', name, len(data.splitlines()), 'statements')
    errors = {}
    scratch = os.path.join(OUT, 'refused.mod')
    for name, build in REFUSED.items():
        m = build()
        try:
            m.generate_ampl_file(scratch)
            raise SystemExit('%s: Python converted a model that should be refused' % name)
        except Exception as err:        # the converter raises plain Exception
            errors[name] = str(err)
        m.cleanup()
        print('refused', name, '->', errors[name])
    if os.path.exists(scratch):
        os.remove(scratch)
    # the checks of solver_extension() itself, which need no library
    m = GEKKO(remote=False)
    m.Var()
    m.options.SOLVER_EXTENSION = 'AMPL'
    try:
        m.solve(disp=False)
    except ValueError as err:
        errors['solver_not_a_string'] = str(err)
    m.options.SOLVER = 'ipopt'
    m.options.SOLVER_EXTENSION = 'cplex'
    try:
        m.solve(disp=False)
    except ValueError as err:
        errors['library_not_recognized'] = str(err)
    m.cleanup()
    with open(os.path.join(OUT, 'errors.json'), 'w', newline='\n') as f:
        json.dump(errors, f, indent=1, sort_keys=True)
        f.write('\n')
    print('froze errors.json:', len(errors), 'messages')


if __name__ == '__main__':
    main()
