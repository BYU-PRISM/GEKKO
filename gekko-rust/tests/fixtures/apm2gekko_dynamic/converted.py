from gekko import GEKKO

m = GEKKO()


#%% Constants

k = m.Const(0.5,'k')

#%% End Constants


#%% Parameters

u = m.Param(2,'u')

#%% End Parameters


#%% Variables

x = m.Var(value=0 , name='x')
y = m.Var(value=1 , lb=0 , name='y')
int_n = m.Var(value=2 , lb=0 , ub=10 , name='int_n')

#%% End Variables


#%% Intermediates

rate = m.Intermediate(k*(u-x),'rate')
half = m.Intermediate(rate/2,'half')

#%% End Intermediates


#%% Equations

m.Equation(x.dt()==rate)
m.Equation(2*y.dt()+y==m.exp(-x)+m.sqrt(u)/(1+x**2)) # the second state
m.Equation(int_n==2+m.cos(0)-1)
m.Equation(y.dt()+x.dt()<=half*100)
m.Obj((y-1)**2+m.log(u)+m.sin(x)*m.tan(x)+m.log10(u+10))

#%% End Equations


m.solve()
