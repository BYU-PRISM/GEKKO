//! GEKKO for Rust: modeling and optimization of algebraic and
//! differential equation systems with the APMonitor suite.
//!
//! This crate is the Rust counterpart of the Python package
//! [GEKKO](https://github.com/BYU-PRISM/GEKKO). A model is written in
//! Rust, the crate writes the APMonitor model and data files, runs the
//! `apm` executable (or sends the files to an APMonitor server) and loads
//! the solution back into the model. No solver code is part of this crate.
//!
//! ```no_run
//! use gekko::prelude::*;
//!
//! fn main() -> Result<(), GekkoError> {
//!     // Hock-Schittkowski problem 71
//!     let mut m = Gekko::new();
//!     let x1 = m.var(Init::value(1).lb(1).ub(5));
//!     let x2 = m.var(Init::value(5).lb(1).ub(5));
//!     let x3 = m.var(Init::value(5).lb(1).ub(5));
//!     let x4 = m.var(Init::value(1).lb(1).ub(5));
//!     m.equation((x1 * x2 * x3 * x4).ge(25));
//!     m.equation((x1.pow(2) + x2.pow(2) + x3.pow(2) + x4.pow(2)).eq(40));
//!     m.minimize(x1 * x4 * (x1 + x2 + x3) + x3);
//!     m.solve(Disp::Off)?;
//!     println!("x1 = {}", m[x1].value[0]);
//!     println!("objective = {}", m.options.objfcnval);
//!     m.cleanup();
//!     Ok(())
//! }
//! ```
//!
//! # The `apm` executable
//!
//! A local solve needs the `apm` executable. It is not part of this
//! crate. It is found in the `gekko/bin` folder of a checkout of the GEKKO
//! repository, in an installed Python GEKKO, on `PATH`, or where the
//! environment variable `GEKKO_APM_EXE` points. See [`Gekko::find_apm`].
//!
//! # Differences from Python
//!
//! * Relations are methods: `x.eq(y)`, `x.le(y)`, `x.ge(y)`.
//! * Values and options are reached through the model: `m[x].value`,
//!   `m[u].status = Some(1)`.
//! * Errors are returned as [`GekkoError`] instead of raised.
//!
//! The file `docs/DIFFERENCES.md` lists every difference.

#![warn(missing_docs)]

pub mod apm2gekko;
pub mod brain;
pub mod chemical;
mod debug;
pub mod error;
pub mod expr;
pub mod extension;
pub mod gui;
pub mod json;
pub mod mcp;
pub mod ml;
pub mod model;
pub mod num;
pub mod objects;
pub mod options;
mod post;
pub mod remote;
pub mod solve;
#[cfg(feature = "support")]
pub mod support;
pub mod sysid;
pub mod value;
pub mod vars;
mod write;

pub mod prelude;

pub use brain::{Brain, BrainBuilder, Layer, LayerType, Learn};
pub use chemical::{AnyQuantity, Attached, Flowsheet, ObjectName, Phase, Properties, PropertyInfo, Thermo};
pub use error::{GekkoError, Result};
pub use expr::{Expr, Operand, RelOp, Relation};
pub use extension::{AmplConverter, Converter, ExtensionOptions, NlConverter};
pub use ml::{MlModel, Prediction, Predictor};
pub use model::{Connection, Counts, CsvStatus, Endpoint, EquationId, Gekko, GekkoBuilder, Pos, Target, DEFAULT_SERVER};
pub use num::{linspace, Num};
pub use objects::{ArxModel, Axb, Bspline, Qobj, StateSpace};
pub use options::{Options, Solver, SolverExtension};
pub use solve::{ApmExe, Disp, SolveArgs};
pub use sysid::{Pred, Shift, Sysid, SysidOptions};
pub use value::{Series, Value};
pub use vars::{
    Base, Const, ConstData, Cv, CvData, Fv, FvData, Init, Intermediate, IntermediateData, Measured, Mv, MvData,
    Param, ParamData, Quantity, Sv, SvData, Var, VarData, Variable,
};
