"""Local solver output regressions from the dynamic optimization examples."""

import contextlib
import csv
import io
import json
from pathlib import Path
import unittest

import numpy as np

from gekko import GEKKO


class LocalOutputTests(unittest.TestCase):
    def model(self, solver, mode):
        m = GEKKO(remote=False)
        self.addCleanup(m.cleanup)
        m.options.SOLVER, m.options.IMODE = solver, mode
        return m

    def test_estimator_reports_current_end_of_horizon(self):
        for solver in (1, 3, 5):
            for mode in (5, 8):
                with self.subTest(solver=solver, mode=mode):
                    m = self.model(solver, mode)
                    m.time = np.arange(11.)
                    u = m.MV([1, 2] * 5 + [1])
                    u.STATUS, u.FSTATUS = 0, 0
                    d = m.MV(0, lb=-1, ub=1)
                    d.STATUS, d.DCOST = 1, .01
                    y = m.CV(np.linspace(0, 2, 11))
                    y.FSTATUS, y.STATUS, y.MEAS_GAP = 1, 0, 0
                    x = m.SV(0)
                    m.Equations([5*y.dt() == -y + u + d, 3*x.dt() == -x + y])
                    m.options.EV_TYPE = 2
                    m.solve(disp=False)
                    self.assertGreater(abs(d.value[1] - d.value[-1]), .01)
                    for v in (x, y):
                        self.assertAlmostEqual(v.MODEL, v.value[-1])
                    self.assertAlmostEqual(d.NEWVAL, d.value[-1])

    def test_simulation_score_and_interior_values_on_irregular_grid(self):
        for solver in (1, 3, 5):
            with self.subTest(solver=solver):
                m = self.model(solver, 4)
                m.time = [0., 1., 3.]
                m.options.NODES, m.options.CSV_WRITE = 3, 2
                x = m.Var(0, name='x')
                m.Equation(x.dt() == 1)
                m.Minimize(x**2)
                m.Maximize(m.Param(1))
                m.solve(disp=False)
                expected = [0., .5, 1., 2., 3.]
                path = Path(m.path)
                data = json.loads((path / 'results_all.json').read_text())
                np.testing.assert_allclose(data['time'], expected)
                np.testing.assert_allclose(data['x'], expected, atol=1e-6)
                with (path / 'results_all.csv').open() as file:
                    for name, *values in csv.reader(file):
                        np.testing.assert_allclose(np.asarray(values, dtype=float), data[name])
                np.testing.assert_allclose(x.value, m.time, atol=1e-6)
                self.assertAlmostEqual(m.options.OBJFCNVAL, sum(t*t - 1 for t in expected[1:]), places=5)

    def test_control_defaults_and_explicit_overrides(self):
        for solver in (1, 3, 5):
            with self.subTest(solver=solver):
                m = self.model(solver, 6)
                m.time = np.arange(5.)
                m.options.NODES, m.options.CSV_WRITE, m.options.CV_TYPE = 3, 2, 2
                u = m.MV(0, lb=0, ub=1)
                u.STATUS = 1
                x = m.CV(0)
                x.STATUS, x.SP, x.WSP = 1, .5, 42
                m.Equation(x.dt() == -x + u)
                output = io.StringIO()
                with contextlib.redirect_stdout(output):
                    m.solve()
                self.assertRegex(output.getvalue(), r'Degrees of freedom\s*:\s*4\b')
                self.assertAlmostEqual(x.MODEL, x.value[0])
                self.assertAlmostEqual(u.NEWVAL, u.value[1])
                opts = json.loads((Path(m.path) / 'options.json').read_text())
                self.assertEqual(opts[u.name]['DCOST'], 1e-5)
                self.assertEqual(opts[x.name]['WSP'], 42)
                self.assertEqual(opts[x.name]['WMEAS'], 20)
                self.assertEqual(opts[x.name]['MEAS_GAP'], 1e-3)

    def test_steady_multipliers_use_original_units(self):
        for solver in (3, 5):
            for scale in (1., 1000.):
                with self.subTest(solver=solver, scale=scale):
                    m = self.model(solver, 3)
                    x, y = m.Var(1, lb=0), m.Var(1, lb=0)
                    m.Equation(scale * (x + y) == scale * 3)
                    m.Equation(x >= 2)
                    m.Minimize(x**2 + y**2)
                    m.options.DIAGLEVEL = 2
                    m.solve(disp=False)
                    lam = np.loadtxt(Path(m.path) / 'apm_lam.txt')
                    np.testing.assert_allclose(lam, [-2 / scale, -2], rtol=1e-5)

    def test_large_truss_slacks_in_both_equation_orders(self):
        for scale in (0, 1):
            for reverse in (False, True):
                with self.subTest(scaling=scale, reverse=reverse):
                    m = self.model(3, 3)
                    m.options.SCALING = scale
                    h, d = m.Var(500., lb=200, ub=1500), m.Var(40., lb=20, ub=120)
                    pi, t, e, w = 3.14159265358979, 2.5, 2e5, 6e4
                    length = m.Intermediate(m.sqrt(750.**2 + h**2))
                    area = m.Intermediate(pi*d*t)
                    inertia = m.Intermediate(pi*d*t*(d**2 + t**2)/8)
                    load = m.Intermediate(w*length/(2*h))
                    rows = [load/area <= 210,
                            load/area <= .6*pi**2*e*inertia/(length**2*area),
                            w*length**3/(2*e*area*h**2) <= 1.5,
                            length**2*area <= 200**2*inertia]
                    m.Equations(rows[::-1] if reverse else rows)
                    m.Minimize(2*7.85e-6*area*length)
                    m.solve(disp=False)
                    self.assertAlmostEqual(m.options.OBJFCNVAL, 3.85648, places=5)

    def test_refusal_names_selected_solver_and_silent_status(self):
        for solver, label in ((1, 'APOPT'), (2, 'BPOPT'), (3, 'CPOPT'), (5, 'IPOPT')):
            with self.subTest(solver=solver):
                m = self.model(solver, 4)
                m.time = [0., 1., 2.]
                m.max2(m.Param([-1., 0., 1.]), 0)
                output = io.StringIO()
                with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
                    m.solve(disp=False, debug=0)
                    self.assertEqual(m.options.APPSTATUS, 0)
                    with self.assertRaisesRegex(Exception, '@refuse: ' + label):
                        m.solve(disp=False)
                self.assertEqual(output.getvalue(), '')
