from gekko import GEKKO

m = GEKKO(remote=False, name="gekko_model")
m.time = [0, 1, 2, 3, 4, 5]

mv = m.MV(value=0, lb=-2, ub=2)
mv.STATUS = 1
mv.DCOST = 0.1
mv.DMAX = 0.5

cv = m.CV(value=0)
cv.STATUS = 1
cv.FSTATUS = 1
cv.TAU = 2
cv.TR_INIT = 1
cv.SP = 1

m.Equation(cv.dt() == -cv + mv)

m.options.IMODE = 6
m.options.CV_TYPE = 2
m.solve(disp=False)

print("predicted_cv =", cv.value)
print("planned_mv =", mv.value)
print("run_directory =", m.path)
