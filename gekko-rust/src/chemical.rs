//! Chemical compounds, thermodynamic properties and flowsheet objects
//! (`gekko.chemical` in Python).
//!
//! * [`Properties`] adds compounds to a model and connects parameters or
//!   variables to their thermodynamic properties (`thermo`).
//! * [`Flowsheet`] adds the unit operations that APMonitor provides
//!   (streams, mixers, splitters, flash drums, reactors, vessels, a PID
//!   controller ...) and connects them.
//!
//! As everywhere in this crate the model owns the data: `Properties` and
//! `Flowsheet` are small values and each of their methods takes the model
//! as its first argument.
//!
//! ```
//! use gekko::chemical::{Flowsheet, Properties};
//! use gekko::prelude::*;
//!
//! let mut m = Gekko::new();
//! let mut c = Properties::new(&m);
//! c.compound(&mut m, "propane").unwrap();
//! c.compound(&mut m, "water").unwrap();
//!
//! // boiling point of water: the temperature at which the vapor pressure is 1 atm
//! let t = m.var(310.0);
//! let vp = c.thermo_at(&mut m, "lvp", t);
//! m.equation(vp["water"].eq(101325));
//!
//! // two feed streams into a mixer
//! let f = Flowsheet::new(&mut m, 1);
//! let feed1 = f.stream(&mut m, false).unwrap();
//! let feed2 = f.stream(&mut m, false).unwrap();
//! let mx = f.mixer(&mut m, 2);
//! f.connect(&mut m, &feed1, &mx.inlet[0]);
//! f.connect(&mut m, &feed2, &mx.inlet[1]);
//! m.fix(feed1.t.unwrap(), Some(300.0.into()), None).unwrap();
//! # m.cleanup();
//! ```
//!
//! Each method follows the Python method of the same name: the same
//! object names, parameters, variables, equations and connections in the
//! same order, so that the model file is the same from either language.

use std::fmt;
use std::ops::{Add, Div, Index, IndexMut, Mul, Neg, Sub};
use std::str::FromStr;

use crate::error::{GekkoError, Result};
use crate::expr::{number_on_left, operators, Expr, Op, Operand, RelOp, Relation, Sym, SymKind};
use crate::model::Gekko;
use crate::num::Num;
use crate::vars::{Base, Cv, Fv, Init, Mv, Param, ParamSlot, Quantity, Sv, Var, VarSlot};

fn model_error(text: impl Into<String>) -> GekkoError {
    GekkoError::Model(text.into())
}

// ------------------------------------------------------------------ handle

/// A parameter or variable of any type, without the type.
///
/// The parameters and variables of properties and flowsheet objects are
/// parameters in some calls and variables in others (a stream that is
/// `fixed` has parameters, a free one has variables). This handle stands
/// for either. It is used like the typed handles: in expressions, as an
/// index into the model for value and bounds, and with `fix`, `free` and
/// connections.
///
/// ```
/// use gekko::chemical::Flowsheet;
/// use gekko::prelude::*;
///
/// let mut m = Gekko::new();
/// let f = Flowsheet::new(&mut m, 1);
/// let pump = f.pump(&mut m);
/// assert_eq!(m[pump.dp].value[0], 0.0);
/// m[pump.dp].value.set(2000.0);
/// m.equation((pump.dp * 2).le(1e4));
/// # m.cleanup();
/// ```
#[derive(Clone, Copy, Debug)]
pub struct AnyQuantity {
    sym: Sym,
}

impl AnyQuantity {
    /// True for a variable (`Var`, `Sv` or `Cv`).
    pub fn is_variable(self) -> bool {
        self.sym.kind == SymKind::Var
    }

    /// True for a parameter (`Param`, `Fv` or `Mv`).
    pub fn is_parameter(self) -> bool {
        self.sym.kind == SymKind::Param
    }

    /// The handle as a [`Param`], when it was declared as one.
    pub fn as_param(self, m: &Gekko) -> Option<Param> {
        check_model(m, self.sym.model);
        match (self.sym.kind, m.params.get(self.sym.index as usize)) {
            (SymKind::Param, Some(ParamSlot::Param(_))) => Some(Param { model: self.sym.model, index: self.sym.index }),
            _ => None,
        }
    }

    /// The handle as a [`Var`], when it was declared as one.
    pub fn as_var(self, m: &Gekko) -> Option<Var> {
        check_model(m, self.sym.model);
        match (self.sym.kind, m.vars.get(self.sym.index as usize)) {
            (SymKind::Var, Some(VarSlot::Var(_))) => Some(Var { model: self.sym.model, index: self.sym.index }),
            _ => None,
        }
    }

    /// Derivative with respect to time, for dynamic modes. `None` for a
    /// parameter, which has no derivative.
    pub fn dt(self) -> Option<Expr> {
        if self.is_variable() {
            Some(Expr::dt(self.sym))
        } else {
            None
        }
    }

    /// Name in the model files.
    pub fn name(self, m: &Gekko) -> &str {
        m.name_of(self.sym)
    }
}

fn check_model(m: &Gekko, model: u32) {
    assert!(model == m.id, "this constant, parameter or variable belongs to another model");
}

macro_rules! any_quantity_from {
    ($($name:ident),*) => {$(
        impl From<$name> for AnyQuantity {
            fn from(h: $name) -> AnyQuantity { AnyQuantity { sym: h.quantity_sym() } }
        }
    )*};
}
any_quantity_from!(Param, Fv, Mv, Var, Sv, Cv);

impl From<AnyQuantity> for Expr {
    fn from(q: AnyQuantity) -> Expr {
        Expr::sym(q.sym)
    }
}

impl From<&AnyQuantity> for Expr {
    fn from(q: &AnyQuantity) -> Expr {
        Expr::sym(q.sym)
    }
}

impl Operand for AnyQuantity {}
operators!(AnyQuantity);
number_on_left!(f64 => AnyQuantity);
number_on_left!(i32 => AnyQuantity);

impl Quantity for AnyQuantity {
    fn quantity_sym(self) -> Sym {
        self.sym
    }
}

impl Index<AnyQuantity> for Gekko {
    type Output = Base;
    fn index(&self, q: AnyQuantity) -> &Base {
        check_model(self, q.sym.model);
        match q.sym.kind {
            SymKind::Param => self.params[q.sym.index as usize].base(),
            SymKind::Var => self.vars[q.sym.index as usize].base(),
            _ => unreachable!("only parameters and variables are quantities"),
        }
    }
}

impl IndexMut<AnyQuantity> for Gekko {
    fn index_mut(&mut self, q: AnyQuantity) -> &mut Base {
        check_model(self, q.sym.model);
        match q.sym.kind {
            SymKind::Param => self.params[q.sym.index as usize].base_mut(),
            SymKind::Var => self.vars[q.sym.index as usize].base_mut(),
            _ => unreachable!("only parameters and variables are quantities"),
        }
    }
}

/// A new parameter (`fixed`) or variable with a value.
fn new_quantity(m: &mut Gekko, val: Num, fixed: bool) -> AnyQuantity {
    if fixed {
        m.param(Init::from(val)).into()
    } else {
        m.var(Init::from(val)).into()
    }
}

