from gekko import GEKKO

m = GEKKO()


#%% Parameters

a = m.Param(1.5,'a')
b = m.Param(-2,'b')
c = m.Param(1e-3,'c')

#%% End Parameters


#%% Variables

x = m.Var(value=0.5 , lb=0 , ub=10 , name='x')
y = m.Var(value=2.0 , name='y')
z = m.Var(value=3 , ub=1.0e2 , name='z')

#%% End Variables


#%% Equations

m.Equation(-x**2+y==2**x**0.5-(y-z)-(y+z))
m.Equation(x-(y-z)*-a/b<=100)
m.Equation(-(x+y)*(a-b)/(c+1)>-5.5e2)
m.Equation(x/y/z*2*3==3*2*x+4/2)
m.Equation((x+y)**(a+1)+abs(y-z)<1.0e3)
m.Equation(x**-2+2**-1*y--z==x-7/2+2**3)
m.Equation((x)==((y))+(-(z))-(-3))
m.Obj(2*3+x)
m.Obj(-y**2)

#%% End Equations


m.solve()
