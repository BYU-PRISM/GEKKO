"""Check an installed GEKKO client and its remote application routing.

Run ``python -m examples.remote_https_check`` from the repository root, or
copy this script into the failing notebook. It uses a unique application
and prints command responses so an empty server model can be investigated.
"""
import importlib
import uuid

import gekko
from gekko import GEKKO
from gekko.apm import get_ip


def main():
    implementation = importlib.import_module('gekko.gekko')
    original_cmd = implementation.cmd

    def trace(server, app, line, *args, **kwargs):
        response = original_cmd(server, app, line, *args, **kwargs)
        print('Command:', repr(line[:40]), 'Application:', app)
        print('Response:', response[:500])
        return response

    print('GEKKO:', gekko.__version__, gekko.__file__)
    server = 'https://byu.apmonitor.com'
    print('Server IP lookup before solve:', get_ip(server))
    implementation.cmd = trace
    model = None
    try:
        model = GEKKO(remote=True, server=server,
                      name='https_check_' + uuid.uuid4().hex)
        y = model.Var(value=2)
        model.Equation(y**2 == 1)
        model.options.SOLVER = 1
        model.solve(disp=True)
        assert abs(y.value[0] - 1) < 1e-6, y.value
        print('PASS y:', y.value)
        print('Server IP lookup after solve:', get_ip(server))
    except Exception:
        if model is not None:
            print('Local model files retained at:', model.path)
        raise
    else:
        original_cmd(server, model._model_name, 'clear all')
        model.cleanup()
    finally:
        implementation.cmd = original_cmd


if __name__ == '__main__':
    main()
