from gekko import GEKKO

m = GEKKO(remote=False, name="gekko_model")
m.time = [0, 1, 2, 3, 4, 5]

u = m.MV(value=0, lb=-2, ub=2)
u.STATUS = 1
x = m.Var(value=0)

m.Equation(x.dt() == -x + u)
m.Minimize((x - 1) ** 2)

m.options.IMODE = 6
m.solve(disp=False)

print("final_x =", x.value[-1])
print("run_directory =", m.path)
