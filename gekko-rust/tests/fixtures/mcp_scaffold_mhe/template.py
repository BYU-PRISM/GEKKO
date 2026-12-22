from gekko import GEKKO

m = GEKKO(remote=False, name="gekko_model")
m.time = [0, 1, 2, 3, 4]

k = m.FV(value=0.8, lb=0.1, ub=2.0)
k.STATUS = 1
y = m.CV(value=[0.0, 0.2, 0.35, 0.5, 0.62])
y.FSTATUS = 1
y.STATUS = 1
y.MEAS_GAP = 0.01
u = m.Param(value=[1, 1, 1, 1, 1])

m.Equation(y.dt() == -k * y + u)

m.options.IMODE = 5
m.options.EV_TYPE = 1
m.solve(disp=False)

print("estimated_k =", k.value[0])
print("run_directory =", m.path)
