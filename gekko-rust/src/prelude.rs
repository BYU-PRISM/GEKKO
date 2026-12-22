//! Everything a model needs: `use gekko::prelude::*;`

pub use crate::brain::{Brain, BrainBuilder, Layer, LayerType, Learn};
pub use crate::chemical::{AnyQuantity, Flowsheet, Phase, Properties};
pub use crate::error::{GekkoError, Result as GekkoResult};
pub use crate::expr::{Expr, Operand, RelOp, Relation};
pub use crate::model::{Connection, Gekko, Pos, Target};
pub use crate::num::{linspace, Num};
pub use crate::objects::{ArxModel, Axb, Bspline, Qobj, StateSpace};
pub use crate::options::{Solver, SolverExtension};
pub use crate::solve::{Disp, SolveArgs};
pub use crate::sysid::{Pred, Shift, Sysid, SysidOptions};
pub use crate::vars::{Const, Cv, Fv, Init, Intermediate, Mv, Param, Quantity, Sv, Var, Variable};
