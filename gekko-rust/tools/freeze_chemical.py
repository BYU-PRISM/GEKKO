"""Freeze reference files from Python GEKKO for tests/chemical.rs.

Development tool only. The Rust crate never runs it and the tests do not
need Python: the files it writes are committed under tests/fixtures/chem_*.

    python tools/freeze_chemical.py --solve      # what the committed fixtures are from
    python tools/freeze_chemical.py              # input files only (no expected.json: the tests need --solve)
    python tools/freeze_chemical.py --probe      # only report which models Python solves
    python tools/freeze_chemical.py --solve chem_mixer chem_python     # some of them

Each fixture is one function that builds a model with gekko.chemical. The
input files that GEKKO writes for it (.apm, .csv, .info, measurements.dbs)
are copied to tests/fixtures/<name>/ with LF line endings. With --solve the
local apm executable is run and results.json, options.json and
expected.json (the values the Python variables hold after the solve) are
stored as well, for the fixtures that Python itself solves with the local
executable. tests/fixtures/chem_python/data.json holds what Python reports
without a model file: units and descriptions of every property, and the
messages of the errors.

The matching Rust models are in tests/chemical.rs. Keep the two in step.

The GEKKO source is found in the repository this crate is in, in the
folder named by the environment variable GEKKO_REPO.
"""
import json
import os
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
for repo in (os.environ.get('GEKKO_REPO'), os.path.dirname(os.path.dirname(HERE))):
    if repo and os.path.isfile(os.path.join(repo, 'gekko', 'chemical.py')):
        sys.path.insert(0, repo)
        break

import numpy as np                      # noqa: E402
from gekko import GEKKO, chemical       # noqa: E402
import frozen_solver                # noqa: E402,F401  IPOPT unless a model selects a solver

OUT = os.path.join(os.path.dirname(HERE), 'tests', 'fixtures')
FIXTURES = {}

CONSTANT = ['mw', 'tc', 'pc', 'vc', 'ccf', 'mp', 'tpt', 'tpp', 'nbp', 'lmv', 'ighf', 'iggf', 'igae', 'shf',
            'sgf', 'sae', 'hfmp', 'snhc', 'af', 'rg', 'sp', 'dm', 'r', 'q', 'ri', 'fp', 'lfl', 'ufl', 'lflt',
            'uflt', 'ait']
TEMPERATURE = ['sd', 'ld', 'svp', 'lvp', 'hvap', 'scp', 'lcp', 'igcp', 'svc', 'lv', 'vv', 'sk', 'lk', 'vk',
               'st', 'sh', 'lh', 'vh']


def fixture(solve=True):
    """solve=False: Python does not solve this model with the local executable."""
    def register(fn):
        FIXTURES['chem_' + fn.__name__] = (fn, solve)
        return fn
    return register


def model(name, compounds=('propane', 'water'), level=1):
    """A model with compounds and a flowsheet, as the examples of the documentation start."""
    m = GEKKO(remote=False, name='chem_' + name)
    c = chemical.Properties(m)
    for compound in compounds:
        c.compound(compound)
    f = chemical.Flowsheet(m, stream_level=level)
    return m, c, f


# ----------------------------------------------------------------- thermo

@fixture()
def thermo_const():
    """Every temperature independent property."""
    m = GEKKO(remote=False, name='chem_thermo_const')
    c = chemical.Properties(m)
    c.compound('water')
    c.compound('hexane')
    props = [c.thermo(prop) for prop in CONSTANT]
    # one variable: the solvers need at least one
    total = m.Var()
    m.Equation(total == props[0]['water'] + props[0]['hexane'])
    return m


@fixture()
def thermo_temp():
    """Every temperature dependent property at one temperature."""
    m = GEKKO(remote=False, name='chem_thermo_temp')
    c = chemical.Properties(m)
    c.compound('water')
    c.compound('hexane')
    T = m.Param(value=310)
    for prop in TEMPERATURE:
        c.thermo(prop, T)
    return m


@fixture()
def thermo_docs():
    """examples/test_thermo.py and the example of the documentation."""
    m = GEKKO(remote=False, name='chem_thermo_docs')
    c = chemical.Properties(m)
    c.compound('water')
    c.compound('hexane')
    c.compound('heptane')
    c.thermo('mw')
    T = m.Param(value=310)
    c.thermo('lvp', T)
    return m


