"""Front-end regressions; run with python -m unittest gekko.gk_frontend_test.

These tests need no apm executable and no server. FakeApm stands in for the
process that GEKKO.solve starts, so the files GEKKO writes, the environment it
passes and the way it reads the answer back can all be checked directly.
"""
import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
import warnings
from unittest.mock import patch
from urllib.parse import parse_qs

import numpy as np

from gekko import GEKKO, apm
from gekko import gk_write_files
from gekko.gk_parameter import GKParameter
from gekko.gk_variable import GKVariable


def apm_options(model, **variables):
    """Content of an options.json file for `model`, as apm writes it."""
    names = model.options._output_option_list + model.options._inout_option_list
    data = {'APM': dict((name, getattr(model.options, name)) for name in names)}
    data.update(variables)
    return data


class FakeProcess(object):
    def __init__(self, out, err):
        self.stdout = io.StringIO(out)
        self._out = out
        self._err = err
        self.unread_at_wait = []

    def _unread(self):
        return len(self._out) - self.stdout.tell()

    def wait(self, timeout=None):
        self.unread_at_wait.append(self._unread())
        return 0

    def communicate(self, timeout=None):
        return self.stdout.read(), self._err

    def kill(self):
        pass


class FakeApm(object):
    """Replacement for subprocess.Popen in gekko.gekko.

    files: name -> text (or a dict, written as JSON) created in the model
    folder when the process starts, as apm would write them.
    """
    def __init__(self, files=None, out='', err=''):
        self.files = files or {}
        self.out = out
        self.err = err
        self.command = None
        self.env = None
        self.folder_at_start = None
        self.inputs = {}
        self.process = None

    def __call__(self, command, **kwargs):
        folder = kwargs['cwd']
        self.command = command
        self.env = kwargs['env']
        self.folder_at_start = sorted(os.listdir(folder))
        for name in self.folder_at_start:
            path = os.path.join(folder, name)
            if os.path.isfile(path):
                with open(path) as f:
                    self.inputs[name] = f.read()
        for name, content in self.files.items():
            if not isinstance(content, str):
                content = json.dumps(content)
            with open(os.path.join(folder, name), 'w') as f:
                f.write(content)
        self.process = FakeProcess(self.out, self.err)
        return self.process


def solve(model, fake, **kwargs):
    kwargs.setdefault('disp', False)
    with patch('gekko.gekko.subprocess.Popen', fake):
        model.solve(**kwargs)


class FrontEndTestCase(unittest.TestCase):
    def model(self, **kwargs):
        m = GEKKO(remote=False, **kwargs)
        self.addCleanup(m.cleanup)
        return m

    def simple(self, **kwargs):
        """One variable, one equation, and the fake apm that solves it."""
        m = self.model(**kwargs)
        x = m.Var(1.0)
        m.Equation(x == 2)
        fake = FakeApm(files={
            'results.json': {'time': [0.0], x.name: [2.0]},
            'options.json': apm_options(m),
        })
        return m, x, fake


