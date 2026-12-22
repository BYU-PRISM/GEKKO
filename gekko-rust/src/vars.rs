//! Handles and data of constants, parameters, variables and intermediates.
//!
//! A declaration returns a small `Copy` handle. The handle is used in
//! expressions and as an index into the model for values and options:
//!
//! ```
//! use gekko::prelude::*;
//! let mut m = Gekko::new();
//! let u = m.mv(Init::value(0.0).lb(0.0).ub(100.0));
//! m[u].status = Some(1);
//! m[u].dcost = Some(0.1);
//! assert_eq!(m[u].value[0], 0.0);
//! # m.cleanup();
//! ```

use std::ops::{Add, Deref, DerefMut, Div, Mul, Neg, Sub};

use crate::expr::{number_on_left, operators, Expr, Op, Operand, Sym, SymKind};
use crate::num::{float_repr, Num};
use crate::value::{Series, Value};

/// Initial value, bounds and name for a declaration.
///
/// ```
/// use gekko::prelude::*;
/// let mut m = Gekko::new();
/// let x = m.var(Init::value(1.0).lb(1.0).ub(5.0));
/// let y = m.var(2.5);                      // value only
/// let z = m.var(Init::new().integer().named("count"));
/// # let _ = (x, y, z); m.cleanup();
/// ```
#[derive(Clone, Debug)]
pub struct Init {
    pub(crate) value: Option<Series>,
    pub(crate) lb: Option<Num>,
    pub(crate) ub: Option<Num>,
    pub(crate) integer: bool,
    pub(crate) fixed_initial: bool,
    pub(crate) name: Option<String>,
}

impl Default for Init {
    fn default() -> Init {
        Init { value: None, lb: None, ub: None, integer: false, fixed_initial: true, name: None }
    }
}

impl Init {
    /// No value, no bounds, default name.
    pub fn new() -> Init {
        Init::default()
    }

    /// Start with a value: a number or an array.
    pub fn value(value: impl Into<Series>) -> Init {
        Init { value: Some(value.into()), ..Init::default() }
    }

    /// Set the value.
    pub fn with_value(mut self, value: impl Into<Series>) -> Init {
        self.value = Some(value.into());
        self
    }

    /// Lower bound.
    pub fn lb(mut self, bound: impl Into<Num>) -> Init {
        self.lb = Some(bound.into());
        self
    }

    /// Upper bound.
    pub fn ub(mut self, bound: impl Into<Num>) -> Init {
        self.ub = Some(bound.into());
        self
    }

    /// Integer values only. The name gets the prefix `int_`, which is how
    /// APMonitor recognizes an integer variable. Needs solver APOPT or CPOPT.
    pub fn integer(mut self) -> Init {
        self.integer = true;
        self
    }

    /// Let the solver calculate the value at the first time point
    /// (`fixed_initial=False` in Python).
    pub fn free_initial(mut self) -> Init {
        self.fixed_initial = false;
        self
    }

    /// Name in the model files. Letters are lowered and every run of other
    /// characters becomes `_`.
    pub fn named(mut self, name: impl Into<String>) -> Init {
        self.name = Some(name.into());
        self
    }
}

impl From<()> for Init {
    fn from(_: ()) -> Init {
        Init::default()
    }
}

macro_rules! init_from_value {
    ($($t:ty),*) => {$(
        impl From<$t> for Init {
            fn from(v: $t) -> Init { Init::value(v) }
        }
    )*};
}
init_from_value!(Num, f64, f32, i32, i64, u32, usize, Vec<f64>, Vec<i32>, Vec<i64>, &[f64], &[i32], &Vec<f64>);

impl<const N: usize> From<[f64; N]> for Init {
    fn from(v: [f64; N]) -> Init {
        Init::value(v)
    }
}

impl<const N: usize> From<[i32; N]> for Init {
    fn from(v: [i32; N]) -> Init {
        Init::value(v)
    }
}