@fixture()
def thermo_inputs():
    """Every kind of temperature argument, names in upper case, compound names of every form."""
    m = GEKKO(remote=False, name='chem_thermo_inputs')
    c = chemical.Properties(m)
    c.compound('ethyl acetate')     # common name with a space
    c.compound('64-17-5')           # CAS number of ethanol
    c.compound('74-98-6')           # CAS number of propane
    c.compound('n-butane')          # common name
    c.compound('Butane')            # IUPAC name, with a capital
    c.compound('water')
    c.compound('water')             # a compound may be repeated
    k = m.Const(320, name='k')
    tp = m.Param(value=305.5)
    tfv = m.FV(value=310)
    tmv = m.MV(value=315)
    tv = m.Var(value=320, lb=280, ub=400)
    tsv = m.SV(value=325)
    tcv = m.CV(value=330)
    ti = m.Intermediate(tv + 5)
    m.Equation(tv == 322)
    m.Equation(tsv == 325)
    m.Equation(tcv == 330)
    c.thermo('lvp')                 # default temperature
    c.thermo('LVP', 350)            # an integer
    c.thermo('Lcp', 290.5)          # a float
    c.thermo('hvap', tp)
    c.thermo('ld', tfv)
    c.thermo('lv', tmv)
    c.thermo('igcp', tv)
    c.thermo('lk', tsv)
    c.thermo('st', tcv)
    c.thermo('lh', k)
    c.thermo('vh', ti)
    c.thermo('vv', tv + 10)
    c.thermo('vk', 2 * tp - 300)
    c.thermo('MW', tv)              # temperature is not used
    c.thermo('Tc')
    return m


@fixture()
def boil():
    """examples/test_chemical.py: the boiling point of water."""
    m = GEKKO(remote=False, name='chem_boil')
    c = chemical.Properties(m)
    c.compound('propane')
    c.compound('water')
    T = m.Var(value=310)
    vp = c.thermo('lvp', T)
    atm = 101325
    m.Equation(vp['water'] == atm)
    f = chemical.Flowsheet(m)
    f.vessel(ni=3, mass=True)
    m.options.solver = 1
    m.options.diaglevel = 0
    return m


@fixture(solve=False)
def unknown():
    """A property name that is not in the list: no error before the solve."""
    m = GEKKO(remote=False, name='chem_unknown')
    c = chemical.Properties(m)
    c.compound('water')
    c.thermo('xyz')
    c.thermo('XyZ', m.Param(300))
    return m


# -------------------------------------------------------------- flowsheet

@fixture()
def mixer():
    """examples/test_mixer.py"""
    m = GEKKO(remote=False, name='chem_mixer')
    f = chemical.Flowsheet(m)
    P = chemical.Properties(m)
    P.compound('Butane')
    P.compound('Propane')
    feed1 = f.stream(fixed=False)
    feed2 = f.stream(fixed=False)
    m_feed1 = f.massflows(sn=feed1.name)
    m_feed2 = f.massflows(sn=feed2.name)
    mx = f.mixer(ni=2)
    f.connect(feed1, mx.inlet[0])
    f.connect(feed2, mx.inlet[1])
    m.options.SOLVER = 1
    f.massflows(sn=mx.outlet)
    mi = [50, 150]
    for i in range(2):
        m.fix(m_feed1.mdoti[i], val=mi[i])
        m.fix(m_feed2.mdoti[i], val=mi[i])
    m.fix(feed1.P, val=101325)
    m.fix(feed2.P, val=101325)
    m.fix(feed1.T, val=300)
    m.fix(feed2.T, val=305)
    return m


@fixture()
def streams():
    """A free stream and a free reserve."""
    m, c, f = model('streams')
    f.stream(fixed=False)
    f.reserve()
    m.options.SOLVER = 1
    return m


@fixture(solve=False)
def fixed():
    """A stream and a reserve of parameters. Nothing is left to solve:
    APMonitor answers 'Solution Not Found'."""
    m, c, f = model('fixed', compounds=('propane', 'water', 'hexane'))
    f.stream()
    f.reserve(fixed=True)
    m.options.SOLVER = 1
    return m


