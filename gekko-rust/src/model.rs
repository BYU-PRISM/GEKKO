//! The model: declarations, equations, objectives and connections.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::ops::{Index, IndexMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::error::{GekkoError, Result};
use crate::expr::{Expr, Names, PyClass, Relation, Sym, SymKind};
use crate::num::Num;
use crate::options::Options;
use crate::value::{Series, Value};
use crate::vars::{
    Base, Const, ConstData, Cv, CvData, Fv, FvData, Init, Intermediate, IntermediateData, Mv, MvData, Param,
    ParamSlot, Quantity, Sv, SvData, Var, VarSlot,
};

static MODEL_COUNT: AtomicU32 = AtomicU32::new(0);

/// Default server for remote solves.
pub const DEFAULT_SERVER: &str = "https://byu.apmonitor.com";

/// Whether the data file was written at the last solve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CsvStatus {
    /// No solve yet.
    Unknown,
    /// No value had changed: no data file was written.
    None,
    /// The data file was written.
    Generated,
}

/// An equation of the model, from `Gekko::equation`.
#[derive(Clone, Copy, Debug)]
pub struct EquationId(pub(crate) usize);

#[derive(Clone, Debug)]
pub(crate) struct EquationEntry {
    pub(crate) text: String,
    pub(crate) relation: Option<Relation>,
}

#[derive(Clone, Debug)]
pub(crate) struct ObjectiveEntry {
    pub(crate) maximize: bool,
    pub(crate) text: String,
    pub(crate) expr: Option<Expr>,
}

/// A step of the time horizon: a number from 1, or the last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pos {
    /// Step or node number, from 1.
    At(usize),
    /// The last step or node.
    End,
}

impl Pos {
    fn text(self) -> String {
        match self {
            Pos::At(n) => n.to_string(),
            Pos::End => "end".to_string(),
        }
    }
}

impl From<usize> for Pos {
    fn from(n: usize) -> Pos {
        Pos::At(n)
    }
}

impl From<i32> for Pos {
    fn from(n: i32) -> Pos {
        Pos::At(n.max(0) as usize)
    }
}

/// First side of a connection.
#[derive(Clone, Debug)]
pub enum Endpoint {
    #[doc(hidden)]
    Quantity(Sym),
    /// The name of a variable that APMonitor defines, such as one of an object.
    Name(String),
}

impl<Q: Quantity> From<Q> for Endpoint {
    fn from(q: Q) -> Endpoint {
        Endpoint::Quantity(q.quantity_sym())
    }
}

impl From<&str> for Endpoint {
    fn from(name: &str) -> Endpoint {
        Endpoint::Name(name.to_string())
    }
}

impl From<String> for Endpoint {
    fn from(name: String) -> Endpoint {
        Endpoint::Name(name)
    }
}

/// Second side of a connection.
#[derive(Clone, Debug)]
pub enum Target {
    #[doc(hidden)]
    Quantity(Sym),
    /// The name of a variable that APMonitor defines.
    Name(String),
    /// Hold the value: the solver does not change it.
    Fixed,
    /// Let the solver calculate the value.
    Calculated,
    /// Hold the value at this number.
    Value(Num),
}

impl<Q: Quantity> From<Q> for Target {
    fn from(q: Q) -> Target {
        Target::Quantity(q.quantity_sym())
    }
}

impl From<&str> for Target {
    fn from(name: &str) -> Target {
        Target::Name(name.to_string())
    }
}

impl From<String> for Target {
    fn from(name: String) -> Target {
        Target::Name(name)
    }
}

impl From<Num> for Target {
    fn from(n: Num) -> Target {
        Target::Value(n)
    }
}

/// A connection between two variables, or a variable and a value
/// (`m.Connection` in Python).
///
/// ```
/// use gekko::prelude::*;
/// let mut m = Gekko::new();
/// m.set_time([0.0, 1.0, 2.0]);
/// let f = m.fv(0.5);
/// let y = m.var(2.0);
/// // f takes the value of y at the end of the horizon
/// m.connection(Connection::new(f).to(y).pos2(Pos::End)).unwrap();
/// # m.cleanup();
/// ```
#[derive(Clone, Debug)]
pub struct Connection {
    var1: Endpoint,
    var2: Target,
    pos1: Option<Pos>,
    pos2: Option<Pos>,
    node1: Pos,
    node2: Pos,
}

impl Connection {
    /// Connection of `var1`, held fixed until `to` names something else.
    pub fn new(var1: impl Into<Endpoint>) -> Connection {
        Connection { var1: var1.into(), var2: Target::Fixed, pos1: None, pos2: None, node1: Pos::End, node2: Pos::End }
    }

