"""EOPT, the engine for embedded systems (SOLVER_EXTENSION = "EOPT"); run with python -m unittest gekko.gk_eopt_test.

The engine solves inside the Python process, so these tests need no apm
executable. They are skipped where Gekko has no compiled engine.
"""
import contextlib
import io
import unittest
from unittest.mock import patch

import numpy as np

import gekko
from gekko import GEKKO
from gekko.gk_solver_extension import solver_extension

try:
    from gekko import gk_eopt
except ImportError as error:
    gk_eopt, reason = None, str(error)
else:
    reason = ''


@unittest.skipIf(gk_eopt is None, reason)
class EoptTests(unittest.TestCase):
    def model(self):
        m = GEKKO(remote=False)
        self.addCleanup(m.cleanup)
        m.options.SOLVER_EXTENSION = 'EOPT'
        return m

    def solve(self, m):
        """Solve and return what is printed. The apm executable must not run."""
        shown = io.StringIO()
        with patch('gekko.gekko.subprocess.Popen', side_effect=AssertionError('apm was started')):
            with contextlib.redirect_stdout(shown):
                m.solve(disp=False)
        return shown.getvalue()

    def test_this_version_of_gekko_is_supported(self):
        from gekko.gk_eopt import model_adapter
        self.assertIn(gekko.__version__, model_adapter.TESTED_GEKKO_VERSIONS)

    def test_nonlinear_program(self):
        m = self.model()
        x = [m.Var(value=v, lb=1, ub=5) for v in (1, 5, 5, 1)]
        m.Equation(x[0]*x[1]*x[2]*x[3] >= 25)
        m.Equation(x[0]**2+x[1]**2+x[2]**2+x[3]**2 == 40)
        m.Minimize(x[0]*x[3]*(x[0]+x[1]+x[2])+x[2])
        self.assertEqual(gk_eopt.check(m, 'solve'), [])
        self.assertEqual(self.solve(m), '')
        self.assertEqual(m.options.APPSTATUS, 1)
        self.assertAlmostEqual(m.options.OBJFCNVAL, 17.0140173, places=6)
        for solved, expected in zip(x, (1.0, 4.743, 3.82115, 1.379408)):
            self.assertAlmostEqual(solved.value[0], expected, places=4)

    def test_the_name_is_read_in_any_case(self):
        for name in ('eopt', ' Eopt '):
            m = self.model()
            m.options.SOLVER_EXTENSION = name
            x = m.Var(1)
            m.Equation(x**2 == 2)
            self.solve(m)
            self.assertAlmostEqual(x.value[0], 2**0.5, places=6)

    def test_solver_4_selects_eopt(self):
        for value in (4, 'EOPT'):
            m = GEKKO(remote=False)
            self.addCleanup(m.cleanup)
            m.options.SOLVER = value
            x = m.Var(1)
            m.Equation(x**2 == 2)
            self.solve(m)
            self.assertAlmostEqual(x.value[0], 2**0.5, places=6)
            self.assertEqual((m.options.SOLVER, m.options.SOLVER_EXTENSION), (4, 0))

    def test_dynamic_simulation(self):
        m = self.model()
        m.time = np.linspace(0, 5, 51)
        y = m.Var(value=1)
        m.Equation(y.dt() == -y)
        m.options.IMODE = 4
        m.options.NODES = 3
        self.solve(m)
        self.assertEqual(len(y.value), 51)
        # the discretization error with 3 nodes is 1.4e-4, as with apm
        self.assertLess(np.max(np.abs(np.array(y.value)-np.exp(-m.time))), 2e-4)

    def test_predictive_control(self):
        m = self.model()
        m.time = np.linspace(0, 20, 41)
        u = m.MV(value=0, lb=0, ub=100)
        u.STATUS = 1
        u.DCOST = 0.1
        y = m.CV(value=0)
        y.STATUS = 1
        y.SP = 40
        y.TR_INIT = 1
        y.TAU = 2
        m.Equation(5*y.dt() == -y+0.8*u)
        m.options.IMODE = 6
        m.options.CV_TYPE = 2
        self.solve(m)
        self.assertAlmostEqual(y.value[-1], 40, places=1)

    def test_all_six_modes(self):
        for mode, expected in [('LP', 2.5), ('MILP', 2), ('QP', 1.7), ('MIQP', 2),
                               ('NLP', np.sqrt(7)), ('MINLP', 2)]:
            with self.subTest(mode=mode):
                m = self.model()
                x = m.Var(1, lb=0, ub=4, integer=mode.startswith('MI'))
                if mode.endswith('QP'):
                    m.Minimize((x-1.7)**2)
                else:
                    if mode.endswith('NLP'):
                        m.Equation(x**2 <= 7)
                    else:
                        m.Equation(2*x <= 5)
                    m.Maximize(2*x+1)
                self.assertEqual(self.solve(m), '')
                self.assertEqual(m.model_class, mode)
                self.assertEqual(m.solver_engine, 'cpopt-'+mode.lower())
                self.assertAlmostEqual(x.value[0], expected, places=5)
                obj = (expected-1.7)**2 if mode.endswith('QP') else -2*expected-1
                self.assertAlmostEqual(m.options.OBJFCNVAL, obj, places=5)
                if mode.startswith('MI'):
                    self.assertEqual(m._eopt_result.minlp['integers'], 1)
                    self.assertEqual(m._eopt_result.minlp['incumbent'], m.options.OBJFCNVAL)

    def test_sparse_cross_term_and_parameter_refresh(self):
        m = self.model()
        p = m.Param(2)
        x, y = m.Var(0), m.Var(0)
        z = m.Intermediate(x + y)
        m.Equation(z / p >= 1)
        m.Minimize(z**2 + (x-y)**2 + x*y)
        for value in [2, 4]:
            p.value = value
            self.solve(m)
            self.assertEqual((m.model_class, m.solver_engine), ('QP', 'cpopt-qp'))
            self.assertAlmostEqual(x.value[0], value/2, places=5)
            self.assertAlmostEqual(y.value[0], value/2, places=5)
            self.assertAlmostEqual(z.value[0], value, places=5)
            self.assertAlmostEqual(m.options.OBJFCNVAL, 1.25*value**2, places=5)

    def test_nonconvex_quadratic_is_local(self):
        m = self.model()
        x = m.Var(1, lb=0, ub=4)
        m.Minimize(-x**2)
        self.solve(m)
        self.assertEqual(m.model_class, 'QP')
        self.assertEqual(m._eopt_result.termination, 'local')
        self.assertAlmostEqual(x.value[0], 4, places=5)

    def test_integer_relaxation_is_explicit(self):
        m = self.model()
        x = m.Var(1, lb=0, ub=4, integer=True)
        m.Minimize((x-1.7)**2)
        m.solver_options = ['minlp_as_nlp 1']
        self.solve(m)
        self.assertEqual(m._eopt_result.termination, 'relaxed')
        self.assertAlmostEqual(x.value[0], 1.7, places=5)
        m.solver_options = []
        self.solve(m)
        self.assertEqual(x.value[0], 2)

    def test_unbounded_linear_objective(self):
        m = self.model()
        x = m.Var(1, lb=0)
        m.Maximize(x)
        with self.assertRaisesRegex(gk_eopt.SolveError, 'unbounded'):
            self.solve(m)
        self.assertEqual(m.options.SOLVESTATUS, 0)

    def test_fractional_integer_fix_is_infeasible(self):
        m = self.model()
        x = m.Var(1, lb=0, ub=2, integer=True)
        m.Equation(2*x == 3)
        m.Minimize(x)
        with self.assertRaises(gk_eopt.SolveError):
            self.solve(m)
        self.assertEqual(m.options.APPSTATUS, 0)
        self.assertEqual(x.value.value, 1)

    def test_time_limit_never_publishes_a_relaxation(self):
        m = self.model()
        x = m.Var(1, lb=0, ub=3, integer=True)
        m.Minimize((x-1.7)**2)
        m.options.MAX_TIME = 1e-12
        with self.assertRaises(gk_eopt.SolveError):
            self.solve(m)
        self.assertEqual(m.options.APPSTATUS, 0)
        self.assertEqual(x.value.value, 1)

    def test_invalid_option_clears_previous_status(self):
        m = self.model()
        x = m.Var(1, lb=0)
        m.Minimize(x)
        self.solve(m)
        m.solver_options = ['invalid_option 1']
        with self.assertRaises(gk_eopt.ModelError):
            self.solve(m)
        self.assertEqual(m.options.APPSTATUS, 0)
        self.assertIsNone(m._eopt_result)

    def test_infeasible_model_is_an_error(self):
        m = self.model()
        x = m.Var(1, lb=0, ub=1)
        m.Equation(x == 3)
        with self.assertRaises(Exception):
            self.solve(m)
        self.assertEqual(m.options.APPSTATUS, 0)


class DispatchTests(unittest.TestCase):
    def test_unknown_extension_lists_the_choices(self):
        m = GEKKO(remote=False)
        self.addCleanup(m.cleanup)
        m.options.SOLVER = 'ipopt'
        m.options.SOLVER_EXTENSION = 'other'
        with self.assertRaisesRegex(ValueError, 'EOPT'):
            solver_extension(m)

    def test_the_name_in_gekko_1_4_0_points_to_eopt(self):
        m = GEKKO(remote=False)
        self.addCleanup(m.cleanup)
        m.options.SOLVER_EXTENSION = 'RUST'
        with self.assertRaisesRegex(ValueError, "= 'EOPT'"):
            solver_extension(m)


if __name__ == '__main__':
    unittest.main()
