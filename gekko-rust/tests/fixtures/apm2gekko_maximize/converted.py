from gekko import GEKKO

m = GEKKO()


#%% Variables

x = m.Var(value=1 , lb=0 , ub=4 , name='x')
y = m.Var(value=1 , name='y')

#%% End Variables


#%% Equations

m.Equation(x+2*y<=6)
m.Obj(-x*y)

#%% End Equations


m.solve()