/// The parameter or variable of `x`, or a new variable set equal to `x`
/// when `x` is a number, a constant, an intermediate or an expression.
fn as_quantity(m: &mut Gekko, x: Expr, val: Option<Num>) -> AnyQuantity {
    if let Some(sym) = x.as_sym() {
        if matches!(sym.kind, SymKind::Param | SymKind::Var) {
            check_model(m, sym.model);
            return AnyQuantity { sym };
        }
    }
    let v = match val {
        Some(val) => m.var(Init::from(val)),
        None => m.var(()),
    };
    m.equation(Relation::new(v, RelOp::Eq, x));
    v.into()
}

fn connect_quantity(m: &mut Gekko, q: AnyQuantity, target: &str) {
    let name = m.name_of(q.sym).to_string();
    m.connections.push(format!("{name}={target}"));
}

impl Gekko {
    /// The compounds of the model, in the order they were added with
    /// [`Properties::compound`].
    pub fn compounds(&self) -> &[String] {
        &self.compounds
    }
}

// -------------------------------------------------------------- properties

/// Temperature independent properties: name, units, description.
const CONSTANT_PROPERTIES: [(&str, &str, &str); 31] = [
    ("mw", "kg/kmol", "Molecular Weight"),
    ("tc", "K", "Critical Temperature"),
    ("pc", "Pa", "Critical Pressure"),
    ("vc", "m^3/kmol", "Critical Volume"),
    ("ccf", "unitless", "Crit Compress Factor"),
    ("mp", "K", "Melting Point"),
    ("tpt", "K", "Triple Pt Temperature"),
    ("tpp", "Pa", "Triple Pt Pressure"),
    ("nbp", "K", "Normal Boiling Point"),
    ("lmv", "m^3/kmol", "Liq Molar Volume"),
    ("ighf", "J/kmol", "IG Heat of Formation"),
    ("iggf", "J/kmol", "IG Gibbs of Formation"),
    ("igae", "J/kmol-K", "IG Absolute Entropy"),
    ("shf", "J/kmol", "Std Heat of Formation"),
    ("sgf", "J/kmol", "Std Gibbs of Formation"),
    ("sae", "J/kmol-K", "Std Absolute Entropy"),
    ("hfmp", "J/kmol", "Heat Fusion at Melt Pt"),
    ("snhc", "J/kmol", "Std Net Heat of Comb"),
    ("af", "unitless", "Acentric Factor"),
    ("rg", "m", "Radius of Gyration"),
    ("sp", "(J/m^3)^0.5", "Solubility Parameter"),
    ("dm", "c*m", "Dipole Moment"),
    ("r", "m^3/kmol", "van der Waals Volume"),
    ("q", "m^2", "van der Waals Area"),
    ("ri", "unitless", "Refractive Index"),
    ("fp", "K", "Flash Point"),
    ("lfl", "K", "Lower Flammability Limit"),
    ("ufl", "K", "Upper Flammability Limit"),
    ("lflt", "K", "Lower Flamm Limit Temp"),
    ("uflt", "K", "Upper Flamm Limit Temp"),
    ("ait", "K", "Auto Ignition Temp"),
];

/// Temperature dependent properties: name, units, description. The units
/// are the texts Python gives, with the space that ends most of them.
const TEMPERATURE_PROPERTIES: [(&str, &str, &str); 18] = [
    ("sd", "kmol/m^3", "Solid Density"),
    ("ld", "kmol/m^3 ", "Liquid Density"),
    ("svp", "Pa ", "Solid Vapor Pressure"),
    ("lvp", "Pa ", "Liquid Vapor Pressure"),
    ("hvap", "J/kmol ", "Heat of Vaporization"),
    ("scp", "J/kmol-K ", "Solid Heat Capacity"),
    ("lcp", "J/kmol-K ", "Liquid Heat Capacity"),
    ("igcp", "J/kmol-K ", "Ideal Gas Heat Capacity"),
    ("svc", "m^3/kmol ", "Second Virial Coefficient"),
    ("lv", "Pa*s ", "Liquid Viscosity"),
    ("vv", "Pa*s ", "Vapor Viscosity"),
    ("sk", "W/m-K ", "Solid Thermal Conductivity"),
    ("lk", "W/m-K ", "Liq Thermal Conductivity"),
    ("vk", "W/m-K ", "Vap Thermal Conductivity"),
    ("st", "N/m ", "Surface Tension"),
    ("sh", "J/kmol ", "Solid Enthalpy"),
    ("lh", "J/kmol ", "Liq Enthalpy"),
    ("vh", "J/kmol ", "Vap Enthalpy"),
];

/// What is known about one thermodynamic property name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropertyInfo {
    /// Name for [`Properties::thermo`], in lower case.
    pub name: &'static str,
    /// Units of the value.
    pub units: &'static str,
    /// Description.
    pub property: &'static str,
    /// True for a property that depends on temperature.
    pub temperature_dependent: bool,
}

/// The result of [`Properties::thermo`]: one parameter or variable for
/// each compound of the model (the dictionary that Python returns).
///
/// ```
/// use gekko::chemical::Properties;
/// use gekko::prelude::*;
///
/// let mut m = Gekko::new();
/// let mut c = Properties::new(&m);
/// c.compound(&mut m, "water").unwrap();
/// c.compound(&mut m, "hexane").unwrap();
/// let mw = c.thermo(&mut m, "mw");
/// assert_eq!(mw.units, Some("kg/kmol"));
/// let ratio = mw["hexane"] / mw["water"];
/// # let _ = ratio; m.cleanup();
/// ```
#[derive(Clone, Debug)]
pub struct Thermo {
    /// Name of the object in the model file, such as `thermo_1`.
    pub name: String,
    /// Property name in lower case, such as `lvp`.
    pub prop: String,
    /// Compound name and its property, in the order the compounds were
    /// added: a parameter for a temperature independent property, a
    /// variable for a temperature dependent one.
    pub values: Vec<(String, AnyQuantity)>,
    /// The temperature (K) of a temperature dependent property: the
    /// parameter or variable that was given, or the variable that was
    /// made for a number or an expression.
    pub t: Option<AnyQuantity>,
    /// Units of the property, `None` for a name that is not in the list.
    pub units: Option<&'static str>,
    /// Description of the property, `None` for a name that is not in the list.
    pub property: Option<&'static str>,
}

impl Thermo {
    /// The property of a compound, by the name it was added with. Of a
    /// compound that was added more than once, the last one.
    pub fn get(&self, compound: &str) -> Option<AnyQuantity> {
        self.values.iter().rev().find(|(name, _)| name == compound).map(|(_, q)| *q)
    }

    /// True for a temperature dependent property.
    pub fn temperature_dependent(&self) -> bool {
        self.t.is_some()
    }
}

impl Index<&str> for Thermo {
    type Output = AnyQuantity;

    /// The property of a compound.
    ///
    /// # Panics
    /// If the compound is not in the model. [`Thermo::get`] returns `None`
    /// instead.
    fn index(&self, compound: &str) -> &AnyQuantity {
        self.values
            .iter()
            .rev()
            .find(|(name, _)| name == compound)
            .map(|(_, q)| q)
            .unwrap_or_else(|| panic!("no compound named {compound:?} in this property"))
    }
}

