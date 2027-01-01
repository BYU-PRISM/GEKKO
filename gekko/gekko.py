import os
import sys
import subprocess
import glob
import re
import tempfile # for temporary directory
import uuid
import numpy as np
from shutil import rmtree
from .apm import cmd, get_file # remote solve functions
from .gk_global_options import GKGlobalOptions, DefaultSolver
from .gk_parameter import GKParameter, GK_MV, GK_FV
from .gk_variable import GKVariable, GK_CV, GK_SV
from .gk_operators import GK_Operators, GK_Intermediate
from itertools import count

#%% Python version compatibility
ver = sys.version_info[0]
subver = sys.version_info[1]

if ver == 2:  # Python 2
    import string

    def compatible_string_strip(s):
        return string.strip(s)

else:  # Python 3+
    def compatible_string_strip(s):
        return s.strip()

# detect IPython
try:
    __IPYTHON__
except NameError:
    ipython=False
else:
    ipython=True

def _try(o):
    try:
        return o.__dict__
    except:
        return str(o)


def _arx_replay_error(a, b, c, y, u):
    """Norm of open-loop predictions from the reported ARX coefficients."""
    na, nb = len(a), len(b)
    prediction = y.astype(float, copy=True)
    m = max(na, nb)
    with np.errstate(over='ignore', invalid='ignore'):
        for i in range(m, len(y)):
            prediction[i] = (a @ prediction[i-na:i][::-1] +
                             np.sum(b*u[i-nb:i][::-1]) + c)
            if not np.isfinite(prediction[i]):
                return np.inf
        return np.linalg.norm(prediction[m:]-y[m:])


def _arx_refit_inputs(a, b, y, u, nk, bias, objf):
    """Solve the output-error least squares problem at fixed AR poles."""
    na, nb = len(a), len(b)
    m = max(na, nb)
    # With fixed poles the trajectory is affine in the input coefficients
    # and offset. Propagate the initial conditions and the response of each
    # free coefficient through the same recurrence, including fixed delays.
    base = y.astype(float, copy=True)
    nfree = b[nk:].size
    cols = nfree + int(bias)
    response = np.zeros((len(y), cols))
    for i in range(m, len(y)):
        inputs = u[i-nb:i][::-1]
        base[i] = a @ base[i-na:i][::-1] + np.sum(b[:nk]*inputs[:nk])
        response[i] = a @ response[i-na:i][::-1]
        response[i, :nfree] += inputs[nk:].ravel()
        if bias:
            response[i, -1] += 1
    # Retain the coefficient penalty in the original sysid objective.
    matrix = np.vstack((response[m:], np.sqrt(1e-3/objf)*np.eye(cols)))
    target = np.r_[y[m:]-base[m:], np.zeros(cols)]
    values = np.linalg.lstsq(matrix, target, rcond=None)[0]
    fitted = b.copy()
    fitted[nk:] = values[:nfree].reshape(b[nk:].shape)
    return base + response @ values, fitted, values[-1] if bias else 0.


#%% Equation Object Class, to allow referencing equation later
class EquationObj(object):
    def __init__(self, value):
        self.value = str(value)
    def __str__(self):
        return self.value