class ResultLoadingTests(FrontEndTestCase):
    def horizon_model(self, steps):
        m = self.model()
        u = m.MV(0.0, name='u')
        y = m.CV(0.0, name='y')
        mv = {'LSTVAL': 0.0, 'NEWVAL': 1.0, 'AWS': 0, 'NXTVAL': 2.0}
        cv = {'MODEL': 0.0, 'LSTVAL': 0.0, 'BIAS': 0.0}
        for i in range(steps + 1):
            mv['PRED[%d]' % i] = 10.0 + i
            cv['PRED[%d]' % i] = 20.0 + i
        for i in range(1, steps + 1):
            mv['DPRED[%d]' % i] = 0.5 * i
        with open(os.path.join(m._path, 'options.json'), 'w') as f:
            json.dump(apm_options(m, u=mv, y=cv), f)
        return m, u, y

    def test_dpred_is_loaded(self):
        m, u, y = self.horizon_model(4)
        m.load_JSON()
        self.assertEqual(u.DPRED, [0.5, 1.0, 1.5, 2.0])

    def test_pred_and_dpred_cover_a_long_horizon(self):
        m, u, y = self.horizon_model(25)
        m.load_JSON()
        self.assertEqual(u.PRED, [10.0 + i for i in range(26)])
        self.assertEqual(y.PRED, [20.0 + i for i in range(26)])
        self.assertEqual(u.DPRED, [0.5 * i for i in range(1, 26)])

    def test_indexed_values_are_ordered_by_number(self):
        # 'PRED[10]' sorts before 'PRED[2]' as text
        m, u, y = self.horizon_model(12)
        m.load_JSON()
        self.assertEqual(u.PRED[2], 12.0)
        self.assertEqual(u.PRED[10], 20.0)

    def test_single_value_pred_is_kept(self):
        m, u, y = self.horizon_model(0)
        with open(os.path.join(m._path, 'options.json')) as f:
            data = json.load(f)
        data['y'] = {'MODEL': 0.0, 'LSTVAL': 0.0, 'BIAS': 0.0, 'PRED': 7.0}
        with open(os.path.join(m._path, 'options.json'), 'w') as f:
            json.dump(data, f)
        m.load_JSON()
        self.assertEqual(y.PRED, 7.0)

    def test_missing_results_file_is_an_error(self):
        m = self.model()
        m.Var(1.0)
        with self.assertRaisesRegex(IOError, 'results.json'):
            m.load_results()

    def test_solve_reads_the_answer(self):
        m, x, fake = self.simple()
        solve(m, fake)
        self.assertEqual(x.value, [2.0])
        self.assertEqual(fake.command[1], m._model_name)

    def test_earlier_answer_is_not_reported_when_apm_writes_nothing(self):
        m, x, fake = self.simple()
        solve(m, fake)
        with self.assertRaisesRegex(Exception, 'Solution Not Found'):
            solve(m, FakeApm(out='stopped early\n'))

    def test_earlier_answer_files_are_removed_before_each_run(self):
        m, x, fake = self.simple()
        solve(m, fake)
        again = FakeApm(files=fake.files)
        solve(m, again)
        for name in ('results.json', 'options.json', 'results.csv'):
            self.assertNotIn(name, again.folder_at_start)

    def test_time_limit_stops_the_solver_and_its_shell(self):
        m, x, fake = self.simple()
        m.options.MAX_TIME = 3
        waits = []

        def communicate(timeout=None):
            waits.append(timeout)
            if len(waits) == 1:
                raise subprocess.TimeoutExpired('apm', timeout)
            return '', ''

        def start(command, **kwargs):
            process = FakeApm.__call__(fake, command, **kwargs)
            process.communicate = communicate
            return process

        with patch('gekko.gekko._kill_process_tree') as stop:
            with patch('gekko.gekko.subprocess.Popen', start):
                with self.assertRaisesRegex(Exception, 'Time Limit Exceeded: 3'):
                    m.solve(disp=False)
        stop.assert_called_once_with(fake.process)
        self.assertEqual(waits, [3, None])

    def test_stopping_a_process_stops_what_it_started(self):
        from gekko.gekko import _kill_process_tree
        code = ("import subprocess, sys, time;"
                "child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)']);"
                "print(child.pid, flush=True); time.sleep(60)")
        parent = subprocess.Popen([sys.executable, '-c', code], stdout=subprocess.PIPE,
                                  universal_newlines=True)
        self.addCleanup(parent.stdout.close)
        child_pid = int(parent.stdout.readline())
        started = time.time()
        _kill_process_tree(parent)
        parent.wait(timeout=20)
        self.assertLess(time.time() - started, 20)
        if sys.platform.startswith('win'):
            listed = subprocess.run(['tasklist', '/FI', 'PID eq %d' % child_pid],
                                    capture_output=True, universal_newlines=True).stdout
            self.assertNotIn(str(child_pid), listed)

    def test_solver_error_is_raised(self):
        m, x, fake = self.simple()
        fake.out = 'APMonitor\n @error: Solution Not Found\n'
        with self.assertRaisesRegex(Exception, '@error: Solution Not Found'):
            solve(m, fake)

    def test_output_is_read_to_the_end_before_waiting(self):
        m, x, fake = self.simple()
        fake.out = ''.join('line %d\n' % i for i in range(50))
        shown = io.StringIO()
        with contextlib.redirect_stdout(shown):
            solve(m, fake, disp=True, debug=2)
        self.assertEqual([n for n in fake.process.unread_at_wait if n > 0], [])
        self.assertIn('line 49', shown.getvalue())

    def test_error_is_found_in_streamed_output(self):
        m, x, fake = self.simple()
        fake.out = 'line 1\n @error: Model Expression\n detail\n'
        with self.assertRaisesRegex(Exception, '@error: Model Expression\n detail'):
            solve(m, fake, debug=2)