/// Chemical compounds and their thermodynamic properties
/// (`chemical.Properties` in Python).
///
/// Compounds are named by IUPAC name (`1,2-ethanediol`), common name
/// (`ethylene glycol`), CAS number (`107-21-1`) or formula (`C2H6O2`).
/// APMonitor looks them up at the solve: a name that is not in its
/// database is an error of the solve, and APMonitor then writes the file
/// `compounds.txt` with the names it has.
///
/// ```
/// use gekko::chemical::Properties;
/// use gekko::prelude::*;
///
/// let mut m = Gekko::new();
/// let mut c = Properties::new(&m);
/// c.compound(&mut m, "water").unwrap();
/// c.compound(&mut m, "hexane").unwrap();
/// let mw = c.thermo(&mut m, "mw");            // molecular weight of each
/// let t = m.param(310.0);
/// let vp = c.thermo_at(&mut m, "lvp", t);     // vapor pressure at 310 K
/// # let _ = (mw, vp); m.cleanup();
/// ```
#[derive(Clone, Debug)]
pub struct Properties {
    model: u32,
    /// True once a property object exists: compounds come first.
    thermo_obj: bool,
}

impl Properties {
    /// Properties for the compounds of one model.
    pub fn new(m: &Gekko) -> Properties {
        Properties { model: m.id, thermo_obj: false }
    }

    /// The names that [`Properties::thermo`] knows, temperature
    /// independent ones first.
    pub fn property_names() -> impl Iterator<Item = &'static str> {
        CONSTANT_PROPERTIES.iter().chain(TEMPERATURE_PROPERTIES.iter()).map(|(name, _, _)| *name)
    }

    /// Units and description of a property name, in any letter case.
    /// `None` for a name that is not in the list.
    pub fn property_info(prop: &str) -> Option<PropertyInfo> {
        let prop = prop.to_lowercase();
        let find = |list: &'static [(&'static str, &'static str, &'static str)], temperature_dependent: bool| {
            list.iter().find(|(name, _, _)| *name == prop).map(|(name, units, property)| PropertyInfo {
                name,
                units,
                property,
                temperature_dependent,
            })
        };
        find(&CONSTANT_PROPERTIES, false).or_else(|| find(&TEMPERATURE_PROPERTIES, true))
    }

    fn check(&self, m: &Gekko) {
        assert!(self.model == m.id, "these properties belong to another model");
    }

    /// Add a compound to the model. A compound may be added more than
    /// once. All compounds are added before the first property: after it
    /// this is an error.
    pub fn compound(&mut self, m: &mut Gekko, name: &str) -> Result<()> {
        self.check(m);
        if self.thermo_obj {
            return Err(model_error(format!("Define compound ({name}) before creating a thermo object")));
        }
        m.compounds.push(name.to_string());
        Ok(())
    }

    /// A thermodynamic property of every compound (`thermo(prop)` in
    /// Python). For a temperature dependent property the temperature is
    /// 300 K: use [`Properties::thermo_at`] to give it.
    ///
    /// Temperature independent, one parameter for each compound:
    ///
    /// | name | property | units |
    /// |------|----------|-------|
    /// | `mw` | molecular weight | kg/kmol |
    /// | `tc` | critical temperature | K |
    /// | `pc` | critical pressure | Pa |
    /// | `vc` | critical volume | m^3/kmol |
    /// | `ccf` | critical compressibility factor | unitless |
    /// | `mp` | melting point | K |
    /// | `tpt` | triple point temperature | K |
    /// | `tpp` | triple point pressure | Pa |
    /// | `nbp` | normal boiling point | K |
    /// | `lmv` | liquid molar volume | m^3/kmol |
    /// | `ighf` | ideal gas heat of formation | J/kmol |
    /// | `iggf` | ideal gas Gibbs energy of formation | J/kmol |
    /// | `igae` | ideal gas absolute entropy | J/kmol-K |
    /// | `shf` | standard heat of formation | J/kmol |
    /// | `sgf` | standard Gibbs energy of formation | J/kmol |
    /// | `sae` | standard absolute entropy | J/kmol-K |
    /// | `hfmp` | heat of fusion at the melting point | J/kmol |
    /// | `snhc` | standard net heat of combustion | J/kmol |
    /// | `af` | acentric factor | unitless |
    /// | `rg` | radius of gyration | m |
    /// | `sp` | solubility parameter | (J/m^3)^0.5 |
    /// | `dm` | dipole moment | c*m |
    /// | `r` | van der Waals volume | m^3/kmol |
    /// | `q` | van der Waals area | m^2 |
    /// | `ri` | refractive index | unitless |
    /// | `fp` | flash point | K |
    /// | `lfl` | lower flammability limit | K |
    /// | `ufl` | upper flammability limit | K |
    /// | `lflt` | lower flammability limit temperature | K |
    /// | `uflt` | upper flammability limit temperature | K |
    /// | `ait` | auto ignition temperature | K |
    ///
    /// Temperature dependent, one variable for each compound:
    ///
    /// | name | property | units |
    /// |------|----------|-------|
    /// | `sd` | solid density | kmol/m^3 |
    /// | `ld` | liquid density | kmol/m^3 |
    /// | `svp` | solid vapor pressure | Pa |
    /// | `lvp` | liquid vapor pressure | Pa |
    /// | `hvap` | heat of vaporization | J/kmol |
    /// | `scp` | solid heat capacity | J/kmol-K |
    /// | `lcp` | liquid heat capacity | J/kmol-K |
    /// | `igcp` | ideal gas heat capacity | J/kmol-K |
    /// | `svc` | second virial coefficient | m^3/kmol |
    /// | `lv` | liquid viscosity | Pa*s |
    /// | `vv` | vapor viscosity | Pa*s |
    /// | `sk` | solid thermal conductivity | W/m-K |
    /// | `lk` | liquid thermal conductivity | W/m-K |
    /// | `vk` | vapor thermal conductivity | W/m-K |
    /// | `st` | surface tension | N/m |
    /// | `sh` | solid enthalpy | J/kmol |
    /// | `lh` | liquid enthalpy | J/kmol |
    /// | `vh` | vapor enthalpy | J/kmol |
    ///
    /// The name is used in lower case. As in Python a name that is not in
    /// these lists is not an error here: the object `thermo_<name>` is
    /// written and APMonitor reports the error at the solve.
    /// [`Properties::property_info`] tells whether a name is known.
    pub fn thermo(&mut self, m: &mut Gekko, prop: &str) -> Thermo {
        self.thermo_at(m, prop, 300.0)
    }

    /// A thermodynamic property of every compound at a temperature in K
    /// (`thermo(prop, T)` in Python).
    ///
    /// A parameter or variable is connected as it is. For a number or an
    /// expression a variable is made and set equal to it. The temperature
    /// is not used for a temperature independent property.
    pub fn thermo_at(&mut self, m: &mut Gekko, prop: &str, t: impl Into<Expr>) -> Thermo {
        self.check(m);
        self.thermo_obj = true;
        let prop = prop.to_lowercase();
        let info = Properties::property_info(&prop);
        let temperature_dependent = info.is_some_and(|i| i.temperature_dependent);
        let tin = if temperature_dependent { Some(as_quantity(m, t.into(), None)) } else { None };

        let name = format!("thermo_{}", m.objects.len() + 1);
        m.objects.push(format!("{name}=thermo_{prop}"));

        let compounds = m.compounds.clone();
        let mut values = Vec::with_capacity(compounds.len());
        for (i, compound) in compounds.into_iter().enumerate() {
            let y: AnyQuantity = if temperature_dependent { m.var(()).into() } else { m.param(()).into() };
            connect_quantity(m, y, &format!("{name}.{prop}[{}]", i + 1));
            values.push((compound, y));
        }
        if let Some(tin) = tin {
            connect_quantity(m, tin, &format!("{name}.T"));
        }
        Thermo { name, prop, values, t: tin, units: info.map(|i| i.units), property: info.map(|i| i.property) }
    }
}