def _kill_process_tree(app):
    '''Stop a process and every process that it started.

    On Windows the solver runs under a command shell. kill() stops only
    the shell: the solver keeps running and keeps the output pipes open,
    so the wait for its output never ends.'''
    if sys.platform.startswith('win'):
        try:
            subprocess.call(['taskkill', '/F', '/T', '/PID', str(app.pid)],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        except Exception:
            pass
    try:
        app.kill()
    except Exception:
        pass


#%%Create class
class GEKKO(object):
    """Create a model object. This is the basic object for solving optimization problems"""
    _ids = count(0) #keep track of number of active class instances to not overwrite each other with default model name

    def __init__(self, remote=False, server='https://byu.apmonitor.com', name=None):
        self._remote = remote
        self._server = compatible_string_strip(server)
        self.options = GKGlobalOptions()
        self._id = next(self._ids) #instance count of class
        self._gui_open = False

        #keep a list of constants, params, vars, eqs, etc associated with this model
        self._constants = []
        self._parameters = []
        self._variables = []
        self._intermediates = []
        self._inter_equations = []
        self._equations = []
        self._objectives = []
        self._connections = []
        self._objects = []
        self._compounds = []
        self._raw = []
        #number of unnamed constants and intermediates in this model
        self._unnamed_count = 0

        #time discretization
        self.time = None

        self._model_initialized = False #probably not needed
        self._csv_status = None #indicate 'provided' or 'generated'
        self._model = ''

        #Default model name, numbered to allow multiple models
        if name == None:
            name = 'gk_model'+str(self._id)
            # The server keys applications by client IP and model name. A
            # process-local counter collides across notebooks behind NAT or
            # a reverse proxy, where another client's clear can erase a model.
            if self._remote:
                name += '_' + uuid.uuid4().hex
        self._model_name = name.lower().replace(" ", "")
        #Path of model folder
        self._path = tempfile.mkdtemp(suffix=self._model_name)
        self.path = self._path #DEPRECATED, temporarily included for backwards compatibility

        #extra, non-default files to send to server (eg solver.opt, cspline.csv)
        self._extra_files = []
        #list of strings for solver options
        self.solver_options = []
        # Report the actual compiled model, including APMonitor-generated rows.
        self.model_class = None
        self.solver_engine = None

        #clear anything already on the server
        if self._remote:
            cmd(self._server,self._model_name,'clear all')


    #%% Parts of the model
    def Const(self, value=0, name=None):
        """ Define a constant. There is no functional difference between using
        this Const, a python variable or a magic number. However, this Const
        can be provided a name to make the .apm model more clear."""
        if name is not None:
            name = re.sub(r'\W+', '_', name).lower()
            if name == '':
                name = None
        if isinstance(value, (list,np.ndarray)):
            raise ValueError("Constant value must be scalar.")
        if name is None:
            name = self._unnamed_name()
        const = GK_Operators(name,value)
        self._constants.append(const)
        return const

    def Param(self, value=None, lb=None, ub=None, integer=False, name=None):
        """GK parameters can become MVs and FVs. Since GEKKO defines
        MVs and FVs directly, there's not much use for parameters. Parameters
        are effectively constants unless the resulting .apm model is used later
        and the parameters can be set as MVs or FVs. """
        if name is not None:
            name = re.sub(r'\W+', '_', name).lower()
        else:
            name = 'p' + str(len(self._parameters) + 1)

        parameter = GKParameter(name, value, lb, ub, integer)
        self._parameters.append(parameter)
        return parameter

    def FV(self, value=None, lb=None, ub=None, integer=False, fixed_initial=True, name=None):
        """A manipulated variable that is fixed with time. Therefore it lacks
        time-based attributes."""
        if name is not None:
            name = re.sub(r'\W+', '_', name).lower()
        else:
            name = 'p' + str(len(self._parameters) + 1)

        parameter = GK_FV(name=name, value=value, lb=lb, ub=ub, gk_model=self._model_name, model_path=self._path, integer=integer)
        self._parameters.append(parameter)
        if fixed_initial is False:
            self.Connection(parameter,'calculated',pos1=1,node1=1)
        return parameter

    def MV(self, value=None, lb=None, ub=None, integer=False, fixed_initial=True, name=None):
        """Change these variables optimally to meet objectives"""
        if name is not None:
            name = re.sub(r'\W+', '_', name).lower()
        else:
            name = 'p' + str(len(self._parameters) + 1)

        parameter = GK_MV(name=name, value=value, lb=lb, ub=ub, gk_model=self._model_name, model_path=self._path, integer=integer)
        self._parameters.append(parameter)
        if fixed_initial is False:
            self.Connection(parameter,'calculated',pos1=1,node1=1)
        return parameter

    def Var(self, value=None, lb=None, ub=None, integer=False, fixed_initial=True, name=None):
        """Calculated by solver to meet constraints (Equations). The number of
        variables (including CVs and SVs) must equal the number of equations."""
        if name is not None:
            name = re.sub(r'\W+', '_', name).lower()
        else:
            name = 'v' + str(len(self._variables) + 1)

        variable = GKVariable(name, value, lb, ub, integer)
        self._variables.append(variable)
        if fixed_initial is False:
            self.Connection(variable,'calculated',pos1=1,node1=1)
        return variable

    def SV(self, value=None, lb=None, ub=None, integer=False, fixed_initial=True, name=None):
        """A variable that's special"""
        if name is not None:
            name = re.sub(r'\W+', '_', name).lower()
        else:
            name = 'v' + str(len(self._variables) + 1)

        variable = GK_SV(name=name, value=value, lb=lb, ub=ub, gk_model=self._model_name, model_path=self._path, integer=integer)
        self._variables.append(variable)
        if fixed_initial is False:
            self.Connection(variable,'calculated',pos1=1,node1=1)
        return variable

    def CV(self, value=None, lb=None, ub=None, integer=False, fixed_initial=True, name=None):
        """A variable with a setpoint. Reaching the setpoint is added to the
        objective."""
        if name is not None:
            name = re.sub(r'\W+', '_', name).lower()
        else:
            name = 'v' + str(len(self._variables) + 1)

        variable = GK_CV(name=name, value=value, lb=lb, ub=ub, gk_model=self._model_name, model_path=self._path, integer=integer)
        self._variables.append(variable)
        if fixed_initial is False:
            self.Connection(variable,'calculated',pos1=1,node1=1)
        return variable

    def Intermediate(self,equation,name=None):
        if name is not None:
            name = re.sub(r'\W+', '_', name).lower()
            if name == '':
                name = None
        if name is None:
            name = self._unnamed_name()
        inter = GK_Intermediate(name)
        self._intermediates.append(inter)
        self._inter_equations.append(str(equation))
        return inter

    def Equation(self,equation):
        if (type(equation) is list) or (type(equation) is tuple):
            l = []
            for eq in equation:
                eo = self.Equation(eq)
                l.append(eo)
            return l
        else:
            EqObj = EquationObj(equation)
            self._equations.append(EqObj)
            return EqObj

    def Equations(self,eqs):
        l = []
        for eq in eqs:
            eo = self.Equation(eq)
            l.append(eo)
        return l

    def Obj(self,obj):
        self._objectives.append('minimize ' + str(obj))

    def Minimize(self,obj):
        self._objectives.append('minimize ' + str(obj))

    def Maximize(self,obj):
        self._objectives.append('maximize ' + str(obj))

    def Raw(self,raw):
        self._raw.append(str(raw))

    def _unnamed_name(self):
        '''Default name (i0, i1, ...) for a constant or intermediate without
        a name. The count is kept per model so that the names of a model do
        not depend on the models that were built before it.'''
        name = 'i' + str(self._unnamed_count)
        self._unnamed_count += 1
        return name

    def _apm_solver(self):
        '''Number of the selected solver in APMonitor: 1=APOPT, 2=BPOPT,
        3=IPOPT, 4=CPOPT (0 compares all). m.options.SOLVER has the numbers
        of Gekko: 1=APOPT, 2=BPOPT, 3=CPOPT, 4=EOPT, 5=IPOPT. CPOPT runs
        only with remote=False. A remote solve uses IPOPT until a solver is
        selected.'''
        solver = self.options.SOLVER
        if isinstance(solver, str):
            names = {'ALL': 0, 'APOPT': 1, 'BPOPT': 2, 'IPOPT': 3, 'CPOPT': 4}
            return names.get(solver.upper(), solver)
        if isinstance(solver, bool) or not isinstance(solver, (int, float)):
            return solver
        if self._remote and isinstance(solver, DefaultSolver):
            return 3
        return {3: 4, 5: 3}.get(solver, solver)

    def _use_integer_solver(self):
        '''Select APOPT for an object that adds binary variables, unless the
        selected solver already enforces integer variables (APOPT or CPOPT).'''
        if self._apm_solver() not in (1, 4):
            self.options.SOLVER = 1

    def Connection(self,var1, var2=None, pos1=None, pos2=None, node1='end', node2='end'):
        '''Connect two variables or a variable to a value. When
        Variables are connected, they become a single entity and are merged.
        The first variable retains all of the properties and the second variable
        becomes an alias for the first.

        var1 = Variable 1 name
        var2 = Variable 2 name (default=None)
        pos1 = Step position in the collocation horizon for var1 (default=None)
               Use 'end' for the last position in the horizon
        pos2 = Step position in the collocation horizon for var2 (default=None)
               Use 'end' for the last position in the horizon
        node1 = Node within the pos1 step (default='end')
        node2 = Node within the pos2 step (default='end')
        '''
        # TODO: add checks for types
            #e.g. if connecting a variable position (pos1 not None) to another variable,
            #     it must be an FV
        # make string versions of var1 and var2
        if pos1 is not None:
            #make sure var1 is a GEKKO param or var
            if isinstance(var1,(GKVariable,GKParameter)):
                var1_str = 'p(' + str(pos1) + ').n(' + str(node1) + ').' + var1.name
            else:
                raise TypeError('Variable 1 must be GEKKO Param or Var to use position')
        else:
            if var1 is not None:
                var1_str = str(var1)
            else:
                raise Exception('Error: var1 must not be None')

        if pos2 is not None:
            # make sure var1 is a GEKKO param or var
            if isinstance(var2,(GKVariable,GKParameter)):
                var2_str = 'p(' + str(pos2) + ').n(' + str(node2) + ').' + var2.name
            elif (var2=='fixed'):
                var2_str = 'fixed'
            elif (var2=='calculated'):
                var2_str = 'calculated'
            else:
                raise TypeError('Variable 2 must be GEKKO Param or Var to use position')
        else:
            if var2 is not None:
                # don't need to check for 'fixed', 'calculated', or number
                var2_str = str(var2)
            else:
                # default with pos2==None and var2==None
                var2_str = 'fixed'

        #check for types
        #if matching variable point to a second variable, the second variable must be an FV
        if pos2 is not None and pos1 is None and isinstance(var1,(GKVariable,GKParameter)):
            if var1.type != 'FV':
                raise TypeError('Must match FV to a single fixed point')

        #add connection to list
        self._connections.append(var1_str+'='+var2_str)

        #ensure that csv gets new value at pos1 location
        if isinstance(var2,(int,float,np.integer,np.floating)):
            self._connections.append(var1_str + '=fixed')
            if not isinstance(var1,(GKVariable,GKParameter)):
               pass # var1 is the text name of an object variable (no csv values)
            elif pos1 is None:
               var1.__dict__['_override_csv'].append((0,var2))
            else:
               # catch case when 'end' is given as pos1 instead of an integer
               if pos1=='end':  # only override_csv if integer pos1
                  if self.time is not None:
                     var1.__dict__['_override_csv'].append((len(self.time)-1,var2))
                  else:
                     print('Warning: Specify m.time before connecting to end node')
               else:
                  var1.__dict__['_override_csv'].append((pos1,var2))

    def fix(self,var, val=None, pos=None):
        '''Fix a variable at a specific value so that the solver cannot adjust the
        value.

        fix(var,val=None,pos=None)

        Inputs:
          var = variable to fix
          val = specified value or None to use default
          pos = position within the horizon or None for all

        The var variable must be a Gekko Parameter or Variable. When val==None,
        the current default value is retained. When pos==None, the value is fixed
        over all horizon nodes.
        '''
        self.Connection(var,var2=val,pos1=pos)

    def fix_initial(self,var,val=None):
        '''Fix the initial condition of a variable so the solver cannot adjust it.

        fix_initial(var,val=None)

        Inputs:
          var = variable to fix
          val = specified value or None to use default

        The var variable must be a Gekko Parameter or Variable. When val==None,
        the current default value is retained. The value is fixed only at the
        initial condition. If no val is given, the value from the time shift is used.

        Variables have fixed initial conditions by default. An example of when this
        function is needed is after a call to the function free but when the initial
        condition should still be fixed.
        '''
        self.Connection(var,var2=val,pos1=1,node1=1)

    def fix_final(self,var,val=None):
        '''Fix the final condition of a variable so the solver cannot adjust it.

        fix_final(var,val=None)

        Inputs:
          var = variable to fix
          val = specified value or None to use default

        The var variable must be a Gekko Parameter or Variable. When val==None,
        the current default value is retained. The value is fixed only at the
        final condition. If no val is given, the value from the time shift is used.
        '''
        self.Connection(var,var2=val,pos1='end',node1='end')

    def free(self,var, pos=None):
        '''Free a variable so that the solver can calculate the value to
        satisfy equation constraints or minimize/maximize an objective.

        free(var,pos=None)

        Inputs:
          var = variable to free (calculate)
          pos = position within the horizon or None for all

        The var variable must be a Gekko Parameter or Variable.
        '''
        self.Connection(var,var2='calculated',pos1=pos)

    def free_initial(self,var):
        '''Free the initial condition of a variable so the solver can adjust it.

        free_initial(var)

        Inputs:
          var = variable to free

        The var variable must be a Gekko Parameter or Variable.

        Variables have fixed initial conditions by default. The default to free
        the initial condition is also available when declaring the variable as
            x = m.Var(fixed_initial=False)
        '''
        self.Connection(var,var2='calculated',pos1=1,node1=1)

    def free_final(self,var):
        '''Free the final condition of a parameter so the solver can adjust it.

        free_final(var)

        Inputs:
          var = variable to free

        The var variable must be a Gekko Parameter or Variable.
        '''
        self.Connection(var,var2='calculated',pos1='end',node1='end')

    #%% Objects
    # There isn't generalized syntax for objects, so each one is added individually

    # APMonitor Objects
    # abs2        = absolute value with MPCC
    # abs3        = absolute value with binary variable for switch
    # arx         = auto-regressive exogenous input (time series) model
    # axb         = matrix equality (Ax=b) and inequality (Ax<b)
    # bspline     = bspline for 2D data
    # cspline     = cubic spline for 1D data
    # delay       = discrete-time delay
    # if          = if conditional
    # max2        = max value with MPCC
    # max3        = max value with binary variable for switch
    # min2        = min value with MPCC
    # min3        = min value with binary variable for switch
    # periodic    = periodic (initial=final) for dynamic problems
    # pwl         = piecewise linear function
    # qobj        = quadratic objective
    # sign2       = signum function with MPCC
    # sign3       = signum function with binary variable for switch
    # state_space = continuous/discrete and dense/sparse state space
    # sum         = summation with APM object
    # sysid       = linear time invariant system identification (ARX / OE)
    # vsum        = vertical summation (integral) of a variable in data direction

    # --- add to GEKKO ---
    # lag, lookup, table

    def abs2(self,x):
        """ Generates the absolute value with continuous first and
        second derivatives. The traditional method for absolute value (abs) has
        a point that is not continuously differentiable at an argument value
        of zero and can cause a gradient-based optimizer to fail to converge.
        Usage: y = m.abs2(x)
        Input: GEKKO variable, parameter, or expression
        Output: GEKKO variable
        """
        # verify that x is a valid GEKKO variable or parameter
        if isinstance(x,(GKVariable,GKParameter)):
            xin = x
        else:
            # create input variable if it is an expression
            xin = self.Var()
            self.Equation(xin==x)
        # build abs object with unique object name
        abs_name = 'abs2_' + str(len(self._objects) + 1)
        self._objects.append(abs_name + ' = abs')
        # add connections between x and abs object attribute x
        self._connections.append(xin.name + ' = ' + abs_name+'.x')
        # add connections between y and abs object attribute y
        y = self.Var()
        self._connections.append(y.name + ' = ' + abs_name+'.y')
        return y

    def abs3(self,x):
        """ Generates the absolute value with a binary switch. The traditional method
        for absolute value (abs) has a point that is not continuously differentiable
        at an argument value of zero and can cause a gradient-based optimizer to fail to converge.
        Usage: y = m.abs3(x)
        Input: GEKKO variable, parameter, or expression
        Output: GEKKO variable
        """
        # add binary (intb) and output (y) variable
        intb = self.Var(0,lb=0,ub=1,integer=True)
        y = self.Var()
        # add equations for switching conditions
        self.Equation((1-intb)*x <= 0)
        self.Equation(intb * (-x) <= 0)
        self.Equation(y==(1-intb)*(-x) + intb*x)
        # binary variables need a mixed-integer solver (APOPT or CPOPT)
        self._use_integer_solver()
        return y

    def arx(self,p,y=[],u=[]):
        """
        Build a GEKKO from ARX representation.
        Usage: y,u = arx(p,y=[],u=[])
        Inputs:
           parameter dictionary p['a'], p['b'], p['c']
           a (coefficients for a polynomial, na x ny)
           b (coefficients for b polynomial, ny x (nb x nu))
           c (coefficients for output bias, ny)
        Optional inputs:
           y = array of Variables of size ny such as
                y = [self.Var() for i in np.arange(ny)]
           u = array of Parameters or Variables of size nu such as
                u = [self.Var() for i in np.arange(nu)]
        Outputs:
           y = array of Variables of size ny
           u = array of Parameters or Variables of size nu
        """
        try:
            a = p['a']
            b = p['b']
            c = p['c']
        except:
            raise TypeError("arx input must be dictionary with a,b,c as output from sysid")

        #set all matricies to numpy
        a = np.array(a,dtype=float)
        b = np.array(b,dtype=float)
        c = np.array(c,dtype=float)
        if a.ndim==1:
            a = np.reshape(a,(-1,1)) # one output
        #get sizes
        na = np.size(a,0)
        ny = np.size(a,1)
        #check consistency
        if b.ndim<=1:
            raise TypeError('b dimension must be (nb,nu,ny) or (nb,nu) when ny=1')
        if b.ndim==2 and ny!=1:
            raise TypeError('b (ny x (nb,nu)) dimension must by consistent with ny=1')
        if b.ndim==2:
            b = np.reshape(b,(1,np.size(b,0),np.size(b,1))) # (nb,nu) with ny=1
        nb = np.size(b,1)
        nu = np.size(b,2)
        if c.size==0:
            c = np.zeros(ny)
        if b.ndim==3:
            if ny!=np.size(b,0):
                raise TypeError('b (ny x (nb,nu)) dimension must by consistent with a matrix (na,ny)')
        if ny!=np.size(c):
            raise TypeError('c (ny) dimension must be length ' + str(ny))

        # build arx object with unique object name
        arx_name = 'sysa'  + str(len(self._objects) + 1)
        self._objects.append(arx_name + ' = arx')

        # write arx object config file objectname.txt
        filename = arx_name + '.txt'
        filedata = ''
        filedata += str(nu) + ' !inputs \n'
        filedata += str(ny) + ' !outputs \n'
        filedata += str(nb) + ' !number of input terms \n'
        filedata += str(na) + ' !number of output terms \n'
        with open(os.path.join(self._path,filename), 'w+') as f:
            f.write(filedata)
        self._extra_files.append(filename) #add csv file to list of extra file to send to server

        #write A,B matricies to objectname.A/B.txt
        filename = arx_name + '.alpha.txt'
        np.savetxt(os.path.join(self._path,filename), a, delimiter=", ", fmt='%1.25s')
        self._extra_files.append(filename) #add csv file to list of extra file to send to server
        filename = arx_name + '.beta.txt'
        if b.ndim==2:
            #write once for 2D array
            np.savetxt(os.path.join(self._path,filename), b, delimiter=", ", fmt='%1.25s')
        elif b.ndim==3:
            #open file in binary mode to append for 3D array
            f=open(os.path.join(self._path,filename),'ab')
            for i in range(ny):
                np.savetxt(f, b[i], delimiter=", ", fmt='%1.25s')
            f.close()
        self._extra_files.append(filename) #add csv file to list of extra file to send to server
        filename = arx_name + '.gamma.txt'
        np.savetxt(os.path.join(self._path,filename), c, delimiter=", ", fmt='%1.25s')
        self._extra_files.append(filename) #add csv file to list of extra file to send to server

        #define arrays of states, outputs and inputs
        if isinstance(y,(GKVariable,GKParameter)):
            y = [y] # convert to list of size 1
        if len(y)==0:
            y = [self.Var() for i in np.arange(ny)]
        else:
            if len(y)!=ny:
                raise Exception('arx input y must be an array of length '+str(ny))
        if isinstance(u,(GKVariable,GKParameter)):
            u = [u] # convert to list of size 1
        if len(u)==0:
            u = [self.Param() for i in np.arange(nu)]
        else:
            if len(u)!=nu:
                raise Exception('arx input u must be an array of length '+str(nu))

        #Add connections between u, x and y with arx object
        for i in range(nu):
            if nu == 1:
                self._connections.append(u[i].name + ' = ' + arx_name+'.u')
            else:
                self._connections.append(u[i].name + ' = ' + arx_name+'.u['+str(i+1)+']')
        for i in range(ny):
            if ny == 1:
                self._connections.append(y[i].name + ' = ' + arx_name+'.y')
            else:
                self._connections.append(y[i].name + ' = ' + arx_name+'.y['+str(i+1)+']')

        return y,u

    ## Ax=b, Ax<=b, or Ax>=b
    def axb(self,A,b,x=None,etype='=',sparse=False):
        """Create Ax=b, Ax<b, Ax>b, Ax<=b, or Ax>=b models
        Usage: x = m.axb(A,b,etype='=,<,>,<=,>=',sparse=[True,False])
        Input: A = numpy 2D array or list in dense or sparse form
               b = numpy 1D array or list in dense or sparse form
               x = 1D array of gekko variables (optional). If None on entry
                     then the array is created and returned.
               etype = ['=','<','>','>=','<='] for equality or inequality form
               sparse = True if data is in sparse form, otherwise dense
                 sparse matrices are stored in COO form with [row,col,value] with
                 starting index 1 for optional matrix A and in [row,value] for
                 vector b
        Output: GEKKO variables x
        """

        #verify data input types
        if not all(isinstance(y, (list,np.ndarray)) for y in [A,b]):
            raise TypeError("Each input (A and b) must be a python list or numpy array")

        if not any(etype[0]==t for t in ['=','>','<']):
            raise TypeError("etype must start with either, '=', '<', or '>'")

        #convert data to flat numpy arrays
        A = np.array(A,dtype=float)
        b = np.array(b,dtype=float).T
        if sparse:
            A = A.T
            m = np.size(b,0)
            n = np.size(b,1)
            if (n!=2):
                raise Exception('The b vector must be in COO form as [row,value] with 2 columns')
        else:
            b = b.flatten()

        # check sizes
        if sparse:
            m = np.size(A,0)
            n = np.size(A,1)
            if (n!=3):
                raise Exception('The A matrix must be in COO form as [row,col,value] with 3 columns')

        if sparse:
            # sparse matrix size
            r_max = int(np.max(A[:,0]))
            c_max = int(np.max(A[:,1]))
        else:
            # dense matrix check
            r_max = np.size(A,0)
            c_max = np.size(A,1)
            if (np.size(b)!=r_max):
                raise Exception('The number of A matrix rows and b vector size must be the same')

        if x is None:
            # create x variable array if none given
            nx = c_max
            xin = self.Array(self.Var,(nx))
        else:
            if not isinstance(x, (list,np.ndarray)):
                raise TypeError("Optional x must be a python list or numpy array of GEKKO variables or parameters")
            nx = len(x)
            if nx!=c_max:
                raise TypeError("Optional x must have same length as number of A columns")
            for i in range(nx):
                if not isinstance(x[i],(GKVariable,GKParameter)):
                    raise TypeError("List x must be composed of GEKKO parameters or variables")
            xin = x

        #build axb object with unique object name
        axb_name = 'axb' + str(len(self._objects) + 1)
        self._objects.append(axb_name + ' = axb')

        # write header file
        filename = axb_name+'.txt'
        fid = open(os.path.join(self._path,filename),'w')
        if sparse:
            fid.write('sparse, ')
        else:
            fid.write('dense, ')
        fid.write('Ax'+etype[0]+'b\n')
        fid.write(str(int(r_max)) + ' ! m = number of rows of A and b size \n')
        fid.write(str(int(c_max)) + ' ! n = number of cols of A and x size \n')
        fid.close()
        self._extra_files.append(filename)

        # write A file
        filename = os.path.join(self._path,axb_name+'.a.txt')
        np.savetxt(filename, A, delimiter=",", fmt='%1.25s')
        self._extra_files.append(axb_name+'.a.txt')

        # write b file
        filename = os.path.join(self._path,axb_name+'.b.txt')
        np.savetxt(filename, b, delimiter=",", fmt='%1.25s')
        self._extra_files.append(axb_name+'.b.txt')

        #Add connections between x and axb object x (index 1)
        for i in range(nx):
            self._connections.append(xin[i].name + ' = ' + axb_name+'.x['+str(i+1)+']')

        if x is None:
            return xin
        else:
            return

    ## bspline
    def bspline(self, x,y,z,x_data,y_data,z_data,data=True,kx=3,ky=3,sf=None):
        """Generate a 2D Bspline with continuous first and seconds derivatives
        from 1-D arrays of x_data and y_data coordinates (in strictly ascending order)
        and 2-D z data of size (x.size,y.size). GEKKO variables x, y and z are
        linked with function z=f(x,y) where the function f is a bspline.

        Usage: m.bspline(x,y,z,x_data,y_data,z_data,data=True,kx=3,ky=3,sf=None)
        Inputs:
          x,y = independent Gekko parameters or variables as predictors for z
          z   = dependent Gekko variable with z = f(x,y)
          If data is True (default) then the bspline is built from data
            x_data = 1D list or array of x values, size (nx)
            y_data = 1D list or array of y values, size (ny)
            z_data = 2D list or matrix of z values, size (nx,ny)
          If data is False then the bspline knots and coefficients are loaded
            x_data = 1D list or array of x knots, size (nx)
            y_data = 1D list or array of y knots, size (ny)
            z_data = 2D list or matrix of c coefficients, size (nx-kx-1)*(ny-ky-1)

          kx = degree of spline in x-direction, default=3
          ky = degree of spline in y-direction, default=3
          sf = smooth factor (sf), only for data=True
            sf controls the tradeoff between smoothness and closeness of fit
            if sf is small, the approximation may follow too much signal noise
            if sf is large, the approximation does not follow the general trend
            a proper sf depends on the data and level of noise
            when sf is None a default value of nx*ny*(0.1)**2 is used
            where 0.1 is the approximate statistical error of each point
            the sf is only used when constructing the bspline (data=True)
        Outputs:
          None
        """

        #verify that x,y,z are valid GEKKO variables
        if not isinstance(x,(GKVariable,GKParameter)):
            raise TypeError("First argument must be a GEKKO parameter or variable")
        if not isinstance(y,(GKVariable,GKParameter)):
            raise TypeError("Second argument must be a GEKKO parameter or variable")
        if not isinstance(z,(GKVariable)):
            raise TypeError("Third argument must be a GEKKO variable")

        #verify data input types
        if not all(isinstance(data, (list,np.ndarray)) for data in [x_data,y_data,z_data]):
            raise TypeError("data must be a python list or numpy array")

        #convert data to flat numpy arrays
        x_data = np.array(x_data,dtype=float).flatten()
        y_data = np.array(y_data,dtype=float).flatten()
        z_data = np.array(z_data,dtype=float)

        #verify data inputs are strictly increasing
        dx = np.diff(x_data)
        dy = np.diff(y_data)
        if np.any(dx < 0) or np.any(dy < 0):
            raise TypeError('x_data and y_data must be strictly increasing')

        #build bspline object with unique object name
        bspline_name = 'bspline' + str(len(self._objects) + 1)
        self._objects.append(bspline_name + ' = bspline')

        #Raw data vs pre-built splines
        if data:
            #verify matching data sizes
            if  z_data.shape != (x_data.size,y_data.size):
                raise Exception('z_data must be of size (x_data.size,y_data.size)')
            #save x,y,z data
            np.savetxt(os.path.join(self._path,bspline_name+'_x.csv'), x_data, delimiter=",", fmt='%1.25s')
            np.savetxt(os.path.join(self._path,bspline_name+'_y.csv'), y_data, delimiter=",", fmt='%1.25s')
            np.savetxt(os.path.join(self._path,bspline_name+'_z.csv'), z_data, delimiter=",", fmt='%1.25s')
            #add files to list of extra file to send to server
            self._extra_files.append(bspline_name+'_x.csv')
            self._extra_files.append(bspline_name+'_y.csv')
            self._extra_files.append(bspline_name+'_z.csv')

        else: #data is knots and coeffs
            #save tx,ty,c data
            np.savetxt(os.path.join(self._path,bspline_name+'_tx.csv'), x_data, delimiter=",", fmt='%1.25s')
            np.savetxt(os.path.join(self._path,bspline_name+'_ty.csv'), y_data, delimiter=",", fmt='%1.25s')
            np.savetxt(os.path.join(self._path,bspline_name+'_c.csv'), z_data, delimiter=",", fmt='%1.25s')
            #add files to list of extra file to send to server
            self._extra_files.append(bspline_name+'_tx.csv')
            self._extra_files.append(bspline_name+'_ty.csv')
            self._extra_files.append(bspline_name+'_c.csv')
        fname = bspline_name+'_info.csv'
        self._extra_files.append(fname)
        fid = open(os.path.join(self._path,fname),'w')
        fid.write(str(kx) + '\n')
        fid.write(str(ky) + '\n')
        if sf is None:
            sf = len(x_data)*len(y_data)*0.1**2
        fid.write(str(sf) + '\n')
        fid.close()

        #Add connections between x and y with bspline object data
        self._connections.append(x.name + ' = ' + bspline_name+'.x')
        self._connections.append(y.name + ' = ' + bspline_name+'.y')
        self._connections.append(z.name + ' = ' + bspline_name+'.z')
        return

    ## covariance
    def cov(self, x, y=None, ddof=1, name=None):
        """
        Covariance (scalar or matrix) built with GEKKO equations.

        Usage:
          c  = m.cov(x, y, ddof=1)           # scalar covariance
          C  = m.cov(X, ddof=1)              # covariance matrix from list of vectors

        Inputs:
          x: 1D vector (list/tuple/np.ndarray) OR 2D collection of vectors (list of vectors / 2D ndarray)
          y: optional 1D vector (same length as x when x is 1D)
          ddof: delta degrees of freedom (0 for population, 1 for sample). Must satisfy 0 <= ddof < N.
          name: optional base name for output variable(s)

        Returns:
          If y is provided: GEKKO Var (scalar covariance)
          If y is None and x is 2D: list-of-lists of GEKKO Vars (covariance matrix)
        """

        def _is_vector(obj):
            return isinstance(obj, (list, tuple, np.ndarray))

        def _to_list(obj):
            if isinstance(obj, np.ndarray):
                return obj.tolist()
            return list(obj)

        def _wrap_numeric(v):
            # allow python numeric scalars inside vectors
            if isinstance(v, (int, float, np.integer, np.floating)):
                return self.Param(value=float(v))
            return v

        def _ensure_1d_vector(vec, vec_name):
            if not _is_vector(vec):
                raise TypeError(f"{vec_name} must be a 1D vector (list/tuple/np.ndarray), got {type(vec)}")

            vv = _to_list(vec)
            if len(vv) == 0:
                raise ValueError(f"{vec_name} must not be empty")

            vv = [_wrap_numeric(v) for v in vv]

            # reject obvious bad element types
            for i, v in enumerate(vv):
                if isinstance(v, (str, bytes, dict, set)):
                    raise TypeError(f"{vec_name}[{i}] has unsupported type {type(v)}")
            return vv

        def _cov_1d(xv, yv, ddof_, out_name=None):
            n = len(xv)

            if not isinstance(ddof_, (int, np.integer)):
                raise TypeError(f"ddof must be an integer, got {type(ddof_)}")
            if ddof_ < 0 or ddof_ >= n:
                raise ValueError(f"ddof must satisfy 0 <= ddof < N (N={n}), got ddof={ddof_}")

            xm = self.sum(xv) / n
            ym = self.sum(yv) / n

            c = self.Var(name=out_name) if out_name else self.Var()

            self.Equation(
                c == (self.sum([(xv[i] - xm) * (yv[i] - ym) for i in range(n)])) / (n - ddof_)
            )
            return c

        # ---- scalar covariance: x and y are 1D vectors ----
        if y is not None:
            xv = _ensure_1d_vector(x, "x")
            yv = _ensure_1d_vector(y, "y")
            if len(xv) != len(yv):
                raise ValueError(f"x and y length mismatch: len(x)={len(xv)} vs len(y)={len(yv)}")

            return _cov_1d(xv, yv, ddof, out_name=name)

        # ---- covariance matrix: x is a list of vectors ----
        X = x
        if not _is_vector(X):
            raise TypeError(f"x must be a 2D collection (list of vectors) when y is None, got {type(X)}")

        Xl = _to_list(X)
        if len(Xl) == 0:
            raise ValueError("x must not be empty")

        if not _is_vector(Xl[0]):
            raise TypeError(
                "For covariance matrix, x must be a list/tuple/2D array of vectors, e.g. [x1, x2, ...]"
            )

        vecs = [_ensure_1d_vector(v, f"x[{k}]") for k, v in enumerate(Xl)]
        nobs = len(vecs[0])
        for k, v in enumerate(vecs[1:], start=1):
            if len(v) != nobs:
                raise ValueError(
                    f"All vectors in x must have the same length. x[0] has {nobs} but x[{k}] has {len(v)}"
                )

        p = len(vecs)
        C = [[None] * p for _ in range(p)]
        for i in range(p):
            for j in range(p):
                out_name = f"{name}_{i}_{j}" if name else None
                C[i][j] = _cov_1d(vecs[i], vecs[j], ddof, out_name=out_name)

        return C


    ## cubic Spline
    def cspline(self, x,y,x_data,y_data,bound_x=False):
        """Generate a 1d cubic spline with continuous first and seconds derivatives
        from arrays of x and y data that link to GEKKO variables x and y with a
        constraint that y=f(x).

        Inputs:
          x: GEKKO parameter or variable
          y: GEKKO variable
          x_data: array of x data
          y_data: array of y data that matches x_data size
          bound_x: boolean to state if x should be bounded
                   at the upper and lower bounds of x_data to avoid
                   extrapolation error of the cubic spline

        Output: none"""


        #verify that x and y are valid GEKKO variables
        if not isinstance(x,(GKVariable,GKParameter)):
            raise TypeError("First argument must be a GEKKO parameter or variable")
        if not isinstance(y,(GKVariable)):
            raise TypeError("Second argument must be a GEKKO variable")

        #verify data input types
        if not isinstance(x_data, (list,np.ndarray)):
            raise TypeError("x_data must be a python list or numpy array")
        if not isinstance(y_data, (list,np.ndarray)):
            raise TypeError("y_data must be a python list or numpy array")

        #convert data to flat numpy arrays
        x_data = np.array(x_data,dtype=float).flatten()
        y_data = np.array(y_data,dtype=float).flatten()

        #verify data inputs for same length and ordered x_data
        if np.size(x_data) != np.size(y_data):
            raise Exception('Data arrays must have the same length')
        sort_order = np.argsort(x_data)
        x_data = x_data[sort_order]
        y_data = y_data[sort_order]

        #build cspline object with unique object name
        cspline_name = 'cspline' + str(len(self._objects) + 1)
        self._objects.append(cspline_name + ' = cspline')

        #write x_data and y_data to objectname.csv
        filename = cspline_name + '.csv'
        csv_data = np.hstack(('x_data',x_data.astype(object)))
        csv_data = np.vstack((csv_data,np.hstack(('y_data',y_data.astype(object)))))
        np.savetxt(os.path.join(self._path,filename), csv_data.T, delimiter=",", fmt='%1.25s')

        #add csv file to list of extra file to send to server
        self._extra_files.append(filename)

        #Add connections between x and y with cspline object data
        self._connections.append(x.name + ' = ' + cspline_name+'.x_data')
        self._connections.append(y.name + ' = ' + cspline_name+'.y_data')

        #Bound x to x_data limits
        if bound_x is True:
            x.lower = x_data[0]
            x.upper = x_data[-1]
        return

    def delay(self,u,y,steps=1):
        """
        Build a delay with number of time steps between input (u) and output (y)
        with a time series model.

        Usage: delay(u,y,steps=1)
          u = delay input
          y = delay output
          steps = integer number of steps (default=1)
        """
        # verify that u is a valid GEKKO variable or parameter
        if isinstance(u,(GKVariable,GKParameter)):
            uin = u
        else:
            # create input variable if it is an expression
            uin = self.Var()
            self.Equation(uin==u)
        # verify that y is a valid GEKKO variable or parameter
        if isinstance(y,(GKVariable,GKParameter)):
            yin = y
        else:
            # create input variable if it is an expression
            yin = self.Var()
            self.Equation(yin==y)
        # validate steps value
        try:
            isteps = int(steps)
        except:
            raise Exception('Gekko delay steps must be an integer number')
        if (not np.isclose(isteps,steps)) or steps<0.99:
            raise Exception('Gekko delay number of steps must be a positive integer >=1')
        # create delay model in time series form
        a = np.array([[0]])
        b = np.zeros(isteps)
        b[-1] = 1.0
        b = np.reshape(b,(1,isteps,1))
        c = np.array([0])

        # create parameter dictionary
        # parameter dictionary p['a'], p['b'], p['c']
        # a (coefficients for a polynomial, na x ny)
        # b (coefficients for b polynomial, ny x (nb x nu))
        # c (coefficients for output bias, ny)
        p = {'a':a,'b':b,'c':c}

        # Build GEKKO ARX model
        self.arx(p,[yin],[uin])

        return

    def if2(self,condition,x1,x2):
        """ IF conditional with complementarity constraint switch variable.
        The traditional method for IF statements is not continuously
        differentiable and can cause a gradient-based optimizer to fail
        to converge.
        Usage: y = m.if2(condition,x1,x2)
        Inputs:
           condition: GEKKO variable, parameter, or expression
           x1 and x2: GEKKO variable, parameter, or expression
        Output: GEKKO variable y = x1 when condition<0
                               y = x2 when condition>=0
        """
        # add binary (intb) and output (y) variable
        b = self.Var(0.01,lb=0,ub=1)
        y = self.Var()
        # add equations for switching conditions
        #  b=0 when condition<0  and y=x1
        #  b=1 when condition>=0 and y=x2
        self.Equation(b==0.5+0.5*self.sign2(condition))
        self.Equation(y==(1-b)*x1+b*x2)
        return y

    def if3(self,condition,x1,x2):
        """ IF conditional with a binary switch variable.
        The traditional method for IF statements is not continuously
        differentiable and can cause a gradient-based optimizer to fail
        to converge.
        Usage: y = m.if3(condition,x1,x2)
        Inputs:
           condition: GEKKO variable, parameter, or expression
           x1 and x2: GEKKO variable, parameter, or expression
        Output: GEKKO variable y = x1 when condition<0
                               y = x2 when condition>=0
        """
        # add binary (intb) and output (y) variable
        intb = self.Var(0.01,lb=0,ub=1,integer=True)
        y = self.Var()
        # add equations for switching conditions
        #  intb=0 when condition<0  and y=x1
        #  intb=1 when condition>=0 and y=x2
        self.Equation((1-intb)*condition<=0)
        self.Equation(intb*condition>=0)
        self.Equation(y==(1-intb)*x1+intb*x2)
        # binary variables need a mixed-integer solver (APOPT or CPOPT)
        self._use_integer_solver()
        return y

    def integral(self,x):
        """ Integral of a constant, parameter, intermediate, variable, or expression.
        Usage: y = m.integral(x)
        Inputs:
           x: GEKKO variable, parameter, or expression
        Output:
           y: GEKKO variable that is the integral up to that time in the horizon
        """
        y = self.Var(0)
        # add integral equation
        self.Equation(y.dt()==x)
        return y

    def max2(self,x1,x2):
        """ Generates the maximum value with continuous first and
        second derivatives. The traditional method for max value (max) is not
        continuously differentiable and can cause a gradient-based optimizer
        to fail to converge.
        Usage: y = m.max2(x1,x2)
        Input: GEKKO variable, parameter, or expression
        Output: GEKKO variable
        """
        # verify that x1 and x2 are valid GEKKO variables or parameters
        if isinstance(x1,(GKVariable,GKParameter)):
            xin1 = x1
        else:
            # create input variable if it is an expression
            xin1 = self.Var()
            self.Equation(xin1==x1)
        if isinstance(x2,(GKVariable,GKParameter)):
            xin2 = x2
        else:
            # create input variable if it is an expression
            xin2 = self.Var()
            self.Equation(xin2==x2)
        # build max object with unique object name
        max_name = 'max2_' + str(len(self._objects) + 1)
        self._objects.append(max_name + ' = max')
        # add connections between x and max object attribute x
        self._connections.append(xin1.name + ' = ' + max_name+'.x[1]')
        self._connections.append(xin2.name + ' = ' + max_name+'.x[2]')
        # add connections between y and max object attribute y
        y = self.Var()
        self._connections.append(y.name + ' = ' + max_name+'.y')
        return y

    def max3(self,x1,x2):
        """ Generates the maximum value with a binary switch variable.
        The traditional method for max value (max) is not continuously
        differentiable and can cause a gradient-based optimizer to fail
        to converge.
        Usage: y = m.max3(x1,x2)
        Input: GEKKO variable, parameter, or expression
        Output: GEKKO variable
        """
        # add binary (intb) and output (y) variable
        intb = self.Var(0,lb=0,ub=1,integer=True)
        y = self.Var()
        # add equations for switching conditions
        #  intb=0 when x1>x2 and y=x1
        #  intb=1 when x2>x1 and y=x2
        self.Equation((1-intb)*(x2-x1) <= 0)
        self.Equation(intb*(x1-x2) <= 0)
        self.Equation(y==(1-intb)*x1+intb*x2)
        # binary variables need a mixed-integer solver (APOPT or CPOPT)
        self._use_integer_solver()
        return y

    def min2(self,x1,x2):
        """ Generates the minimum value with continuous first and
        second derivatives. The traditional method for min value (min) is not
        continuously differentiable and can cause a gradient-based optimizer
        to fail to converge.
        Usage: y = m.min2(x1,x2)
        Input: GEKKO variable, parameter, or expression
        Output: GEKKO variable
        """
        # verify that x1 and x2 are valid GEKKO variables or parameters
        if isinstance(x1,(GKVariable,GKParameter)):
            xin1 = x1
        else:
            # create input variable if it is an expression
            xin1 = self.Var()
            self.Equation(xin1==x1)
        if isinstance(x2,(GKVariable,GKParameter)):
            xin2 = x2
        else:
            # create input variable if it is an expression
            xin2 = self.Var()
            self.Equation(xin2==x2)
        # build min object with unique object name
        min_name = 'min2_' + str(len(self._objects) + 1)
        self._objects.append(min_name + ' = min')
        # add connections between x and min object attribute x
        self._connections.append(xin1.name + ' = ' + min_name+'.x[1]')
        self._connections.append(xin2.name + ' = ' + min_name+'.x[2]')
        # add connections between y and min object attribute y
        y = self.Var()
        self._connections.append(y.name + ' = ' + min_name+'.y')
        return y

    def min3(self,x1,x2):
        """ Generates the minimum value with a binary switch variable.
        The traditional method for min value (min) is not continuously
        differentiable and can cause a gradient-based optimizer to fail
        to converge.
        Usage: y = m.min3(x1,x2)
        Input: GEKKO variable, parameter, or expression
        Output: GEKKO variable
        """
        # add binary (intb) and output (y) variable
        intb = self.Var(0,lb=0,ub=1,integer=True)
        y = self.Var()
        # add equations for switching conditions
        #  intb=0 when x1<x2 and y=x1
        #  intb=1 when x2<x1 and y=x2
        self.Equation((1-intb)*(x1-x2) <= 0)
        self.Equation(intb*(x2-x1) <= 0)
        self.Equation(y==(1-intb)*x1+intb*x2)
        # binary variables need a mixed-integer solver (APOPT or CPOPT)
        self._use_integer_solver()
        return y

    def periodic(self,v):
        """ Makes the variable argument periodic by adding an equation to
        constrains v[end] = v[0]. This does not affect the default behavior of
        fixing initial conditions (v[0]).
        """

        #Verify that v is calculated (MV,SV,CV,Var)
        if not isinstance(v,(GKVariable,GKParameter)):
            raise TypeError("Variable must be calculated and dynamic (Var,SV,CV,MV)")
        if isinstance(v,(GKParameter)):
            if v.type != 'MV':
                raise TypeError("Variable must be calculated and dynamic (Var,SV,CV,MV)")

        #build periodic object with unique object name
        periodic_name = 'periodic_obj_' + str(len(self._objects) + 1)
        self._objects.append(periodic_name + ' = periodic')

        #Add connections between v and periodic object attribute x
        self._connections.append(v.name + ' = ' + periodic_name+'.x')
        return

    ## piecewise linear
    def pwl(self, x,y,x_data,y_data,bound_x=False):
        """Generate a 1d piecewise linear function with continuous derivatives
        from vectors of x and y data that link to GEKKO variables x and y with a
        constraint that y=f(x) with piecewise linear units.

        Inputs:
          x: GEKKO parameter or variable
          y: GEKKO variable
          x_data: array of x data
          y_data: array of y data that matches x_data size
          bound_x: boolean to state if x should be bounded
                   at the upper and lower bounds of x_data to avoid
                   extrapolation error of the piecewise linear region.

        Output: none"""

        #verify that x and y are valid GEKKO variables
        if not isinstance(x,(GKVariable,GKParameter)):
            raise TypeError("First argument must be a GEKKO parameter or variable")
        if not isinstance(y,(GKVariable)):
            raise TypeError("Second argument must be a GEKKO variable")

        #verify data input types
        if not isinstance(x_data, (list,np.ndarray)):
            raise TypeError("x_data must be a python list or numpy array")
        if not isinstance(y_data, (list,np.ndarray)):
            raise TypeError("y_data must be a python list or numpy array")

        #convert data to flat numpy arrays
        x_data = np.array(x_data,dtype=float).flatten()
        y_data = np.array(y_data,dtype=float).flatten()

        #verify data inputs for same length and ordered x_data
        if np.size(x_data) != np.size(y_data):
            raise Exception('Data arrays must have the same length')
        sort_order = np.argsort(x_data)
        x_data = x_data[sort_order]
        y_data = y_data[sort_order]

        #build pwl object with unique object name
        pwl_name = 'pwl' + str(len(self._objects) + 1)
        self._objects.append(pwl_name + ' = pwl')

        #write x_data and y_data to objectname.txt
        filename = pwl_name + '.txt'
        data = np.vstack((x_data,y_data))
        np.savetxt(os.path.join(self._path,filename), data.T, delimiter=",", fmt='%1.25s')

        #add txt file to list of extra file to send to server
        self._extra_files.append(filename)

        #Add connections between x and y with pwl object data
        self._connections.append(x.name + ' = ' + pwl_name+'.x')
        self._connections.append(y.name + ' = ' + pwl_name+'.y')

        #Bound x to x_data limits
        if bound_x is True:
            x.lower = x_data[0]
            x.upper = x_data[-1]
        return

    ## qobj
    def qobj(self,b,A=[],x=None,otype='min',sparse=False):
        """Create quadratic objective  = 0.5 x^T A x + c^T x
        Usage: x = m.qobj(c,Q=[2d array],otype=['min','max'],sparse=[True,False])
        Input: b = numpy 1D array or list in dense or sparse form
               A = numpy 2D array or list in dense or sparse form
               x = array of gekko variables (optional). If None on entry
                     then the array is created and returned.
               etype = ['=','<','>','>=','<='] for equality or inequality form
               sparse = True if data is in sparse form, otherwise dense
                 sparse matrices are stored in COO form with [row,col,value] with
                 starting index 1 for optional matrix A and in [row,value] for
                 vector b
               sparse matrices must have 3 columns
        Output: GEKKO variables x
        """

        #verify data input types
        if not isinstance(b, (list,np.ndarray)):
            raise TypeError("QOBJ input b must be a python list or numpy array")

        if not any(otype[0:min(3,len(otype))].lower()==t for t in ['min','max']):
            raise TypeError("otype must start with either, 'min' or 'max'")

        b = np.array(b,dtype=float)
        if sparse:
            b = b.T
            m = np.size(b,0)
            n = np.size(b,1)
            if (n!=2):
                raise Exception('The b vector must be in COO form as [row,value] with 2 rows')
        else:
            b = b.flatten()

        if (len(A)>=1):
            if not isinstance(A, (list,np.ndarray)):
                raise TypeError("QOBJ input A must be a python list or numpy array")
            A = np.array(A,dtype=float).T
            # check sizes
            if sparse:
                m = np.size(A,0)
                n = np.size(A,1)
                if (n!=3):
                    raise Exception('The A matrix must be in COO form as [row,col,value] with 3 rows')

            if sparse:
                # sparse matrix size
                r_max = np.max(A[:,0])
                c_max = np.max(A[:,1])
            else:
                # dense matrix check
                r_max = np.size(A,0)
                c_max = np.size(A,1)
                if (r_max!=c_max):
                    raise Exception('QOBJ: A matrix must have same number of rows and columns')

        if x is None:
            # create x variable array if none given
            if sparse:
                # maximum row index
                nx = int(np.max(b[:,0]))
            else:
                nx = np.size(b)
            xin = self.Array(self.Var,(nx))
        else:
            if not isinstance(x, (list,np.ndarray)):
                raise TypeError("Optional x must be a python list or numpy array of GEKKO variables or parameters")
            nx = len(x)
            if sparse:
                if (nx!=int(np.max(b[:,0]))):
                    raise TypeError("Optional x must have same dimension as sparse b")
            else:
                if nx!=np.size(b):
                    raise TypeError("Optional x must have same dimension as b")
            if len(A)>=1:
                if nx!=c_max:
                    raise TypeError("Optional x must have same dimension as A")
            for i in range(nx):
                if not isinstance(x[i],(GKVariable,GKParameter)):
                    raise TypeError("List x must be composed of GEKKO parameters or variables")
            xin = x

        #build qobj object with unique object name
        qobj_name = 'qobj' + str(len(self._objects) + 1)
        self._objects.append(qobj_name + ' = qobj')

        # write header file
        filename = qobj_name+'.txt'
        fid = open(os.path.join(self._path,filename),'w')
        if sparse:
            fid.write('sparse, ')
        else:
            fid.write('dense, ')
        if (otype[0:min(3,len(otype))].lower()=='min'):
            fid.write('minimize\n')
        else:
            fid.write('maximize\n')
        fid.write(str(int(nx)) + ' ! n = number of variables \n')
        fid.close()
        self._extra_files.append(filename)

        # write A file
        if (len(A)>=1):
            filename = qobj_name+'.a.txt'
            np.savetxt(os.path.join(self._path,filename), A, delimiter=",", fmt='%1.25s')
            self._extra_files.append(qobj_name+'.a.txt')

        # write b file
        filename = qobj_name+'.b.txt'
        np.savetxt(os.path.join(self._path,filename), b, delimiter=",", fmt='%1.25s')
        self._extra_files.append(qobj_name+'.b.txt')

        #Add connections between x and qobj object x (index 1)
        for i in range(nx):
            self._connections.append(xin[i].name + ' = ' + qobj_name+'.x['+str(i+1)+']')

        if x is None:
            return xin
        else:
            return

    def sign2(self,x):
        """ Generates the sign of an argument with MPCC. The traditional method
        for signum (sign) is not continuously differentiable and can cause
        a gradient-based optimizer to fail to converge.
        Usage: y = m.sign2(x)
        Input: GEKKO variable, parameter, or expression
        Output: GEKKO variable
        """
        # verify that x is a valid GEKKO variable or parameter
        if isinstance(x,(GKVariable,GKParameter)):
            xin = x
        else:
            # create input variable if it is an expression
            xin = self.Var()
            self.Equation(xin==x)
        # build abs object with unique object name
        sign_name = 'sign2_' + str(len(self._objects) + 1)
        self._objects.append(sign_name + ' = sign')
        # add connections between x and sign object attribute x
        self._connections.append(xin.name + ' = ' + sign_name+'.x')
        # add connections between y and sign object attribute y
        y = self.Var()
        self._connections.append(y.name + ' = ' + sign_name+'.y')
        return y

    def sign3(self,x):
        """ Generates the sign of an argument with binary switching variable.
        The traditional method for signum (sign) is not continuously differentiable
        and can cause a gradient-based optimizer to fail to converge.
        Usage: y = m.sign3(x)
        Input: GEKKO variable, parameter, or expression
        Output: GEKKO variable
        """
        # add binary (intb) and output (y) variable
        intb = self.Var(0,lb=0,ub=1,integer=True)
        y = self.Var()
        # add equations for switching conditions
        self.Equation((1-intb)*x <= 0)
        self.Equation(intb * (-x) <= 0)
        self.Equation(y+1==intb*2)
        # binary variables need a mixed-integer solver (APOPT or CPOPT)
        self._use_integer_solver()
        return y

    def sos1(self,values):
        """ Special Ordered Set (SOS), Type-1
        Chose one from a set of possible numeric values that are
        mutually exclusive options. The SOS is a combination of binary
        variables with only one that is allowed to be non-zero. The binary
        variable (bi) signals which option is selected.

        values = [y0,y1,...,yn]
        b0 + b1 + ... + bn = 1, 0<=bi<=1
        y = y0*b0 + y1*b1 + ... + yn*bn

        Usage: y = m.sos1(values)
        Input: values (possible y numeric values as a list)
        Output: y (GEKKO variable)
        """
        # convert input to list
        if not isinstance(values, list):
            try:
                values = list(values)
            except:
                raise Exception('Error: sos1 input must be a numeric list')
        # add binary variables (intb) and output (y) variable
        intb = [self.Var(0.01,lb=0,ub=1,integer=True) for i in range(len(values))]
        y = self.Var()
        # add equation for selecting only one option
        self.Equation(sum(intb)==1)
        x = self.Intermediate(sum([values[i]*intb[i] for i in range(len(values))]))
        self.Equation(y==x)
        # binary variables need a mixed-integer solver (APOPT or CPOPT)
        self._use_integer_solver()
        return y

    ## State Space
    def state_space(self,A,B,C,D=None,E=None,discrete=False,dense=False):
        """
        Build a GEKKO from SS representation.
        Give A,B,C (D,E optional) returns:
        m (GEKKO model)
        x (states)
        y (outputs)
        u (inputs)

        E dx/dt = Ax + Bu
              y = Cx + Du
        """
        #set all matricies to numpy
        A = np.array(A,dtype=float)
        B = np.array(B,dtype=float)
        C = np.array(C,dtype=float)
        if D is not None:
            D = np.array(D,dtype=float)
        if E is not None:
            E = np.array(E,dtype=float)

        # E dx/dt = A * x + B * u
        #       y = C * x + D * u
        #
        # dimensions
        # (nxn) (nx1) = (nxn)*(nx1) + (nxm)*(mx1)
        #       (px1) = (pxn)*(nx1) + (pxm)*(mx1)

        #count number of states, inputs and outputs
        n = A.shape[0]
        m = B.shape[1]
        p = C.shape[0]

        #verify that all inputs are 2D of appropriate size
        if A.shape[1] != n or B.shape[0] != n or C.shape[1] != n:
            raise Exception("Inconsistent matrix sizes.")
        if D is not None:
            if D.shape[0] != p or D.shape[1] != m:
                raise Exception("Inconsistent matrix size for D (pxm).")
        if E is not None:
            if E.shape[0] != n or E.shape[1] != n:
                raise Exception("Inconsistent matrix size for E (nxn).")

        # build lti object with unique object name
        SS_name = 'statespace' + str(len(self._objects) + 1)
        self._objects.append(SS_name + ' = lti')

        # write lti object config file objectname.txt
        filename = SS_name + '.txt'
        if dense is True:
            filedata = 'dense, '
        else:
            filedata = 'sparse, '
        if discrete is False:
            filedata += 'continuous \n'
        else:
            filedata += 'discrete \n'
        filedata += str(m) + ' !inputs \n'
        filedata += str(n) + ' !states \n'
        filedata += str(p) + ' !outputs \n'
        with open(os.path.join(self._path,filename), 'w+') as f:
            f.write(filedata)
        self._extra_files.append(filename) #add csv file to list of extra file to send to server

        if dense is True:
            #write A,B,C,[D,E] matricies to objectname.A/B/C/D/E.txt
            filename = SS_name + '.a.txt'
            np.savetxt(os.path.join(self._path,filename), A, delimiter=" ", fmt='%1.25s')
            self._extra_files.append(filename) #add csv file to list of extra file to send to server
            filename = SS_name + '.b.txt'
            np.savetxt(os.path.join(self._path,filename), B, delimiter=" ", fmt='%1.25s')
            self._extra_files.append(filename) #add csv file to list of extra file to send to server
            filename = SS_name + '.c.txt'
            np.savetxt(os.path.join(self._path,filename), C, delimiter=" ", fmt='%1.25s')
            self._extra_files.append(filename) #add csv file to list of extra file to send to server
            if D is not None:
                filename = SS_name + '.d.txt'
                np.savetxt(os.path.join(self._path,filename), D, delimiter=" ", fmt='%1.25s')
                self._extra_files.append(filename) #add csv file to list of extra file to send to server
            if E is not None:
                filename = SS_name + '.e.txt'
                np.savetxt(os.path.join(self._path,filename), E, delimiter=" ", fmt='%1.25s')
                self._extra_files.append(filename) #add csv file to list of extra file to send to server
        else: #sparse form
        # (nx1) = (nxn)*(nx1) + (nxm)*(mx1)
        # (px1) = (pxn)*(nx1) + (pxm)*(mx1)
            filename = SS_name + '.a.txt'
            sparse_matrix = []
            for j in range(n):
                for i in range(n):
                    if A[i,j] != 0:
                        sparse_matrix.append([i+1,j+1,A[i,j]])
            np.savetxt(os.path.join(self._path,filename), sparse_matrix, delimiter=" ", fmt='%1.25s')
            self._extra_files.append(filename) #add csv file to list of extra file to send to server
            filename = SS_name + '.b.txt'
            sparse_matrix = []
            for j in range(m):
                for i in range(n):
                    if B[i,j] != 0:
                        sparse_matrix.append([i+1,j+1,B[i,j]])
            np.savetxt(os.path.join(self._path,filename), sparse_matrix, delimiter=" ", fmt='%1.25s')
            self._extra_files.append(filename) #add csv file to list of extra file to send to server
            filename = SS_name + '.c.txt'
            sparse_matrix = []
            for j in range(n):
                for i in range(p):
                    if C[i,j] != 0:
                        sparse_matrix.append([i+1,j+1,C[i,j]])
            np.savetxt(os.path.join(self._path,filename), sparse_matrix, delimiter=" ", fmt='%1.25s')
            self._extra_files.append(filename) #add csv file to list of extra file to send to server
            if D is not None:
                filename = SS_name + '.d.txt'
                sparse_matrix = []
                for j in range(m):
                    for i in range(p):
                        if D[i,j] != 0:
                            sparse_matrix.append([i+1,j+1,D[i,j]])
                np.savetxt(os.path.join(self._path,filename), sparse_matrix, delimiter=" ", fmt='%1.25s')
                self._extra_files.append(filename) #add csv file to list of extra file to send to server
            if E is not None:
                filename = SS_name + '.e.txt'
                sparse_matrix = []
                for j in range(n):
                    for i in range(n):
                        if E[i,j] != 0:
                            sparse_matrix.append([i+1,j+1,E[i,j]])
                np.savetxt(os.path.join(self._path,filename), sparse_matrix, delimiter=" ", fmt='%1.25s')
                self._extra_files.append(filename) #add csv file to list of extra file to send to server

        #define arrays of states, outputs and inputs
        x = [self.SV() for i in np.arange(n)]
        y = [self.CV() for i in np.arange(p)]
        u = [self.MV() for i in np.arange(m)]

        #Add connections between u, x and y with lti object
        for i in range(n):
            self._connections.append(x[i].name + ' = ' + SS_name+'.x['+str(i+1)+']')
        for i in range(m):
            self._connections.append(u[i].name + ' = ' + SS_name+'.u['+str(i+1)+']')
        for i in range(p):
            self._connections.append(y[i].name + ' = ' + SS_name+'.y['+str(i+1)+']')

        return x,y,u

    def sum(self,x):
        """ Summation using APM object.
        Usage: y = m.sum(x)
        Input: Numpy array or List of GEKKO variables, parameters,
               constants, intermediates, or expressions
        Output: GEKKO variable
        """
        #check for numpy array
        if isinstance(x, np.ndarray):
            if len(x)<=1000:
                y = sum(x)
                if len(str(y))<15000:
                    return y
                else:
                    x = list(x)
            else:
                x = list(x)

        #verify data input types
        if not isinstance(x, list):
            raise TypeError("x must be a python list of GEKKO parameters, variables, or expressions")

        # build sum object with unique object name
        sum_name = 'sum_' + str(len(self._objects) + 1)
        self._objects.append(sum_name + ' = sum('+str(len(x))+')')

        # cycle through list
        i = 0
        for xi in x:
            i += 1
            # verify that x is a valid GEKKO variable or parameter
            if isinstance(xi,(GKVariable,GKParameter)):
                xin = xi
            elif isinstance(xi, np.ndarray):
                xin = self.Param(value=np.sum(xi))
            else:
                # create variable if it is an expression
                # can't use an intermediate because they don't create connections
                xin = self.Var()
                self.Equation(xin==xi)
            # add connections between x and sum object attribute x
            self._connections.append(xin.name + ' = ' + sum_name+'.x['+str(i)+']')

        # add connections between y and sum object attribute y
        y = self.Var()
        self._connections.append(y.name + ' = ' + sum_name+'.y')

        return y

    ## System identification of time series model
    def sysid(self,t,u,y,na=1,nb=1,nk=0,shift='calc',scale=True,diaglevel=0,pred='model',objf=100):
        '''
         Identification of linear time-invariant models

         y,p,K = sysid(t,u,y,na,nb,shift=0,pred='model',objf=1)

         Input:     t = time data
                    u = input data for the regression
                    y = output data for the regression
                    na   = number of output coefficients (default=1)
                    nb   = number of input coefficients (default=1)
                    nk   = input delay steps (default=0)
                    shift (optional) =
                       'none' (no shift)
                       'init' (initial pt),
                       'mean' (mean center)
                       'calc' (calculate c)
                    scale (optional) =
                       scale data to between zero to one unless
                         data range is already less than one
                    pred (option) =
                       'model' for output error regression form, implicit solution
                       'meas' for ARX regression form, explicit solution
                       Using 'model' favors an unbiased model prediction but
                         can require more time to compute, especially for large
                         data sets
                       Using 'meas' computes the coefficients of the time series
                         model with an explicit solution
                    objf = objective scaling factor
                       when pred='model':
                          minimize objf*(model-meas)**2 + 1e-3 * (a^2 + b^2 + c^2)
                       when pred='meas':
                          minimize (model-meas)**2
                    diaglevel = display solver output and diagnostics (0-6)

         Output:    returns
                    ypred (predicted outputs)
                    p as coefficient dictionary with keys 'a','b','c'
                    K gain matrix
        '''
        # string options to lowercase
        shift = str(shift).lower()
        pred = str(pred).lower()
        # convert to numpy arrays
        t = np.array(t,dtype=float)
        u = np.array(u,dtype=float)
        y = np.array(y,dtype=float)
        n = np.size(u,0)
        # sizes
        if u.ndim==1:
            nu = 1
            u = np.reshape(u,(n,nu))
        else:
            nu = np.size(u,1)
        if y.ndim==1:
            ny = 1
            y = np.reshape(y,(n,ny))
        else:
            ny = np.size(y,1)
        # consistency checks
        if ny<=0 or nu<=0 or np.size(t)<=0:
            raise TypeError('time (t), inputs (u), outputs (y) must contain data')
        if np.size(t)!=np.size(u,0) or np.size(t)!=np.size(y,0):
            raise TypeError('Data rows must be equal for t,u,y')
        nbk = nb+nk
        m = max(na,nbk)

        # first column is time
        dt = t[1] - t[0]

        # gain scaling
        Ks = np.ones((ny,nu))
        if scale:
            # scale data to 0-1
            y_max = np.max(y,axis=0)
            y_min = np.min(y,axis=0)
            u_max = np.max(u,axis=0)
            u_min = np.min(u,axis=0)
            # limit range >= 1
            y_range = np.empty(ny)
            u_range = np.empty(nu)
            for i in range(ny):
                y_range[i] = np.max([1.0,(y_max[i]-y_min[i])])
            for i in range(nu):
                u_range[i] = np.max([1.0,(u_max[i]-u_min[i])])
            for i in range(n):
                for j in range(nu):
                    u[i][j] = (u[i][j]-u_min[j])/u_range[j]
                for j in range(ny):
                    y[i][j] = (y[i][j]-y_min[j])/y_range[j]
            # gain scaling factor - scaled to unscaled
            for i in range(ny):
                for j in range(nu):
                    Ks[i][j] = y_range[i]/u_range[j]

        # shift options
        if shift=='init':
            u_ss = u[0].copy()
            y_ss = y[0].copy()
        elif shift=='mean':
            u_ss = np.mean(u,0)
            y_ss = np.mean(y,0)
        else:
            # all other cases
            u_ss = np.zeros(nu)
            y_ss = np.zeros(ny)

        # shift down to initial or mean values
        if shift=='init' or shift=='mean':
            for i in range(n):
                for j in range(nu):
                    u[i][j] = u[i][j] - u_ss[j]
                for j in range(ny):
                    y[i][j] = y[i][j] - y_ss[j]

        # explicit solution
        alpha = np.empty((na,ny))
        beta = np.empty((ny,nbk,nu))
        gamma = np.zeros((ny))
        ypred = np.zeros((n,ny))
        #np.warnings.filterwarnings('ignore')
        #%% Least Square fitting
        # y(k+1) = A*y(k) + B*u(k)
        for i in range(ny):
            yc = y[:,i]
            yut = tuple()
            for j in range(na):
                yut += (yc[m-j-1:n-j-1],)
            for j in range(nu):
                for k in range(nbk):
                    yut += (u[m-k-1:n-k-1,j],)
            if shift=='calc':
                # add ones for gamma calculation
                yut += (np.ones(n-m),)
            # combine input data
            yu = np.vstack(yut)
            # output data
            yk1 = yc[m:n]
            # calculate parameters
            params = np.linalg.lstsq(yu.T, yk1,rcond=1e-15)[0]
            for j in range(na):
                alpha[j,i] = params[j]
            for j in range(nu):
                for k in range(nbk):
                    beta[i][k][j] = params[na+j*(nbk)+k]
            if shift=='calc':
               gamma[i] = params[-1]
            else:
               gamma[i] = 0.0

            # Predict using prior model values
            ypred[0:m,i] = y[0:m,i]
            for j in range(m,n):
                for k in range(na):
                    ypred[j][i] += alpha[k][i] * ypred[j-1-k][i]
                for iu in range(nu):
                    for k in range(nbk):
                        ypred[j][i] += beta[i][k][iu] * u[j-1-k][iu]
                ypred[j][i] += gamma[i]

            # Predict using prior measurements
            # This makes predictions look better, but it is not a
            #   good assessment because it is just the error in one
            #   prediction step
            #ypred[0:m,i] = y[0:m,i]
            #for j in range(n-m):
            #    ypred[j+m,i] = np.dot(params.T,yu[:,j])

        K = np.zeros((ny,nu))
        for j in range(ny):
            for k in range(nu):
                sa = 0.0
                sb = 0.0
                for kk in range(na):
                    sa += alpha[kk][j]
                for kk in range(nbk):
                    sb += beta[j][kk][k]
                K[j][k] = sb / (1.0-sa)

        # Check if solver solution is required
        if (pred=='model'):
            if n>=1000:
               print("sysid recommendation: switch to pred='meas' for faster solution")
            # create new GEKKO model
            syid = GEKKO(remote=self._remote,server=self._server)
            syid.options.SOLVER = 5 # IPOPT
            #syid.open_folder()

            syid.Raw('Objects')
            syid.Raw('  sum_a[1:ny] = sum(%i)'%na)
            syid.Raw('  sum_b[1:ny][1::nu] = sum(%i)'%nbk)
            syid.Raw('End Objects')
            syid.Raw('  ')
            syid.Raw('Connections')
            syid.Raw('  a[1:na][1::ny] = sum_a[1::ny].x[1:na]')
            syid.Raw('  b[1:nb][1::nu][1:::ny] = sum_b[1:::ny][1::nu].x[1:nb]')
            syid.Raw('  sum_a[1:ny] = sum_a[1:ny].y')
            syid.Raw('  sum_b[1:ny][1::nu] = sum_b[1:ny][1::nu].y')
            syid.Raw('End Connections')
            syid.Raw('  ')
            syid.Raw('Constants')
            syid.Raw('  n = %i' %n)
            syid.Raw('  nu = %i'%nu)
            syid.Raw('  ny = %i'%ny)
            syid.Raw('  na = %i'%na)
            syid.Raw('  nb = %i'%nbk)
            syid.Raw('  m = %i'%m)
            syid.Raw('  ')
            syid.Raw('Parameters')
            syid.Raw('  a[1:na][1::ny] = 0.9 !>= 0.00001 <= 0.9999999')
            syid.Raw('  b[1:nb][1::nu][1:::ny] = 0')
            syid.Raw('  c[1:ny] = 0')
            syid.Raw('  u[1:n][1::nu]')
            syid.Raw('  y[1:m][1::ny]')
            syid.Raw('  z[1:n][1::ny]')
            syid.Raw('  Ks[1:ny][1::nu] = 1')
            syid.Raw('  ')
            syid.Raw('Variables')
            syid.Raw('  y[m+1:n][1::ny] = 0')
            syid.Raw('  sum_a[1:ny] = 0 !<= 1')
            syid.Raw('  sum_b[1:ny][1::nu] = 0')
            syid.Raw('  K[1:ny][1::nu] = 0 >=-1e8 <=1e8')
            syid.Raw('  ')
            syid.Raw('Equations')
            if pred=='model':
                # use model to predict next y (Output error)
                eqn = '  y[m+1:n][1::ny] = a[1][1::ny]*y[m:n-1][1::ny]'
            else:
                # use measurement to predict next y (ARX)
                eqn = '  y[m+1:n][1::ny] = a[1][1::ny]*z[m:n-1][1::ny]'
            for j in range(1,nu+1):
                eqn += '+b[1][%i][1::ny]*u[m:n-1][%i]'%(j,j,)
                for i in range(2,nbk+1):
                    eqn += '+b[%i][%i][1::ny]*u[m-%i:n-%i][%i]'%(i,j,i-1,i,j,)
            if pred=='model':
                # use model to predict next y (Output error)
                seqn = '+a[%i][1::ny]*y[m-%i:n-%i][1::ny]'
            else:
                # use measurement to predict next y (ARX)
                seqn = '+a[%i][1::ny]*z[m-%i:n-%i][1::ny]'
            for i in range(2,na+1):
                eqn += seqn%(i,i-1,i,)
            eqn += '+c[1::ny]'
            syid.Raw(eqn)
            syid.Raw('')
            syid.Raw('  K[1:ny][1::nu] * (1 - sum_a[1:ny]) = Ks[1:ny][1::nu] * sum_b[1:ny][1::nu]')
            syid.Raw('  minimize %e * (y[m+1:n][1::ny] - z[m+1:n][1::ny])^2'%objf)
            syid.Raw('  minimize 1e-3 * a[1:na][1::ny]^2')
            syid.Raw('  minimize 1e-3 * b[1:nb][1::nu][1:::ny]^2')
            syid.Raw('  minimize 1e-3 * c[1:ny]^2')

            syid.Raw('File *.csv')
            for j in range(1,nu+1):
                for i in range(1,n+1):
                    syid.Raw('u[%i][%i], %e'%(i,j,u[i-1][j-1]))
            for k in range(1,ny+1):
                for i in range(1,n+1):
                    syid.Raw('z[%i][%i], %e'%(i,k,y[i-1][k-1]))
            for k in range(1,ny+1):
                for i in range(1,n+1):
                    syid.Raw('y[%i][%i], %e'%(i,k,y[i-1][k-1]))
            for k in range(1,ny+1):
                for j in range(1,nu+1):
                    syid.Raw('Ks[%i][%i], %e'%(k,j,Ks[k-1][j-1]))
                    syid.Raw('K[%i][%i], %e'%(k,j,K[k-1][j-1]))
            for j in range(1,na+1):
                for k in range(1,ny+1):
                    syid.Raw('a[%i][%i], %e'%(j,k,alpha[j-1][k-1]))
            for k in range(1,ny+1):
                for j in range(1,nbk+1):
                    for kk in range(1,nu+1):
                        syid.Raw('b[%i][%i][%i], %e'%(j,kk,k,beta[k-1][j-1][kk-1]))
            for j in range(1,ny+1):
                syid.Raw('c[%i], %e'%(j,gamma[j-1]))

            syid.Raw('End File')

            syid.Raw('File overrides.dbs')
            syid.Raw(' apm.solver=3')
            syid.Raw(' apm.imode=2')
            syid.Raw(' apm.max_iter=800')
            syid.Raw(' apm.diaglevel='+str(diaglevel-1))
            for i in range(1,ny+1):
                name = ' c[' + str(i) + ']'
                if shift=='calc':
                    syid.Raw(name+'.status=1')
                else:
                    syid.Raw(name+'.status=0')
            for k in range(1,ny+1):
                for i in range(1,na+1):
                    name = ' a[' + str(i) + '][' + str(k) + ']'
                    syid.Raw(name+'.status=1')
            for k in range(1,ny+1):
                for j in range(1,nu+1):
                    for i in range(1,nbk+1):
                        name = ' b[' + str(i) + '][' + str(j) + '][' + str(k) + ']'
                        if i<=nk:
                            syid.Raw(name+'.status=0')
                        else:
                            syid.Raw(name+'.status=1')
            syid.Raw('End File')

            syid.Raw('File *.info')
            for i in range(1,ny+1):
                name = 'c[' + str(i) + ']'
                syid.Raw('FV, '+name)
            for k in range(1,ny+1):
                for i in range(1,na+1):
                    name = 'a[' + str(i) + '][' + str(k) + ']'
                    syid.Raw('FV, '+name)
            for k in range(1,ny+1):
                for j in range(1,nu+1):
                    for i in range(1,nbk+1):
                        name = 'b[' + str(i) + '][' + str(j) + '][' + str(k) + ']'
                        syid.Raw('FV, '+name)
            syid.Raw('End File')

            # solve system ID
            syid.solve(disp=(diaglevel>=1))
            # retrieve and visualize solution
            import json
            with open(syid.path+'//results.json') as f:
                sol = json.load(f)

            first_alpha = alpha.copy()
            for j in range(ny):
                for i in range(n):
                    yn = 'y['+str(i+1)+']['+str(j+1)+']'
                    ypred[i,j] = sol[yn][0]
            for j in range(1,ny+1):
                for i in range(1,na+1):
                    name = 'a['+str(i)+']['+str(j)+']'
                    alpha[i-1][j-1] = sol[name][0];
            for k in range(1,ny+1):
                for j in range(1,nu+1):
                    for i in range(1,nbk+1):
                        name = 'b['+str(i)+']['+str(j)+']['+str(k)+']'
                        beta[k-1][i-1][j-1] = sol[name][0]
            for i in range(1,ny+1):
                name = 'c['+str(i)+']'
                gamma[i-1] = sol[name][0]
            for j in range(1,ny+1):
                for i in range(1,nu+1):
                    name = 'k['+str(j)+']['+str(i)+']'
                    K[j-1][i-1] = sol[name][0];

            # A simultaneous fit may hide a diverging recurrence in tiny
            # per-row errors. Keep genuinely unstable fits that reproduce
            # their trajectory. Recover only an output whose independent
            # replay is worse and for which a stable starting fit exists.
            if not self._remote and na > 0 and objf > 0:
                for j in range(ny):
                    a0 = first_alpha[:,j]
                    if (np.max(np.abs(np.roots(np.r_[1., -alpha[:,j]]))) <= 1 or
                            np.max(np.abs(np.roots(np.r_[1., -a0]))) >= 1):
                        continue
                    err = _arx_replay_error(alpha[:,j], beta[j], gamma[j], y[:,j], u)
                    fitted = np.linalg.norm(ypred[m:,j]-y[m:,j])
                    if err <= fitted + 1e-6*max(1., np.linalg.norm(y[m:,j])):
                        continue
                    trial, b, c = _arx_refit_inputs(a0, beta[j], y[:,j], u, nk, shift=='calc', objf)
                    if np.linalg.norm(trial[m:]-y[m:,j]) < err:
                        alpha[:,j], beta[j], gamma[j], ypred[:,j] = a0, b, c, trial

        if shift=='init' or shift=='mean':
            for i in range(ny):
                gamma[i] = y_ss[i]
                for j in range(na):
                    gamma[i] = gamma[i] - y_ss[i] * alpha[j,i]
                for j in range(nu):
                    for k in range(nbk):
                        gamma[i] = gamma[i] - u_ss[j] * beta[i][k][j]

        # add steady state to output
        for i in range(n):
            for j in range(ny):
                ypred[i,j] = ypred[i,j] + y_ss[j]

        if scale:
            # scaled form with:
            #    ys = (y-ym)/yr (yr=y_range, ym=y_min)
            #    us = (u-um)/ur (ur=u_range, um=u_min)
            # Fit with scaled variables
            #    ys[k+1] = a * ys[k] + b * us[k] + c
            # Un-scale parameters
            #    (y[k+1]-ym)/yr = a*(y[k]-ym)/yr + b*(u[k]-um)/ur + c
            # Multiply by yr
            #    (y[k+1]-ym) = a*(y[k]-ym) + b*(u[k]-um)*yr/ur + yr*c
            for i in range(ny):
                gamma[i] = gamma[i] * y_range[i] # c' = c*yr
                for j in range(nbk):
                    for k in range(nu):
                        # b' = b*yr/ur
                        beta[i,j,k] = beta[i,j,k] * y_range[i]/u_range[k]
            # Move constants to end
            #    (y[k+1] = a * y[k] + (b*yr/ur) * u[k]) + (ym-a*ym-b'*um+c')
            for i in range(ny):
                bsum = 0
                for j in range(nu):
                    bsum += np.sum(beta[i,:,j])*u_min[j]
                gamma[i] = gamma[i] + y_min[i]*(1-np.sum(alpha[:,i])) - bsum
            # un-scale ypred
            for i in range(n):
                for j in range(ny):
                    ypred[i,j] = ypred[i,j]*y_range[j]+y_min[j]

        # steady state gains in the units of u and y
        for j in range(ny):
            for k in range(nu):
                K[j][k] = np.sum(beta[j,:,k]) / (1.0-np.sum(alpha[:,j]))

        # create parameter dictionary
        p = {'a': alpha, 'b': beta, 'c': gamma}

        if (diaglevel>=1):
            print('---Final---')
            print('Gain')
            print(K)
            print('alpha')
            print(alpha)
            print('beta')
            print(beta)
            print('gamma')
            print(gamma)

        # predictions, parameters, gain matrix
        return ypred,p,K

    def vsum(self,x):
        """ Summation of variable in the data or time direction. This is
        similar to an integral but only does the summation of all points,
        not the integral area that considers time intervals.
        """

        #Verify that x is Gekko Param or Var
        if not isinstance(x,(GKVariable,GKParameter)):
            raise TypeError("Variable must be a Gekko Param or Var")

        #build vsum object with unique object name
        vsum_name = 'vsum_obj_' + str(len(self._objects) + 1)
        self._objects.append(vsum_name + ' = vsum')

        #Add connections between x and vsum object attribute x
        self._connections.append(x.name + ' = ' + vsum_name+'.x')
        y = self.Var() # output
        self._connections.append(y.name + ' = ' + vsum_name+'.y')
        return y

    #%% Add array functionality to all types
    def Array(self,f,dim,**args):
        x = np.ndarray(dim,dtype=object)
        for i in np.nditer(x, flags=["refs_ok"],op_flags=['readwrite']):
            i[...] = f(**args)
        return x
    """
    #gives an array in a list instead of numpy ndarray
    def Arraylist(sizes, f):
        if (len(sizes) == 1):
            return [f()] * sizes[0]
        else:
            return [init(sizes[1:], f) for i in xrange(sizes[0])]
    """

    #%% Import functions from other scripts
    from .gk_debug import gk_logic_tree, verify_input_options, like, name_check
    from .gk_write_files import _write_solver_options, _generate_dbs_file, _write_info, _write_csv, _build_model
    from .gk_post_solve import load_JSON, load_results
    from .gk_solver_extension import solver_extension, solve_with_converter, is_eopt
    from .gk_solver_extension_amplpy import solver_extension_amplpy, create_amplpy_object, generate_ampl_file
    from .gk_solver_extension_pyomo import solver_extension_pyomo, create_pyomo_object


    #%% Get a solution
    def _rust_observations(self, previous):
        """Separate regression observations from the fitted CV outputs."""
        observed = {}
        for p in self._variables:
            if p.type != 'CV' or p.FSTATUS != 1 or p.MEAS is not None or getattr(p,'_override_csv',None):
                continue
            key = (id(p),p.name)
            v = p.value
            if v.change is True:
                a = np.asarray(v.value)
                if a.ndim==1 and a.size and a.dtype.kind in 'fiu' and np.isfinite(a).all():
                    observed[key] = a.copy()
            elif previous and key in previous[3]:
                a = previous[3][key].copy()
                if isinstance(v.change,list):
                    a = a.astype(float)
                    a[v.change] = np.asarray(v.value)[v.change]
                observed[key] = a
        return observed

    def _rust_write_inputs(self, write_model, observed=None):
        """Supply plain inputs when the engine has no matching dynamic restart."""
        import numpy as np
        mode = self.options.IMODE
        previous = self.__dict__.get('_rust_input_layout')
        if mode > 3:
            size = len(self.time)
        elif mode == 2:
            sizes = [np.size(p.value.value) for p in self._variables+self._parameters
                     if p.value.change is not False and np.size(p.value.value)>1]
            size = sizes[0] if sizes else previous[2]
        else:
            size = 1
        staged = []
        for p in self._parameters:
            v = p.value
            # Generated models omit list-valued inputs on repeat solves.
            # Reuse a uniform fixed FV even after STATUS was turned off.
            fixed = (p.type == 'FV' and not p.STATUS
                     and (not p.FSTATUS or mode in (1,3))
                     and (mode == 2 or (not self._connections and (write_model or not p.name.startswith('int_'))))
                     and not getattr(p,'_override_csv',None)
                     and (p.MEAS is None or write_model))
            if ((p.type is not None and not fixed) or (not write_model and v.change is True)
                    or not isinstance(v.value,(list,np.ndarray))):
                continue
            # There is no changed CSV column for a new measurement alone.
            # Keep the caller's VALUE and change marker intact on failure.
            # A new VALUE takes precedence. Measurements often are NumPy scalars.
            # Any positive FSTATUS uses the full measurement in a steady model.
            if (fixed and write_model and v.change is False and p.FSTATUS is not None and 0 < p.FSTATUS <= 1
                    and isinstance(p.MEAS,(float,int,np.floating,np.integer))
                    and np.isfinite(p.MEAS)):
                staged.append((v,v.value,v.change,p.MEAS if type(p.MEAS) in (float,int) else float(p.MEAS)))
                continue
            # A previous steady FV result is normally one Python scalar.
            # Avoid allocating a NumPy array and reducing a singleton.
            if (write_model and fixed and isinstance(v.value,list) and len(v.value)==1
                    and type(v.value[0]) in (float,int)):
                staged.append((v,v.value,v.change,v.value[0]))
                continue
            values = np.asarray(v.value).reshape(-1)
            if not values.size or values.dtype.kind not in 'fiu':
                continue
            if fixed and not np.all(values == values[0]):
                continue
            if write_model and v.change is True and values.size > 1:
                continue
            if values.size!=size:
                if not np.all(values==values[0]):
                    raise ValueError('Supply a new profile for '+p.name+' after the horizon change')
                values = np.full(size,values[0])
            staged.append((v,v.value,v.change,values))
        if observed:
            for p in self._variables:
                a = observed.get((id(p),p.name))
                if a is not None and p.value.change is not True:
                    if (len(a)!=size and mode==2 and not any(
                            q.type in ('FV','MV') and q.STATUS for q in self._parameters)):
                        # A prediction has nothing to fit. Leave out the
                        # measurements of the earlier data set.
                        continue
                    if len(a)!=size:
                        raise ValueError('Supply new measurements for '+p.name+' after the horizon change')
                    staged.append((p.value,p.value.value,p.value.change,a))
        try:
            for v,_,_,values in staged:
                if write_model:
                    v.value = values if type(values) in (float,int) else values[0].item()
                else:
                    v.value = values
                    v.change = True
            return self._build_model() if write_model else self._write_csv()
        finally:
            for v,old,flag,_ in staged:
                v.value = old
                v.change = flag

    def _rust_estimator_key(self):
        """Identify the same generated estimator across clear_data()."""
        if (self._model == 'provided' or self._csv_status == 'provided'
                or self._connections or self._objects or self.time is None or self.options.IMODE != 5 or self._apm_solver() not in (1,2,3)
                or not any(p.type == 'FV' for p in self._parameters)):
            return None
        return (id(self), self._path, self._model_name, self._apm_solver(),
                self.options.CYCLECOUNT, self.options.NODES, tuple(self.time),
                tuple((id(p),p.name,p.type) for p in self._parameters+self._variables),
                tuple(map(str,self._equations)),tuple(self._inter_equations),
                tuple(map(str,self._objectives)))

    def _rust_fv_memory(self):
        # Only keep measured FV inputs. Neither estimates nor state and
        # measurement trajectories should survive a clear_data() cold start.
        import math, os, re
        try:
            key = self._rust_estimator_key()
            prior = self.__dict__.pop('_rust_last_estimator',None)
            if key is None or prior is None or prior[0] != key:
                return None
            path, stamp = prior[1:]
            stat = path.stat()
            if (path.is_symlink() or (stat.st_dev,stat.st_ino,stat.st_size,stat.st_mtime_ns,stat.st_ctime_ns) != stamp
                    or stat.st_size > 16777216):
                return None
            names = {p.name for p in self._parameters if p.type == 'FV'
                     and re.fullmatch('[a-z][a-z0-9_]*',p.name)}
            held = {}
            with path.open() as stream:
                opened = os.fstat(stream.fileno())
                if (opened.st_dev,opened.st_ino,opened.st_size,opened.st_mtime_ns,opened.st_ctime_ns) != stamp:
                    return None
                if not stream.readline().startswith('opt-v3 5 '+str(key[5])+' '):
                    return None
                grid = stream.readline().split()
                if grid != ['grid',str(key[5]),str(len(key[6])-1),str(key[4])]:
                    return None
                for line in stream:
                    if not line.startswith('s '):
                        break
                    if line.startswith('s measp:'):
                        name,value = line[8:].split()
                        if name in names:
                            if name in held or not math.isfinite(float(value)):
                                return None
                            held[name] = float(value)
                final = os.fstat(stream.fileno())
                if (final.st_dev,final.st_ino,final.st_size,final.st_mtime_ns,final.st_ctime_ns) != stamp:
                    return None
            return (key,held) if held else None
        except (OSError,TypeError,ValueError):
            return None

    def _rust_apply_fvs(self, memory):
        import csv
        from pathlib import Path
        if (self.options.COLDSTART != 1 or memory[0] != self._rust_estimator_key()
                or self.options.CSV_READ != 2):
            return
        root = Path(self._path)
        dbs = root/'measurements.dbs'
        data = root/(self._model_name+'.csv')
        model = root/(self._model_name+'.apm')
        if (any(p.is_symlink() or not p.is_file() for p in (data,dbs,model))
                or any(root.glob('*_opt.t0')) or self._connections):
            return
        with data.open() as stream:
            columns = {name.strip().lower() for name in next(csv.reader(stream),[])}
        declared = {line.split('>=',1)[0].split('<=',1)[0].strip() for line in model.read_text().splitlines()}
        options = {line.split('=',1)[0].strip().lower() for line in dbs.read_text().splitlines()}
        extra = []
        for p in self._parameters:
            name = p.name
            if (name in memory[1] and name in declared and name not in columns
                    and name+'.meas' not in options and p.FSTATUS in (None,1)):
                extra.append(name+'.MEAS = '+str(memory[1][name])+'\n')
        if extra:
            with dbs.open('a') as stream:
                stream.writelines(extra)

    def _rust_steady_start(self):
        """One-use proof for switching a plain steady ODE to simulation."""
        import math, re
        from pathlib import Path
        try:
            if (self._model == 'provided' or self._csv_status == 'provided'
                    or self.options.CYCLECOUNT != 1 or self.options.COLDSTART != 0
                    or self.options.SOLVER_EXTENSION or self.solver_options
                    or not 0 < len(self._variables) <= 128 or len(self._parameters)>128
                    or any(v.type or v.name.startswith('int_') for v in self._variables+self._parameters)):
                return None
            root = Path(self._path)
            source = (root/(self._model_name+'.apm')).read_text()
            if '$' not in source or len(source)>262144:
                return None
            # Preserve all model structure except scalar initial guesses.
            lines = source.splitlines()
            for section, items in [('Variables',self._variables),('Parameters',self._parameters)]:
                if not items:
                    continue
                at = lines.index(section)+1
                if lines.index('End '+section) != at+len(items):
                    return None
                for i,v in enumerate(items,at):
                    name,eq,value = lines[i].strip().partition('=')
                    if (name.strip()!=v.name or not re.fullmatch('[a-z][a-z0-9_]{0,30}',v.name)
                            or (eq and (self.options.IMODE==4 or not math.isfinite(float(value))))):
                        return None
                    lines[i] = v.name
            vals = {}
            for v in self._variables+self._parameters:
                if v.name in vals:
                    return None
                vals[v.name] = float(v.value[0])
            if not all(math.isfinite(x) for x in vals.values()):
                return None
            if any(len(v.value)!=1 or v.value.change for v in self._variables):
                return None
            if self.options.IMODE == 4:
                # Validate the staged data as well as the in-memory input.
                # Do not transfer steady state to an unrelated CSV profile.
                profiles = {'time': self.time}
                profiles.update((v.name, [v.value[0]]*len(self.time) if len(v.value)==1
                                 else v.value) for v in self._parameters)
                if len(profiles) != 1+len(self._parameters) or any(
                        len(v) != len(self.time) for v in profiles.values()):
                    return None
                with (root/(self._model_name+'.csv')).open() as f:
                    names = f.readline().strip().split(',')
                    if len(names)!=len(profiles) or set(names)!=set(profiles):
                        return None
                    for k in range(len(self.time)):
                        row = f.readline().strip().split(',')
                        if len(row)!=len(names) or any(float(v)!=float(profiles[n][k])
                                                       for n,v in zip(names,row)):
                            return None
                    if f.read(1):
                        return None
            restart = (root/'rto.t0').read_bytes()
            check = dict(vals)
            for row in restart.decode().splitlines()[1:]:
                val,name,*flags = row.split()
                if not name.startswith('ss.') or not math.isclose(check.pop(name[3:]),float(val),rel_tol=6e-9):
                    return None
            if check:
                return None
            initial = ';'.join(v.name+'='+repr(vals[v.name]) for v in self._variables)
            return id(self),self._path,self._model_name,self._apm_solver(),lines,restart,vals,initial
        except (AttributeError, KeyError, IndexError, ValueError, OSError, TypeError, OverflowError):
            return None

    def _local_exe(self):
        """Path of the APMonitor executable for this platform. It runs all solvers."""
        folder = os.path.join(os.path.dirname(os.path.realpath(__file__)),'bin')
        if sys.platform in ('win32','win64'): # Windows 64 bit
            name = 'apm_rust.exe'
        elif sys.platform=='darwin': # MacOS (Intel and Apple silicon)
            name = 'apm_rust_mac'
        elif sys.platform in ('linux','linux2'): # Linux
            machine = os.uname()[4]
            if machine.startswith(('aarch64','arm64')): # ARM64 / AARCH64 processor
                name = 'apm_rust_aarch64'
            elif machine.startswith(('arm','aarch')): # ARM / AARCH processor 32-bit
                name = 'apm_rust_arm'
            else: # Other Linux, and Windows Subsystem for Linux (WSL)
                name = 'apm_rust'
        else:
            raise Exception('Platform '+sys.platform+' not supported for local solve, set remote=True')
        return os.path.join(folder,name)

    def _equation_error(self):
        # Python evaluates a comparison of two numbers before Equation
        # sees it. Report the malformed equation before starting a solver.
        for index, equation in enumerate(self._equations, 1):
            if str(equation) in ('False', 'True'):
                return ('@error: Equation Definition\nEquation %d evaluated to %s. '
                        'Use a GEKKO expression on at least one side of the comparison.'
                        % (index, equation))
        return None

    def solve(self,disp=True,debug=1,GUI=False,**kwargs):
        """Solve the optimization problem.

        This function has these substeps:
        -Validates the model and write .apm file (if .apm not supplied)
        -Validate and write .csv file (if none provided)
        -Write options to dbs file
        -Solve the problem using the apm commandline interface.
        -Load results into python variables.
        """
        cleared_fvs = self.__dict__.pop('_rust_cleared_fvs',None)
        self.__dict__.pop('_rust_last_estimator',None)
        prior_steady = self.__dict__.pop('_rust_prior_steady',None)
        cleared_cycle = self.__dict__.pop('_rust_cleared_cycle', None)
        self.__dict__.pop('_rust_last_simulation', None)
        if 'remote' in kwargs:
            raise TypeError('"remote" argument has been moved to model initialization (GEKKO(remote=True))')
        
        self.model_class = None
        self.solver_engine = None
        # Check for integer variables or parameters.      
        has_integer = any(
            getattr(v, 'integer', False)
            for v in (self._variables + self._parameters)
        )
        extension = self.options.SOLVER_EXTENSION
        if (not extension or str(extension).upper() == 'GEKKO') and (
                (self.options.SOLVER == 4 and not isinstance(self.options.SOLVER, bool))
                or str(self.options.SOLVER).upper() == 'EOPT'):
            # EOPT is the engine for embedded systems. It solves in this process.
            self.options.SOLVER = 4
            self.options.SOLVER_EXTENSION = 'EOPT'
            try:
                return self.solve(disp=disp,debug=debug,GUI=GUI,**kwargs)
            finally:
                self.options.SOLVER_EXTENSION = extension
        # One local executable runs every solver. GEKKO_APM_EXE selects
        # another executable.
        local_rust = (not self._remote and not extension
                      and not os.environ.get('GEKKO_APM_EXE'))
        if has_integer and not GEKKO.is_eopt(extension):
            # APOPT and CPOPT enforce integer variables
            solver = self._apm_solver()
            supports_mip = solver in (1, 4)
            steady_bpopt = (not self._remote and not extension and self.options.IMODE == 3
                            and solver == 2)
            if steady_bpopt and local_rust:
                supports_mip = os.environ.get('APM_BPOPT_MINLP') != '0'
            # Mode 2 may fix binary switches before the continuous solve.
            # Most general integer models remain unsupported in this mode.
            if (local_rust and not extension and self.options.IMODE == 2
                    and solver == 2):
                if disp:
                    print('Rust BPOPT mode 2 supports limited binary switch models. '
                          'Check the solver output for integer verification.')
            elif (local_rust and not extension and self.options.IMODE == 6
                  and solver == 2
                  and any(p.name.lower().startswith('int_') for p in self._parameters)
                  and os.environ.get('APM_BPOPT_CONTROL') == '1' and os.environ.get('APM_MV_MINLP','1') == '1'):
                if disp:
                    print('Experimental BPOPT integer control requires a verified feasible '
                          'incumbent. Unsupported models can be refused.')
            elif steady_bpopt and os.environ.get('GEKKO_APM_EXE'):
                print('Check integer enforcement in the BPOPT executable selected by GEKKO_APM_EXE.')
            elif steady_bpopt and local_rust and not supports_mip:
                print('WARNING: APM_BPOPT_MINLP=0. Integer constraints will be relaxed.')
            elif not supports_mip:
                print("WARNING: Integer variables detected, but the selected solver "
                      f"(SOLVER={self.options.SOLVER})\n"
                      "         does not support mixed-integer optimization.\n"
                      "         Integer constraints will be relaxed.\n"
                      "         Use SOLVER=1 (APOPT) or SOLVER=3 (CPOPT) for integer enforcement.")

        # allow solver options to be submitted as dictionary
        if isinstance(self.solver_options, dict):
            options = []
            for option in self.solver_options.keys():
                options.append("%s %s" % (option, self.solver_options[option]))
            self.solver_options = options

        solver_extension_option = self.options.SOLVER_EXTENSION
        if solver_extension_option and not (isinstance(solver_extension_option, str) and solver_extension_option.upper() == "GEKKO"):
            # solve using solver extension
            self.solver_extension(disp=disp, debug=debug)
            return

        # else solve normally
        if isinstance(self.options.SOLVER, float):
            self.options.SOLVER = int(self.options.SOLVER)
        if isinstance(self.options.SOLVER, str):
            # allow solver to be specified by string
            available_solvers = ["ALL", "APOPT", "BPOPT", "CPOPT", "EOPT", "IPOPT"]
            if self.options.SOLVER.upper() in ("MINOS", "SNOPT"):
                raise ValueError('Retired solver. Select APOPT=1, BPOPT=2, CPOPT=3, EOPT=4 or IPOPT=5.')
            try:
                self.options.SOLVER = available_solvers.index(self.options.SOLVER.upper())
            except:
                raise ValueError("Solver `%s` not found. If you are trying to use solver extension make sure you set m.options.SOLVER_EXTENSION = True." % self.options.SOLVER)

        if self.options.SOLVER in (6, 7, 8):
            raise ValueError('Retired solver. Select APOPT=1, BPOPT=2, CPOPT=3, EOPT=4 or IPOPT=5.')
        if self.options.SOLVER not in (0, 1, 2, 3, 5):
            raise ValueError("Solver `%s` not found. Select APOPT=1, BPOPT=2, CPOPT=3, EOPT=4 or IPOPT=5 (0 tries all available solvers)." % self.options.SOLVER)
        if self._apm_solver() == 4 and self._remote:
            raise ValueError('CPOPT (SOLVER=3) requires GEKKO(remote=False). IPOPT is SOLVER=5 in Gekko 2.0.0 and newer.')

        timing = False
        if timing == True:
            import time

        if timing == True:
            t = time.time()
        # Build the model
        previous_layout = self.__dict__.get('_rust_input_layout')
        eligible = (self._model != 'provided'
                   and self._csv_status != 'provided'
                   and (self.options.CSV_READ == 2 or self.options.IMODE in (1,3))
                   and not self._remote and not extension and not os.environ.get('GEKKO_APM_EXE')
                   and (self._apm_solver() == 4 or local_rust and self._apm_solver() in (1,2,3))
                   and self.options.IMODE in range(1,10))
        # MEAS is a DBS input independent of the numeric CSV read mode.
        # A simultaneous value edit makes the CSV writer consume it even
        # when the solver will ignore the CSV. Keep file staging separate.
        control_edits = (self.options.IMODE == 6 and not self._remote and not extension
                         and self._model != 'provided' and self._csv_status != 'provided'
                         and not os.environ.get('GEKKO_APM_EXE')
                         and self.options.CSV_READ in (0, 1, 2)
                         and (self._apm_solver() == 4 or local_rust and self._apm_solver() in (1, 2, 3)))
        if control_edits:
            self.options.APPSTATUS = (True, 0)
            self.options.SOLVESTATUS = (True, 0)
            # Validate before the CSV writer consumes a measurement. None
            # is an omitted observation. An active nonfinite value is invalid.
            for item in self._parameters:
                if (item.type == 'MV' and item.FSTATUS is not None and 0 < item.FSTATUS <= 1
                        and isinstance(item.MEAS, (float, np.floating)) and not np.isfinite(item.MEAS)):
                    raise ValueError('Nonfinite measurement for ' + item.name)
        restage = (eligible and previous_layout and previous_layout[1] == (id(self),self._path,self._model_name))
        observed = self._rust_observations(previous_layout if restage else None) if (
            eligible and self.options.IMODE==2) else {}
        if eligible and not previous_layout and self.options.IMODE != 2:
            self.__dict__['_rust_input_layout'] = (self.options.IMODE,
                                                    (id(self),self._path,self._model_name),1,{},
                                                    (len(self._variables),len(self._parameters)))
        if self._model != 'provided':
            if restage:
                self.options.APPSTATUS = (True, 0)
                self.options.SOLVESTATUS = (True, 0)
            if restage and self.options.IMODE in (1,3):
                self._rust_write_inputs(True)
            else:
                self._build_model()
        if timing == True:
            print('build model', time.time() - t)


        if timing == True:
            t = time.time()
        # The CSV writer consumes change markers before the local driver
        # can refuse an unsupported solve. Preserve partial edits as well.
        retry_edits = []
        def restore_control_edits():
            # A failed control solve must not consume a pending input,
            # even with measurement feedback off or on a process timeout.
            if control_edits:
                for item, value, flag, measurement in retry_edits:
                    if measurement is not None and getattr(item, 'MEAS', None) is None:
                        item.__dict__['MEAS'] = measurement
                    if value.change is False:
                        value.change = flag

        if self._csv_status != 'provided':
            if not self._remote:
                for item in self._parameters + self._variables:
                    value = item.value
                    flag = value.change
                    if flag is not False:
                        # The writer also consumes MEAS on changed CSV columns.
                        saved = flag[:] if isinstance(flag, list) else flag
                        retry_edits.append((item, value, saved, getattr(item, 'MEAS', None)))
            # _write_csv clears change flags before the solver can refuse a
            # run. Keep new measured data pending until load_results commits
            # the successful outputs, including retries after budget errors.
            pending = [p.value for p in self._variables
                       if (id(p),p.name) in observed and p.value.change is True] if observed else []
            try:
                if restage and (self.options.IMODE == 2 or
                                (self.options.IMODE >= 4 and previous_layout[0] in (1,3))):
                    self._rust_write_inputs(False, observed)
                else:
                    self._write_csv()
            except Exception:
                restore_control_edits()
                raise
            finally:
                for v in pending:
                    v.change = True
        if timing == True:
            print('build csv', time.time() - t)

        if timing == True:
            t = time.time()
        # The CSV marker identifies the measured row but carries no value.
        # Keep its numeric MV observation available to the DBS writer once.
        marked_mvs = []
        if control_edits:
            for item, value, flag, measurement in retry_edits:
                if (item.type == 'MV' and measurement is not None and item.MEAS is None
                        and item.FSTATUS is not None and 0 < item.FSTATUS <= 1
                        and isinstance(measurement, (int, float, np.integer, np.floating))
                        and np.isfinite(measurement)):
                    marked_mvs.append((item, value, flag, measurement))

        for item, _, _, measurement in marked_mvs:
            item.__dict__['MEAS'] = measurement
        try:
            self._generate_dbs_file()
        except Exception:
            restore_control_edits()
            raise
        for item, _, _, _ in marked_mvs:
            item.__dict__['MEAS'] = None
        if timing == True:
            print('build dbs', time.time() - t)

        if timing == True:
            t = time.time()
        def clear_local_result(rust_apm):
            if rust_apm:
                # A refusal or timeout may leave no new options.json.
                self.options.APPSTATUS = (True, 0)
                self.options.SOLVESTATUS = (True, 0)
            # a run that is refused, crashes or is stopped writes nothing:
            # remove the previous solve's answer files first so they cannot be
            # read back as this solve's result
            for _f in ('options.json', 'results.json', 'results.csv',
                       'results_all.json', 'results_all.csv', 'apm_lam.txt'):
                try:
                    os.remove(os.path.join(self._path, _f))
                except FileNotFoundError:
                    pass

        try:
            self._write_solver_options()
        except TypeError:
            # BPOPT rejects option files during staging, before process launch.
            # A preceding solve must not look successful after this failure.
            restore_control_edits()
            if local_rust and self._apm_solver() == 2:
                clear_local_result(True)
            raise
        if timing == True:
            print('build solver options', time.time() - t)

        if timing == True:
            t = time.time()
        # The default writer only emits .info for cycle zero. If the
        # generated steady model grew, classify new FVs before loading
        # options.json. Leave the solver's actual cycle count untouched.
        if (restage and self.options.IMODE in (1,3) and self.options.CYCLECOUNT >= 1
                and previous_layout[4] != (len(self._variables),len(self._parameters))):
            with open(os.path.join(self._path,self._model_name+'.info'), 'w') as info:
                for item in self._variables+self._parameters:
                    if item.type is not None:
                        info.write(item.type+', '+item.name+'\n')
        else:
            self._write_info()
        if timing == True:
            print('write info', time.time() - t)

        if debug >= 3:
            self.name_check()

        if self._remote == False: # local_solve
            if timing == True:
                t = time.time()

            # initialize printing
            outs = ''
            record_error = False
            apm_error = ''
            sselect = False

            # Calls apmonitor through the command line
            dirname = os.path.dirname(os.path.realpath(__file__))
            penv = {"PATH" : self._path }
            if sys.platform in ('win32','win64') and not ipython:
                sselect = True  # set shell=False for IPython
            # GEKKO_APM_EXE selects any other executable for every solver.
            bundled_rust = rust_only = not os.environ.get('GEKKO_APM_EXE')
            rust_apm = True
            clear_local_result(rust_apm)
            message = self._equation_error()
            if message:
                restore_control_edits()
                if disp:
                    print(message)
                if debug >= 1:
                    raise ValueError(message)
                return
            if bundled_rust:
                apm_exe = self._local_exe()
                if not os.path.isfile(apm_exe):
                    raise FileNotFoundError('The local solver executable was not found: ' + apm_exe
                                            + '. Reinstall gekko or use GEKKO(remote=True).')
            if self._apm_solver() == 4:
                # Each solve recompiles the model. Never reuse a previous type
                # or derivative data after a change to a parameter or equation.
                penv['CPOPT_APM_SOLUTION_FILE'] = '1'
                penv['APM_GEKKO_STORE'] = '1'
                report = os.path.join(self._path, 'cpopt_solution.json')
                if os.path.isfile(report):
                    os.remove(report)
            # A bundled Rust executable needs the same options.json and
            # stale-result handling as an explicit GEKKO_APM_EXE override.
            if rust_apm:
                apm_exe = os.environ.get('GEKKO_APM_EXE') or apm_exe
                # the Rust apm renders options.json for GEKKO's measurements.dbs /
                # model-CSV staging only on this opt-in
                penv['APM_GEKKO_STORE'] = '1'
                # the engine switches of that build (CPOPT_*, APM_*) reach it only
                # through this minimal environment, so they are forwarded here
                for _k, _v in os.environ.items():
                    if _k.upper().startswith(('CPOPT_', 'APM_')):
                        penv[_k] = _v
                # Use the requested backend for local Rust-only solves.
                # Keep explicit environment choices and installed routes.
                # CPOPT can optimize active continuous FVs in a single steady
                # data row. The CLI checks model structure before dispatch.
                if rust_only and self._apm_solver() == 4 and self.options.IMODE == 3:
                    penv.setdefault('APM_SHARED_OPT', '1')
                if rust_only and self._apm_solver() in (0, 1, 2, 3):
                    if self._apm_solver() in (0, 3):
                        penv.setdefault('APM_SHARED_IPOPT', '1')
                    for key in ('SIM', 'OPT', 'IVP', 'DAE'):
                        penv.setdefault('APM_SHARED_' + key, '1')
                if cleared_fvs and rust_only and self.options.IMODE == 5:
                    self._rust_apply_fvs(cleared_fvs)
                penv.pop('APM_GEKKO_SS_START',None)
                penv.pop('APM_GEKKO_CLEAR_CYCLE', None)
                if cleared_cycle and rust_only and self.options.IMODE == 4:
                    penv['APM_GEKKO_CLEAR_CYCLE'] = 'invalid'
                if (cleared_cycle and rust_only and self.options.IMODE == 4
                        and self._model != 'provided' and self._csv_status != 'provided'
                        and cleared_cycle == (id(self), self._path, self._model_name,
                                              self._apm_solver(), self.options.CYCLECOUNT)):
                    penv['APM_GEKKO_CLEAR_CYCLE'] = str(self.options.CYCLECOUNT)
                if (prior_steady and rust_only and self.options.IMODE==4
                        and prior_steady==self._rust_steady_start()):
                    penv['APM_GEKKO_SS_START'] = prior_steady[-1]
            def runnable(exe):
                # pip and git can drop the permission to execute on Linux and MacOS
                if not sys.platform.startswith('win') and os.path.isfile(exe) and not os.access(exe, os.X_OK):
                    try:
                        os.chmod(exe, os.stat(exe).st_mode | 0o111)
                    except OSError:
                        pass
                return exe
            runnable(apm_exe)
            app = subprocess.Popen([apm_exe, self._model_name], stdout=subprocess.PIPE, \
                                   stderr=subprocess.PIPE, cwd = self._path, bufsize=4096, \
                                   env = penv, universal_newlines=True, shell=sselect)

            if debug<=1:
                if ver == 2:  # Python 2 doesn't have timeout
                    outs, errs = app.communicate()
                else:  # Python 3+
                    # limit max time to 1e6
                    max_time = min(1e6,self.options.max_time)
                    try:
                        outs, errs = app.communicate(timeout=max_time)
                    except subprocess.TimeoutExpired:
                        _kill_process_tree(app)
                        outs, errs = app.communicate()
                        restore_control_edits()
                        raise Exception('Time Limit Exceeded: ' + str(max_time))
                if '@error' in outs:
                    i = outs.find('@error')
                    apm_error = outs[i:]
                    record_error = True
            else:
                # show each line as the solver writes it; wait for the process
                # only after its output has been read to the end
                for line in iter(app.stdout.readline, ""):
                    if disp == True:
                        try:
                            print(line.replace('\n', ''))
                        except:
                            pass
                    # Start recording output if error is detected
                    if '@error' in line:
                        record_error = True
                    if record_error:
                        apm_error+=line
                outs, errs = app.communicate()

            if self._apm_solver() == 4 and os.path.isfile(report):
                import json as _json
                with open(report, encoding='utf-8') as _file:
                    _info = _json.load(_file)
                self.model_class = _info.get('model_class')
                self.solver_engine = _info.get('engine')
            if timing == True:
                print('solve', time.time() - t)
            if disp == True:
                print(outs)
            if disp and errs and bundled_rust:
                # The Rust executable writes diagnostics to stderr on every solve.
                # Show them for debugging or when the solve did not succeed.
                if (debug > 1 or '@refuse' in errs or penv.get('CPOPT_APM_PROFILE') == '1'
                        or (record_error and disp and self._apm_solver() != 0)):
                    print('APMonitor:', errs)
            elif disp and errs:
                print('Error:', errs)
            if rust_apm and errs and '@refuse' in errs:
                # the Rust apm reports a model or option it does not port as
                # '@refuse: <reason>' on stderr and solves nothing
                record_error = True
                for item, value, flag, measurement in retry_edits:
                    if value.change is False:
                        value.change = flag
                    if measurement is not None and item.MEAS is None:
                        # Restore the consumed input without marking a new edit.
                        item.__dict__['MEAS'] = measurement
                apm_error = '@error: Solution Not Found (apm refused the run)\n' + errs[errs.find('@refuse'):].splitlines()[0]
                if bundled_rust:
                    apm_error += '\nThe local executable does not have this feature. A remote solve may have it.'
            if (bundled_rust and not record_error
                    and not os.path.isfile(os.path.join(self._path, 'results.json'))):
                # The solver stopped at a point that has no valid results.
                record_error = True
                apm_error = '@error: Solution Not Found'
                for line in errs.splitlines():
                    if 'unsupported syntax' in line or 'not supported' in line:
                        # a model feature that the local executable does not have
                        apm_error += ('\n' + line.strip()[:300]
                                      + '\nThe local executable does not have this feature. A remote solve may have it.')
                        break
            if record_error and debug >= 1:
                restore_control_edits()
                raise Exception(apm_error)
            if debug < 1 and not all(os.path.isfile(os.path.join(self._path, filename))
                                     for filename in ('results.json', 'options.json')):
                # A refusal has no solution files. Keep the failure flags
                # set by clear_local_result and preserve the previous values.
                restore_control_edits()
                return
        else: #solve on APM server
            def send_if_exists(extension):
                path = os.path.join(self._path,self._model_name + '.' + extension)
                if os.path.isfile(path):
                    with open(path) as f:
                        file = f.read()
                    cmd(self._server, self._model_name, extension+' '+file)

            #clear .apm, .csv, measurements.dbs files already on the server
            cmd(self._server,self._model_name,'clear apm')
            cmd(self._server,self._model_name,'clear csv')
            cmd(self._server,self._model_name,'clear meas')

            #send model file
            with open(os.path.join(self._path,self._model_name + '.apm')) as f:
                model = f.read()
            cmd(self._server, self._model_name, ' '+model)
            #send csv file
            send_if_exists('csv')
            #send info file
            send_if_exists('info')
            #send dbs file
            with open(os.path.join(self._path,'measurements.dbs')) as f:
                dbs = f.read()
            # write to measurements.dbs (meas) instead of overrides.dbs (option)
            cmd(self._server, self._model_name, 'meas '+dbs)
            #solver options
            if self.solver_options:
                opt_file=self._write_solver_options()
                cmd(self._server,self._model_name, ' '+opt_file)

            #extra files (eg solver.opt, cspline.data)
            for f_name in self._extra_files:
                with open(os.path.join(self._path,f_name)) as f:
                    extra_filedata = f.read() #read data
                    extra_filedata = 'File ' + f_name + '\n' + extra_filedata + 'End File \n' #format for appending to apm file
                cmd(self._server,self._model_name, ' '+extra_filedata)

            #solve remotely
            response = cmd(self._server, self._model_name, 'solve', disp, debug)

            #print APM error message and die
            if (debug >= 1) and ('@error' in response):
                raise Exception(response)

            #load results
            def byte2str(byte):
                if type(byte) is bytes:
                    return byte.decode().replace('\r','')
                else:
                    return byte

            try:
                results = byte2str(get_file(self._server,self._model_name,'results.json'))
                f = open(os.path.join(self._path,'results.json'), 'w')
                f.write(str(results))
                f.close()
                options = byte2str(get_file(self._server,self._model_name,'options.json'))
                f = open(os.path.join(self._path,'options.json'), 'w')
                f.write(str(options))
                f.close()
                if self.options.CSV_WRITE >= 1:
                    results = byte2str(get_file(self._server,self._model_name,'results.csv'))
                    with open(os.path.join(self._path,'results.csv'), 'w') as f:
                        f.write(str(results))
                    if self.options.CSV_WRITE >1:
                        results_all = byte2str(get_file(self._server,self._model_name,'results_all.csv'))
                        with open(os.path.join(self._path,'results_all.csv'), 'w') as f:
                            f.write(str(results_all))
            except Exception as exc:
                raise ImportError('No solution or server unreachable.\n'+\
                                  '  Show errors with m.solve(disp=True).\n'+\
                                  '  Try local solve with m=GEKKO(remote=False).\n'+\
                                  '  Server: {0}\n  Error: {1}'.format(self._server, exc))

        if timing == True:
            print('solve', time.time() - t)

        if timing == True:
            t = time.time()
        self._sanitize_results_json()
        if timing == True:
            print('load results', time.time() - t)

        if timing == True:
            t = time.time()
        self.load_results()
        if timing == True:
            print('load results', time.time() - t)

        if timing == True:
            t = time.time()
        self.load_JSON()
        if (eligible and rust_only and not record_error
                and self._model != 'provided' and self._csv_status != 'provided'
                and self.options.APPSTATUS == self.options.SOLVESTATUS == 1):
            size = max((np.size(p.value.value) for p in self._parameters+self._variables),
                       default=1) if self.options.IMODE == 2 else 1
            self.__dict__['_rust_input_layout'] = (self.options.IMODE,
                                                    (id(self),self._path,self._model_name),size,observed,
                                                      (len(self._variables),len(self._parameters)))
        else:
            self.__dict__.pop('_rust_input_layout',None)
        if timing == True:
            print('load JSON', time.time() - t)

        if timing == True:
            t = time.time()
        if debug >= 3:
            self.verify_input_options()
            self.gk_logic_tree()
        if timing == True:
            print('debug', time.time() - t)

        if self._gui_open:
            self.gui.update()
        elif GUI is True:
            from .gk_gui import GK_GUI
            self._gui_open = True
            self.gui = GK_GUI(self._path)
            self.gui.display()

        if (local_rust and not extension and rust_only and not record_error
                and self._apm_solver() in (1,2,3) and self.options.IMODE==3
                and self.options.APPSTATUS==1 and self.options.SOLVESTATUS==1
                and any('$' in str(eq) for eq in self._equations)):
            proof = self._rust_steady_start()
            if proof:
                self.__dict__['_rust_prior_steady'] = proof
        if (local_rust and not extension and rust_only and not record_error
                and self._apm_solver() in (1,2,3) and self.options.IMODE == 4
                and self.options.APPSTATUS == self.options.SOLVESTATUS == 1):
            self.__dict__['_rust_last_simulation'] = (
                id(self), self._path, self._model_name, self._apm_solver(), self.options.CYCLECOUNT)

        if (local_rust and not extension and rust_only and not record_error
                and self.options.IMODE == 5 and self.options.APPSTATUS == self.options.SOLVESTATUS == 1):
            key = self._rust_estimator_key()
            if key:
                from pathlib import Path as _Path
                state = _Path(self._path)/{1:'apopt_opt.t0',2:'bpopt_opt.t0',3:'ipopt_opt.t0'}[key[3]]
                try:
                    st = state.stat()
                    self.__dict__['_rust_last_estimator'] = (key,state,(st.st_dev,st.st_ino,st.st_size,st.st_mtime_ns,st.st_ctime_ns))
                except OSError:
                    pass

    #%% Name matching
    def get_names(self):
        """ Matches names of constants, parameters, intermediates and variables
        to the python name from scope __main__. Name is converted to lowercase.
        The function cannot be used after a variable is used (including in
        defining intermediate equations). USE WITH CAUTION. """
        import __main__ as main
        main_dict = vars(main)
        for var in main_dict:
            if isinstance(main_dict[var], GK_Operators):
                main_dict[var].__dict__['name'] = re.sub(r'\W+', '_', var).lower()
                print('Found ' + var)
            if isinstance(main_dict[var], list):
                list_var = main_dict[var]
                for i in range(len(list_var)):
                    if isinstance(list_var[i], GK_Operators):
                        list_var[i].__dict__['name'] = re.sub(r'\W+', '_', var).lower()+'['+str(i)+']'
                        print('Found ' + var+'['+str(i)+']')


    def open_folder(self):
        """Opens the backend folder that holds the APM model and csv files that
        Gekko writes.  Mainly used for debugging."""
        if sys.platform == "win32":
            os.startfile(self._path)
        else:
            opener ="open" if sys.platform == "darwin" else "xdg-open"
            subprocess.call([opener, self._path])


    #%% Remove files and directories that are no longer needed

    def clear(self):
        '''Clear the gekko files but do not delete the application directory
        '''
        self.__dict__.pop('_rust_input_layout',None)
        files = glob.glob(os.path.join(self._path,'*'))
        for f in files:
            os.remove(f)
    def cleanup(self):
        '''Remove gekko files and the application (temp) directory
        '''
        try:
            rmtree(self._path)
        except:
            print('Directory ' + str(self._path) + ' not found')
    def clear_data(self):
        '''Remove the data (csv) file that contains input data
        '''
        # A steady layout contains no observations or state. Keep its
        # identity so the next solve can write the current fixed inputs.
        if self.__dict__.get('_rust_input_layout', (None,))[0] not in (1,3):
            self.__dict__.pop('_rust_input_layout',None)
        if '_rust_last_estimator' in self.__dict__:
            self.__dict__['_rust_cleared_fvs'] = self._rust_fv_memory()
        prior = self.__dict__.pop('_rust_last_simulation', None)
        if prior is not None:
            self.__dict__.pop('_rust_cleared_cycle', None)
        self.__dict__.pop('_rust_prior_steady', None)
        #csv file
        try:
            os.remove(os.path.join(self._path,self._model_name+'.csv'))
        except:
            pass
        #t0 files
        d = os.listdir(self._path)
        for f in d:
            if f.endswith('.t0') or f.endswith('.dxdt'):
                os.remove(os.path.join(self._path,f))
        if prior:
            state = {1:'apopt_sim.t0', 2:'bpopt_sim.t0', 3:'ipopt_sim.t0'}[prior[3]]
            if state in d and not os.path.lexists(os.path.join(self._path, state)):
                self.__dict__['_rust_cleared_cycle'] = prior

    # check for +Inf / -Inf and replace with NaN
    def _sanitize_results_json(self):
        """Replace non-JSON Inf tokens with NaN in results.json so json.load succeeds."""
        import os
        path = os.path.join(self._path, 'results.json')
        try:
            with open(path, 'r', encoding='utf-8') as f:
                s = f.read()
            # Replace +Inf, -Inf, and Inf (without letters around them) with NaN
            # so that json.load can parse and values become float('nan') in Python.
            # the sign is part of the token: '-Inf' must not become '-NaN'
            s2 = re.sub(r'(?<![A-Za-z0-9_])[+-]?Inf(?![A-Za-z0-9_])', 'NaN', s)
            if s2 != s:
                with open(path, 'w', encoding='utf-8') as f:
                    f.write(s2)
        except FileNotFoundError:
            # If results.json isn't there, let upstream logic handle error reporting
            pass

    # Functions
    #  abs(x) absolute value |x|
    #  acos(x) inverse cosine, cos^-1(x)
    #  acosh(x) inverse hyperbolic cosine, cosh^-1(x)
    #  asin(x) inverse sine, sin^-1(x)
    #  asinh(x) inverse hyperbolic sine, sinh^-1(x)
    #  atan(x) inverse tangent, tan^-1(x)
    #  atanh(x) inverse hyperbolic tangent, tanh^-1(x)
    #  cos(x) cosine
    #  erf(x) error function
    #  erfc(x) complementary error function
    #  exp(x) e^x
    #  log(x) log_e (x), natural log
    #  log10(x) log_10 (x), log base 10
    #  sin(x) sine
    #  sinh(x) hyperbolic sine
    #  sqrt(x) square root
    #  tan(x) tangent
    #  tanh(x) hyperbolic tangent
    #  sigmoid(x) sigmoid function
    def abs(self,other):
        return GK_Operators('abs('+str(other) + ')')
    def acos(self,other):
        return GK_Operators('acos('+str(other) + ')')
    def acosh(self,other):
        z = str(other)
        return GK_Operators('log('+z+'+sqrt(('+z+')^2-1))')
    def asin(self,other):
        return GK_Operators('asin('+str(other) + ')')
    def asinh(self,other):
        z = str(other)
        return GK_Operators('log('+z+'+sqrt(('+z+')^2+1))')
    def atan(self,other):
        return GK_Operators('atan('+str(other) + ')')
    def atanh(self,other):
        z = str(other)
        return GK_Operators('(0.5*log((1+'+z+')/(1-'+z+')))')
    def cos(self,other):
        return GK_Operators('cos(' + str(other) + ')')
    def cosh(self,other):
        return GK_Operators('cosh(' + str(other) + ')')
    def erf(self,other):
        return GK_Operators('erf('+str(other) + ')')
    def erfc(self,other):
        return GK_Operators('erfc('+str(other) + ')')
    def exp(self,other):
        return GK_Operators('exp(' + str(other) + ')')
    def log(self,other):
        return GK_Operators('log('+str(other) + ')')
    def log10(self,other):
        return GK_Operators('log10('+str(other) + ')')
    def sin(self,other):
        return GK_Operators('sin(' + str(other) + ')')
    def sinh(self,other):
        return GK_Operators('sinh(' + str(other) + ')')
    def sqrt(self,other):
        return GK_Operators('sqrt('+str(other) + ')')
    def tan(self,other):
        return GK_Operators('tan(' + str(other) + ')')
    def tanh(self,other):
        return GK_Operators('tanh(' + str(other) + ')')
    def sigmoid(self,other):
        return GK_Operators('sigmd(' + str(other) + ')')

    def GUI(self):
        if not self._gui_open:
            from .gk_gui import GK_GUI
            self._gui_open = True
            self.gui = GK_GUI(self._path)
            self.gui.display()



