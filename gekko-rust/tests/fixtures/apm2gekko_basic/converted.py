from gekko import GEKKO

m = GEKKO()

# Hock-Schittkowski problem 71

#%% Model hs71


#%% Constants

target = m.Const(40,'target') # right side of the equality

#%% End Constants



#%% Parameters

p = m.Param(25,'p')

#%% End Parameters



#%% Variables

x1 = m.Var(value=1 , lb=1 , ub=5 , name='x1')
x2 = m.Var(value=5 , lb=1 , ub=5 , name='x2')
x3 = m.Var(value=5 , lb=1 , ub=5 , name='x3')
x4 = m.Var(value=1 , lb=1 , ub=5 , name='x4')

#%% End Variables



#%% Intermediates

total = m.Intermediate(x1+x2+x3,'total')

#%% End Intermediates



#%% Equations

# the constraints
m.Equation(x1*x2*x3*x4>=p)
m.Equation(x1**2+x2**2+x3**2+x4**2==target)
m.Obj(x1*x4*total+x3)

#%% End Equations


#%% End Model


m.solve()