    /// What `var1` is connected to.
    pub fn to(mut self, var2: impl Into<Target>) -> Connection {
        self.var2 = var2.into();
        self
    }

    /// Hold `var1` at a number.
    pub fn to_value(mut self, value: impl Into<Num>) -> Connection {
        self.var2 = Target::Value(value.into());
        self
    }

    /// Step of the horizon for `var1`.
    pub fn pos1(mut self, pos: impl Into<Pos>) -> Connection {
        self.pos1 = Some(pos.into());
        self
    }

    /// Step of the horizon for `var2`.
    pub fn pos2(mut self, pos: impl Into<Pos>) -> Connection {
        self.pos2 = Some(pos.into());
        self
    }

    /// Node within the step of `var1`. The last node unless set.
    pub fn node1(mut self, node: impl Into<Pos>) -> Connection {
        self.node1 = node.into();
        self
    }

    /// Node within the step of `var2`. The last node unless set.
    pub fn node2(mut self, node: impl Into<Pos>) -> Connection {
        self.node2 = node.into();
        self
    }
}

/// Settings for a new model. Made by `Gekko::builder`.
#[derive(Clone, Debug)]
pub struct GekkoBuilder {
    remote: bool,
    server: String,
    name: Option<String>,
}

impl GekkoBuilder {
    /// Solve on the APMonitor server instead of with the local executable.
    pub fn remote(mut self, remote: bool) -> GekkoBuilder {
        self.remote = remote;
        self
    }

    /// Address of the APMonitor server for remote solves.
    pub fn server(mut self, server: impl Into<String>) -> GekkoBuilder {
        self.server = server.into();
        self
    }

    /// Name of the model: the name of its files.
    pub fn name(mut self, name: impl Into<String>) -> GekkoBuilder {
        self.name = Some(name.into());
        self
    }

    /// Create the model and its folder.
    pub fn build(self) -> Result<Gekko> {
        Gekko::create(self)
    }
}

/// A model and its application: the Rust counterpart of Python's `GEKKO`.
///
/// ```no_run
/// use gekko::prelude::*;
///
/// fn main() -> Result<(), GekkoError> {
///     let mut m = Gekko::new();
///     let x = m.var(Init::value(1.0).lb(0.0));
///     let y = m.var(2.0);
///     m.equation((x + y).eq(3));
///     m.minimize(x.pow(2) + y.pow(2));
///     m.solve(Disp::Off)?;
///     println!("x = {}, y = {}", m[x].value[0], m[y].value[0]);
///     m.cleanup();
///     Ok(())
/// }
/// ```
#[derive(Debug)]
pub struct Gekko {
    /// Global options.
    pub options: Options,
    /// Options for the solver itself, one `name value` per entry. Written
    /// to `apopt.opt`, `ipopt.opt` or `cpopt.opt`.
    pub solver_options: Vec<String>,
    /// Settings of the solver extension: the solver to run and how to
    /// start it. Used when `options.solver_extension` is not `Off`.
    pub extension: crate::extension::ExtensionOptions,
    pub(crate) id: u32,
    pub(crate) remote: bool,
    pub(crate) server: String,
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) constants: Vec<ConstData>,
    pub(crate) params: Vec<ParamSlot>,
    pub(crate) vars: Vec<VarSlot>,
    pub(crate) intermediates: Vec<IntermediateData>,
    pub(crate) inter_exprs: Vec<Expr>,
    pub(crate) equations: Vec<EquationEntry>,
    pub(crate) objectives: Vec<ObjectiveEntry>,
    pub(crate) connections: Vec<String>,
    pub(crate) objects: Vec<String>,
    pub(crate) compounds: Vec<String>,
    pub(crate) raw: Vec<String>,
    pub(crate) unnamed_count: usize,
    pub(crate) time: Option<Value>,
    pub(crate) csv_status: CsvStatus,
    pub(crate) extra_files: Vec<String>,
    pub(crate) model_class: Option<String>,
    pub(crate) solver_engine: Option<String>,
    pub(crate) apm_exe: Option<PathBuf>,
    pub(crate) warnings: Vec<String>,
    pub(crate) output: String,
    pub(crate) remove_on_drop: bool,
    pub(crate) remote_cleared: bool,
    /// What the last successful local solve was given, to supply it again.
    pub(crate) input_layout: Option<InputLayout>,
    /// The measured data of the files that were written last, until they are solved.
    pub(crate) staged_inputs: Option<Observed>,
}

/// Python's `re.sub(r'\W+', '_', name).lower()`.
pub(crate) fn clean_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut in_run = false;
    for c in name.chars() {
        if c.is_alphanumeric() || c == '_' {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push('_');
            in_run = true;
        }
    }
    out.to_lowercase()
}