class ModelBuildingTests(FrontEndTestCase):
    def test_fixed_connection_with_second_position(self):
        m = self.model()
        x = m.FV(1.0)
        m.Connection(x, 'fixed', pos2=1)
        self.assertEqual(m._connections, [x.name + '=fixed'])

    def test_fv_and_mv_bounds_are_written_once(self):
        m = self.model()
        f = m.FV(1.0, lb=0, ub=5, name='f')
        u = m.MV(1.0, lb=0, ub=5, name='u')
        u.STATUS = 1
        m._generate_dbs_file()
        with open(os.path.join(m._path, 'measurements.dbs')) as dbs:
            lines = dbs.read().splitlines()
        for name in ('f', 'u'):
            self.assertEqual(lines.count(name + '.LOWER = 0'), 1)
            self.assertEqual(lines.count(name + '.UPPER = 5'), 1)
        self.assertIn('u.STATUS = 1', lines)
        self.assertEqual(len(lines), len(set(lines)))

    def test_bounds_are_still_options_of_every_type(self):
        m = self.model()
        for item in (m.Param(1), m.FV(1), m.MV(1), m.Var(1), m.SV(1), m.CV(1)):
            item.LOWER = -1
            item.UPPER = 1
            self.assertEqual((item.LOWER, item.UPPER), (-1, 1))

    def test_options_print_as_text(self):
        m = self.model()
        m.options.IMODE = 6
        lines = str(m.options).splitlines()
        self.assertIn('IMODE = 6', lines)
        self.assertIn('SOLVER = 3', lines)
        self.assertIn('APPSTATUS = 1', lines)
        self.assertEqual(lines, sorted(lines))

    def test_unnamed_intermediates_are_numbered_per_model(self):
        first = self.model()
        a = first.Var(1.0)
        names = [first.Intermediate(a * 2).name, first.Const(3).name, first.Intermediate(a + 1).name]
        self.assertEqual(names, ['i0', 'i1', 'i2'])
        second = self.model()
        b = second.Var(1.0)
        self.assertEqual(second.Intermediate(b * 2).name, 'i0')
        self.assertEqual(first.Intermediate(a * 3).name, 'i3')

    def test_named_items_do_not_use_a_number(self):
        m = self.model()
        x = m.Var(1.0)
        self.assertEqual(m.Intermediate(x * 2, name='Total Flow').name, 'total_flow')
        self.assertEqual(m.Const(2, name='k').name, 'k')
        self.assertEqual(m.Intermediate(x * 3).name, 'i0')

    def test_integer_names_have_one_prefix(self):
        m = self.model()
        names = [getattr(m, kind)(integer=True).name
                 for kind in ('Param', 'FV', 'MV', 'Var', 'SV', 'CV')]
        self.assertEqual(names, ['int_p1', 'int_p2', 'int_p3', 'int_v1', 'int_v2', 'int_v3'])
        self.assertEqual(m.CV(integer=True, name='Level').name, 'int_level')

    def test_parameter_and_variable_classes_name_themselves(self):
        self.assertRegex(GKParameter().name, r'^p\d+$')
        self.assertRegex(GKVariable().name, r'^v\d+$')

    def test_unused_json_writers_are_gone(self):
        self.assertFalse(hasattr(gk_write_files, '_to_JSON'))
        self.assertFalse(hasattr(gk_write_files, '_jsonify'))

    def test_values_convert_to_numpy_arrays(self):
        m = self.model()
        m.time = [0, 1, 2]
        m.options.IMODE = 4
        x = m.Var([1, 2, 3])
        p = m.Param(2)
        with warnings.catch_warnings():
            warnings.simplefilter('error')
            self.assertEqual(np.array(x.value).tolist(), [1, 2, 3])
            self.assertEqual(np.array(x.value, dtype=float).dtype, np.dtype(float))
            self.assertEqual(np.asarray(x.value, dtype=float).tolist(), [1.0, 2.0, 3.0])
            self.assertEqual(float(np.array(p.value, dtype=float)), 2.0)
            m._write_csv()

    def test_csv_status_uses_one_attribute(self):
        m = self.model()
        x = m.Var(1.0)
        m._write_csv()
        self.assertEqual(m._csv_status, 'generated')
        self.assertFalse(hasattr(m, 'csv_status'))
        empty = self.model()
        empty._write_csv()
        self.assertEqual(empty._csv_status, 'none')


class DebugTests(FrontEndTestCase):
    def test_name_check_accepts_a_model_with_objects(self):
        m = self.model()
        a = m.Var(1.0)
        b = m.Var(2.0)
        m.sum([a, b])
        m.max2(a, b)
        m.name_check()

    def test_name_check_finds_a_repeated_name(self):
        m = self.model()
        m.Var(1.0, name='flow')
        m.Param(1.0, name='flow')
        with self.assertRaisesRegex(NameError, 'flow is used multiple times'):
            m.name_check()

    def test_name_check_finds_a_reserved_name(self):
        m = self.model()
        m.Var(1.0, name='sqrt')
        with self.assertRaisesRegex(NameError, 'sqrt is an illegal name'):
            m.name_check()

    def test_debug_level_three_runs_every_check(self):
        m = self.model()
        m.time = [0, 1, 2]
        u = m.MV(0.0, name='u')
        u.STATUS = 1
        y = m.CV(0.0, name='y')
        y.STATUS = 1
        y.SP = 1
        y.TR_INIT = 1
        s = m.sum([u, y])
        m.Equation(y.dt() == -y + u)
        m.options.IMODE = 6
        m.options.CV_TYPE = 2
        mv = {'LSTVAL': 0.0, 'NEWVAL': 1.0, 'AWS': 0, 'NXTVAL': 1.0, 'PRED[0]': 0.0,
              'DPRED[1]': 0.0, 'STATUS': 1, 'LOWER': -1e20, 'UPPER': 1e20}
        cv = {'MODEL': 0.0, 'LSTVAL': 0.0, 'BIAS': 0.0, 'PRED[0]': 0.0, 'STATUS': 1,
              'SP': 1, 'TR_INIT': 1, 'FDELAY': 0, 'LOWER': -1e20, 'UPPER': 1e20}
        options = apm_options(m, u=mv, y=cv)
        for name in m.options._input_option_list:
            options['APM'][name] = getattr(m.options, name)
        zeros = [0.0, 0.0, 0.0]
        fake = FakeApm(files={
            'results.json': {'time': [0.0, 1.0, 2.0], 'u': zeros, 'y': zeros, s.name: zeros},
            'options.json': options,
        })
        shown = io.StringIO()
        with contextlib.redirect_stdout(shown):
            solve(m, fake, debug=3)
        self.assertNotIn('was not written correctly', shown.getvalue())