@fixture()
def flash():
    """A flash drum with a vapor inlet (documentation of set_phase)."""
    m, c, f = model('flash')
    fl = f.flash()
    f.set_phase(fl.inlet, 'vapor')
    f.set_phase(fl.liquid, 'Liquid')
    m.options.SOLVER = 1
    return m


@fixture(solve=False)
def flash_column():
    """The local apm executable stops with an access violation on a flash column."""
    m, c, f = model('flash_column')
    f.flash_column()
    m.options.SOLVER = 1
    return m


@fixture()
def mass():
    """Mass of a new and of a named reserve, mass flow of a new and of a named stream."""
    m, c, f = model('mass')
    f.mass()
    r = f.reserve()
    f.mass(rn=r.name)
    f.massflow()
    s = f.stream()
    f.massflow(sn=s.name)
    m.options.SOLVER = 1
    return m


@fixture()
def flows():
    """Mass and molar flows of the compounds of new and of named streams."""
    m, c, f = model('flows', compounds=('propane', 'water', 'hexane'))
    f.massflows()
    s = f.stream()
    f.massflows(sn=s.name)
    f.molarflows()
    s2 = f.stream()
    f.molarflows(sn=s2)             # the object in place of its name
    m.options.SOLVER = 1
    return m


@fixture()
def presets():
    """Objects with values given by the caller: parameters, variables, numbers and expressions."""
    m, c, f = model('presets')
    total = m.Var(value=20.0)
    y = chemical.MassObj()
    y.m = total                     # a variable
    f.mass(y)
    y = chemical.MassObj()
    y.m = 2 * total                 # an expression
    r = f.reserve()
    f.mass(y, rn=r.name)
    y = chemical.MassflowObj()
    y.mdot = m.Param(value=3.0)     # a parameter
    s = f.stream(fixed=False)
    f.massflow(y, sn=s.name)
    y = chemical.MassflowObj()
    y.mdot = 44.0                   # a number
    y.mdoti = [m.Var(value=30.0), m.Var(value=14.0)]
    s = f.stream(fixed=False)
    f.massflows(y, sn=s.name)
    y = chemical.MolarflowObj()
    a = m.Param(value=0.25)
    y.ndoti = [a, 3 * a]
    s = f.stream(fixed=False)
    f.molarflows(y, sn=s.name)
    m.options.SOLVER = 1
    return m


@fixture()
def units():
    """One of each unit operation, not connected."""
    m, c, f = model('units')
    f.mixer()
    f.mixer(ni=3)
    f.pid()
    f.pump()
    f.reactor(ni=2)
    f.recovery()
    f.splitter()
    f.splitter(4)
    f.splitter(1)
    f.stage(opt=2)
    f.stream_lag()
    f.vessel(ni=3)
    f.vessel(ni=1, mass=True)
    f.reactor()
    m.options.SOLVER = 1
    return m


@fixture(solve=False)
def stage1():
    """The local apm executable stops with an access violation on the index-1 stage."""
    m, c, f = model('stage1')
    f.stage(opt=1)
    f.stage(opt=3)
    m.options.SOLVER = 1
    return m


@fixture()
def connect():
    """A mixer into a splitter (documentation of connect)."""
    m, c, f = model('connect')
    mix = f.mixer()
    spl = f.splitter()
    f.connect(mix.outlet, spl.inlet)
    m.options.SOLVER = 1
    return m


@fixture()
def level0():
    """Stream level 0: compositions only."""
    m, c, f = model('level0', level=0)
    s = f.stream(fixed=False)
    f.reserve()
    mx = f.mixer()
    f.connect(s, mx.inlet[0])
    f.splitter()
    f.massflows()
    f.molarflows()
    f.recovery()
    f.stream_lag()
    f.pump()
    f.mass()
    m.options.SOLVER = 1
    return m


