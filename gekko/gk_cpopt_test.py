"""Solves with CPOPT (SOLVER=3) and the executable distributed with Gekko.

Each case was a wrong or missing answer in an earlier version.
"""
import unittest

import numpy as np

from gekko import GEKKO


class TestCPOPT(unittest.TestCase):
    def model(self, imode, time=None):
        m = GEKKO(remote=False)
        self.addCleanup(m.cleanup)
        m.options.SOLVER = 3
        m.options.IMODE = imode
        if time is not None:
            m.time = time
        return m

    def solve(self, m):
        m.solve(disp=False)
        self.assertEqual(m.options.APPSTATUS, 1)

    def test_steady_repeat_keeps_unchanged_parameters(self):
        m = self.model(3)
        a, b = m.Param(3), m.Param(2)
        x = m.Var(1)
        m.Equation(x == a*b)
        self.solve(m)
        self.assertAlmostEqual(x.value[0], 6, 5)
        b.value = 5
        self.solve(m)
        self.assertAlmostEqual(x.value[0], 15, 5)

    def test_dynamic_repeat_uses_new_fv_value(self):
        m = self.model(4, [0, 0.5, 1])
        u = m.FV(2)
        x = m.Var(1)
        m.Equation(x.dt() == u)
        self.solve(m)
        np.testing.assert_allclose(x.value, [1, 2, 3], atol=1e-5)
        u.value = 4
        self.solve(m)
        np.testing.assert_allclose(np.diff(x.value), [2, 2], atol=1e-5)

    def test_sequential_repeat_continues(self):
        m = self.model(7, [0, 0.5, 1])
        u = m.Param(1)
        x = m.Var(1)
        m.Equation(x.dt() == u)
        self.solve(m)
        np.testing.assert_allclose(x.value, [1, 1.5, 2], atol=1e-5)
        self.solve(m)
        np.testing.assert_allclose(x.value, [2, 2.5, 3], atol=1e-5)

    def epidemic(self, solver, imode):
        # the states start near the tolerance, so "no epidemic" has small residuals
        m = self.model(imode, np.insert(np.linspace(0, 200, 101), 1,
                       [0.001, 0.002, 0.004, 0.008, 0.02, 0.04, 0.08, 0.2, 0.4, 0.8]))
        m.options.SOLVER = solver
        m.options.NODES = 3
        u = m.MV(0, lb=0, ub=0.8)
        s, e, i = m.Var(1-1e-5), m.Var(1e-5), m.Var(0)
        k = 2.4/3.3
        m.Equations([s.dt() == -(1-u)*k*s*i,
                     e.dt() == (1-u)*k*s*i - e/5.1,
                     i.dt() == e/5.1 - i/3.3])
        self.solve(m)
        return m, u, (s, e, i)

    def test_simulation_from_very_small_states(self):
        for solver in (1, 2, 3, 5):
            i = self.epidemic(solver, 4)[2][2]
            self.assertAlmostEqual(max(i.value), 0.0845, 3, 'solver %d' % solver)

    def test_ipopt_control_after_simulation_with_another_solver(self):
        for solver in (1, 3):
            m, u, x = self.epidemic(solver, 7)
            for v in x:
                v.value = v.value.value
            x[2].UPPER = 0.02
            u.STATUS = 1
            m.Minimize(u)
            m.options.TIME_SHIFT = 0
            m.options.IMODE = 6
            m.options.SOLVER = 5
            self.solve(m)
            self.assertAlmostEqual(max(x[2].value), 0.02, 4)
            # a single move cannot hold the limit
            self.assertGreater(sum(v > 0.1 for v in u.value), 20)
            self.assertAlmostEqual(x[0].value[-1], 0.258, 2)

    def test_steady_manipulated_variables(self):
        for imode in (1, 3):
            m = self.model(imode)
            f = m.FV(1, lb=0, ub=10)
            u = m.MV(1, lb=0, ub=10)
            f.STATUS = u.STATUS = int(imode == 3)
            x, y = m.Var(1), m.Var(1)
            m.Equations([x == 2*f, y == 3*u])
            m.Minimize((x-8)**2 + (y-9)**2)
            self.solve(m)
            want = [4, 3] if imode == 3 else [1, 1]
            np.testing.assert_allclose([f.value[0], u.value[0]], want, atol=1e-4)
            np.testing.assert_allclose([x.value[0], y.value[0]], [2*want[0], 3*want[1]], atol=1e-4)

    def test_sign_limits(self):
        m = self.model(3)
        x = m.Var(-2, lb=-5, ub=5)
        y = m.sign2(x)
        m.Equation(x == -2)
        self.solve(m)
        self.assertAlmostEqual(y.value[0], -1, 5)

    def test_long_cubic_spline(self):
        points = np.linspace(0, 10, 201)
        m = self.model(4, [0, 1, 2])
        x = m.Param([1, 1.0123, 7.777])
        y = m.Var(0)
        m.cspline(x, y, points, np.sin(points), bound_x=False)
        self.solve(m)
        np.testing.assert_allclose(y.value[1:], np.sin([1.0123, 7.777]), atol=1e-5)


if __name__ == '__main__':
    unittest.main()
