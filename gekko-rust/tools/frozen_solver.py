"""Solve every model of the freeze tools with IPOPT unless the model selects a solver.

The fixtures were first frozen when IPOPT was the default solver of GEKKO.
GEKKO 2.0.0 made CPOPT the default. The Rust tests select IPOPT in the same
way (`with_solver(Solver::Ipopt)`), so the files stay comparable.

Import this module before a model is created.
"""
from gekko import gk_global_options

_init = gk_global_options.GKGlobalOptions.__init__


def _ipopt(self, *args, **kwargs):
    _init(self, *args, **kwargs)
    self.__dict__['SOLVER'] = 5   # IPOPT, as an explicit choice


gk_global_options.GKGlobalOptions.__init__ = _ipopt