class SolverSelectionTests(FrontEndTestCase):
    def solver_written(self, value):
        m, x, fake = self.simple()
        m.options.SOLVER = value
        solve(m, fake)
        lines = fake.inputs['measurements.dbs'].splitlines()
        return [line for line in lines if line.startswith('APM.SOLVER =')], m

    def test_solvers_by_name_and_number(self):
        # APMonitor numbers the solvers 1=APOPT, 2=BPOPT, 3=IPOPT, 4=CPOPT
        for number, name, written in ((0, 'ALL', 0), (1, 'APOPT', 1), (2, 'BPOPT', 2), (3, 'CPOPT', 4), (5, 'IPOPT', 3)):
            for value in (number, float(number), name, name.lower()):
                lines, m = self.solver_written(value)
                self.assertEqual(lines, ['APM.SOLVER = %d' % written])
                self.assertEqual(m.options.SOLVER, number)

    def test_default_solver_is_cpopt(self):
        self.assertEqual(self.model().options.SOLVER, 3)
        m, x, fake = self.simple()
        solve(m, fake)
        self.assertIn('APM.SOLVER = 4', fake.inputs['measurements.dbs'].splitlines())
        self.assertEqual(m.options.SOLVER, 3)

    def test_default_solver_of_a_remote_model_is_ipopt(self):
        with patch('gekko.gekko.cmd'):     # nothing is sent to a server
            m = GEKKO(remote=True)
            self.assertEqual(m.options.SOLVER, 3)
            self.assertEqual(m._apm_solver(), 3)
            m._generate_dbs_file()
            with open(os.path.join(m._path, 'measurements.dbs')) as f:
                self.assertIn('APM.SOLVER = 3', f.read().splitlines())
            m.options.SOLVER = 1
            self.assertEqual(m._apm_solver(), 1)
            m.cleanup()

    def test_eopt_is_a_solver_number(self):
        for value in (4, 4.0, 'EOPT', 'eopt'):
            m, x, fake = self.simple()
            m.options.SOLVER = value
            used = []
            with patch.object(GEKKO, 'solver_extension', lambda self, **k: used.append(self.options.SOLVER_EXTENSION)):
                solve(m, fake)
            self.assertEqual(used, ['EOPT'])
            self.assertIsNone(fake.command)
            self.assertEqual((m.options.SOLVER, m.options.SOLVER_EXTENSION), (4, 0))

    def test_retired_solvers_are_rejected(self):
        for value in (6, 7, 8, 6.0, 'MINOS', 'snopt'):
            m, x, fake = self.simple()
            m.options.SOLVER = value
            with self.assertRaisesRegex(ValueError, 'Retired solver'):
                solve(m, fake)
            self.assertIsNone(fake.command)

    def test_unknown_solvers_are_rejected(self):
        for value in (9, -1, 'GUROBI'):
            m, x, fake = self.simple()
            m.options.SOLVER = value
            with self.assertRaisesRegex(ValueError, 'not found'):
                solve(m, fake)
            self.assertIsNone(fake.command)

    def test_cpopt_is_local_only(self):
        for value in ('CPOPT', 3):
            with patch('gekko.gekko.cmd') as cmd:
                m = GEKKO(remote=True)
                self.addCleanup(m.cleanup)
                x = m.Var(1.0)
                m.Equation(x == 2)
                m.options.SOLVER = value
                sent = cmd.call_count
                with self.assertRaisesRegex(ValueError, 'remote=False'):
                    m.solve(disp=False)
                self.assertEqual(cmd.call_count, sent)

    def integer_warning(self, value):
        m, x, fake = self.simple()
        m.Var(1, lb=0, ub=3, integer=True)
        m.options.SOLVER = value
        shown = io.StringIO()
        with contextlib.redirect_stdout(shown):
            solve(m, fake)
        return 'Integer constraints will be relaxed' in shown.getvalue()

    def test_bpopt_integer_warning_follows_local_engine(self):
        with patch.dict(os.environ):
            os.environ.pop('GEKKO_APM_EXE', None)
            for value in (2, 'BPOPT'):
                for integer, relaxed in (('1', False), ('0', True)):
                    os.environ['APM_BPOPT_MINLP'] = integer
                    self.assertEqual(self.integer_warning(value), relaxed)

    def test_integer_warning_only_for_solvers_that_relax(self):
        for value in (1, 2, 3, 'APOPT', 'BPOPT', 'cpopt'):
            self.assertFalse(self.integer_warning(value), value)
        for value in (0, 5, 'IPOPT'):
            self.assertTrue(self.integer_warning(value), value)

    def test_solver_option_file_names(self):
        for value, name in ((1, 'apopt.opt'), (5, 'ipopt.opt'), (3, 'cpopt.opt')):
            m, x, fake = self.simple()
            m.options.SOLVER = value
            m.solver_options = ['max_iter 50', 'tol 1e-8']
            solve(m, fake)
            self.assertEqual(fake.inputs[name], 'max_iter 50\ntol 1e-8\n')

    def test_solver_options_as_a_dictionary(self):
        m, x, fake = self.simple()
        m.options.SOLVER = 'CPOPT'
        m.solver_options = {'time_limit': 5}
        solve(m, fake)
        self.assertEqual(fake.inputs['cpopt.opt'], 'time_limit 5\n')

    def test_solver_options_need_a_solver_that_reads_them(self):
        for value in (0, 2):
            m, x, fake = self.simple()
            m.options.SOLVER = value
            m.solver_options = ['max_iter 50']
            with self.assertRaisesRegex(TypeError, 'Solver options only available'):
                solve(m, fake)

    def binary_objects(self, m):
        a = m.Var(1.0)
        b = m.Var(2.0)
        return [lambda: m.abs3(a), lambda: m.if3(a, a, b), lambda: m.max3(a, b),
                lambda: m.min3(a, b), lambda: m.sign3(a), lambda: m.sos1([1, 2, 3])]

    def test_binary_objects_keep_a_solver_that_enforces_integers(self):
        for value in (1, 3, 'APOPT', 'CPOPT', 'cpopt'):
            m = self.model()
            for add in self.binary_objects(m):
                m.options.SOLVER = value
                add()
                self.assertEqual(m.options.SOLVER, value)

    def test_binary_objects_replace_a_solver_that_relaxes_integers(self):
        for value in (0, 2, 5, 'IPOPT', 'BPOPT'):
            m = self.model()
            for add in self.binary_objects(m):
                m.options.SOLVER = value
                add()
                self.assertEqual(m.options.SOLVER, 1)


