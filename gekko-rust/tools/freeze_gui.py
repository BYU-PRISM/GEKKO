"""Freeze what the Python GUI serves, for tests/gui.rs.

The GUI of Python GEKKO needs flask, which is replaced here by a stand-in
that only records what would be served: no server is started and no
browser is opened. The script's variables have the names they have in the
model files, because the Rust GUI shows model names.

    python tools/freeze_gui.py
"""
import json
import os
import shutil
import sys
import types

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, '..', '..'))
OUT = os.path.join(HERE, '..', 'tests', 'fixtures', 'gui')
sys.path.insert(0, REPO)

# ---- stand-in for flask: nothing is served
flask = types.ModuleType('flask')


class _App:
    def __init__(self, *a, **k):
        pass

    def route(self, *a, **k):
        return lambda f: f

    def errorhandler(self, *a, **k):
        return lambda f: f


flask.Flask = _App
flask.jsonify = lambda *a, **k: None
flask.redirect = lambda *a, **k: None
cors = types.ModuleType('flask_cors')
cors.CORS = lambda app: None
sys.modules['flask'] = flask
sys.modules['flask_cors'] = cors

import numpy as np  # noqa: E402
from gekko import GEKKO  # noqa: E402
import frozen_solver                # noqa: E402,F401  IPOPT unless a model selects a solver
from gekko import gk_gui  # noqa: E402

m = GEKKO(remote=False, name='gui')
m.time = np.linspace(0, 5, 6)
k = m.Param(value=2.0, name='k')
gain = m.FV(value=0.8, lb=0.1, ub=2.0, name='gain')
u = m.MV(value=0.0, lb=-5.0, ub=5.0, name='u')
u.STATUS = 1
u.DCOST = 0.1
s = m.SV(value=0.0, name='s')
y = m.CV(value=0.0, name='y')
y.STATUS = 1
y.SP = 1.0
y.TAU = 1.0
y.TR_INIT = 1
x = m.Var(value=0.5, name='x')
rate = m.Intermediate(gain * u, name='rate')
m.Equation(k * y.dt() == -y + rate)
m.Equation(s.dt() == y - s)
m.Equation(x.dt() == -x)
m.options.IMODE = 6
m.options.CV_TYPE = 2


def save(step, thread):
    folder = os.path.join(OUT, step)
    os.makedirs(folder, exist_ok=True)
    for name in ('options.json', 'results.json'):
        shutil.copyfile(os.path.join(m.path, name), os.path.join(folder, name))
    with open(os.path.join(folder, 'data.json'), 'w', newline='\n') as f:
        json.dump(thread.gekko_data, f, sort_keys=True)
    with open(os.path.join(folder, 'get_options.json'), 'w', newline='\n') as f:
        json.dump(thread.options_dict, f, sort_keys=True)


m.solve(disp=False)
thread = gk_gui.FlaskThread(m.path, False, 0)
save('step1', thread)
for step in ('step2', 'step3'):
    y.SP = 2.0
    m.solve(disp=False)
    thread.update()
    assert thread.has_new_update
    save(step, thread)
m.cleanup()
print('gui            step1 step2 step3')
