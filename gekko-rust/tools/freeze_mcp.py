"""Freeze what Python's gekko.gk_mcp returns, for tests/mcp.rs.

Development tool only. The Rust crate never runs it and the tests do not
need Python: the files it writes are committed under tests/fixtures.

    python tools/freeze_mcp.py

Run tools/freeze_fixtures.py --solve first: the model folders it writes
(tests/fixtures/hs71, mpc, ...) are the bundles that are analysed here.

Written:

  tests/fixtures/mcp_runs/<run id>/      bundled runs, the content of <workspace>/.mcp/runs
  tests/fixtures/mcp_expected/cases.json every call and what Python returned
  tests/fixtures/mcp_expected/manifests.json  manifests of run_python_script
  tests/fixtures/mcp_scaffold_<type>/    files and solution of each scaffold template

Paths in the results are stored with placeholders: <ROOT> for the
workspace, <TMP> for the folder above it, <FIXTURES> for tests/fixtures and
<MODEL> for the folder of a model. Path separators after a placeholder are stored as '/'.

Only the local apm executable is run. No server is contacted.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.dirname(HERE)
REPO = os.environ.get('GEKKO_REPO') or os.path.dirname(CRATE)
sys.path.insert(0, REPO)           # use the GEKKO source of the repository
sys.path.insert(0, HERE)

import numpy as np                  # noqa: E402
from gekko import GEKKO, gk_mcp     # noqa: E402
import frozen_solver                # noqa: E402,F401  IPOPT unless a model selects a solver
import freeze_fixtures              # noqa: E402

OUT = os.path.join(CRATE, 'tests', 'fixtures')
RUNS = os.path.join(OUT, 'mcp_runs')
EXPECTED = os.path.join(OUT, 'mcp_expected')
APM = os.path.join(REPO, 'gekko', 'bin', 'apm_rust.exe' if os.name == 'nt' else 'apm_rust')

MODEL_FOLDERS = ['arx', 'connections', 'estimation', 'expressions', 'hs71', 'integer', 'linear', 'logic2',
                 'logic3', 'mpc', 'simulation', 'splines', 'statespace', 'sums', 'vsum']
FIXED_TIME = '2026-01-31T12:00:00+00:00'      # the time in the metadata of the frozen runs
GOALS = ['improve performance', 'Smoother moves, less aggressive', 'better tracking response',
         'estimate with MHE and measurement', 'nothing that matches']


def empty_folder(folder):
    if os.path.isdir(folder):
        shutil.rmtree(folder)
    os.makedirs(folder)


def write_text(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, 'w', encoding='utf-8', newline='\n') as f:
        f.write(text)


def copy_lf(source, dest):
    """Copy a folder with line endings stored as LF."""
    os.makedirs(dest, exist_ok=True)
    for item in sorted(os.listdir(source)):
        path = os.path.join(source, item)
        if os.path.isdir(path):
            copy_lf(path, os.path.join(dest, item))
            continue
        with open(path, 'rb') as f:
            data = f.read().replace(b'\r\n', b'\n')
        with open(os.path.join(dest, item), 'wb') as f:
            f.write(data)


def apm_log(name):
    """Output of the local apm executable for one frozen model folder."""
    with tempfile.TemporaryDirectory() as tmp:
        copy_lf(os.path.join(OUT, name), tmp)
        done = subprocess.run([APM, name], cwd=tmp, capture_output=True, text=True, timeout=120,
                              env={'PATH': tmp, 'SYSTEMROOT': os.environ.get('SYSTEMROOT', '')})
        return done.stdout


# ------------------------------------------------------------ bundled runs

SYNTAX_ERROR = '''Traceback (most recent call last):
  File "model.py", line 7
    m.Equation(x + y == )
                        ^
SyntaxError: invalid syntax
'''

APM_ERROR = ''' ----------------------------------------------------------------
 APMonitor, Version 1.0.3
 APMonitor Optimization Suite
 ----------------------------------------------------------------


 @error: Equation Definition
 Equation without an equality (=) or inequality (>,<)
 true
 STOPPING...
'''

INFEASIBLE = ''' Iter    Objective  Convergence
    0  1.67772E+01  1.75000E+00
    1  1.60000E+01  1.00000E+00
 No feasible solution
 EXIT: Converged to a point of local infeasibility. Problem may be infeasible.

 An error occured.
 The error code is            2
'''

TIME_LIMIT = ''' Iter    Objective  Convergence
    0  1.00000E+00  1.00000E+00
  250  9.99000E-01  5.00000E-01
 EXIT: Maximum Number of Iterations Exceeded.

 Time Limit Exceeded: 10.0
'''

OVERSPECIFIED = ''' --------- APM Model Size ------------
 Each time step contains
   Objects      :            0
   Constants    :            0
   Variables    :            1
   Intermediates:            0
   Connections  :            0
   Equations    :            2
   Residuals    :            2

 Number of state variables:              1
 Number of total equations: -            2
 Number of slack variables: -            0
 ---------------------------------------
 Degrees of freedom       :             -1

 * Warning: DOF <= 0
'''


def bundle_metadata(run_id, models, status='bundled_model'):
    return {
        'run_id': run_id,
        'status': status,
        'script_path': None,
        'started_at': FIXED_TIME,
        'duration_seconds': 1.25,
        'models': [
            {'index': i, 'model_name': name, 'bundle_subdir': 'models/%d' % i,
             'materialization': {'success': True, 'notes': []},
             'files': sorted(os.listdir(os.path.join(OUT, name)))}
            for i, name in enumerate(models)
        ],
    }


def make_run(run_id, models=(), stdout='', stderr='', metadata=True, status='bundled_model', extra=None):
    folder = os.path.join(RUNS, run_id)
    os.makedirs(folder)
    for i, name in enumerate(models):
        copy_lf(os.path.join(OUT, name), os.path.join(folder, 'models', str(i)))
    if stdout is not None:
        write_text(os.path.join(folder, 'stdout.txt'), stdout)
    if stderr is not None:
        write_text(os.path.join(folder, 'stderr.txt'), stderr)
    if metadata:
        write_text(os.path.join(folder, 'metadata.json'),
                   json.dumps(bundle_metadata(run_id, models, status), indent=2, sort_keys=True))
    for name, text in (extra or {}).items():
        write_text(os.path.join(folder, name), text)


def make_runs():
    empty_folder(RUNS)
    make_run('run-a-hs71', ['hs71'], stdout=apm_log('hs71'))
    make_run('run-b-mpc', ['mpc'], stdout=apm_log('mpc'))
    make_run('run-c-syntax', [], stderr=SYNTAX_ERROR, status='syntax_error')
    make_run('run-d-apm-error', ['expressions'], stdout=APM_ERROR, status='runtime_error')
    make_run('run-e-infeasible', ['integer'], stdout=INFEASIBLE, status='runtime_error')
    make_run('run-f-time-limit', ['simulation'], stdout=TIME_LIMIT, status='runtime_error')
    make_run('run-g-overspecified', ['logic2'], stdout=OVERSPECIFIED, status='runtime_error')
    # no metadata: the models are found by their folders
    make_run('run-h-no-metadata', ['simulation', 'estimation'], stdout=None, stderr=None, metadata=False)
    make_run('run-i-two-models', ['estimation', 'connections'], stdout='', stderr='')
    # logs in the model folder, searched by their endings
    make_run('run-j-logs', ['sums'], stdout='', stderr='', extra={
        'models/0/solver.log': 'iteration 250\nMaximum iterations reached\n',
        'models/0/infeasibilities.txt': 'nothing here\n',
        'models/0/apm.lst': 'listing\n',
    })
    # a bundle whose files are beside the metadata, and whose metadata lists no model
    make_run('run-k-flat', [], stdout='Degrees of freedom: 3\n', stderr='', status='success',
             extra={'model.apm': 'Model\nVariables\n\tx = 1\nEnd Variables\nEnd Model\n',
                    'notes.txt': 'a note\n'})


# ------------------------------------------------------------------ cases

class Places:
    """Placeholders for the folders that differ between two machines."""

    def __init__(self):
        self.items = []

    def add(self, path, name):
        resolved = str(gk_mcp.Path(path).resolve())
        self.items.append((resolved, name))
        self.items.sort(key=lambda item: -len(item[0]))

    def text(self, value):
        for path, name in self.items:
            value = value.replace(path, name)
        if any(name in value for _, name in self.items):
            value = value.replace('\\', '/')
        return value

    def norm(self, value, key=None):
        if isinstance(value, str):
            if key == 'bundle_subdir':
                return value.replace('\\', '/')
            if key in ('created_at', 'started_at', 'completed_at') and value != FIXED_TIME:
                return '<TIME>'
            return self.text(value)
        if isinstance(value, list):
            return [self.norm(item) for item in value]
        if isinstance(value, dict):
            return {self.text(k): self.norm(v, k) for k, v in value.items()}
        if isinstance(value, gk_mcp.Path):
            return self.text(str(value))
        return value


PLACES = Places()
CASES = []


def record(fn, args, call):
    """Call Python and keep the result or the error."""
    entry = {'fn': fn, 'args': args}
    try:
        entry['result'] = PLACES.norm(call())
    except Exception as exc:    # noqa: BLE001
        entry['error'] = {'type': type(exc).__name__, 'message': PLACES.text(str(exc))}
    CASES.append(entry)
    return entry


def source_kwargs(root, args):
    kwargs = {'workspace_root': root}
    if 'run_id' in args:
        kwargs['run_id'] = args['run_id']
    if 'path' in args:
        kwargs['path'] = args['path'].replace('<FIXTURES>', OUT).replace('<ROOT>', str(root))
    if 'model_index' in args:
        kwargs['model_index'] = args['model_index']
    return kwargs


def analyse(root, args, goals=GOALS):
    kwargs = source_kwargs(root, args)
    record('get_options', args, lambda: gk_mcp.get_options(**kwargs))
    record('summarize_results', args, lambda: gk_mcp.summarize_results(**kwargs))
    record('get_degrees_of_freedom', args, lambda: gk_mcp.get_degrees_of_freedom(**kwargs))
    record('diagnose_model', args, lambda: gk_mcp.diagnose_model(**kwargs))
    for goal in goals:
        record('suggest_tuning_changes', dict(args, goal=goal),
               lambda: gk_mcp.suggest_tuning_changes(goal=goal, **kwargs))


TRICKY_DBS = '''! a comment
# another
APM.IMODE = 6
apm.nodes = 3
APM.NODES = 5
 u . status = 1
u.DCOST = 0
u.DMAX = 1.0e20
u.MEAS = 5.0, 1, none
y.TAU = 2.5
y.TR_INIT = 0
y.FSTATUS = 0
y.NAME = 'quoted text'
y.OTHER = "double"
y.FLAG = true
y.FLAG2 = FALSE
y.BIG = 123456789012
y.NEG = -7
y.PLUS = +7
y.EXP = 1e-06
y.INF = inf
y.TEXT = some words
y.EMPTY =
no equals sign here
nodot = 5
k.STATUS = 1
k.STATUS = 0
x.y.z = 1.5
'''

TRICKY_INFO = '''FV, gain
MV, u
CV, y
SV, s
MV, a
 MV ,  b
FV, gain
no comma
, missing
CV,
SV, t, with, commas
'''

TRICKY_MODEL = '''! comment
Model example
Model
Constants
  k = 2.5
End Constants
Parameters
  p = 1  ! a parameter
End Parameters
Variables
  x = 1
  ! comment in a section
  y = 2

End Variables
Intermediates
  i = x + y
End Intermediates
Equations
  x + y = 3
  minimize x
End Equations
Connections
  x = obj.x
End Connections
Objects
  obj = sum(2)
End Objects
Compounds
  water
End Compounds
End Model
after the model
'''


def text_cases():
    for name in MODEL_FOLDERS:
        folder = os.path.join(OUT, name)
        with open(os.path.join(folder, 'measurements.dbs'), encoding='utf-8') as f:
            record('parse_dbs_text', {'file': name + '/measurements.dbs'}, lambda: gk_mcp.parse_dbs_text(f.read()))
        with open(os.path.join(folder, name + '.info'), encoding='utf-8') as f:
            record('parse_info_text', {'file': '%s/%s.info' % (name, name)}, lambda: gk_mcp.parse_info_text(f.read()))
        with open(os.path.join(folder, name + '.apm'), encoding='utf-8') as f:
            record('extract_model_sections', {'file': '%s/%s.apm' % (name, name)},
                   lambda: gk_mcp.extract_model_sections(f.read()))
    record('parse_dbs_text', {'text': TRICKY_DBS}, lambda: gk_mcp.parse_dbs_text(TRICKY_DBS))
    record('parse_info_text', {'text': TRICKY_INFO}, lambda: gk_mcp.parse_info_text(TRICKY_INFO))
    record('extract_model_sections', {'text': TRICKY_MODEL}, lambda: gk_mcp.extract_model_sections(TRICKY_MODEL))
    crlf = TRICKY_DBS.replace('\n', '\r\n')
    record('parse_dbs_text', {'text': crlf}, lambda: gk_mcp.parse_dbs_text(crlf))


def dumps_cases(root):
    """The text json.dumps gives, for results with every kind of value."""
    values = [
        gk_mcp.get_options(workspace_root=root, run_id='run-b-mpc'),
        gk_mcp.summarize_results(workspace_root=root, run_id='run-a-hs71'),
        {'text': 'caf\u00e9 \u2603 \U0001f600 "quoted" back\\slash \t tab \x01 \x7f', 'none': None, 'yes': True,
         'no': False, 'numbers': [0, -1, 1.0, -0.0, 0.1, 1e-07, 1.5e+300, 123456789.125, 1e16, 2 ** 40],
         'empty': {}, 'list': [], 'nested': {'b': [1, {'a': []}], 'a': {'z': 1, 'y': 2}}},
    ]
    for value in values:
        norm = PLACES.norm(value)
        CASES.append({'fn': 'dumps', 'args': {'value': norm},
                      'result': {'compact': json.dumps(norm), 'pretty': json.dumps(norm, indent=2, sort_keys=True)}})


def set_times(root):
    """Give the bundles times that put them in the order of their names."""
    runs = os.path.join(str(root), '.mcp', 'runs')
    for i, name in enumerate(sorted(os.listdir(runs))):
        stamp = 1_700_000_000 + 100 * i
        os.utime(os.path.join(runs, name), (stamp, stamp))


def workspace_cases(root):
    for name in MODEL_FOLDERS:
        analyse(root, {'path': '<FIXTURES>/' + name}, goals=GOALS if name in ('mpc', 'estimation', 'hs71') else GOALS[:1])
    # a file in a model folder stands for the folder
    analyse(root, {'path': '<FIXTURES>/hs71/hs71.apm'}, goals=[])
    # a path that is not there
    analyse(root, {'path': '<FIXTURES>/not_there'}, goals=GOALS[:1])
    # a relative path starts at the workspace root
    analyse(root, {'path': '.mcp/runs/run-b-mpc'}, goals=GOALS[1:3])
    analyse(root, {'path': '.mcp/runs/run-h-no-metadata', 'model_index': 1}, goals=[])
    analyse(root, {'path': '.mcp/runs/run-k-flat/model.apm'}, goals=[])
    for run_id in sorted(os.listdir(RUNS)):
        analyse(root, {'run_id': run_id}, goals=GOALS[:2])
    analyse(root, {'run_id': 'run-h-no-metadata', 'model_index': 1}, goals=[])
    analyse(root, {'run_id': 'run-h-no-metadata', 'model_index': 5}, goals=[])
    analyse(root, {'run_id': 'run-i-two-models', 'model_index': 1}, goals=GOALS[3:4])
    analyse(root, {'run_id': 'run-i-two-models', 'model_index': 2}, goals=GOALS[:1])
    analyse(root, {'run_id': 'run-i-two-models', 'model_index': -1}, goals=[])
    analyse(root, {'run_id': 'run-not-there'}, goals=GOALS[:1])
    analyse(root, {}, goals=GOALS[:1])
    record('list_runs', {}, lambda: gk_mcp.list_runs(root))
    record('list_runs', {'limit': 3}, lambda: gk_mcp.list_runs(root, limit=3))
    record('list_runs', {'limit': 0}, lambda: gk_mcp.list_runs(root, limit=0))
    for run_id in ('run-a-hs71', 'run-h-no-metadata', 'run-k-flat'):
        target = gk_mcp.resolve_analysis_target(root, run_id=run_id)
        record('iter_log_texts', {'run_id': run_id}, lambda: list(gk_mcp.iter_log_texts(target)))
        record('artifact_paths', {'run_id': run_id}, lambda: gk_mcp.artifact_paths(target.model_dir))
        record('resolve_analysis_target', {'run_id': run_id}, lambda: {
            'workspace_root': target.workspace_root, 'bundle_dir': target.bundle_dir, 'model_dir': target.model_dir,
            'metadata': target.metadata, 'model_metadata': target.model_metadata})
    target = gk_mcp.resolve_analysis_target(root, run_id='run-j-logs')
    record('iter_log_texts', {'run_id': 'run-j-logs'}, lambda: list(gk_mcp.iter_log_texts(target)))
    record('bundle_io_paths', {'run_id': 'run-a-hs71'},
           lambda: gk_mcp.bundle_io_paths(gk_mcp.runs_root(root) / 'run-a-hs71'))
    record('runs_root', {}, lambda: gk_mcp.runs_root(root))
    for candidate, flags in [('models/x.py', {}), ('../outside.py', {}), ('../outside.py', {'allow_outside_workspace': True}),
                             ('missing.py', {'must_exist': True}), ('.mcp/runs', {'must_exist': True}),
                             ('a/./b/../c.py', {})]:
        record('resolve_workspace_path', dict(flags, candidate=candidate),
               lambda: gk_mcp.resolve_workspace_path(root, candidate, **flags))


def model_cases(root):
    """The functions called with a model in place of a folder."""
    log = apm_log('mpc')
    for name, stdout in [('hs71', None), ('mpc', log), ('estimation', OVERSPECIFIED), ('expressions', APM_ERROR)]:
        build, _ = freeze_fixtures.FIXTURES[name]
        m = build()
        PLACES.add(m._path, '<MODEL>')
        args = {'model': name}
        try:
            record('materialize_model', args, lambda: gk_mcp.materialize_model(m))
            record('get_options', args, lambda: gk_mcp.get_options(m, workspace_root=root))
            record('summarize_results', args, lambda: gk_mcp.summarize_results(m, workspace_root=root))
            log_args = dict(args, stdout_text=stdout) if stdout else args
            record('get_degrees_of_freedom', log_args,
                   lambda: gk_mcp.get_degrees_of_freedom(m, workspace_root=root, stdout_text=stdout))
            record('diagnose_model', log_args,
                   lambda: gk_mcp.diagnose_model(m, workspace_root=root, stdout_text=stdout))
            record('diagnose_model', dict(args, stderr_text=SYNTAX_ERROR),
                   lambda: gk_mcp.diagnose_model(m, workspace_root=root, stderr_text=SYNTAX_ERROR))
            for goal in GOALS[:4]:
                record('suggest_tuning_changes', dict(args, goal=goal),
                       lambda: gk_mcp.suggest_tuning_changes(m, workspace_root=root, goal=goal))
            run_id = 'model-' + name
            entry = record('bundle_model', dict(args, run_id=run_id, stdout_text='the log\n'),
                           lambda: gk_mcp.bundle_model(m, workspace_root=root, run_id=run_id, stdout_text='the log\n'))
            bundle = os.path.join(str(root), '.mcp', 'runs', run_id)
            with open(os.path.join(bundle, 'metadata.json'), encoding='utf-8') as f:
                written = json.load(f)
            entry['metadata_json'] = PLACES.norm(written)
            entry['bundle_files'] = sorted(
                os.path.relpath(os.path.join(folder, item), bundle).replace('\\', '/')
                for folder, _, items in os.walk(bundle) for item in items)
        finally:
            m.cleanup()
    # a solved model
    build, _ = freeze_fixtures.FIXTURES['hs71']
    m = build()
    PLACES.add(m._path, '<MODEL>')
    try:
        m.solve(disp=False)
        record('summarize_results', {'model': 'hs71', 'solved': True},
               lambda: gk_mcp.summarize_results(m, workspace_root=root))
        record('diagnose_model', {'model': 'hs71', 'solved': True},
               lambda: gk_mcp.diagnose_model(m, workspace_root=root))
        wrapper = gk_mcp.attach_model(m, workspace_root=root)
        record('attach_model', {'model': 'hs71', 'solved': True}, lambda: {
            'workspace_root': wrapper.workspace_root,
            'get_degrees_of_freedom': wrapper.get_degrees_of_freedom(stdout_text='Degrees of freedom: 9'),
            'suggest_tuning_changes': wrapper.suggest_tuning_changes(goal='speed'),
        })
    finally:
        m.cleanup()


# ---------------------------------------------------------------- scripts

def script_cases(root):
    for problem_type in ['steady_state', 'dynamic_optimization', 'mhe', 'mpc', 'Steady-State', 'pid']:
        record('scaffold_model_script', {'problem_type': problem_type},
               lambda: gk_mcp.scaffold_model_script(root, problem_type=problem_type))
    record('scaffold_model_script', {'problem_type': 'mpc', 'model_name': 'tank', 'path': 'scripts/tank.py'},
           lambda: gk_mcp.scaffold_model_script(root, problem_type='mpc', model_name='tank', path='scripts/tank.py'))
    record('scaffold_model_script', {'problem_type': 'mpc', 'model_name': 'tank', 'path': 'scripts/tank.py'},
           lambda: gk_mcp.scaffold_model_script(root, problem_type='mpc', model_name='tank', path='scripts/tank.py'))
    record('scaffold_model_script',
           {'problem_type': 'mpc', 'model_name': 'tank', 'path': 'scripts/tank.py', 'overwrite': True},
           lambda: gk_mcp.scaffold_model_script(root, problem_type='mpc', model_name='tank', path='scripts/tank.py',
                                                overwrite=True))
    record('save_model_script', {'path': 'scripts/a.py', 'source': 'one\ntwo\n\nfour'},
           lambda: gk_mcp.save_model_script(root, 'scripts/a.py', 'one\ntwo\n\nfour'))
    record('save_model_script', {'path': 'scripts/a.py', 'source': 'x'},
           lambda: gk_mcp.save_model_script(root, 'scripts/a.py', 'x'))
    record('save_model_script', {'path': 'scripts/a.py', 'source': '', 'overwrite': True},
           lambda: gk_mcp.save_model_script(root, 'scripts/a.py', '', overwrite=True))
    record('save_model_script', {'path': '../escape.py', 'source': 'x'},
           lambda: gk_mcp.save_model_script(root, '../escape.py', 'x'))


def scaffold_models():
    """Files and solution of the model of each template."""
    gk = sys.modules['gekko.gekko']
    for problem_type in ['steady_state', 'dynamic_optimization', 'mhe', 'mpc']:
        folder = os.path.join(OUT, 'mcp_scaffold_' + problem_type)
        empty_folder(folder)
        source = gk_mcp._template_for(problem_type, 'gekko_model').replace('m.solve(disp=True)', 'm.solve(disp=False)')
        write_text(os.path.join(folder, 'template.py'), source)
        namespace = {'__name__': 'scaffold'}
        real_popen = gk.subprocess.Popen
        state = {}

        def popen(*args, **kwargs):
            m = state['model']()
            for item in sorted(os.listdir(m._path)):
                if item.endswith(('.apm', '.csv', '.info')) or item == 'measurements.dbs':
                    with open(os.path.join(m._path, item), 'rb') as f:
                        data = f.read().replace(b'\r\n', b'\n')
                    with open(os.path.join(folder, item), 'wb') as f:
                        f.write(data)
            return real_popen(*args, **kwargs)

        state['model'] = lambda: namespace['m']
        gk.subprocess.Popen = popen
        printed = []
        namespace['print'] = lambda *args: printed.append(' '.join(str(a) for a in args))
        try:
            exec(compile(source, 'template.py', 'exec'), namespace)
        finally:
            gk.subprocess.Popen = real_popen
        m = namespace['m']
        for item in ('results.json', 'options.json'):
            with open(os.path.join(m._path, item), 'rb') as f:
                data = f.read().replace(b'\r\n', b'\n')
            with open(os.path.join(folder, item), 'wb') as f:
                f.write(data)
        expected = {
            'printed': [line for line in printed if not line.startswith('run_directory')],
            'variables': {v.name: [float(x) for x in np.array(v.value, dtype=float).flatten()] for v in m._variables},
            'parameters': {p.name: [float(x) for x in np.array(p.value, dtype=float).flatten()] for p in m._parameters},
            'objfcnval': float(m.options.OBJFCNVAL),
            'appstatus': int(m.options.APPSTATUS),
        }
        write_text(os.path.join(folder, 'expected.json'), json.dumps(expected, indent=1))
        m.cleanup()


def manifests(root):
    """Manifests of run_python_script: the shape that run_model_program gives."""
    out = {}
    scripts = {
        'success': gk_mcp._template_for('steady_state', 'gekko_model'),
        'runtime_error': 'import sys\nprint("before")\nsys.exit(3)\n',
        'exception': 'from gekko import GEKKO\nm = GEKKO(remote=False)\nraise ValueError("bad value")\n',
        'syntax_error': 'x = (\n',
        'timeout': 'import time\nprint("waiting", flush=True)\ntime.sleep(30)\n',
    }
    for name, source in scripts.items():
        path = 'scripts/%s.py' % name
        gk_mcp.save_model_script(root, path, source, overwrite=True)
        timeout = 2 if name == 'timeout' else 120
        manifest = gk_mcp.run_python_script(root, path=path, timeout_seconds=timeout)
        for model in manifest.get('models', []):
            PLACES.add(model['original_path'], '<MODEL>')
        bundle = os.path.join(str(root), '.mcp', 'runs', manifest['run_id'])
        norm = PLACES.norm(manifest)
        for key in ('runner_stdout', 'runner_stderr'):
            if key in norm:
                norm[key] = norm[key].replace(manifest['run_id'], '<RUN>')
        norm['run_id'] = '<RUN>'
        norm['bundle_dir'] = norm.get('bundle_dir', '').replace(manifest['run_id'], '<RUN>') or None
        if norm['bundle_dir'] is None:
            del norm['bundle_dir']
        norm['duration_seconds'] = '<SECONDS>' if isinstance(norm['duration_seconds'], float) else norm['duration_seconds']
        for model in norm.get('models', []):
            model['model_name'] = '<NAME>' if model['model_name'].startswith('gk_model') else model['model_name']
        out[name] = {
            'manifest': norm,
            'bundle_files': sorted(
                os.path.relpath(os.path.join(folder, item), bundle).replace('\\', '/')
                for folder, _, items in os.walk(bundle) for item in items if 'models' not in folder.replace(bundle, '')),
        }
    return out


def main():
    make_runs()
    empty_folder(EXPECTED)
    with tempfile.TemporaryDirectory() as tmp:
        root = gk_mcp.Path(tmp).resolve() / 'workspace'
        shutil.copytree(RUNS, root / '.mcp' / 'runs')
        set_times(root)
        PLACES.add(root, '<ROOT>')
        PLACES.add(tmp, '<TMP>')
        PLACES.add(OUT, '<FIXTURES>')
        text_cases()
        workspace_cases(root)
        dumps_cases(root)
        model_cases(root)
        script_cases(root)
        result = manifests(root)
    # the folders of the models, also those the runner left behind
    for resolved, name in PLACES.items:
        if name == '<MODEL>':
            shutil.rmtree(resolved, ignore_errors=True)
    write_text(os.path.join(EXPECTED, 'cases.json'), json.dumps(CASES, indent=1))
    write_text(os.path.join(EXPECTED, 'manifests.json'), json.dumps(result, indent=1))
    scaffold_models()
    print('%d cases, %d runs' % (len(CASES), len(os.listdir(RUNS))))


if __name__ == '__main__':
    main()