// ------------------------------------------------------------------- names

/// A flowsheet object or the name of one: what [`Flowsheet::connect`],
/// [`Flowsheet::set_phase`] and the `sn` and `rn` arguments accept.
///
/// Implemented for the objects, for text (`&str`, `String`: the name of an
/// object or of one of its streams, such as `mixer1.outlet`) and for `()`,
/// the empty name.
pub trait ObjectName {
    /// Name in the model file.
    fn object_name(&self) -> &str;
}

impl ObjectName for str {
    fn object_name(&self) -> &str {
        self
    }
}

impl ObjectName for String {
    fn object_name(&self) -> &str {
        self
    }
}

impl ObjectName for () {
    fn object_name(&self) -> &str {
        ""
    }
}

impl<T: ObjectName + ?Sized> ObjectName for &T {
    fn object_name(&self) -> &str {
        (**self).object_name()
    }
}

macro_rules! object_name {
    ($($name:ident),*) => {$(
        impl ObjectName for $name {
            fn object_name(&self) -> &str { &self.name }
        }
    )*};
}
object_name!(
    ReserveObj,
    StreamObj,
    FlashObj,
    MassObj,
    MassflowObj,
    MolarflowObj,
    MixerObj,
    PidObj,
    PumpObj,
    ReactorObj,
    RecoveryObj,
    SplitterObj,
    StageObj,
    StreamLagObj,
    VesselObj
);

/// The stream or reserve that a mass or flow object reads: the object
/// that the call made, or the name that the caller gave.
#[derive(Clone, Debug)]
pub enum Attached<T> {
    /// Made by the call.
    Object(T),
    /// Named by the caller.
    Name(String),
}

impl<T: ObjectName> Attached<T> {
    /// Name in the model file.
    pub fn name(&self) -> &str {
        match self {
            Attached::Object(object) => object.object_name(),
            Attached::Name(name) => name,
        }
    }

    /// The object, when the call made it.
    pub fn object(&self) -> Option<&T> {
        match self {
            Attached::Object(object) => Some(object),
            Attached::Name(_) => None,
        }
    }
}

impl<T: ObjectName> ObjectName for Attached<T> {
    fn object_name(&self) -> &str {
        self.name()
    }
}

/// Phase of a stream or reserve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Solid.
    Solid,
    /// Liquid.
    Liquid,
    /// Vapor.
    Vapor,
}

impl Phase {
    /// `solid`, `liquid` or `vapor`.
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Solid => "solid",
            Phase::Liquid => "liquid",
            Phase::Vapor => "vapor",
        }
    }

    /// Solid, liquid and vapor fraction.
    fn fractions(self) -> [u8; 3] {
        match self {
            Phase::Solid => [1, 0, 0],
            Phase::Liquid => [0, 1, 0],
            Phase::Vapor => [0, 0, 1],
        }
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Phase {
    type Err = GekkoError;

    /// `solid`, `liquid` or `vapor` in any letter case.
    fn from_str(text: &str) -> Result<Phase> {
        match text.to_lowercase().as_str() {
            "solid" => Ok(Phase::Solid),
            "liquid" => Ok(Phase::Liquid),
            "vapor" => Ok(Phase::Vapor),
            _ => Err(model_error("Phase must be a string: solid, liquid, or vapor")),
        }
    }
}

// ----------------------------------------------------------------- objects

/// A molar holdup, from [`Flowsheet::reserve`].
#[derive(Clone, Debug)]
pub struct ReserveObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Pressure (Pa). `None` at stream level 0.
    pub p: Option<AnyQuantity>,
    /// Temperature (K). `None` at stream level 0.
    pub t: Option<AnyQuantity>,
    /// Molar holdup (kmol).
    pub n: AnyQuantity,
    /// Mole fraction of each compound.
    pub x: Vec<AnyQuantity>,
    /// Phase. `None` at stream level 0.
    pub phase: Option<Phase>,
}

/// A stream, from [`Flowsheet::stream`].
#[derive(Clone, Debug)]
pub struct StreamObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Pressure (Pa). `None` at stream level 0.
    pub p: Option<AnyQuantity>,
    /// Temperature (K). `None` at stream level 0.
    pub t: Option<AnyQuantity>,
    /// Molar flow rate (kmol/sec).
    pub ndot: AnyQuantity,
    /// Mole fraction of each compound.
    pub x: Vec<AnyQuantity>,
    /// Phase. `None` at stream level 0.
    pub phase: Option<Phase>,
}

/// A flash drum, from [`Flowsheet::flash`] or [`Flowsheet::flash_column`].
#[derive(Clone, Debug)]
pub struct FlashObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Pressure (Pa).
    pub p: AnyQuantity,
    /// Temperature (K).
    pub t: AnyQuantity,
    /// Heat input (J/sec).
    pub q: AnyQuantity,
    /// Activity coefficient of each compound.
    pub gamma: Vec<AnyQuantity>,
    /// Molar holdup (kmol) of a flash column. `None` for a flash.
    pub n: Option<AnyQuantity>,
    /// Name of the inlet stream.
    pub inlet: String,
    /// Name of the molar holdup of a flash column. `None` for a flash.
    pub reserve: Option<String>,
    /// Name of the vapor outlet stream.
    pub vapor: String,
    /// Name of the liquid outlet stream.
    pub liquid: String,
}

/// The mass of a molar holdup, from [`Flowsheet::mass`].
#[derive(Clone, Debug)]
pub struct MassObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Mass (kg).
    pub m: AnyQuantity,
    /// The reserve whose mass this is.
    pub reserve: Attached<ReserveObj>,
}

/// The mass flow of a stream, from [`Flowsheet::massflow`] or
/// [`Flowsheet::massflows`].
#[derive(Clone, Debug)]
pub struct MassflowObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Mass flow (kg/sec).
    pub mdot: AnyQuantity,
    /// Mass flow of each compound (kg/sec). Empty from `massflow`.
    pub mdoti: Vec<AnyQuantity>,
    /// The stream whose flow this is.
    pub stream: Attached<StreamObj>,
}