class CpoptRunTests(FrontEndTestCase):
    def test_cpopt_environment_and_report(self):
        m, x, fake = self.simple()
        m.options.SOLVER = 3
        fake.files['cpopt_solution.json'] = {'model_class': 'NLP', 'engine': 'cpopt-nlp'}
        with patch.dict(os.environ, {'CPOPT_TRACE': '2', 'APM_EXTRA': 'on', 'UNRELATED': 'x'}):
            os.environ.pop('GEKKO_APM_EXE', None)
            solve(m, fake)
        self.assertEqual(fake.env['CPOPT_APM_SOLUTION_FILE'], '1')
        self.assertEqual(fake.env['APM_GEKKO_STORE'], '1')
        self.assertEqual(fake.env['PATH'], m._path)
        self.assertNotIn('UNRELATED', fake.env)
        self.assertEqual((m.model_class, m.solver_engine), ('NLP', 'cpopt-nlp'))

    def test_report_of_an_earlier_solve_is_not_reused(self):
        m, x, fake = self.simple()
        m.options.SOLVER = 3
        fake.files['cpopt_solution.json'] = {'model_class': 'NLP', 'engine': 'cpopt-nlp'}
        solve(m, fake)
        del fake.files['cpopt_solution.json']
        again = FakeApm(files=fake.files)
        solve(m, again)
        self.assertNotIn('cpopt_solution.json', again.folder_at_start)
        self.assertEqual((m.model_class, m.solver_engine), (None, None))

    def test_other_solvers_do_not_ask_for_the_cpopt_report(self):
        m, x, fake = self.simple()
        m.options.SOLVER = 5
        with patch.dict(os.environ):
            os.environ.pop('GEKKO_APM_EXE', None)
            solve(m, fake)
        self.assertNotIn('CPOPT_APM_SOLUTION_FILE', fake.env)

    def test_selected_executable_and_forwarded_switches(self):
        m, x, fake = self.simple()
        with patch.dict(os.environ, {'GEKKO_APM_EXE': '/opt/apm/apm_rust',
                                     'CPOPT_TRACE': '2', 'APM_EXTRA': 'on', 'UNRELATED': 'x'}):
            solve(m, fake)
        self.assertEqual(fake.command[0], '/opt/apm/apm_rust')
        self.assertEqual(fake.env['CPOPT_TRACE'], '2')
        self.assertEqual(fake.env['APM_EXTRA'], 'on')
        self.assertEqual(fake.env['APM_GEKKO_STORE'], '1')
        self.assertNotIn('UNRELATED', fake.env)

    def executable(self, solver, system, machine='x86_64', release='6.1', **options):
        m, x, fake = self.simple()
        m.options.SOLVER = solver
        for name, value in options.items():
            setattr(m.options, name, value)
        uname = ('Linux', 'host', release, '#1', machine)
        result = type('Uname', (tuple,), {'release': release})(uname)
        # A platform wheel only ships its own binaries. Simulate other
        # platforms' bin directories together with their uname and access calls.
        installed = os.path.isfile
        def available(path):
            if os.path.basename(os.path.dirname(path)) == 'bin':
                return os.path.basename(path).startswith('apm_rust')
            return installed(path)
        with patch('gekko.gekko.os.path.isfile', available), patch.dict(os.environ), patch('gekko.gekko.sys.platform', system), \
                patch('gekko.gekko.os.uname', lambda: result, create=True), \
                patch('gekko.gekko.os.access', lambda *a: True):
            os.environ.pop('GEKKO_APM_EXE', None)
            solve(m, fake)
        return os.path.basename(fake.command[0])

    def test_installed_executables(self):
        for solver in (0, 1, 2, 3, 5):
            m, x, fake = self.simple()
            m.options.SOLVER = solver
            with patch.dict(os.environ):
                os.environ.pop('GEKKO_APM_EXE', None)
                solve(m, fake)
            self.assertTrue(os.path.isfile(fake.command[0]), fake.command[0])

    def test_executable_of_each_platform(self):
        wsl = '5.15.0-microsoft-standard-WSL2'
        for system, machine, release, file in (
                ('win32', 'AMD64', '11', 'apm_rust.exe'),
                ('darwin', 'arm64', '23', 'apm_rust_mac'),
                ('linux', 'x86_64', '6.1', 'apm_rust'),
                ('linux', 'aarch64', '6.1', 'apm_rust_aarch64'),
                ('linux', 'armv7l', '6.1', 'apm_rust_arm'),
                ('linux', 'x86_64', wsl, 'apm_rust')):
            for solver in (0, 1, 2, 3, 5, 'CPOPT'):
                for choice in (0, 1):
                    self.assertEqual(self.executable(solver, system, machine, release, WSL_EXE=choice), file)

    def test_sysid_gains_have_the_units_of_the_data(self):
        import numpy as np
        u = np.repeat([[0., 1], [2, -1], [-3, 2], [1, 3], [2, -2]], 8, axis=0)
        y = np.zeros((40, 2))
        for k in range(1, 40):
            y[k] = [.8*y[k-1, 0] + .3*u[k-1, 0] + .1*u[k-1, 1], .6*y[k-1, 1] + 8*u[k-1, 0] - 2*u[k-1, 1]]
        for scale in (True, False):
            with contextlib.redirect_stdout(io.StringIO()):
                gains = self.model().sysid(np.arange(40.), u, y, pred='meas', scale=scale)[2]
            np.testing.assert_allclose(gains, [[1.5, .5], [20, -5]], rtol=1e-6)

    def test_sysid_checks_a_diverging_output_error_fit_by_replay(self):
        u = np.tile([0., 1., -.5, 1.5], 10)
        for pole in (.8, 1.03):
            with self.subTest(pole=pole):
                y = np.zeros(len(u))
                for i in range(1, len(y)):
                    y[i] = pole*y[i-1] + u[i-1]
                calls = []

                def solve_id(s, **kwargs):
                    if not calls:
                        self.addCleanup(s.cleanup)
                    calls.append(s)
                    # One transcription has a small reported residual but
                    # cannot reproduce its own trajectory from the coefficients.
                    a = 2. if pole < 1 else pole
                    data = {'a[1][1]': [a], 'b[1][1][1]': [1.],
                            'c[1]': [0.], 'k[1][1]': [1./(1-a)]}
                    data.update({'y[%d][1]' % (i+1): [v] for i, v in enumerate(y)})
                    with open(os.path.join(s.path, 'results.json'), 'w') as f:
                        json.dump(data, f)

                with patch.object(GEKKO, 'solve', solve_id):
                    yp, p, gain = self.model().sysid(np.arange(len(u)), u, y, scale=False)
                self.assertEqual(len(calls), 1)
                self.assertAlmostEqual(p['a'][0, 0], pole)
                self.assertAlmostEqual(gain[0, 0], 1./(1-pole), places=4)
                np.testing.assert_allclose(gain[0, 0], p['b'][0,0,0]/(1-p['a'][0,0]))
                np.testing.assert_allclose(yp[:, 0], y, atol=1e-5)

    def test_refused_model_is_not_solved_again(self):
        m, x, fake = self.simple()
        used = []
        def run(command, **kwargs):
            used.append(os.path.basename(command[0]))
            return FakeApm({}, err='@refuse: object type vsum')(command, **kwargs)
        with patch.dict(os.environ):
            os.environ.pop('GEKKO_APM_EXE', None)
            for k in range(2):
                with self.assertRaisesRegex(Exception, 'apm refused the run'):
                    solve(m, run)
        self.assertEqual(len(used), 2)
        self.assertTrue(all(name.startswith('apm_rust') for name in used), used)

    def test_missing_feature_is_named_in_the_error(self):
        m, x, fake = self.simple()
        missing = FakeApm({}, err="apm-steady: parse: unsupported syntax: line 12: object type 'thermo_tc'\nmore\n")
        with patch.dict(os.environ):
            os.environ.pop('GEKKO_APM_EXE', None)
            with self.assertRaisesRegex(Exception, "thermo_tc'\nThe local executable does not have this feature. A remote solve may have it."):
                solve(m, missing)

    def test_refused_run_is_an_error(self):
        m, x, fake = self.simple()
        refused = FakeApm(err='@refuse: object type lti is not ported\nmore detail\n')
        shown = io.StringIO()
        with patch.dict(os.environ, {'GEKKO_APM_EXE': '/opt/apm/apm_rust'}):
            with contextlib.redirect_stdout(shown):
                with self.assertRaisesRegex(Exception, 'apm refused the run') as raised:
                    solve(m, refused)
        self.assertIn('@refuse: object type lti is not ported', str(raised.exception))
        self.assertNotIn('more detail', str(raised.exception))
        self.assertEqual(shown.getvalue(), '')

    def test_refusal_without_debug_keeps_the_last_solution_and_clears_files(self):
        m, x, fake = self.simple()
        solve(m, fake)
        before = list(x.value)
        for name in ('apm_lam.txt', 'results_all.json', 'results_all.csv'):
            with open(os.path.join(m.path, name), 'w') as f:
                f.write('previous result')
        shown = io.StringIO()
        with contextlib.redirect_stdout(shown), contextlib.redirect_stderr(shown):
            solve(m, FakeApm(err='@refuse: unsupported model'), debug=0)
        self.assertEqual(shown.getvalue(), '')
        self.assertEqual((m.options.APPSTATUS, m.options.SOLVESTATUS), (0, 0))
        self.assertEqual(list(x.value), before)
        for name in ('apm_lam.txt', 'results_all.json', 'results_all.csv', 'results.json', 'options.json'):
            self.assertFalse(os.path.exists(os.path.join(m.path, name)))

    def test_boolean_equation_identifies_the_row_before_solving(self):
        m, x, fake = self.simple()
        m.Equation(2.0 == 3.0)
        with self.assertRaisesRegex(ValueError, '@error: Equation Definition\\nEquation 2 evaluated to False'):
            solve(m, fake)
        self.assertIsNone(fake.command)
        self.assertEqual(m.options.APPSTATUS, 0)


