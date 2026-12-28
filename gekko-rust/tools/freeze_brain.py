"""Freeze reference files from Python GEKKO's brain module for tests/brain.rs.

Development tool only. The Rust crate never runs it and the tests do not
need Python: the files it writes are committed under tests/fixtures.

    python tools/freeze_brain.py            # every network
    python tools/freeze_brain.py explicit   # one network

Each network is described by a small dictionary (NETS). The tool builds it
with gekko.brain.Brain, replaces the random starting weights with fixed
numbers, and replays a list of steps (learn, think, set weights). For every
solve the input files are copied as they were when apm started, to

    tests/fixtures/brain_<name>/<step>/

together with expected.json: the values every Python variable held after
the solve. data.json in tests/fixtures/brain_<name>/ holds the network and
the steps with every number, so that the Rust test replays the same thing
with the same floats.
"""
import json
import os
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.environ.get('GEKKO_REPO') or os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, REPO)          # use the GEKKO source of the repository

import numpy as np                 # noqa: E402
from gekko import GEKKO            # noqa: E402
import frozen_solver                # noqa: E402,F401  IPOPT unless a model selects a solver
from gekko.brain import Brain      # noqa: E402

OUT = os.path.join(os.path.dirname(HERE), 'tests', 'fixtures')
ACTIVATIONS = ['linear', 'relu', 'tanh', 'sigmoid', 'gaussian', 'bent', 'leaky']


def numbers(count, phase):
    """Fixed weights in [-0.5, 0.5] with short decimal forms."""
    return [round(0.5 * float(np.sin(1.7 * (k + 1) + phase)), 4) for k in range(count)]


X = [round(float(v), 3) for v in np.linspace(0.0, 1.0, 6)]
X2 = [round(v * v, 4) for v in X]
Y = [round(float(np.sin(2.0 * v)), 4) for v in X]
Y2 = [round(float(np.cos(v)), 4) for v in X]

NETS = {}
for explicit in (True, False):
    tag = 'explicit' if explicit else 'implicit'
    NETS[tag] = dict(
        explicit=explicit, bfgs=True, inputs=2,
        layers=[dict(linear=1, tanh=1, sigmoid=1), dict(relu=1, gaussian=1, bent=1)], outputs=1,
        steps=[dict(kind='weights', phase=0.0),
               dict(kind='learn', inputs=[X, X2], outputs=[Y]),
               dict(kind='think', inputs=[[0.1, 0.5, 0.9], [0.2, 0.3, 0.7]]),
               dict(kind='weights', phase=1.0),
               dict(kind='learn', inputs=[X, X2], outputs=[Y2])])
    NETS['leaky_' + tag] = dict(
        explicit=explicit, bfgs=True, inputs=1, layers=[dict(leaky=2, linear=1)], outputs=1,
        steps=[dict(kind='weights', phase=0.5),
               dict(kind='learn', inputs=[X], outputs=[Y]),
               dict(kind='think', inputs=[[0.25, 0.75]])])
    for act in ACTIVATIONS:
        NETS['act_%s_%s' % (act, tag)] = dict(
            explicit=explicit, bfgs=True, inputs=1, layers=[{act: 2}], outputs=1,
            steps=[dict(kind='weights', phase=0.3),
                   dict(kind='learn', inputs=[X], outputs=[Y])])
# L1 norm with a dead band, no limited-memory option, two outputs,
# integer data and a single data set for think
NETS['l1'] = dict(
    explicit=True, bfgs=False, inputs=2, layers=[dict(tanh=2)], outputs=2,
    steps=[dict(kind='weights', phase=2.0),
           dict(kind='learn', inputs=[X, X2], outputs=[Y, Y2], obj=1, gap=0.05),
           dict(kind='think', inputs=[[0.4], [0.6]])])


def empty_folder(folder):
    if os.path.isdir(folder):
        shutil.rmtree(folder)
    os.makedirs(folder)


def values(items):
    return {v.name: [float(x) for x in np.array(v.value, dtype=float).flatten()] for v in items}


def freeze(name, net):
    gk = sys.modules['gekko.gekko']
    full = 'brain_' + name
    folder = os.path.join(OUT, full)
    empty_folder(folder)
    b = Brain(m=GEKKO(remote=False, name=full), bfgs=net['bfgs'], explicit=net['explicit'])
    m = b.m
    b.input_layer(net['inputs'])
    for layer in net['layers']:
        b.layer(**layer)
    b.output_layer(net['outputs'])
    real_popen = gk.subprocess.Popen
    state = {'dest': None}

    def popen(*args, **kwargs):
        os.makedirs(state['dest'])
        for item in sorted(os.listdir(m._path)):
            keep = item.endswith(('.apm', '.csv', '.info', '.opt')) or item == 'measurements.dbs'
            if not keep or item == 'results.csv':
                continue
            with open(os.path.join(m._path, item), 'rb') as f:
                data = f.read().replace(b'\r\n', b'\n')
            with open(os.path.join(state['dest'], item), 'wb') as f:
                f.write(data)
        return real_popen(*args, **kwargs)

    steps = []
    for n, step in enumerate(net['steps']):
        step = dict(step)
        if step['kind'] == 'weights':
            step['values'] = []
            for k, layer in enumerate(b._weights):
                vals = numbers(len(layer), step['phase'] + k)
                for w, v in zip(layer, vals):
                    w.value = [v]
                step['values'].append(vals)
            steps.append(step)
            continue
        step['folder'] = 'step%d_%s' % (n, step['kind'])
        state['dest'] = os.path.join(folder, step['folder'])
        gk.subprocess.Popen = popen
        result = None
        try:
            if step['kind'] == 'learn':
                b.learn(step['inputs'], step['outputs'], obj=step.get('obj', 2), gap=step.get('gap', 0.0),
                        disp=False)
            else:
                result = b.think(step['inputs'])
        except Exception as err:
            # a network that apm cannot solve: the input files are kept and
            # the Rust test expects the same failure
            if '@error' not in str(err):
                raise
            step['error'] = [line for line in str(err).splitlines() if '@error' in line][0].strip()
            steps.append(step)
            break
        finally:
            gk.subprocess.Popen = real_popen
        expected = {
            'variables': values(m._variables),
            'parameters': values(m._parameters),
            'intermediates': values(m._intermediates),
            'objfcnval': m.options.OBJFCNVAL,
            'appstatus': m.options.APPSTATUS,
        }
        if result is not None:
            expected['think'] = [[float(x) for x in np.array(r, dtype=float).flatten()] for r in result]
        with open(os.path.join(state['dest'], 'expected.json'), 'w', newline='\n') as f:
            json.dump(expected, f, indent=1)
            f.write('\n')
        steps.append(step)
    data = dict(net)
    data['steps'] = steps
    with open(os.path.join(folder, 'data.json'), 'w', newline='\n') as f:
        json.dump(data, f, indent=1)
        f.write('\n')
    m.cleanup()
    return [s['folder'] + (' (apm error)' if 'error' in s else '') for s in steps if 'folder' in s]


def main():
    only = [a for a in sys.argv[1:] if not a.startswith('--')]
    for name, net in NETS.items():
        if only and name not in only:
            continue
        print('%-22s %s' % (name, ' '.join(freeze(name, net))))


if __name__ == '__main__':
    main()