/// The molar flow of each compound of a stream, from
/// [`Flowsheet::molarflows`].
#[derive(Clone, Debug)]
pub struct MolarflowObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Molar flow of each compound (kmol/sec).
    pub ndoti: Vec<AnyQuantity>,
    /// The stream whose flows these are.
    pub stream: Attached<StreamObj>,
}

/// A mixer of streams, from [`Flowsheet::mixer`].
#[derive(Clone, Debug)]
pub struct MixerObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Names of the inlet streams.
    pub inlet: Vec<String>,
    /// Name of the outlet stream.
    pub outlet: String,
}

/// A PID controller, from [`Flowsheet::pid`] (`PIDObj` in Python).
#[derive(Clone, Debug)]
pub struct PidObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Controller output (u).
    pub co: AnyQuantity,
    /// Process variable (y).
    pub pv: AnyQuantity,
    /// Set point of the process variable (ysp).
    pub sp: AnyQuantity,
    /// Proportional constant (`Kc` in Python).
    pub kc: AnyQuantity,
    /// Integral time constant (`tauI` in Python).
    pub tau_i: AnyQuantity,
    /// Derivative time constant (`tauD` in Python).
    pub tau_d: AnyQuantity,
    /// Integral term.
    pub i: AnyQuantity,
}

/// A pump, from [`Flowsheet::pump`].
#[derive(Clone, Debug)]
pub struct PumpObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Change in pressure (Pa).
    pub dp: AnyQuantity,
    /// Name of the inlet stream.
    pub inlet: String,
    /// Name of the outlet stream.
    pub outlet: String,
}

/// A reactor, from [`Flowsheet::reactor`]: a vessel with generation of
/// species (+) or consumption (-) and heat of reaction.
#[derive(Clone, Debug)]
pub struct ReactorObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Volume (m^3).
    pub v: AnyQuantity,
    /// Heat input (J/sec).
    pub q: AnyQuantity,
    /// Heat generation by reaction (J/sec).
    pub qr: AnyQuantity,
    /// Mole generation (kmol/sec).
    pub r: AnyQuantity,
    /// Mole generation of each compound (kmol/sec).
    pub rx: Vec<AnyQuantity>,
    /// Names of the inlet streams.
    pub inlet: Vec<String>,
    /// Name of the molar holdup.
    pub reserve: String,
    /// Name of the outlet stream.
    pub outlet: String,
}

/// A separation of compounds into two streams, from [`Flowsheet::recovery`].
#[derive(Clone, Debug)]
pub struct RecoveryObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Fraction of each compound that goes to the first outlet (0-1).
    pub split: Vec<AnyQuantity>,
    /// Name of the inlet stream.
    pub inlet: String,
    /// Names of the two outlet streams.
    pub outlet: Vec<String>,
}

/// A splitter, from [`Flowsheet::splitter`]: the flow is divided, the
/// mole fractions stay the same.
#[derive(Clone, Debug)]
pub struct SplitterObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Fraction of the flow to each outlet (0-1). The last one is a
    /// variable: the remainder.
    pub split: Vec<AnyQuantity>,
    /// Name of the inlet stream.
    pub inlet: String,
    /// Names of the outlet streams.
    pub outlet: Vec<String>,
}

/// One equilibrium stage of a distillation column, from [`Flowsheet::stage`].
#[derive(Clone, Debug)]
pub struct StageObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Name of the inlet liquid stream.
    pub l_in: String,
    /// Name of the outlet liquid stream.
    pub l_out: String,
    /// Name of the inlet vapor stream.
    pub v_in: String,
    /// Name of the outlet vapor stream.
    pub v_out: String,
    /// Heat addition (+) or loss (-) rate. `None` for the index-1 form.
    pub q: Option<AnyQuantity>,
    /// Pressure drop below the stage. `None` for the index-1 form.
    pub dp_in_liq: Option<AnyQuantity>,
    /// Pressure drop above the stage. `None` for the index-1 form.
    pub dp_in_vap: Option<AnyQuantity>,
}

/// A first-order lag of a stream, from [`Flowsheet::stream_lag`].
#[derive(Clone, Debug)]
pub struct StreamLagObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Time constant (sec).
    pub tau: AnyQuantity,
    /// Name of the inlet stream.
    pub inlet: String,
    /// Name of the outlet stream.
    pub outlet: String,
}

/// A vessel with inlets, mixing and an outlet, from [`Flowsheet::vessel`].
#[derive(Clone, Debug)]
pub struct VesselObj {
    /// Name of the object in the model file.
    pub name: String,
    /// Volume (m^3).
    pub v: AnyQuantity,
    /// Heat input (J/sec).
    pub q: AnyQuantity,
    /// Names of the inlet streams.
    pub inlet: Vec<String>,
    /// Name of the molar holdup.
    pub reserve: String,
    /// Name of the outlet stream.
    pub outlet: String,
}

// --------------------------------------------------------------- flowsheet

/// Flowsheet objects of a model (`chemical.Flowsheet` in Python).
///
/// Creating it sets the option `STREAM_LEVEL`: 1 for streams with
/// pressure, temperature, molar flow and mole fractions, which flash and
/// other vapor-liquid calculations need, or 0 for streams with molar flow
/// and mole fractions only.
///
/// ```
/// use gekko::chemical::{Flowsheet, Properties};
/// use gekko::prelude::*;
///
/// let mut m = Gekko::new();
/// let mut c = Properties::new(&m);
/// c.compound(&mut m, "propane").unwrap();
/// c.compound(&mut m, "water").unwrap();
/// let f = Flowsheet::new(&mut m, 1);
/// let mix = f.mixer(&mut m, 2);
/// let spl = f.splitter(&mut m, 2);
/// f.connect(&mut m, &mix.outlet, &spl.inlet);
/// # m.cleanup();
/// ```
#[derive(Clone, Debug)]
pub struct Flowsheet {
    model: u32,
    /// Stream level as given.
    sl: i64,
}

impl Flowsheet {
    /// Flowsheet objects for one model. `stream_level` 1 or more is for
    /// pressure and energy balances (Python's default), less is for
    /// compositions only.
    pub fn new(m: &mut Gekko, stream_level: i64) -> Flowsheet {
        m.options.stream_level = if stream_level >= 1 { 1 } else { 0 };
        Flowsheet { model: m.id, sl: stream_level }
    }

    /// The stream level this was created with.
    pub fn stream_level(&self) -> i64 {
        self.sl
    }

    fn check(&self, m: &Gekko) {
        assert!(self.model == m.id, "this flowsheet belongs to another model");
    }

    /// Add an object of an APMonitor type, with a size for the types that
    /// have one (`Mixer(3)`). Returns its name: the type in lower case and
    /// the number of the object in the model.
    pub fn add_obj(&self, m: &mut Gekko, name: &str, n: Option<usize>) -> String {
        self.check(m);
        let x = format!("{}{}", name.to_lowercase(), m.objects.len() + 1);
        match n {
            None => m.objects.push(format!("{x}={name}")),
            Some(n) => m.objects.push(format!("{x}={name}({n})")),
        }
        x
    }

    /// Default fraction: one over the number of compounds, or 1 when
    /// there are none.
    pub fn dfrac(&self, m: &Gekko) -> f64 {
        self.check(m);
        1.0 / (m.compounds.len() as f64).max(1.0)
    }