class ExpressionTests(FrontEndTestCase):
    def test_scalar_and_short_circuit_iteration(self):
        x = self.model().Var(1)
        self.assertEqual(next(iter(x.value)), 1)
        x.value = [0, 1, 2]
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            self.assertEqual(next(v for v in x.value if v > 0), 1)
        self.assertEqual(errors.getvalue(), '')

    def test_atanh_stays_together_inside_an_expression(self):
        m = self.model()
        x = m.Var(0.5, name='x')
        self.assertEqual(str(m.atanh(x)), '(0.5*log((1+x)/(1-x)))')
        self.assertEqual(str(1 / m.atanh(x)), '(1/(0.5*log((1+x)/(1-x))))')

    def test_number_raised_to_a_variable_keeps_its_sign(self):
        m = self.model()
        x = m.Var(2.0, name='x')
        self.assertEqual(str((-2) ** x), '((-2)^(x))')
        self.assertEqual(str(2 ** x), '((2)^(x))')
        self.assertEqual(str(x ** -2), '((x)^(-2))')

    def test_expression_as_a_starting_value_is_written(self):
        m = self.model()
        x = m.Var(0.5, name='x')
        z = m.Var(name='z')
        z.value = x * 2
        m._build_model()
        with open(os.path.join(m._path, m._model_name + '.apm')) as f:
            self.assertIn('\tz = ((x)*(2))', f.read().splitlines())