@fixture()
def process():
    """Two feeds into a mixer, a pump and a splitter, with the mass flows of each outlet."""
    m, c, f = model('process', compounds=('butane', 'propane', 'pentane'))
    feed1 = f.stream(fixed=False)
    feed2 = f.stream(fixed=False)
    mf1 = f.massflows(sn=feed1.name)
    mf2 = f.massflows(sn=feed2.name)
    mx = f.mixer(ni=2)
    f.connect(feed1, mx.inlet[0])
    f.connect(feed2, mx.inlet[1])
    spl = f.splitter(no=3)
    f.connect(mx.outlet, spl.inlet)
    out = [f.massflows(sn=o) for o in spl.outlet]
    for i, (a, b) in enumerate([(10, 40), (20, 25), (30, 5)]):
        m.fix(mf1.mdoti[i], val=a)
        m.fix(mf2.mdoti[i], val=b)
    m.fix(feed1.P, val=202650)
    m.fix(feed2.P, val=202650)
    m.fix(feed1.T, val=290)
    m.fix(feed2.T, val=310)
    spl.split[0].value = 0.5
    spl.split[1].value = 0.3
    m.Equation(out[0].mdot >= 0)
    m.options.SOLVER = 1
    return m


@fixture()
def dynamic():
    """A step in the molar flow of a feed through a stream lag, over time."""
    m, c, f = model('dynamic', level=0)
    m.time = [0, 1, 2, 3, 4, 5, 6, 8, 10]
    feed = f.stream(fixed=True)
    feed.ndot.value = [1, 1, 2, 2, 2, 2, 2, 2, 2]
    lag = f.stream_lag()
    lag.tau.value = 2.0
    f.connect(feed, lag.inlet)
    f.molarflows(sn=lag.outlet)
    m.options.IMODE = 4
    m.options.SOLVER = 1
    return m


# ---------------------------------------------------------------- python

def message(call):
    try:
        call()
    except Exception as err:                # noqa: BLE001
        return {'type': type(err).__name__, 'message': str(err)}
    return None


def python_data(do_solve):
    """What Python reports without a model file."""
    data = {'properties': {}, 'errors': {}}
    m = GEKKO(remote=False)
    c = chemical.Properties(m)
    c.compound('water')
    T = m.Param(300)
    for prop in CONSTANT + TEMPERATURE:
        y = c.thermo(prop, T)
        data['properties'][prop] = {'units': y['units'], 'property': y['property'],
                                    'temperature_dependent': 'T' in y}
    y = c.thermo('xyz', T)
    data['unknown_keys'] = sorted(y.keys())
    errors = data['errors']
    errors['compound_after_thermo'] = message(lambda: c.compound('hexane'))
    m.cleanup()

    m, c, f = model('errors')
    errors['phase_unknown'] = message(lambda: f.set_phase('feed1', 'plasma'))
    errors['phase_not_text'] = message(lambda: f.set_phase('feed1', 3))
    errors['phase_no_name'] = message(lambda: f.set_phase(3, 'liquid'))
    y = chemical.MassflowObj()
    y.mdoti = [1.0, 2.0, 3.0]
    errors['list_length'] = message(lambda: f.massflows(y))
    errors['cxnl_length'] = message(lambda: f.cxnl([1.0], 0.5))
    data['phase_returned'] = [f.set_phase('feed1', 'VAPOR'), f.set_phase('feed1', None)]
    data['dfrac'] = [f.dfrac()]
    m.cleanup()

    m, c, f = model('errors', level=0)
    errors['flash_level0'] = message(f.flash)
    errors['flash_column_level0'] = message(f.flash_column)
    data['objects_after_flash_error'] = list(m._objects)
    m.cleanup()

    m = GEKKO(remote=False)
    f = chemical.Flowsheet(m)
    data['dfrac'].append(f.dfrac())
    errors['stream_no_compounds'] = message(f.stream)
    errors['reserve_no_compounds'] = message(f.reserve)
    data['objects_after_stream_error'] = list(m._objects)
    data['parameters_after_stream_error'] = [p.name for p in m._parameters]
    data['variables_after_stream_error'] = [v.name for v in m._variables]
    data['stream_levels'] = []
    for level in (-1, 0, 1, 2):
        chemical.Flowsheet(m, stream_level=level)
        data['stream_levels'].append([level, m.options.STREAM_LEVEL])
    m.cleanup()

    if do_solve:
        # the error of the solve for a property and for a compound that APMonitor does not have
        m = FIXTURES['chem_unknown'][0]()
        errors['solve_unknown_property'] = message(lambda: m.solve(disp=False))
        m.cleanup()
        m = GEKKO(remote=False)
        c = chemical.Properties(m)
        c.compound('unobtainium')
        c.thermo('mw')
        errors['solve_unknown_compound'] = message(lambda: m.solve(disp=False))
        m.cleanup()
    folder = os.path.join(OUT, 'chem_python')
    os.makedirs(folder, exist_ok=True)
    path = os.path.join(folder, 'data.json')
    if not do_solve and os.path.isfile(path):
        # keep the messages of the solve from an earlier run
        with open(path) as f:
            old = json.load(f)
        for key in ('solve_unknown_property', 'solve_unknown_compound'):
            if key in old.get('errors', {}):
                errors[key] = old['errors'][key]
    with open(path, 'w', newline='\n') as f:
        # one line for each top-level item and each property
        f.write('{\n')
        for i, (key, value) in enumerate(data.items()):
            if isinstance(value, dict):
                inner = ',\n'.join('  %s: %s' % (json.dumps(k), json.dumps(v)) for k, v in value.items())
                text = '{\n%s\n }' % inner
            else:
                text = json.dumps(value)
            f.write(' %s: %s%s\n' % (json.dumps(key), text, ',' if i + 1 < len(data) else ''))
        f.write('}\n')
    return ['data.json']