    /// A parameter or variable for one input of an object.
    ///
    /// * `x`: `None` makes a parameter (`fixed`) or a variable with the
    ///   value `val`. A parameter or variable is used as it is. For
    ///   anything else a variable with the value `val` is made and set
    ///   equal to `x`.
    /// * `cn`: name to connect to, or the empty text for no connection.
    pub fn cxn(&self, m: &mut Gekko, x: Option<Expr>, val: impl Into<Num>, cn: &str, fixed: bool) -> AnyQuantity {
        self.check(m);
        let val: Num = val.into();
        let x = match x {
            None => new_quantity(m, val, fixed),
            Some(x) => as_quantity(m, x, Some(val)),
        };
        if !cn.is_empty() {
            connect_quantity(m, x, cn);
        }
        x
    }

    /// [`Flowsheet::cxn`] for a list with one item for each compound:
    /// an empty list makes the parameters or variables, and `cn` is
    /// connected with the numbers `[1]` to `[n]`.
    pub fn cxnl(
        &self,
        m: &mut Gekko,
        x: Vec<Expr>,
        val: impl Into<Num>,
        cn: &str,
        fixed: bool,
    ) -> Result<Vec<AnyQuantity>> {
        self.check(m);
        let val: Num = val.into();
        let nc = m.compounds.len();
        let x: Vec<AnyQuantity> = if x.is_empty() {
            (0..nc).map(|_| new_quantity(m, val, fixed)).collect()
        } else {
            if x.len() != nc {
                return Err(model_error(format!("Error: array length must match number of declared compounds: {nc}")));
            }
            x.into_iter().map(|xi| as_quantity(m, xi, Some(val))).collect()
        };
        if !cn.is_empty() {
            for (i, xi) in x.iter().enumerate() {
                connect_quantity(m, *xi, &format!("{cn}[{}]", i + 1));
            }
        }
        Ok(x)
    }

    /// Connect two objects or streams: every variable of the second is
    /// joined to the variable of the first with the same name. The first
    /// one gives the properties of the joined stream.
    pub fn connect(&self, m: &mut Gekko, s1: impl ObjectName, s2: impl ObjectName) {
        self.check(m);
        m.connections.push(format!("{}.*={}.*", s1.object_name(), s2.object_name()));
    }

    fn connect_phase(&self, m: &mut Gekko, name: &str, phase: Phase) {
        let [solid, liquid, vapor] = phase.fractions();
        m.connections.push(format!("{name}.sfrc={solid}"));
        m.connections.push(format!("{name}.lfrc={liquid}"));
        m.connections.push(format!("{name}.vfrc={vapor}"));
    }

    /// Set the phase of a stream or reserve: `solid`, `liquid` or `vapor`
    /// in any letter case. Anything else is an error.
    pub fn set_phase(&self, m: &mut Gekko, y: impl ObjectName, phase: &str) -> Result<Phase> {
        self.check(m);
        let phase: Phase = phase.parse()?;
        self.connect_phase(m, y.object_name(), phase);
        Ok(phase)
    }

    /// Pressure, temperature and phase of a stream or reserve at stream
    /// level 1.
    fn state(
        &self,
        m: &mut Gekko,
        name: &str,
        fixed: bool,
    ) -> (Option<AnyQuantity>, Option<AnyQuantity>, Option<Phase>) {
        if self.sl < 1 {
            return (None, None, None);
        }
        let p = self.cxn(m, None, 101325.0, &format!("{name}.P"), fixed);
        let t = self.cxn(m, None, 300.0, &format!("{name}.T"), fixed);
        self.connect_phase(m, name, Phase::Liquid);
        (Some(p), Some(t), Some(Phase::Liquid))
    }

    /// Mole fractions of a stream or reserve. The last one is not
    /// connected: when it is a variable it is one minus the others.
    fn mole_fractions(&self, m: &mut Gekko, name: &str, fixed: bool) -> Result<Vec<AnyQuantity>> {
        let default = self.dfrac(m);
        let x = self.cxnl(m, Vec::new(), default, "", fixed)?;
        // Python reads the last item of the list here
        let (last, others) = x.split_last().ok_or_else(|| model_error("list index out of range"))?;
        if last.is_variable() {
            let total: Expr = others.iter().sum();
            m.equation(last.eq(1 - total));
        }
        for (i, xi) in others.iter().enumerate() {
            connect_quantity(m, *xi, &format!("{name}.x[{}]", i + 1));
        }
        Ok(x)
    }

    /// A molar holdup (`reserve(fixed=False)` in Python) with pressure,
    /// temperature, moles and mole fractions: parameters when `fixed`,
    /// otherwise variables. The model needs at least one compound.
    pub fn reserve(&self, m: &mut Gekko, fixed: bool) -> Result<ReserveObj> {
        let name = self.add_obj(m, "Reserve", None);
        let (p, t, phase) = self.state(m, &name, fixed);
        let n = self.cxn(m, None, 1.0, &format!("{name}.n"), fixed);
        let x = self.mole_fractions(m, &name, fixed)?;
        Ok(ReserveObj { name, p, t, n, x, phase })
    }

    /// A stream (`stream(fixed=True)` in Python) with pressure,
    /// temperature, molar flow and mole fractions: parameters when
    /// `fixed`, otherwise variables. The model needs at least one compound.
    pub fn stream(&self, m: &mut Gekko, fixed: bool) -> Result<StreamObj> {
        let name = self.add_obj(m, "Feed", None);
        let (p, t, phase) = self.state(m, &name, fixed);
        let ndot = self.cxn(m, None, 1.0, &format!("{name}.ndot"), fixed);
        let x = self.mole_fractions(m, &name, fixed)?;
        Ok(StreamObj { name, p, t, ndot, x, phase })
    }

    fn need_stream_level(&self) -> Result<()> {
        if self.sl == 0 {
            return Err(model_error("Stream level required >=1 for flash calculation"));
        }
        Ok(())
    }

    /// A flash drum: an inlet stream that separates into a vapor and a
    /// liquid outlet stream. Needs stream level 1.
    pub fn flash(&self, m: &mut Gekko) -> Result<FlashObj> {
        let name = self.add_obj(m, "Flash", None);
        self.need_stream_level()?;
        let inlet = format!("{name}.inlet");
        let vapor = format!("{name}.outlet_vap");
        let liquid = format!("{name}.outlet_liq");
        let p = self.cxn(m, None, 101325.0, &format!("{inlet}.P"), true);
        let t = self.cxn(m, None, 300.0, &format!("{liquid}.T"), false);
        let q = self.cxn(m, None, 0.0, &format!("{name}.Q"), true);
        let gamma = self.cxnl(m, Vec::new(), 1.0, &format!("{name}.gamma"), true)?;
        Ok(FlashObj { name, p, t, q, gamma, n: None, inlet, reserve: None, vapor, liquid })
    }