class ObjectTests(FrontEndTestCase):
    def test_numpy_numbers_fix_a_value(self):
        for number in (3, 3.5, np.int64(3), np.float32(3.5), np.float64(3.5)):
            m = self.model()
            v = m.Var(1.0, name='v')
            m.Connection(v, number)
            self.assertEqual(m._connections, ['v=' + str(number), 'v=fixed'])
            self.assertEqual(v._override_csv, [(0, number)])

    def test_number_connected_to_a_name_given_as_text(self):
        m = self.model()
        m.Connection('abc.x', 5)
        self.assertEqual(m._connections, ['abc.x=5', 'abc.x=fixed'])

    def test_axb_and_qobj_accept_an_array_of_variables(self):
        m = self.model()
        x = m.Array(m.Var, 2)
        shown = io.StringIO()
        with contextlib.redirect_stdout(shown):
            self.assertIsNone(m.axb([[1, 2], [3, 4]], [5, 6], x=x))
            self.assertIsNone(m.qobj([1, 2], A=[[1, 0], [0, 1]], x=x))
            created = m.axb([[1, 2], [3, 4]], [5, 6])
        self.assertEqual(len(created), 2)
        self.assertEqual(shown.getvalue(), '')
        self.assertEqual([o.split(' = ')[1] for o in m._objects], ['axb', 'qobj', 'axb'])

    def test_arx_with_one_output_and_two_dimensional_b(self):
        m = self.model()
        y, u = m.arx({'a': [[0.5]], 'b': [[0.1], [0.2]], 'c': [0.0]})
        self.assertEqual((len(y), len(u)), (1, 1))
        name = m._objects[-1].split(' = ')[0]
        with open(os.path.join(m._path, name + '.txt')) as f:
            sizes = [int(line.split()[0]) for line in f.read().splitlines()]
        self.assertEqual(sizes, [1, 1, 2, 1])   # inputs, outputs, input terms, output terms

    def test_arx_with_three_dimensional_b_is_unchanged(self):
        m = self.model()
        p = {'a': np.array([[0.5], [0.1]]), 'b': np.array([[[0.1, 0.3], [0.2, 0.4]]]), 'c': np.array([0.0])}
        y, u = m.arx(p)
        self.assertEqual((len(y), len(u)), (1, 2))

    def test_arx_reports_the_number_of_inputs(self):
        m = self.model()
        with self.assertRaisesRegex(Exception, 'array of length 1'):
            m.arx({'a': [[0.5], [0.2]], 'b': [[0.1], [0.2]], 'c': [0.0]}, u=[m.Param(), m.Param()])

    def test_delay_accepts_a_whole_number_given_as_a_float(self):
        m = self.model()
        m.delay(m.Var(), m.Var(), steps=2.0)
        self.assertEqual(m._objects[-1].split(' = ')[1], 'arx')

    def test_infinite_results_are_read(self):
        m = self.model()
        path = os.path.join(m._path, 'results.json')
        with open(path, 'w') as f:
            f.write('{"a": [1.0, -Inf, +Inf, Inf], "Infx": [2.0]}')
        m._sanitize_results_json()
        with open(path) as f:
            data = json.load(f)
        self.assertEqual(data['a'][0], 1.0)
        self.assertTrue(all(value != value for value in data['a'][1:]))   # NaN
        self.assertEqual(data['Infx'], [2.0])

    def test_flowsheet_connection_accepts_a_variable_and_an_expression(self):
        from gekko import chemical
        m = self.model()
        f = chemical.Flowsheet(m)
        v = m.Var(3.0)
        self.assertIs(f.cxn(v, 1.0), v)
        made = f.cxn(v * 2, 1.0)
        self.assertTrue(any(made is item for item in m._variables))
        self.assertEqual(str(m._equations[-1]), str(made == v * 2))
        created = f.cxn(None, 1.0)
        self.assertTrue(any(created is item for item in m._parameters))