# ---------------------------------------------------------------- driver

def empty_folder(folder):
    """Create the folder, or delete what is in it."""
    os.makedirs(folder, exist_ok=True)
    for item in os.listdir(folder):
        path = os.path.join(folder, item)
        if os.path.isdir(path):
            shutil.rmtree(path)
        else:
            os.remove(path)


def copy_lf(source, dest):
    with open(source, 'rb') as f:
        data = f.read().replace(b'\r\n', b'\n')
    with open(dest, 'wb') as f:
        f.write(data)


def values(items):
    return {v.name: [float(x) for x in np.array(v.value, dtype=float).flatten()] for v in items}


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
        copy_lf(os.path.join(m._path, item), os.path.join(folder, item))
    m.cleanup()
    if do_solve:
        # a second model: the writers above changed value states of the first
        m = build()
        try:
            m.solve(disp=False)
        except Exception as err:            # noqa: BLE001
            if 'The local executable does not have this feature' not in str(err):
                raise
            # the files are compared; the tests expect this error from the solve
            with open(os.path.join(folder, 'local_error.txt'), 'w', newline='\n') as f:
                f.write(str(err).replace('\r', '') + '\n')
            m.cleanup()
            return sorted(os.listdir(folder))
        for item in ('results.json', 'options.json'):
            copy_lf(os.path.join(m._path, item), os.path.join(folder, item))
        expected = {
            'variables': values(m._variables),
            'parameters': values(m._parameters),
            'intermediates': values(m._intermediates),
            'objfcnval': m.options.OBJFCNVAL,
            'appstatus': m.options.APPSTATUS,
        }
        with open(os.path.join(folder, 'expected.json'), 'w', newline='\n') as f:
            json.dump(expected, f, indent=1)
            f.write('\n')
        m.cleanup()
    return sorted(os.listdir(folder))


def probe(name, build):
    """Report whether Python solves the model with the local executable."""
    m = build()
    try:
        m.solve(disp=False)
        print('%-20s solved   APPSTATUS=%s variables=%d parameters=%d' %
              (name, m.options.APPSTATUS, len(m._variables), len(m._parameters)))
    except Exception as err:                # noqa: BLE001
        print('%-20s FAILED   %s' % (name, ' | '.join(str(err).split('\n'))[-300:]))
    m.cleanup()


def main():
    do_solve = '--solve' in sys.argv
    only = [a for a in sys.argv[1:] if not a.startswith('--')]
    for name, (build, solvable) in FIXTURES.items():
        if only and name not in only:
            continue
        if '--probe' in sys.argv:
            probe(name, build)
            continue
        files = freeze(name, build, do_solve and solvable)
        print('%-20s %s' % (name, ' '.join(files)))
    if '--probe' not in sys.argv and (not only or 'chem_python' in only):
        print('%-20s %s' % ('chem_python', ' '.join(python_data(do_solve))))


if __name__ == '__main__':
    main()
