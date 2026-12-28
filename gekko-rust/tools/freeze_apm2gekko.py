"""Freeze what Python's apm2gekko tool makes of hand-written model files.

    python tools/freeze_apm2gekko.py

For each model file below, in tests/fixtures/apm2gekko_<name>/:

    input.apm       the model file, as a person writes one
    converted.py    the script that gekko.utilities.apm2gekko.convertAPM wrote
    python.apm      the model file that GEKKO wrote when that script ran
    expected.json   the solution, where the script was solved (local solve)

tests/apm2gekko.rs reads input.apm with Gekko::from_apm and compares the
model text with python.apm, and the solution with expected.json.

The inputs keep to what Python's tool reads without error: a space on
each side of `=` and of the bound signs, and no acos, asin or atan. The
script is run with remote=False, and solved only where SOLVE says so.

One repair is made to the script before it runs (converted.py keeps what
the tool wrote): the tool writes `m.Param(25,'p')`, and the second
argument of m.Param is the lower bound, so the name becomes a bound and
the parameter is named p1. The name is passed as `name='p'` here.
"""
import io
import json
import os
import re
import shutil
import sys
import tempfile
from contextlib import redirect_stdout

sys.path.insert(0, os.environ.get('GEKKO_REPO') or os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))

from gekko import GEKKO  # noqa: E402
import frozen_solver                # noqa: E402,F401  IPOPT unless a model selects a solver
from gekko.utilities.apm2gekko import convertAPM  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
FIXTURES = os.path.join(HERE, '..', 'tests', 'fixtures')

INPUTS = {}

# Hock-Schittkowski 71, with a constant, an intermediate and comments
INPUTS['basic'] = '''! Hock-Schittkowski problem 71
Model hs71
  Constants
    target = 40   ! right side of the equality
  End Constants

  Parameters
    p = 25
  End Parameters

  Variables
    x1 = 1 , >= 1 , <= 5
    x2 = 5 , >= 1 , <= 5
    x3 = 5 , >= 1 , <= 5
    x4 = 1 , >= 1 , <= 5
  End Variables

  Intermediates
    total = x1 + x2 + x3
  End Intermediates

  Equations
    ! the constraints
    x1 * x2 * x3 * x4 >= p
    x1^2 + x2^2 + x3^2 + x4^2 = target
    minimize x1 * x4 * total + x3
  End Equations
End Model
'''

# derivatives, functions, an integer variable
INPUTS['dynamic'] = '''Constants
  k = 0.5
End Constants
Parameters
  u = 2
End Parameters
Variables
  x = 0
  y = 1 , >= 0
  int_n = 2 , >= 0 , <= 10
End Variables
Intermediates
  rate = k * (u - x)
  half = rate / 2
End Intermediates
Equations
  $x = rate
  2 * $y + y = exp(-x) + sqrt(u) / (1 + x^2)   ! the second state
  int_n = 2 + cos(0) - 1
  $y + $x <= half * 100
  minimize (y - 1)^2 + log(u) + sin(x) * tan(x) + log10(u + 10)
End Equations
'''

# the order of the operators, signs and numbers
INPUTS['operators'] = '''Parameters
  a = 1.5
  b = -2
  c = 1e-3
End Parameters
Variables
  x = 0.5 , > 0 , < 10
  y = 2.0
  z = 3 , <= 1.0e2
End Variables
Equations
  -x^2 + y = 2^x^0.5 - (y - z) - (y + z)
  x - (y - z) * -a / b <= 100
  -(x + y) * (a - b) / (c + 1) > -5.5e2
  x / y / z * 2 * 3 = 3 * 2 * x + 4 / 2
  (x + y) ^ (a + 1) + abs(y - z) < 1.0e3
  x^-2 + 2^-1 * y - -z = x - 7 / 2 + 2^3
  (x) = ((y)) + (-(z)) - (-3)
  minimize 2 * 3 + x
  minimize -y^2
End Equations
'''

# maximize and declarations without a value: the texts differ, the solutions do not
INPUTS['maximize'] = '''Variables
  x , >= 0 , <= 4
  y
End Variables
Equations
  x + 2 * y <= 6
  maximize x * y
End Equations
'''

# compared as text / solved
TEXT = ['basic', 'dynamic', 'operators']
SOLVE = ['basic', 'maximize']


def freeze(name):
    folder = os.path.join(FIXTURES, 'apm2gekko_' + name)
    shutil.rmtree(folder, ignore_errors=True)
    os.makedirs(folder)
    work = tempfile.mkdtemp(prefix='apm2gekko_')
    try:
        source = os.path.join(work, 'input.apm')
        with open(source, 'w', newline='\n') as f:
            f.write(INPUTS[name])
        convertAPM(source)
        with open(os.path.join(work, 'input_converted.py')) as f:
            script = f.read()
    finally:
        shutil.rmtree(work, ignore_errors=True)
    for item, text in (('input.apm', INPUTS[name]), ('converted.py', script)):
        with open(os.path.join(folder, item), 'w', newline='\n') as f:
            f.write(text)

    # run the script: a local model, and the solve left to this tool
    assert 'm = GEKKO()' in script and script.rstrip().endswith('m.solve()')
    code = script.replace('m = GEKKO()', 'm = GEKKO(remote=False)')
    code = code[:code.rstrip().rindex('m.solve()')]
    code = re.sub(r"(= m\.Param\([^,\n]*,)('\w+'\))", r"\1name=\2", code)
    scope = {}
    with redirect_stdout(io.StringIO()):
        exec(compile(code, 'converted.py', 'exec'), scope)
    m = scope['m']
    try:
        m._build_model()
        with open(os.path.join(m._path, m._model_name + '.apm'), 'rb') as f:
            apm = f.read().decode().replace('\r\n', '\n')
        with open(os.path.join(folder, 'python.apm'), 'w', newline='\n') as f:
            f.write(apm)
        if name in SOLVE:
            m.solve(disp=False)
            values = {}
            for var in m._variables:
                values[var.name] = [float(v) for v in var.value]
            expected = {
                'variables': values,
                'objfcnval': float(m.options.OBJFCNVAL),
                'appstatus': int(m.options.APPSTATUS),
            }
            with open(os.path.join(folder, 'expected.json'), 'w', newline='\n') as f:
                json.dump(expected, f, indent=1)
    finally:
        m.cleanup()
    return script, apm


if __name__ == '__main__':
    for case in INPUTS:
        freeze(case)
        print('froze', case)