fn random_tag() -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
    let mut seed = RandomState::new().build_hasher().finish();
    (0..8)
        .map(|_| {
            let c = CHARS[(seed % CHARS.len() as u64) as usize] as char;
            seed /= CHARS.len() as u64;
            c
        })
        .collect()
}

impl Default for Gekko {
    fn default() -> Gekko {
        Gekko::new()
    }
}

impl Gekko {
    /// A model that is solved with the local `apm` executable.
    ///
    /// # Panics
    /// If the model's folder cannot be created in the system's temporary
    /// folder. `Gekko::builder().build()` returns the error instead.
    pub fn new() -> Gekko {
        Gekko::builder().build().expect("create the model folder")
    }

    /// A local model with a name.
    ///
    /// # Panics
    /// As [`Gekko::new`].
    pub fn named(name: impl Into<String>) -> Gekko {
        Gekko::builder().name(name).build().expect("create the model folder")
    }

    /// The model with another solver: `Gekko::new().with_solver(Solver::Ipopt)`.
    pub fn with_solver(mut self, solver: crate::options::Solver) -> Gekko {
        self.options.solver = solver;
        self
    }

    /// Settings for a new model.
    pub fn builder() -> GekkoBuilder {
        GekkoBuilder { remote: false, server: DEFAULT_SERVER.to_string(), name: None }
    }