    /// A flash drum with a molar holdup. Needs stream level 1.
    pub fn flash_column(&self, m: &mut Gekko) -> Result<FlashObj> {
        let name = self.add_obj(m, "Flash_Column", None);
        self.need_stream_level()?;
        let inlet = format!("{name}.feed");
        let reserve = format!("{name}.holdup.reserve");
        let vapor = format!("{name}.flash.outlet_vap");
        let liquid = format!("{name}.flash.outlet_liq");
        let p = self.cxn(m, None, 101325.0, &format!("{inlet}.P"), true);
        let t = self.cxn(m, None, 300.0, &format!("{liquid}.T"), false);
        let q = self.cxn(m, None, 0.0, &format!("{name}.flash.Q"), true);
        let n = self.cxn(m, None, 1.0, &format!("{reserve}.n"), true);
        let gamma = self.cxnl(m, Vec::new(), 1.0, &format!("{name}.flash.gamma"), true)?;
        Ok(FlashObj { name, p, t, q, gamma, n: Some(n), inlet, reserve: Some(reserve), vapor, liquid })
    }

    /// The reserve of a mass object: a new fixed one, or the named one.
    fn attach_reserve(&self, m: &mut Gekko, rn: &str, port: &str) -> Result<Attached<ReserveObj>> {
        if rn.is_empty() {
            let reserve = self.reserve(m, true)?;
            self.connect(m, &reserve, port);
            Ok(Attached::Object(reserve))
        } else {
            self.connect(m, rn, port);
            Ok(Attached::Name(rn.to_string()))
        }
    }

    /// The stream of a flow object: a new fixed one, or the named one.
    fn attach_stream(&self, m: &mut Gekko, sn: &str, port: &str) -> Result<Attached<StreamObj>> {
        if sn.is_empty() {
            let stream = self.stream(m, true)?;
            self.connect(m, &stream, port);
            Ok(Attached::Object(stream))
        } else {
            self.connect(m, sn, port);
            Ok(Attached::Name(sn.to_string()))
        }
    }

    /// The mass (kg) of a molar holdup (`mass(rn=...)` in Python).
    ///
    /// `rn` is a reserve or the name of one. With `()` or the empty name
    /// a reserve with parameters is made.
    pub fn mass(&self, m: &mut Gekko, rn: impl ObjectName) -> Result<MassObj> {
        self.mass_object(m, None, rn.object_name())
    }

    /// [`Flowsheet::mass`] with the mass given (`mass(y, rn)` in Python
    /// with `y.m` set): a parameter or variable is connected as it is,
    /// and for a number or an expression a variable is made and set equal
    /// to it.
    pub fn mass_with(&self, m: &mut Gekko, mass: impl Into<Expr>, rn: impl ObjectName) -> Result<MassObj> {
        self.mass_object(m, Some(mass.into()), rn.object_name())
    }

    fn mass_object(&self, m: &mut Gekko, mass: Option<Expr>, rn: &str) -> Result<MassObj> {
        let name = self.add_obj(m, "Mass", None);
        let reserve = self.attach_reserve(m, rn, &format!("{name}.acc"))?;
        let mass = self.cxn(m, mass, 1.0, &format!("{name}.m"), false);
        Ok(MassObj { name, m: mass, reserve })
    }

    /// The mass flow (kg/sec) of a stream (`massflow(sn=...)` in Python).
    ///
    /// `sn` is a stream or the name of one, such as the outlet of a
    /// mixer. With `()` or the empty name a stream with parameters is made.
    pub fn massflow(&self, m: &mut Gekko, sn: impl ObjectName) -> Result<MassflowObj> {
        self.massflow_object(m, None, sn.object_name())
    }

    /// [`Flowsheet::massflow`] with the mass flow given (`massflow(y, sn)`
    /// in Python with `y.mdot` set).
    pub fn massflow_with(&self, m: &mut Gekko, mdot: impl Into<Expr>, sn: impl ObjectName) -> Result<MassflowObj> {
        self.massflow_object(m, Some(mdot.into()), sn.object_name())
    }

    fn massflow_object(&self, m: &mut Gekko, mdot: Option<Expr>, sn: &str) -> Result<MassflowObj> {
        let name = self.add_obj(m, "Massflow", None);
        let stream = self.attach_stream(m, sn, &format!("{name}.stream"))?;
        let mdot = self.cxn(m, mdot, 1.0, &format!("{name}.mdot"), false);
        Ok(MassflowObj { name, mdot, mdoti: Vec::new(), stream })
    }

    /// The mass flow (kg/sec) of a stream and of each of its compounds
    /// (`massflows(sn=...)` in Python). `sn` as for [`Flowsheet::massflow`].
    pub fn massflows(&self, m: &mut Gekko, sn: impl ObjectName) -> Result<MassflowObj> {
        self.massflows_object(m, None, Vec::new(), sn.object_name())
    }

    /// [`Flowsheet::massflows`] with flows given (`massflows(y, sn)` in
    /// Python with `y.mdot` or `y.mdoti` set). `mdot` is the total or
    /// `None`. `mdoti` has one item for each compound, or is empty.
    pub fn massflows_with(
        &self,
        m: &mut Gekko,
        mdot: Option<Expr>,
        mdoti: Vec<Expr>,
        sn: impl ObjectName,
    ) -> Result<MassflowObj> {
        self.massflows_object(m, mdot, mdoti, sn.object_name())
    }

    fn massflows_object(&self, m: &mut Gekko, mdot: Option<Expr>, mdoti: Vec<Expr>, sn: &str) -> Result<MassflowObj> {
        let name = self.add_obj(m, "Massflows", None);
        let stream = self.attach_stream(m, sn, &format!("{name}.stream"))?;
        let mdot = self.cxn(m, mdot, 1.0, &format!("{name}.mdot"), false);
        let default = self.dfrac(m);
        let mdoti = self.cxnl(m, mdoti, default, &format!("{name}.mdoti"), false)?;
        Ok(MassflowObj { name, mdot, mdoti, stream })
    }

    /// The molar flow (kmol/sec) of each compound of a stream
    /// (`molarflows(sn=...)` in Python). `sn` as for [`Flowsheet::massflow`].
    pub fn molarflows(&self, m: &mut Gekko, sn: impl ObjectName) -> Result<MolarflowObj> {
        self.molarflows_object(m, Vec::new(), sn.object_name())
    }

    /// [`Flowsheet::molarflows`] with the flows given (`molarflows(y, sn)`
    /// in Python with `y.ndoti` set): one item for each compound.
    pub fn molarflows_with(&self, m: &mut Gekko, ndoti: Vec<Expr>, sn: impl ObjectName) -> Result<MolarflowObj> {
        self.molarflows_object(m, ndoti, sn.object_name())
    }

    fn molarflows_object(&self, m: &mut Gekko, ndoti: Vec<Expr>, sn: &str) -> Result<MolarflowObj> {
        let name = self.add_obj(m, "Molarflows", None);
        let stream = self.attach_stream(m, sn, &format!("{name}.stream"))?;
        let default = self.dfrac(m);
        let ndoti = self.cxnl(m, ndoti, default, &format!("{name}.ndoti"), false)?;
        Ok(MolarflowObj { name, ndoti, stream })
    }

    fn inlets(name: &str, ni: usize) -> Vec<String> {
        (1..=ni).map(|i| format!("{name}.inlet[{i}]")).collect()
    }