macro_rules! handle {
    ($(#[$doc:meta])* $name:ident, $kind:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug)]
        pub struct $name {
            pub(crate) model: u32,
            pub(crate) index: u32,
        }

        impl $name {
            pub(crate) fn sym(self) -> Sym {
                Sym { model: self.model, kind: SymKind::$kind, index: self.index }
            }

            /// Position in the model's list of its kind, from 0.
            pub fn index(self) -> usize {
                self.index as usize
            }
        }

        impl From<$name> for Expr {
            fn from(h: $name) -> Expr { Expr::sym(h.sym()) }
        }

        impl From<&$name> for Expr {
            fn from(h: &$name) -> Expr { Expr::sym(h.sym()) }
        }

        impl Operand for $name {}

        operators!($name);
        number_on_left!(f64 => $name);
        number_on_left!(i32 => $name);
    };
}

handle!(
    /// A named constant, from `Gekko::constant`.
    Const, Const);
handle!(
    /// A parameter, from `Gekko::param`: a value the solver does not change.
    Param, Param);
handle!(
    /// A fixed value, from `Gekko::fv`: one value over the whole horizon
    /// that the solver may adjust when `status` is 1.
    Fv, Param);
handle!(
    /// A manipulated variable, from `Gekko::mv`: a value at every time
    /// point that the solver may adjust when `status` is 1.
    Mv, Param);
handle!(
    /// A variable, from `Gekko::var`: calculated by the solver.
    Var, Var);
handle!(
    /// A state variable, from `Gekko::sv`: a variable to watch.
    Sv, Var);
handle!(
    /// A controlled variable, from `Gekko::cv`: a variable with a setpoint
    /// or a measurement to match.
    Cv, Var);
handle!(
    /// An intermediate, from `Gekko::intermediate`: an explicit expression
    /// with a name.
    Intermediate, Inter);

macro_rules! time_derivative {
    ($($name:ident),*) => {$(
        impl $name {
            /// Derivative with respect to time, for dynamic modes.
            pub fn dt(self) -> Expr { Expr::dt(self.sym()) }
        }
    )*};
}
time_derivative!(Var, Sv, Cv);

mod sealed {
    pub trait Sealed {}
}

/// A parameter or variable of any type: what connections, `fix` and `free`
/// accept.
pub trait Quantity: sealed::Sealed + Copy + Into<Expr> {
    #[doc(hidden)]
    fn quantity_sym(self) -> Sym;
}

macro_rules! quantity {
    ($($name:ident),*) => {$(
        impl sealed::Sealed for $name {}
        impl Quantity for $name {
            fn quantity_sym(self) -> Sym { self.sym() }
        }
    )*};
}
quantity!(Param, Fv, Mv, Var, Sv, Cv);
// the handle without a type of the flowsheet objects; its `Quantity` is in chemical.rs
impl sealed::Sealed for crate::chemical::AnyQuantity {}

/// A variable of any type (`Var`, `Sv` or `Cv`): the output of an object.
pub trait Variable: Quantity {}
impl Variable for Var {}
impl Variable for Sv {}
impl Variable for Cv {}

/// A parameter or variable that takes a measurement: what `Gekko::meas`
/// accepts.
pub trait Measured: Quantity {}
impl Measured for Fv {}
impl Measured for Mv {}
impl Measured for Cv {}

/// Value, bounds and name of a parameter or variable of any type.
#[derive(Clone, Debug)]
pub struct Base {
    pub(crate) name: String,
    /// The value: initial guess before a solve, solution after it.
    pub value: Value,
    /// Lower bound.
    pub lower: Option<Num>,
    /// Upper bound.
    pub upper: Option<Num>,
    pub(crate) integer: bool,
    /// Values a connection fixed, as (row of the data file, value).
    pub(crate) override_csv: Vec<(usize, Num)>,
}

impl Base {
    pub(crate) fn new(name: String, init: &Init) -> Base {
        Base {
            name,
            value: Value::new(init.value.clone()),
            lower: init.lb,
            upper: init.ub,
            integer: init.integer,
            override_csv: Vec::new(),
        }
    }

    /// Name in the model files.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// True for an integer parameter or variable.
    pub fn is_integer(&self) -> bool {
        self.integer
    }
}

/// Data of a [`Param`].
pub type ParamData = Base;
/// Data of a [`Var`].
pub type VarData = Base;

/// Data and options of an [`Fv`]. Options that are `None` are left to
/// APMonitor's defaults.
#[derive(Clone, Debug)]
pub struct FvData {
    pub(crate) base: Base,
    /// CRITICAL: 1 to stop the application when the measurement is bad.
    pub critical: Option<i64>,
    /// DMAX: largest change per cycle.
    pub dmax: Option<f64>,
    /// DMAXHI: largest increase per cycle.
    pub dmaxhi: Option<f64>,
    /// DMAXLO: largest decrease per cycle (negative).
    pub dmaxlo: Option<f64>,
    /// FSTATUS: how much of a measurement is used, 0 to 1.
    pub fstatus: Option<f64>,
    /// MEAS: measured value.
    pub meas: Option<f64>,
    /// PSTATUS: instrument status.
    pub pstatus: Option<i64>,
    /// STATUS: 1 lets the solver adjust the value, 0 holds it.
    pub status: Option<i64>,
    /// VDVL: measurement validity limit on the change.
    pub vdvl: Option<f64>,
    /// VLACTION: action when a validity limit is passed.
    pub vlaction: Option<i64>,
    /// VLHI: upper validity limit of the measurement.
    pub vlhi: Option<f64>,
    /// VLLO: lower validity limit of the measurement.
    pub vllo: Option<f64>,
    /// LSTVAL: value of the last cycle (output).
    pub lstval: Option<f64>,
    /// NEWVAL: value to use now (output).
    pub newval: Option<f64>,
}

/// Data and options of an [`Mv`]. Has every option of [`FvData`] too.
#[derive(Clone, Debug)]
pub struct MvData {
    pub(crate) fv: FvData,
    /// COST: cost of the value in the objective (negative to maximize).
    pub cost: Option<f64>,
    /// DCOST: cost of a change between time points.
    pub dcost: Option<f64>,
    /// MV_STEP_HOR: number of time points held between moves.
    pub mv_step_hor: Option<i64>,
    /// REQONCTRL: 1 when this MV is required for control.
    pub reqonctrl: Option<i64>,
    /// TIER: order in a sequence of solves.
    pub tier: Option<i64>,
    /// AWS: anti-windup status (output).
    pub aws: Option<i64>,
    /// DPRED: predicted change at each move of the horizon (output).
    pub dpred: Vec<f64>,
    /// NXTVAL: value after the next one (output).
    pub nxtval: Option<f64>,
    /// PRED: predicted value at each time point of the horizon (output).
    pub pred: Vec<f64>,
}

/// Data and options of an [`Sv`].
#[derive(Clone, Debug)]
pub struct SvData {
    pub(crate) base: Base,
    /// FSTATUS: how much of a measurement is used, 0 to 1.
    pub fstatus: Option<f64>,
    /// MEAS: measured value.
    pub meas: Option<f64>,
    /// MODEL: model value at the current time (output).
    pub model: Option<f64>,
    /// PRED: predicted value at each time point of the horizon (output).
    pub pred: Vec<f64>,
}

/// Data and options of a [`Cv`]. Has every option of [`SvData`] too.
#[derive(Clone, Debug)]
pub struct CvData {
    pub(crate) sv: SvData,
    /// BIAS: difference between measurement and model, carried between cycles.
    pub bias: Option<f64>,
    /// COST: cost of the value in the objective (negative to maximize).
    pub cost: Option<f64>,
    /// CRITICAL: 1 to stop the application when the measurement is bad.
    pub critical: Option<i64>,
    /// FDELAY: number of cycles the measurement is delayed. Starts as 0.
    pub fdelay: Option<i64>,
    /// MEAS_GAP: width of the dead band around a measurement (estimation, type 1).
    pub meas_gap: Option<f64>,
    /// PSTATUS: instrument status.
    pub pstatus: Option<i64>,
    /// SP: setpoint (control, type 2).
    pub sp: Option<f64>,
    /// SPHI: upper limit of the setpoint range (control, type 1).
    pub sphi: Option<f64>,
    /// SPLO: lower limit of the setpoint range (control, type 1).
    pub splo: Option<f64>,
    /// STATUS: 1 puts the variable in the control objective.
    pub status: Option<i64>,
    /// TAU: time constant of the reference trajectory.
    pub tau: Option<f64>,
    /// TIER: order in a sequence of solves.
    pub tier: Option<i64>,
    /// TR_INIT: how the reference trajectory starts. Starts as 0.
    pub tr_init: Option<i64>,
    /// TR_OPEN: opening of the trajectory funnel at the start.
    pub tr_open: Option<f64>,
    /// VDVL: measurement validity limit on the change.
    pub vdvl: Option<f64>,
    /// VLACTION: action when a validity limit is passed.
    pub vlaction: Option<i64>,
    /// VLHI: upper validity limit of the measurement.
    pub vlhi: Option<f64>,
    /// VLLO: lower validity limit of the measurement.
    pub vllo: Option<f64>,
    /// WMEAS: weight on the measurement (estimation).
    pub wmeas: Option<f64>,
    /// WMODEL: weight on the earlier model value (estimation).
    pub wmodel: Option<f64>,
    /// WSP: weight on the setpoint (control, type 2).
    pub wsp: Option<f64>,
    /// WSPHI: weight on the upper setpoint limit (control, type 1).
    pub wsphi: Option<f64>,
    /// WSPLO: weight on the lower setpoint limit (control, type 1).
    pub wsplo: Option<f64>,
    /// LSTVAL: value of the last cycle (output).
    pub lstval: Option<f64>,
}

impl FvData {
    pub(crate) fn new(base: Base) -> FvData {
        FvData {
            base,
            critical: None,
            dmax: None,
            dmaxhi: None,
            dmaxlo: None,
            fstatus: None,
            meas: None,
            pstatus: None,
            status: None,
            vdvl: None,
            vlaction: None,
            vlhi: None,
            vllo: None,
            lstval: None,
            newval: None,
        }
    }
}

impl MvData {
    pub(crate) fn new(base: Base) -> MvData {
        MvData {
            fv: FvData::new(base),
            cost: None,
            dcost: None,
            mv_step_hor: None,
            reqonctrl: None,
            tier: None,
            aws: None,
            dpred: Vec::new(),
            nxtval: None,
            pred: Vec::new(),
        }
    }
}

impl SvData {
    pub(crate) fn new(base: Base) -> SvData {
        SvData { base, fstatus: None, meas: None, model: None, pred: Vec::new() }
    }
}

impl CvData {
    pub(crate) fn new(base: Base) -> CvData {
        CvData {
            sv: SvData::new(base),
            bias: None,
            cost: None,
            critical: None,
            fdelay: Some(0),
            meas_gap: None,
            pstatus: None,
            sp: None,
            sphi: None,
            splo: None,
            status: None,
            tau: None,
            tier: None,
            tr_init: Some(0),
            tr_open: None,
            vdvl: None,
            vlaction: None,
            vlhi: None,
            vllo: None,
            wmeas: None,
            wmodel: None,
            wsp: None,
            wsphi: None,
            wsplo: None,
            lstval: None,
        }
    }
}

macro_rules! deref_to {
    ($from:ty, $field:ident, $to:ty) => {
        impl Deref for $from {
            type Target = $to;
            fn deref(&self) -> &$to {
                &self.$field
            }
        }
        impl DerefMut for $from {
            fn deref_mut(&mut self) -> &mut $to {
                &mut self.$field
            }
        }
    };
}
deref_to!(FvData, base, Base);
deref_to!(MvData, fv, FvData);
deref_to!(SvData, base, Base);
deref_to!(CvData, sv, SvData);

fn int(out: &mut Vec<(&'static str, String)>, name: &'static str, value: Option<i64>) {
    if let Some(v) = value {
        out.push((name, v.to_string()));
    }
}

fn real(out: &mut Vec<(&'static str, String)>, name: &'static str, value: Option<f64>) {
    if let Some(v) = value {
        out.push((name, float_repr(v)));
    }
}

fn bound(out: &mut Vec<(&'static str, String)>, name: &'static str, value: Option<Num>) {
    if let Some(v) = value {
        out.push((name, v.py()));
    }
}

fn fv_options(out: &mut Vec<(&'static str, String)>, d: &FvData) {
    bound(out, "LOWER", d.lower);
    bound(out, "UPPER", d.upper);
    int(out, "CRITICAL", d.critical);
    real(out, "DMAX", d.dmax);
    real(out, "DMAXHI", d.dmaxhi);
    real(out, "DMAXLO", d.dmaxlo);
    real(out, "FSTATUS", d.fstatus);
    real(out, "MEAS", d.meas);
    int(out, "PSTATUS", d.pstatus);
    int(out, "STATUS", d.status);
    real(out, "VDVL", d.vdvl);
    int(out, "VLACTION", d.vlaction);
    real(out, "VLHI", d.vlhi);
    real(out, "VLLO", d.vllo);
}

fn sv_options(out: &mut Vec<(&'static str, String)>, d: &SvData) {
    bound(out, "LOWER", d.lower);
    bound(out, "UPPER", d.upper);
    real(out, "FSTATUS", d.fstatus);
    real(out, "MEAS", d.meas);
}

/// A parameter of the model, with the data of its type.
#[derive(Clone, Debug)]
pub(crate) enum ParamSlot {
    Param(Base),
    Fv(FvData),
    Mv(MvData),
}

impl ParamSlot {
    pub(crate) fn base(&self) -> &Base {
        match self {
            ParamSlot::Param(b) => b,
            ParamSlot::Fv(d) => &d.base,
            ParamSlot::Mv(d) => &d.fv.base,
        }
    }

    pub(crate) fn base_mut(&mut self) -> &mut Base {
        match self {
            ParamSlot::Param(b) => b,
            ParamSlot::Fv(d) => &mut d.base,
            ParamSlot::Mv(d) => &mut d.fv.base,
        }
    }

    /// `FV` or `MV`, or `None` for a plain parameter.
    pub(crate) fn type_name(&self) -> Option<&'static str> {
        match self {
            ParamSlot::Param(_) => None,
            ParamSlot::Fv(_) => Some("FV"),
            ParamSlot::Mv(_) => Some("MV"),
        }
    }

    pub(crate) fn fv(&self) -> Option<&FvData> {
        match self {
            ParamSlot::Param(_) => None,
            ParamSlot::Fv(d) => Some(d),
            ParamSlot::Mv(d) => Some(&d.fv),
        }
    }

    pub(crate) fn fv_mut(&mut self) -> Option<&mut FvData> {
        match self {
            ParamSlot::Param(_) => None,
            ParamSlot::Fv(d) => Some(d),
            ParamSlot::Mv(d) => Some(&mut d.fv),
        }
    }

    /// The options that were set, in the order Python writes them.
    pub(crate) fn options(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        match self {
            ParamSlot::Param(b) => {
                bound(&mut out, "LOWER", b.lower);
                bound(&mut out, "UPPER", b.upper);
            }
            ParamSlot::Fv(d) => fv_options(&mut out, d),
            ParamSlot::Mv(d) => {
                fv_options(&mut out, &d.fv);
                real(&mut out, "COST", d.cost);
                real(&mut out, "DCOST", d.dcost);
                int(&mut out, "MV_STEP_HOR", d.mv_step_hor);
                int(&mut out, "REQONCTRL", d.reqonctrl);
                int(&mut out, "TIER", d.tier);
            }
        }
        out
    }
}

/// A variable of the model, with the data of its type.
#[derive(Clone, Debug)]
pub(crate) enum VarSlot {
    Var(Base),
    Sv(SvData),
    Cv(CvData),
}

impl VarSlot {
    pub(crate) fn base(&self) -> &Base {
        match self {
            VarSlot::Var(b) => b,
            VarSlot::Sv(d) => &d.base,
            VarSlot::Cv(d) => &d.sv.base,
        }
    }

    pub(crate) fn base_mut(&mut self) -> &mut Base {
        match self {
            VarSlot::Var(b) => b,
            VarSlot::Sv(d) => &mut d.base,
            VarSlot::Cv(d) => &mut d.sv.base,
        }
    }

    /// `SV` or `CV`, or `None` for a plain variable.
    pub(crate) fn type_name(&self) -> Option<&'static str> {
        match self {
            VarSlot::Var(_) => None,
            VarSlot::Sv(_) => Some("SV"),
            VarSlot::Cv(_) => Some("CV"),
        }
    }

    pub(crate) fn sv(&self) -> Option<&SvData> {
        match self {
            VarSlot::Var(_) => None,
            VarSlot::Sv(d) => Some(d),
            VarSlot::Cv(d) => Some(&d.sv),
        }
    }

    pub(crate) fn sv_mut(&mut self) -> Option<&mut SvData> {
        match self {
            VarSlot::Var(_) => None,
            VarSlot::Sv(d) => Some(d),
            VarSlot::Cv(d) => Some(&mut d.sv),
        }
    }

    /// The options that were set, in the order Python writes them.
    pub(crate) fn options(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        match self {
            VarSlot::Var(b) => {
                bound(&mut out, "LOWER", b.lower);
                bound(&mut out, "UPPER", b.upper);
            }
            VarSlot::Sv(d) => sv_options(&mut out, d),
            VarSlot::Cv(d) => {
                sv_options(&mut out, &d.sv);
                real(&mut out, "COST", d.cost);
                int(&mut out, "CRITICAL", d.critical);
                int(&mut out, "FDELAY", d.fdelay);
                real(&mut out, "MEAS_GAP", d.meas_gap);
                int(&mut out, "PSTATUS", d.pstatus);
                real(&mut out, "SP", d.sp);
                real(&mut out, "SPHI", d.sphi);
                real(&mut out, "SPLO", d.splo);
                int(&mut out, "STATUS", d.status);
                real(&mut out, "TAU", d.tau);
                int(&mut out, "TIER", d.tier);
                int(&mut out, "TR_INIT", d.tr_init);
                real(&mut out, "TR_OPEN", d.tr_open);
                real(&mut out, "VDVL", d.vdvl);
                int(&mut out, "VLACTION", d.vlaction);
                real(&mut out, "VLHI", d.vlhi);
                real(&mut out, "VLLO", d.vllo);
                real(&mut out, "WMEAS", d.wmeas);
                real(&mut out, "WMODEL", d.wmodel);
                real(&mut out, "WSP", d.wsp);
                real(&mut out, "WSPHI", d.wsphi);
                real(&mut out, "WSPLO", d.wsplo);
                real(&mut out, "BIAS", d.bias);
            }
        }
        out
    }
}

/// A named constant.
#[derive(Clone, Debug)]
pub struct ConstData {
    pub(crate) name: String,
    pub(crate) value: Num,
}

impl ConstData {
    /// Name in the model files.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The value.
    pub fn value(&self) -> f64 {
        self.value.as_f64()
    }
}

/// An intermediate: its name, and its value after a solve.
#[derive(Clone, Debug)]
pub struct IntermediateData {
    pub(crate) name: String,
    pub(crate) equation: String,
    /// The value after a solve.
    pub value: Value,
}

impl IntermediateData {
    /// Name in the model files.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The expression as written in the model file.
    pub fn equation(&self) -> &str {
        &self.equation
    }
}