class ModelStub(object):
    """Stands in for a fitted scikit-learn model."""
    def __init__(self, **attributes):
        self.__dict__.update(attributes)


class MachineLearningTests(FrontEndTestCase):
    def test_linear_regression_accepts_a_list_of_variables(self):
        from gekko import ML
        m = self.model()
        x1 = m.Var(1.0, name='x1')
        x2 = m.Var(2.0, name='x2')
        fitted = ModelStub(coef_=np.array([[2.0, 3.0]]), intercept_=np.array([1.0]))
        ML.Gekko_LinearRegression(fitted, m).predict([x1, x2])
        self.assertIn('x1', m._inter_equations[-1])
        self.assertIn('x2', m._inter_equations[-1])

    def test_scaled_model_without_scalers(self):
        from gekko import ML
        m = self.model()
        x1 = m.Var(1.0, name='x1')
        inner = ModelStub(m=m, predict=lambda X, return_std=False: [X[0] * 2])
        self.assertEqual(str(ML.Gekko_Scaled_Model(inner).predict([x1])), str(x1 * 2))

    def test_tree_ensembles_use_their_own_model(self):
        from gekko import ML
        m = self.model()
        x1 = m.Var(1.0, name='x1')
        empty = ModelStub(estimators_=[], init_=ModelStub(constant_=np.array([[0.0]])),
                          learning_rate=0.1)
        self.assertNotIn('m', vars(ML))
        before = len(m._intermediates)
        ML.Gekko_RandomForest(empty, m).predict([x1])
        self.assertEqual(len(m._intermediates), before + 1)


class ScriptRunTests(unittest.TestCase):
    def run_script(self, text):
        from pathlib import Path
        from gekko import gk_mcp
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, str(folder), True)
        script = folder / 'script.py'
        script.write_text(text, encoding='utf-8')
        run_dir = folder / 'run'
        run_dir.mkdir()
        return gk_mcp.execute_script(script, run_dir, 'run1')

    def test_exit_without_a_code_is_success(self):
        self.assertEqual(self.run_script('import sys\nsys.exit()\n')['status'], 'success')
        self.assertEqual(self.run_script('import sys\nsys.exit(0)\n')['status'], 'success')

    def test_exit_with_a_code_or_message_is_an_error(self):
        self.assertEqual(self.run_script('import sys\nsys.exit(3)\n')['status'], 'runtime_error')
        self.assertEqual(self.run_script('import sys\nsys.exit("stopped")\n')['status'], 'runtime_error')


class RemoteNameTests(unittest.TestCase):
    def test_spaces_are_removed_from_the_application_name(self):
        with patch('urllib.request.urlopen', return_value=io.BytesIO(b'OK')) as open_url:
            apm.cmd('https://byu.apmonitor.com', 'My Model', 'clear all')
        request = open_url.call_args[0][0]
        self.assertEqual(parse_qs(request.data.decode())['p'], ['mymodel'])

    def test_spaces_are_removed_from_the_download_address(self):
        with patch('urllib.request.urlopen', side_effect=[
            io.BytesIO(b'192.0.2.1'), io.BytesIO(b'{}')
        ]) as open_url:
            apm.get_file('https://byu.apmonitor.com', 'My Model', 'results.json')
        request = open_url.call_args_list[1][0][0]
        self.assertEqual(request.full_url,
                         'https://byu.apmonitor.com/online/192.0.2.1_mymodel/results.json')


if __name__ == '__main__':
    unittest.main()