    /// A mixer of `ni` inlet streams into one outlet stream (Python's
    /// default is 2).
    pub fn mixer(&self, m: &mut Gekko, ni: usize) -> MixerObj {
        let name = self.add_obj(m, "Mixer", Some(ni));
        let inlet = Flowsheet::inlets(&name, ni);
        let outlet = format!("{name}.outlet");
        MixerObj { name, inlet, outlet }
    }

    /// A PID (proportional integral derivative) controller.
    ///
    /// In the time domain the controller is
    ///
    /// `u(t) = Kc*(ysp-y(t)) + (Kc/tauI)*integral(ysp-y(t))dt + Kc*tauD*dy(t)/dt`
    ///
    /// APMonitor writes it as two equations, with the integral as a
    /// variable and the integral time constant multiplied through so that
    /// a small one does not divide by zero:
    ///
    /// `0 = -u*tauI + Kc*((ysp-y)*tauI + i + tauD*(dy/dt)*tauI)` and
    /// `0 = di/dt - (ysp-y)`
    pub fn pid(&self, m: &mut Gekko) -> PidObj {
        let name = self.add_obj(m, "PID", None);
        let co = self.cxn(m, None, 0.0, &format!("{name}.u"), false);
        let pv = self.cxn(m, None, 0.0, &format!("{name}.y"), false);
        let sp = self.cxn(m, None, 0.0, &format!("{name}.ysp"), true);
        let kc = self.cxn(m, None, 0.0, &format!("{name}.Kc"), true);
        let tau_i = self.cxn(m, None, 0.0, &format!("{name}.tauI"), true);
        let tau_d = self.cxn(m, None, 0.0, &format!("{name}.tauD"), true);
        let i = self.cxn(m, None, 0.0, &format!("{name}.i"), false);
        PidObj { name, co, pv, sp, kc, tau_i, tau_d, i }
    }

    /// A pump: changes the pressure of a stream.
    pub fn pump(&self, m: &mut Gekko) -> PumpObj {
        let name = self.add_obj(m, "Pump", None);
        let dp = self.cxn(m, None, 0.0, &format!("{name}.dp"), true);
        let inlet = format!("{name}.inlet");
        let outlet = format!("{name}.outlet");
        PumpObj { name, dp, inlet, outlet }
    }

    /// A reactor with `ni` inlet streams (Python's default is 1): a
    /// vessel with generation (+) or consumption (-) of each compound and
    /// heat from exothermic (+) or endothermic (-) reactions.
    pub fn reactor(&self, m: &mut Gekko, ni: usize) -> Result<ReactorObj> {
        let name = self.add_obj(m, "Reactor", Some(ni));
        let v = self.cxn(m, None, 1.0, &format!("{name}.V"), true);
        let q = self.cxn(m, None, 0.0, &format!("{name}.Q"), true);
        let qr = self.cxn(m, None, 0.0, &format!("{name}.Qr"), true);
        let r = self.cxn(m, None, 0.0, &format!("{name}.r"), false);
        let rx = self.cxnl(m, Vec::new(), 0.0, &format!("{name}.r"), true)?;
        let inlet = Flowsheet::inlets(&name, ni);
        let reserve = format!("{name}.acc");
        let outlet = format!("{name}.outlet");
        Ok(ReactorObj { name, v, q, qr, r, rx, inlet, reserve, outlet })
    }

    /// A separation of the compounds of a stream into two outlet streams:
    /// a general form of any separation process (membrane, filter ...).
    pub fn recovery(&self, m: &mut Gekko) -> Result<RecoveryObj> {
        let name = self.add_obj(m, "Recovery", None);
        let split = self.cxnl(m, Vec::new(), 1.0, &format!("{name}.split"), true)?;
        let inlet = format!("{name}.inlet");
        let outlet = (1..=2).map(|i| format!("{name}.outlet[{i}]")).collect();
        Ok(RecoveryObj { name, split, inlet, outlet })
    }

    /// A splitter of one stream into `no` outlet streams with the same
    /// mole fractions. At least 2 (Python's default). The split fractions
    /// are equal parameters, and the last one a variable.
    pub fn splitter(&self, m: &mut Gekko, no: usize) -> SplitterObj {
        let no = no.max(2);
        let name = self.add_obj(m, "Splitter", Some(no));
        let sf = 1.0 / no as f64;
        let mut split = Vec::with_capacity(no);
        for i in 0..no {
            let s = new_quantity(m, Num::Float(sf), i != no - 1);
            connect_quantity(m, s, &format!("{name}.split[{}]", i + 1));
            split.push(s);
        }
        let inlet = format!("{name}.inlet");
        let outlet = (1..=no).map(|i| format!("{name}.outlet[{i}]")).collect();
        SplitterObj { name, split, inlet, outlet }
    }

    /// One equilibrium stage (tray or packing height) of a distillation
    /// column. `opt` 2 is the index-2 form of the equations (Python's
    /// default), with heat rate and pressure drops as parameters. Any
    /// other value is the index-1 form.
    pub fn stage(&self, m: &mut Gekko, opt: i64) -> StageObj {
        let name = self.add_obj(m, if opt == 2 { "stage_2" } else { "stage_1" }, None);
        let l_in = format!("{name}.l_in");
        let l_out = format!("{name}.l_out");
        let v_in = format!("{name}.v_in");
        let v_out = format!("{name}.v_out");
        let (q, dp_in_liq, dp_in_vap) = if opt == 2 {
            (
                Some(self.cxn(m, None, 0.0, &format!("{name}.q"), true)),
                Some(self.cxn(m, None, 0.0, &format!("{name}.dp_in_liq"), true)),
                Some(self.cxn(m, None, 0.0, &format!("{name}.dp_in_vap"), true)),
            )
        } else {
            (None, None, None)
        };
        StageObj { name, l_in, l_out, v_in, v_out, q, dp_in_liq, dp_in_vap }
    }

    /// A first-order lag of a stream, as blending in a vessel gives. The
    /// time constant is about the volume over the volumetric flow.
    pub fn stream_lag(&self, m: &mut Gekko) -> StreamLagObj {
        let name = self.add_obj(m, "Stream_Lag", None);
        let tau = self.cxn(m, None, 1.0, &format!("{name}.tau"), true);
        let inlet = format!("{name}.inlet");
        let outlet = format!("{name}.outlet");
        StreamLagObj { name, tau, inlet, outlet }
    }

    /// A vessel with `ni` inlet streams (Python's default is 1), mixing
    /// and an outlet. `mass` is true for mass flows in place of molar
    /// flows.
    pub fn vessel(&self, m: &mut Gekko, ni: usize, mass: bool) -> VesselObj {
        let name = self.add_obj(m, if mass { "Vesselm" } else { "Vessel" }, Some(ni));
        let v = self.cxn(m, None, 1.0, &format!("{name}.V"), true);
        let q = self.cxn(m, None, 0.0, &format!("{name}.Q"), true);
        let inlet = Flowsheet::inlets(&name, ni);
        let reserve = format!("{name}.acc");
        let outlet = format!("{name}.outlet");
        VesselObj { name, v, q, inlet, reserve, outlet }
    }
}
