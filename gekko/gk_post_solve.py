# -*- coding: utf-8 -*-

import json
import os

from .properties import parameter_options, variable_options


#%% Post-solve processing

def _indexed_option(entry, name):
    """Return option `name` from one variable's entry in options.json.

    APMonitor writes a horizon option either as one value under `name` or as
    indexed values `name[0]`, `name[1]`, ... (PRED starts at 0, DPRED at 1).
    Indexed values are returned as a list in index order.
    """
    if name in entry:
        return entry[name]
    prefix = name + '['
    indexed = []
    for key in entry:
        if key.startswith(prefix) and key.endswith(']'):
            try:
                indexed.append((int(key[len(prefix):-1]), entry[key]))
            except ValueError:
                pass
    indexed.sort()
    return [value for _, value in indexed]


## options.JSON has all APM options
def load_JSON(self):
    f = open(os.path.join(self._path,'options.json'))
    data = json.load(f)
    f.close()
    #global (APM) options
    for o in self.options._output_option_list+self.options._inout_option_list:
        self.options.__dict__[o] = data['APM'][o]
    #Variable options (FV/MV/SV/CV)
    for vp in self._parameters:
        if vp.type != None: #(FV/MV/SV/CV) not Param or Var
            for o in parameter_options[vp.type]['outputs']+parameter_options[vp.type]['inout']:
                if o == 'VALUE':
                    continue
                elif o in ('PRED', 'DPRED'): #one value or one per horizon step
                    vp.__dict__[o] = _indexed_option(data[vp.name], o)
                else: #everything besides value, dpred and pred
                    vp.__dict__[o] = data[vp.name][o]
    for vp in self._variables:
        if vp.type != None: #(FV/MV/SV/CV) not Param or Var
            for o in variable_options[vp.type]['outputs']+variable_options[vp.type]['inout']:
                if o == 'VALUE':
                    continue
                elif o == 'PRED': #one value or one per horizon step
                    vp.__dict__[o] = _indexed_option(data[vp.name], o)
                else: #everything besides value and pred
                    vp.__dict__[o] = data[vp.name][o]
    return data


## results.json has variable value results
def load_results(self):
    if (os.path.isfile(os.path.join(self._path, 'results.json'))):
        f = open(os.path.join(self._path,'results.json'))
        data = json.load(f)
        f.close()

        for vp in self._parameters:
            try:
                vp.VALUE = data[vp.name]
                vp.value.change = False
            except Exception:
                print(vp.name+ " not found in results file")
        for i in self._intermediates:
            try:
                i.value.value = data[i.name]
                i.value.change = False
            except Exception:
                print(i.name+ " not found in results file")
        for vp in self._variables:
            try:
                vp.VALUE = data[vp.name]
                vp.value.change = False
            except Exception:
                print(vp.name+ " not found in results file")

        return data

    else:
        # No results file means that apm did not finish this solve. Values
        # from an earlier solve must not be reported as this solve's answer.
        raise IOError("'results.json' not found in " + str(self._path) +
                      ". The solver did not return a solution." +
                      " Show the solver output with m.solve(disp=True).")
