from gekko import GEKKO

m = GEKKO(remote=False, name="gekko_model")

x = m.Var(value=1, lb=0)
y = m.Var(value=2, lb=0)

m.Equations([
    x + y == 5,
    x - y == 1,
])
m.Minimize((x - 3) ** 2 + (y - 2) ** 2)

m.solve(disp=False)

print("x =", x.value[0])
print("y =", y.value[0])
print("run_directory =", m.path)
