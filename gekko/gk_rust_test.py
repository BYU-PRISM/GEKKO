"""Rust engine (SOLVER_EXTENSION = "RUST"); run with python -m unittest gekko.gk_rust_test.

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
    from gekko import gk_rust
except ImportError as error:
    gk_rust, reason = None, str(error)
else:
    reason = ''


@unittest.skipIf(gk_rust is None, reason)
class RustEngineTests(unittest.TestCase):
    def model(self):
        m = GEKKO(remote=False)
        self.addCleanup(m.cleanup)
        m.options.SOLVER_EXTENSION = 'RUST'
        return m

    def solve(self, m):
        """Solve and return what is printed. The apm executable must not run."""
        shown = io.StringIO()
        with patch('gekko.gekko.subprocess.Popen', side_effect=AssertionError('apm was started')):
            with contextlib.redirect_stdout(shown):
                m.solve(disp=False)
        return shown.getvalue()

    def test_this_version_of_gekko_is_supported(self):
        from gekko.gk_rust import model_adapter
        self.assertIn(gekko.__version__, model_adapter.TESTED_GEKKO_VERSIONS)

    def test_nonlinear_program(self):
        m = self.model()
        x = [m.Var(value=v, lb=1, ub=5) for v in (1, 5, 5, 1)]
        m.Equation(x[0]*x[1]*x[2]*x[3] >= 25)
        m.Equation(x[0]**2+x[1]**2+x[2]**2+x[3]**2 == 40)
        m.Minimize(x[0]*x[3]*(x[0]+x[1]+x[2])+x[2])
        self.assertEqual(gk_rust.check(m, 'solve'), [])
        self.assertEqual(self.solve(m), '')
        self.assertEqual(m.options.APPSTATUS, 1)
        self.assertAlmostEqual(m.options.OBJFCNVAL, 17.0140173, places=6)
        for solved, expected in zip(x, (1.0, 4.743, 3.82115, 1.379408)):
            self.assertAlmostEqual(solved.value[0], expected, places=4)

    def test_the_name_is_read_in_any_case(self):
        m = self.model()
        m.options.SOLVER_EXTENSION = 'rust'
        x = m.Var(1)
        m.Equation(x**2 == 2)
        self.solve(m)
        self.assertAlmostEqual(x.value[0], 2**0.5, places=6)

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

    def test_warning_with_integer_variables(self):
        m = self.model()
        x = m.Var(1, lb=0, ub=3, integer=True)
        m.Minimize((x-1.7)**2)
        shown = self.solve(m)
        self.assertIn('is an NLP solver', shown)
        self.assertNotIn('relaxed', shown)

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
        with self.assertRaisesRegex(ValueError, 'RUST'):
            solver_extension(m)


if __name__ == '__main__':
    unittest.main()