    fn create(builder: GekkoBuilder) -> Result<Gekko> {
        let id = MODEL_COUNT.fetch_add(1, Ordering::Relaxed);
        let name = match builder.name {
            Some(name) => name,
            None => {
                let mut name = format!("gk_model{id}");
                // The server keys an application by client address and
                // name: a counter alone collides between clients that
                // share an address.
                if builder.remote {
                    name.push('_');
                    name.push_str(&random_tag());
                    name.push_str(&random_tag());
                }
                name
            }
        };
        let name = name.to_lowercase().replace(' ', "");
        let mut path = PathBuf::new();
        let mut made = false;
        for _ in 0..100 {
            path = std::env::temp_dir().join(format!("tmp{}{}", random_tag(), name));
            match std::fs::create_dir(&path) {
                Ok(()) => {
                    made = true;
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(GekkoError::Io(err)),
            }
        }
        if !made {
            return Err(GekkoError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "no free folder name for the model",
            )));
        }
        let mut options = Options::default();
        if builder.remote {
            // CPOPT, the default of a local model, is not on the server
            options.solver = crate::options::Solver::Ipopt;
        }
        Ok(Gekko {
            options,
            solver_options: Vec::new(),
            extension: crate::extension::ExtensionOptions::default(),
            id,
            remote: builder.remote,
            server: builder.server.trim().trim_end_matches('/').to_string(),
            name,
            path,
            constants: Vec::new(),
            params: Vec::new(),
            vars: Vec::new(),
            intermediates: Vec::new(),
            inter_exprs: Vec::new(),
            equations: Vec::new(),
            objectives: Vec::new(),
            connections: Vec::new(),
            objects: Vec::new(),
            compounds: Vec::new(),
            raw: Vec::new(),
            unnamed_count: 0,
            time: None,
            csv_status: CsvStatus::Unknown,
            extra_files: Vec::new(),
            model_class: None,
            solver_engine: None,
            apm_exe: None,
            warnings: Vec::new(),
            output: String::new(),
            remove_on_drop: false,
            remote_cleared: false,
            input_layout: None,
            staged_inputs: None,
        })
    }

    /// Name of the model.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Folder that holds the model's files.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// True for a model that is solved on the APMonitor server.
    pub fn is_remote(&self) -> bool {
        self.remote
    }

    /// Address of the APMonitor server.
    pub fn server(&self) -> &str {
        &self.server
    }

    /// Use this `apm` executable for local solves.
    pub fn set_apm_exe(&mut self, path: impl Into<PathBuf>) {
        self.apm_exe = Some(path.into());
    }

    /// Delete the model's folder when the model is dropped. Off unless
    /// set: as in Python, the files stay until `cleanup` is called.
    pub fn remove_files_on_drop(&mut self, remove: bool) {
        self.remove_on_drop = remove;
    }

    /// The time points of a dynamic model.
    pub fn set_time(&mut self, time: impl Into<Series>) {
        let mut value = Value::new(Some(time.into()));
        value.scalar = false;
        self.time = Some(value);
    }

    /// The time points, empty when none were set.
    pub fn time(&self) -> &[f64] {
        match &self.time {
            Some(t) => t,
            None => &[],
        }
    }

    /// Messages that Python GEKKO prints, from the last calls.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Output of APMonitor from the last solve.
    pub fn output(&self) -> &str {
        &self.output
    }

    /// Model class reported by CPOPT at the last solve (CPOPT only).
    pub fn model_class(&self) -> Option<&str> {
        self.model_class.as_deref()
    }

    /// Engine reported by CPOPT at the last solve (CPOPT only).
    pub fn solver_engine(&self) -> Option<&str> {
        self.solver_engine.as_deref()
    }

    /// Whether the data file was written at the last solve.
    pub fn csv_status(&self) -> CsvStatus {
        self.csv_status
    }

    pub(crate) fn warn(&mut self, message: impl Into<String>) {
        self.warnings.push(message.into());
    }

    fn check(&self, model: u32) {
        assert!(model == self.id, "this constant, parameter or variable belongs to another model");
    }

    fn unnamed_name(&mut self) -> String {
        let name = format!("i{}", self.unnamed_count);
        self.unnamed_count += 1;
        name
    }

    // ------------------------------------------------------------ declarations

    /// A named constant (`m.Const` in Python). The same as using the
    /// number, with a name that shows in the model file.
    ///
    /// # Panics
    /// If the value is an array.
    pub fn constant(&mut self, init: impl Into<Init>) -> Const {
        let init: Init = init.into();
        let name = init.name.as_deref().map(clean_name).filter(|n| !n.is_empty());
        let value = match &init.value {
            Some(series) if series.scalar => {
                if series.int {
                    Num::Int(series.data[0] as i64)
                } else {
                    Num::Float(series.data[0])
                }
            }
            Some(_) => panic!("Constant value must be scalar."),
            None => Num::Int(0),
        };
        let name = match name {
            Some(name) => name,
            None => self.unnamed_name(),
        };
        self.constants.push(ConstData { name, value });
        Const { model: self.id, index: self.constants.len() as u32 - 1 }
    }

    fn param_base(&mut self, init: &Init) -> Base {
        let mut name = match &init.name {
            Some(name) => clean_name(name),
            None => format!("p{}", self.params.len() + 1),
        };
        if init.integer {
            name.insert_str(0, "int_");
        }
        Base::new(name, init)
    }

    fn var_base(&mut self, init: &Init) -> Base {
        let mut name = match &init.name {
            Some(name) => clean_name(name),
            None => format!("v{}", self.vars.len() + 1),
        };
        if init.integer {
            name.insert_str(0, "int_");
        }
        Base::new(name, init)
    }

    fn free_first_point(&mut self, sym: Sym) {
        let name = self.name_of(sym).to_string();
        self.connections.push(format!("p(1).n(1).{name}=calculated"));
    }

    /// A parameter (`m.Param`): a value that the solver does not change.
    pub fn param(&mut self, init: impl Into<Init>) -> Param {
        let init: Init = init.into();
        let base = self.param_base(&init);
        self.params.push(ParamSlot::Param(base));
        Param { model: self.id, index: self.params.len() as u32 - 1 }
    }

    /// A fixed value (`m.FV`): one value over the horizon that the solver
    /// may adjust when its `status` is 1.
    pub fn fv(&mut self, init: impl Into<Init>) -> Fv {
        let init: Init = init.into();
        let base = self.param_base(&init);
        self.params.push(ParamSlot::Fv(FvData::new(base)));
        let handle = Fv { model: self.id, index: self.params.len() as u32 - 1 };
        if !init.fixed_initial {
            self.free_first_point(handle.sym());
        }
        handle
    }

    /// A manipulated variable (`m.MV`): a value at each time point that
    /// the solver may adjust when its `status` is 1.
    pub fn mv(&mut self, init: impl Into<Init>) -> Mv {
        let init: Init = init.into();
        let base = self.param_base(&init);
        self.params.push(ParamSlot::Mv(MvData::new(base)));
        let handle = Mv { model: self.id, index: self.params.len() as u32 - 1 };
        if !init.fixed_initial {
            self.free_first_point(handle.sym());
        }
        handle
    }

    /// A variable (`m.Var`): calculated by the solver.
    pub fn var(&mut self, init: impl Into<Init>) -> Var {
        let init: Init = init.into();
        let base = self.var_base(&init);
        self.vars.push(VarSlot::Var(base));
        let handle = Var { model: self.id, index: self.vars.len() as u32 - 1 };
        if !init.fixed_initial {
            self.free_first_point(handle.sym());
        }
        handle
    }

    /// A state variable (`m.SV`): a variable to watch.
    pub fn sv(&mut self, init: impl Into<Init>) -> Sv {
        let init: Init = init.into();
        let base = self.var_base(&init);
        self.vars.push(VarSlot::Sv(SvData::new(base)));
        let handle = Sv { model: self.id, index: self.vars.len() as u32 - 1 };
        if !init.fixed_initial {
            self.free_first_point(handle.sym());
        }
        handle
    }

    /// A controlled variable (`m.CV`): a variable with a setpoint or a
    /// measurement to match.
    pub fn cv(&mut self, init: impl Into<Init>) -> Cv {
        let init: Init = init.into();
        let base = self.var_base(&init);
        self.vars.push(VarSlot::Cv(CvData::new(base)));
        let handle = Cv { model: self.id, index: self.vars.len() as u32 - 1 };
        if !init.fixed_initial {
            self.free_first_point(handle.sym());
        }
        handle
    }

    /// `count` items from one declaration (`m.Array` in Python):
    /// `m.array(4, |m| m.var(Init::value(1.0).lb(0.0)))`.
    pub fn array<T>(&mut self, count: usize, mut declare: impl FnMut(&mut Gekko) -> T) -> Vec<T> {
        (0..count).map(|_| declare(self)).collect()
    }

    /// `rows` by `columns` items from one declaration.
    pub fn array2<T>(&mut self, rows: usize, columns: usize, mut declare: impl FnMut(&mut Gekko) -> T) -> Vec<Vec<T>> {
        (0..rows).map(|_| (0..columns).map(|_| declare(self)).collect()).collect()
    }

    /// An intermediate (`m.Intermediate`): an explicit expression that is
    /// evaluated instead of being solved as an equation.
    pub fn intermediate(&mut self, equation: impl Into<Expr>) -> Intermediate {
        let name = self.unnamed_name();
        self.push_intermediate(name, equation.into())
    }

    /// An intermediate with a name.
    pub fn intermediate_named(&mut self, name: &str, equation: impl Into<Expr>) -> Intermediate {
        let name = clean_name(name);
        let name = if name.is_empty() { self.unnamed_name() } else { name };
        self.push_intermediate(name, equation.into())
    }

    fn push_intermediate(&mut self, name: String, expr: Expr) -> Intermediate {
        let equation = self.text(&expr);
        self.intermediates.push(IntermediateData { name, equation, value: Value::unset() });
        self.inter_exprs.push(expr);
        Intermediate { model: self.id, index: self.intermediates.len() as u32 - 1 }
    }

    // ------------------------------------------------ equations and objectives

    /// The APMonitor text of an expression.
    pub fn text(&self, expr: &Expr) -> String {
        let mut out = String::new();
        expr.render(self, &mut out);
        out
    }

    /// The APMonitor text of a relation.
    pub fn relation_text(&self, relation: &Relation) -> String {
        let mut out = String::new();
        relation.render(self, &mut out);
        out
    }

    /// Add an equation or inequality (`m.Equation`).
    pub fn equation(&mut self, relation: Relation) -> EquationId {
        let text = self.relation_text(&relation);
        self.equations.push(EquationEntry { text, relation: Some(relation) });
        EquationId(self.equations.len() - 1)
    }

    /// Add several equations (`m.Equations`).
    pub fn equations(&mut self, relations: impl IntoIterator<Item = Relation>) -> Vec<EquationId> {
        relations.into_iter().map(|r| self.equation(r)).collect()
    }

    /// Add an equation written in APMonitor syntax.
    pub fn equation_text(&mut self, text: impl Into<String>) -> EquationId {
        self.equations.push(EquationEntry { text: text.into(), relation: None });
        EquationId(self.equations.len() - 1)
    }

    /// The text of an equation as written in the model file.
    pub fn equation_str(&self, id: EquationId) -> &str {
        &self.equations[id.0].text
    }

    /// Add a term to minimize (`m.Obj`).
    pub fn obj(&mut self, objective: impl Into<Expr>) {
        self.minimize(objective);
    }

    /// Add a term to minimize (`m.Minimize`).
    pub fn minimize(&mut self, objective: impl Into<Expr>) {
        let expr: Expr = objective.into();
        let text = format!("minimize {}", self.text(&expr));
        self.objectives.push(ObjectiveEntry { maximize: false, text, expr: Some(expr) });
    }

    /// Add a term to maximize (`m.Maximize`).
    pub fn maximize(&mut self, objective: impl Into<Expr>) {
        let expr: Expr = objective.into();
        let text = format!("maximize {}", self.text(&expr));
        self.objectives.push(ObjectiveEntry { maximize: true, text, expr: Some(expr) });
    }

    /// Add a line after the model, in APMonitor syntax (`m.Raw`).
    pub fn raw(&mut self, text: impl Into<String>) {
        self.raw.push(text.into());
    }

    // ------------------------------------------------------------- connections

    fn slot_type(&self, sym: Sym) -> Option<&'static str> {
        match sym.kind {
            SymKind::Param => self.params[sym.index as usize].type_name(),
            SymKind::Var => self.vars[sym.index as usize].type_name(),
            _ => None,
        }
    }

    fn base_mut_of(&mut self, sym: Sym) -> &mut Base {
        match sym.kind {
            SymKind::Param => self.params[sym.index as usize].base_mut(),
            SymKind::Var => self.vars[sym.index as usize].base_mut(),
            _ => unreachable!("only parameters and variables have values"),
        }
    }

    /// Connect two variables, or a variable and a value (`m.Connection`).
    pub fn connection(&mut self, c: Connection) -> Result<()> {
        let var1_sym = match &c.var1 {
            Endpoint::Quantity(sym) => {
                self.check(sym.model);
                Some(*sym)
            }
            Endpoint::Name(_) => None,
        };
        let var1_str = match (c.pos1, &c.var1) {
            (Some(pos), Endpoint::Quantity(sym)) => {
                format!("p({}).n({}).{}", pos.text(), c.node1.text(), self.name_of(*sym))
            }
            (Some(_), Endpoint::Name(_)) => {
                return Err(GekkoError::Model("Variable 1 must be GEKKO Param or Var to use position".to_string()))
            }
            (None, Endpoint::Quantity(sym)) => self.name_of(*sym).to_string(),
            (None, Endpoint::Name(name)) => name.clone(),
        };
        let var2_str = match (c.pos2, &c.var2) {
            (Some(pos), Target::Quantity(sym)) => {
                self.check(sym.model);
                format!("p({}).n({}).{}", pos.text(), c.node2.text(), self.name_of(*sym))
            }
            (_, Target::Fixed) => "fixed".to_string(),
            (_, Target::Calculated) => "calculated".to_string(),
            (Some(_), _) => {
                return Err(GekkoError::Model("Variable 2 must be GEKKO Param or Var to use position".to_string()))
            }
            (None, Target::Quantity(sym)) => {
                self.check(sym.model);
                self.name_of(*sym).to_string()
            }
            (None, Target::Name(name)) => name.clone(),
            (None, Target::Value(n)) => n.py(),
        };
        // a variable matched to one point of another must be an FV
        if c.pos2.is_some() && c.pos1.is_none() {
            if let Some(sym) = var1_sym {
                if self.slot_type(sym) != Some("FV") {
                    return Err(GekkoError::Model("Must match FV to a single fixed point".to_string()));
                }
            }
        }
        self.connections.push(format!("{var1_str}={var2_str}"));
        // the data file must hold the same value at that point, or the
        // initial value in it replaces the requested one
        if let Target::Value(n) = c.var2 {
            self.connections.push(format!("{var1_str}=fixed"));
            if let Some(sym) = var1_sym {
                match c.pos1 {
                    None => self.base_mut_of(sym).override_csv.push((0, n)),
                    Some(Pos::End) => match &self.time {
                        Some(time) => {
                            let last = time.len().saturating_sub(1);
                            self.base_mut_of(sym).override_csv.push((last, n));
                        }
                        None => self.warn("Warning: Specify m.time before connecting to end node"),
                    },
                    Some(Pos::At(pos)) => self.base_mut_of(sym).override_csv.push((pos, n)),
                }
            }
        }
        Ok(())
    }

    /// Hold a parameter or variable (`m.fix`). With `val` it is held at
    /// that number, otherwise at its current value. With `pos` it is held
    /// at that step of the horizon only, otherwise over the whole horizon.
    pub fn fix(&mut self, var: impl Quantity, val: Option<Num>, pos: Option<Pos>) -> Result<()> {
        let mut c = Connection::new(var);
        if let Some(val) = val {
            c = c.to_value(val);
        }
        c.pos1 = pos;
        self.connection(c)
    }

    /// Hold the value at the first time point (`m.fix_initial`).
    pub fn fix_initial(&mut self, var: impl Quantity, val: Option<Num>) -> Result<()> {
        let mut c = Connection::new(var).pos1(1usize).node1(1usize);
        if let Some(val) = val {
            c = c.to_value(val);
        }
        self.connection(c)
    }

    /// Hold the value at the last time point (`m.fix_final`).
    pub fn fix_final(&mut self, var: impl Quantity, val: Option<Num>) -> Result<()> {
        let mut c = Connection::new(var).pos1(Pos::End).node1(Pos::End);
        if let Some(val) = val {
            c = c.to_value(val);
        }
        self.connection(c)
    }

    /// Let the solver calculate a parameter or variable (`m.free`), at one
    /// step of the horizon or over all of it.
    pub fn free(&mut self, var: impl Quantity, pos: Option<Pos>) -> Result<()> {
        let mut c = Connection::new(var).to(Target::Calculated);
        c.pos1 = pos;
        self.connection(c)
    }

    /// Let the solver calculate the value at the first time point (`m.free_initial`).
    pub fn free_initial(&mut self, var: impl Quantity) -> Result<()> {
        self.connection(Connection::new(var).to(Target::Calculated).pos1(1usize).node1(1usize))
    }

    /// Let the solver calculate the value at the last time point (`m.free_final`).
    pub fn free_final(&mut self, var: impl Quantity) -> Result<()> {
        self.connection(Connection::new(var).to(Target::Calculated).pos1(Pos::End).node1(Pos::End))
    }

    /// Give a measurement to an FV, MV or CV (`x.meas(value)` in Python).
    /// Sets its `meas` option, adds the measurement to the options file
    /// and writes it to a file with the variable's name.
    pub fn meas(&mut self, var: impl crate::vars::Measured, measurement: f64) -> Result<()> {
        use std::io::Write;
        let sym = var.quantity_sym();
        let name = self.name_of(sym).to_string();
        match sym.kind {
            SymKind::Param => {
                if let Some(d) = self.params[sym.index as usize].fv_mut() {
                    d.meas = Some(measurement);
                }
            }
            SymKind::Var => {
                if let Some(d) = self.vars[sym.index as usize].sv_mut() {
                    d.meas = Some(measurement);
                }
            }
            _ => {}
        }
        let text = crate::num::float_repr(measurement);
        let mut dbs = std::fs::OpenOptions::new().append(true).create(true).open(self.path.join("measurements.dbs"))?;
        writeln!(dbs, "{name}.MEAS = {text}, 1, none")?;
        std::fs::write(self.path.join(&name), text)?;
        Ok(())
    }

    // ------------------------------------------------------------------- names

    pub(crate) fn name_of(&self, sym: Sym) -> &str {
        self.check(sym.model);
        match sym.kind {
            SymKind::Const => &self.constants[sym.index as usize].name,
            SymKind::Param => &self.params[sym.index as usize].base().name,
            SymKind::Var => &self.vars[sym.index as usize].base().name,
            SymKind::Inter => &self.intermediates[sym.index as usize].name,
        }
    }

    /// Name of a constant, parameter, variable or intermediate in the
    /// model files, or `None` for anything else.
    pub fn name_in_model(&self, item: impl Into<Expr>) -> Option<&str> {
        let expr: Expr = item.into();
        expr.as_sym().map(|sym| self.name_of(sym))
    }

    /// The value of the parameter, variable or intermediate with this name
    /// in the model files.
    pub fn value_of(&self, name: &str) -> Option<&[f64]> {
        if let Some(p) = self.params.iter().find(|p| p.base().name == name) {
            return Some(&p.base().value);
        }
        if let Some(v) = self.vars.iter().find(|v| v.base().name == name) {
            return Some(&v.base().value);
        }
        self.intermediates.iter().find(|i| i.name == name).map(|i| &*i.value)
    }

    /// Number of constants, parameters, variables, intermediates,
    /// equations and objectives.
    pub fn counts(&self) -> Counts {
        Counts {
            constants: self.constants.len(),
            parameters: self.params.len(),
            variables: self.vars.len(),
            intermediates: self.intermediates.len(),
            equations: self.equations.len(),
            objectives: self.objectives.len(),
            connections: self.connections.len(),
            objects: self.objects.len(),
        }
    }

    // ------------------------------------------------------------- housekeeping

    /// Delete the files of the model and keep its folder (`m.clear`).
    pub fn clear(&mut self) -> Result<()> {
        self.input_layout = None;
        for entry in std::fs::read_dir(&self.path)? {
            let path = entry?.path();
            if path.is_file() {
                std::fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    /// Delete the model's folder and its files (`m.cleanup`).
    pub fn cleanup(&mut self) {
        if std::fs::remove_dir_all(&self.path).is_err() {
            self.warn(format!("Directory {} not found", self.path.display()));
        }
    }

    /// Delete the data file and the restart files (`m.clear_data`).
    pub fn clear_data(&mut self) -> Result<()> {
        // a steady-state solve leaves no measurements or state behind
        if self.input_layout.as_ref().is_some_and(|layout| layout.imode != 1 && layout.imode != 3) {
            self.input_layout = None;
        }
        let _ = std::fs::remove_file(self.path.join(format!("{}.csv", self.name)));
        for entry in std::fs::read_dir(&self.path)? {
            let path = entry?.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.ends_with(".t0") || name.ends_with(".dxdt") {
                std::fs::remove_file(&path)?;
            }
        }
        Ok(())
    }
}

/// Measured values of the controlled variables of a regression, by name:
/// the numbers and whether they are whole numbers.
pub(crate) type Observed = std::collections::HashMap<String, (Vec<f64>, bool)>;

/// What a successful local solve was given. The distributed executable
/// keeps nothing between solves, so the next solve supplies the values
/// that did not change again (`_rust_input_layout` in Python).
#[derive(Clone, Debug)]
pub(crate) struct InputLayout {
    pub(crate) imode: i64,
    /// Folder and name of the model that was solved.
    pub(crate) identity: (PathBuf, String),
    /// Number of data rows of a regression (IMODE 2), otherwise 1.
    pub(crate) size: usize,
    pub(crate) observed: Observed,
    /// Number of variables and of parameters.
    pub(crate) counts: (usize, usize),
}

/// Size of a model, from `Gekko::counts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counts {
    /// Constants.
    pub constants: usize,
    /// Parameters of every type.
    pub parameters: usize,
    /// Variables of every type.
    pub variables: usize,
    /// Intermediates.
    pub intermediates: usize,
    /// Equations.
    pub equations: usize,
    /// Objective terms.
    pub objectives: usize,
    /// Connections.
    pub connections: usize,
    /// Objects.
    pub objects: usize,
}

impl Drop for Gekko {
    fn drop(&mut self) {
        if self.remove_on_drop {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

impl Names for Gekko {
    fn name(&self, sym: Sym) -> &str {
        self.name_of(sym)
    }

    fn class(&self, sym: Sym) -> PyClass {
        match sym.kind {
            SymKind::Const => PyClass::Base,
            SymKind::Inter => PyClass::Inter,
            SymKind::Param => match self.params[sym.index as usize] {
                ParamSlot::Param(_) => PyClass::Param,
                ParamSlot::Fv(_) => PyClass::Fv,
                ParamSlot::Mv(_) => PyClass::Mv,
            },
            SymKind::Var => match self.vars[sym.index as usize] {
                VarSlot::Var(_) => PyClass::Var,
                VarSlot::Sv(_) => PyClass::Sv,
                VarSlot::Cv(_) => PyClass::Cv,
            },
        }
    }
}

macro_rules! index_params {
    ($handle:ident, $variant:ident, $data:ty) => {
        impl Index<$handle> for Gekko {
            type Output = $data;
            fn index(&self, h: $handle) -> &$data {
                self.check(h.model);
                match &self.params[h.index as usize] {
                    ParamSlot::$variant(d) => d,
                    _ => unreachable!("handle type matches the declaration"),
                }
            }
        }
        impl IndexMut<$handle> for Gekko {
            fn index_mut(&mut self, h: $handle) -> &mut $data {
                self.check(h.model);
                match &mut self.params[h.index as usize] {
                    ParamSlot::$variant(d) => d,
                    _ => unreachable!("handle type matches the declaration"),
                }
            }
        }
    };
}
index_params!(Param, Param, Base);
index_params!(Fv, Fv, FvData);
index_params!(Mv, Mv, MvData);

macro_rules! index_vars {
    ($handle:ident, $variant:ident, $data:ty) => {
        impl Index<$handle> for Gekko {
            type Output = $data;
            fn index(&self, h: $handle) -> &$data {
                self.check(h.model);
                match &self.vars[h.index as usize] {
                    VarSlot::$variant(d) => d,
                    _ => unreachable!("handle type matches the declaration"),
                }
            }
        }
        impl IndexMut<$handle> for Gekko {
            fn index_mut(&mut self, h: $handle) -> &mut $data {
                self.check(h.model);
                match &mut self.vars[h.index as usize] {
                    VarSlot::$variant(d) => d,
                    _ => unreachable!("handle type matches the declaration"),
                }
            }
        }
    };
}
index_vars!(Var, Var, Base);
index_vars!(Sv, Sv, SvData);
index_vars!(Cv, Cv, CvData);

impl Index<Const> for Gekko {
    type Output = ConstData;
    fn index(&self, h: Const) -> &ConstData {
        self.check(h.model);
        &self.constants[h.index as usize]
    }
}

impl Index<Intermediate> for Gekko {
    type Output = IntermediateData;
    fn index(&self, h: Intermediate) -> &IntermediateData {
        self.check(h.model);
        &self.intermediates[h.index as usize]
    }
}

impl IndexMut<Intermediate> for Gekko {
    fn index_mut(&mut self, h: Intermediate) -> &mut IntermediateData {
        self.check(h.model);
        &mut self.intermediates[h.index as usize]
    }
}
