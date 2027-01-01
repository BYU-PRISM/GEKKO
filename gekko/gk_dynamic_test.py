"""Regression tests for issues 2–7, 9 and 12. Run with the rebuilt local GEKKO."""

from pathlib import Path
import unittest

import numpy as np
from gekko import GEKKO


class EngineRegressionTests(unittest.TestCase):
    def model(self, solver, mode):
        m = GEKKO(remote=False)
        self.addCleanup(m.cleanup)
        m.options.SOLVER = solver
        m.options.IMODE = mode
        return m

    def test_arx_steady_input_and_output_lags(self):
        for solver in (1, 3, 5):
            for mode in (4, 6):
                with self.subTest(solver=solver, mode=mode):
                    m = self.model(solver, 1)
                    y, u = m.CV(18), m.MV(2)
                    m.arx(dict(a=np.array([[.5], [.25]]),
                               b=np.array([[[.5], [.25], [.25]]]),
                               c=np.array([3.])), y, u)
                    m.solve(disp=False)
                    self.assertAlmostEqual(y.value[0], 20)
                    # The first input changes at t=0. Both older inputs must
                    # still be 2, and the older output must be 20, not 18.
                    m.time = np.arange(6)
                    m.options.IMODE = mode
                    u.value = [3.] * 6
                    m.solve(disp=False)
                    np.testing.assert_allclose(list(y.value),
                        [20., 20.5, 21., 21.625, 22.0625, 22.4375], atol=1e-6)

    def test_simulation_survives_a_nonfinite_objective(self):
        for solver in (1, 2, 3, 5):
            with self.subTest(solver=solver):
                m = self.model(solver, 4)
                m.time = np.linspace(0, 2, 5)
                u, x = m.Param([0, 1, 1, 0, 0]), m.Var(1)
                m.Equation(x.dt() == -x + u)
                m.Minimize(m.log(u))
                m.solve(disp=False)
                self.assertEqual(m.options.APPSTATUS, 1)
                self.assertAlmostEqual(x.value[-1], 4 / 9, places=5)

    def test_shared_intermediates_retain_nonlinear_dependence(self):
        for solver in (1, 3, 5):
            with self.subTest(solver=solver):
                m = self.model(solver, 3)
                x = m.Var(1., lb=.5, ub=5.)
                p = m.Param(3.)
                z = m.Intermediate(x**2 + p)
                for _ in range(48):
                    z = m.Intermediate(.5 * (z + z))
                m.Equation(z <= 7)
                m.Minimize((x - 3)**2)
                m.solve(disp=False)
                self.assertAlmostEqual(x.value[0], 2., places=4)
                self.assertAlmostEqual(z.value[0], 7., places=4)

    def test_steady_derivatives_in_regression_and_design(self):
        for solver in (1, 2, 3, 5):
            with self.subTest(solver=solver):
                m = self.model(solver, 2)
                u = m.Param([1., 2., 3.])
                y = m.CV([2., 4., 6.])
                y.FSTATUS = 1
                k = m.FV(1.)
                k.STATUS = 1
                m.Equation(3 * y.dt() == -y + k * u)
                m.solve(disp=False)
                self.assertAlmostEqual(k.value[0], 2., places=3)
                m = self.model(solver, 3)
                u = m.FV(1., lb=0, ub=10)
                u.STATUS = 1
                y = m.Var(1.)
                m.Equations([3 * y.dt() == -y + 2 * u, y == 4])
                m.Minimize(u)
                m.solve(disp=False)
                self.assertAlmostEqual(u.value[0], 2., places=5)

    def controller(self, solver, kind):
        m = self.model(solver, 6)
        m.time = np.arange(6.)
        u = m.MV(0., lb=0, ub=2)
        u.STATUS = 1
        x = getattr(m, kind)(1.1, lb=0, ub=1)
        m.Equation(x.dt() == -x + u)
        m.Minimize((x - .9)**2)
        return m, x

    def test_true_initial_state_and_future_bounds(self):
        for solver in (1, 3, 5):
            for kind in ("Var", "CV"):
                with self.subTest(solver=solver, kind=kind):
                    m, x = self.controller(solver, kind)
                    for _ in range(2):
                        x.value = 1.1
                        m.solve(disp=False)
                        self.assertAlmostEqual(x.value[0], 1.1)
                        self.assertTrue(all(0 <= v <= 1 for v in x.value[1:]))

    def test_repeated_mpc_failure_preserves_committed_restart(self):
        for solver in (1, 3, 5):
            with self.subTest(solver=solver):
                m, x = self.controller(solver, "CV")
                x.value = .2
                m.solve(disp=False)
                restart = {p: p.read_bytes() for p in Path(m.path).glob("*.t0")}
                self.assertTrue(restart)
                count = m.options.CYCLECOUNT
                for _ in range(2):
                    # x[1] = (x[0]+u[1])/2 >= 2, contradicting its upper bound.
                    x.value = 4.
                    m.solve(disp=False, debug=0)
                    self.assertEqual(m.options.APPSTATUS, 0)
                    self.assertEqual(m.options.CYCLECOUNT, count)
                    self.assertEqual({p: p.read_bytes() for p in Path(m.path).glob("*.t0")}, restart)
                x.value = .2
                m.solve(disp=False)
                self.assertEqual(m.options.CYCLECOUNT, count + 1)
                self.assertAlmostEqual(x.value[1], .9, places=3)

    def test_simulation_grid_grows_and_shrinks(self):
        for solver in (1, 2, 3, 5):
            for nodes, shift in ((2, 1), (3, 0), (3, 1)):
                with self.subTest(solver=solver, nodes=nodes, shift=shift):
                    m = self.model(solver, 4)
                    m.options.NODES, m.options.TIME_SHIFT = nodes, shift
                    x = m.Var(0.)
                    m.Equation(5 * x.dt() == -x + 2)
                    expected = 0.
                    for n in (6, 9, 4):
                        m.time = np.arange(float(n))
                        m.solve(disp=False)
                        self.assertEqual(len(x.value), n)
                        self.assertAlmostEqual(x.value[0], expected, places=6)
                        if nodes == 2:
                            self.assertAlmostEqual(x.value[1], (5 * expected + 2) / 6, places=6)
                        expected = x.value[shift]

    def test_simulation_is_independent_of_volume_and_time_units(self):
        # A tank with area 1 and outflow proportional to sqrt(height).
        # Compare all four choices of units with the implicit Euler root.
        expected = [4.]
        for _ in range(6):
            expected.append((np.sqrt(expected[-1] + .01) - .1)**2)
        for solver in (1, 3):
            for volume in (1., 1.e9):
                for duration in (1., 31557600.):
                    with self.subTest(solver=solver, volume=volume, duration=duration):
                        m = self.model(solver, 4)
                        m.time = np.arange(7.) * duration
                        v, h = m.Var(4.*volume), m.Var(4.)
                        rate = .2 * volume / duration
                        flow = m.Var(2.*rate, lb=0.)
                        m.Equations([v.dt() == -flow, v == h*volume, flow**2 == rate**2*h])
                        m.solve(disp=False)
                        np.testing.assert_allclose(list(h.value), expected, rtol=1e-6)

    def test_long_linear_apopt_controller(self):
        m = self.model(1, 6)
        m.time = np.arange(301.)
        q, t, ts = m.MV(0., lb=0, ub=300), m.SV(20.), m.CV(20.)
        m.Equations([450 * t.dt() == q - 5 * (t - 20), 15 * ts.dt() == t - ts])
        q.STATUS, q.DMAX, q.DCOST = 1, 100., .01
        ts.STATUS, ts.SP, ts.TR_INIT, ts.WSP = 1, 60., 0, 1
        m.options.MV_DCOST_SLOPE, m.options.CV_TYPE = 0, 2
        m.solve(disp=False)
        self.assertLessEqual(m.options.ITERATIONS, m.options.MAX_ITER)
        self.assertAlmostEqual(m.options.OBJFCNVAL, 61402.06, places=2)
        self.assertLessEqual(max(abs(np.diff(list(q.value)))), 100.000001)


if __name__ == "__main__":
    unittest.main()
