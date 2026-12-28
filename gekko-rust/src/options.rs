//! Global options of an application (`m.options` in Python).

use std::fmt;

use crate::error::{GekkoError, Result};
use crate::json::Json;
use crate::num::float_repr;

/// Solver selection. `Cpopt` is the default of a local model and `Ipopt`
/// of a remote model. The numbers are those of `m.options.SOLVER` in Python
/// GEKKO 2.0.0. Number 4 is EOPT, which is not part of this crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Solver {
    /// 0: try every available solver and keep the best answer.
    All = 0,
    /// 1: APOPT, active-set, handles integer variables.
    Apopt = 1,
    /// 2: BPOPT, interior-point.
    Bpopt = 2,
    /// 3: CPOPT, handles integer variables. Local models only.
    #[default]
    Cpopt = 3,
    /// 5: IPOPT, interior-point.
    Ipopt = 5,
}

const RETIRED: &str = "Retired solver. Select APOPT=1, BPOPT=2, CPOPT=3 or IPOPT=5.";
const NOT_FOUND: &str = "not found. Select APOPT=1, BPOPT=2, CPOPT=3 or IPOPT=5 (0 tries all available solvers).";

impl Solver {
    /// The number of `m.options.SOLVER`.
    pub fn number(self) -> i64 {
        self as i64
    }

    /// The number that APMonitor uses and that is written to the files:
    /// 1=APOPT, 2=BPOPT, 3=IPOPT, 4=CPOPT.
    pub fn apm_number(self) -> i64 {
        match self {
            Solver::Cpopt => 4,
            Solver::Ipopt => 3,
            other => other as i64,
        }
    }

    /// Solver for a number of `m.options.SOLVER`.
    pub fn from_number(number: i64) -> Result<Solver> {
        match number {
            0 => Ok(Solver::All),
            1 => Ok(Solver::Apopt),
            2 => Ok(Solver::Bpopt),
            3 => Ok(Solver::Cpopt),
            4 => Err(GekkoError::Model(
                "EOPT (SOLVER=4) is not available in gekko-rust. Select APOPT=1, BPOPT=2, CPOPT=3 or IPOPT=5.".to_string(),
            )),
            5 => Ok(Solver::Ipopt),
            6..=8 => Err(GekkoError::Model(RETIRED.to_string())),
            other => Err(GekkoError::Model(format!("Solver `{other}` {NOT_FOUND}"))),
        }
    }

    /// Solver for a number that APMonitor uses (see `apm_number`).
    pub fn from_apm_number(number: i64) -> Option<Solver> {
        [Solver::All, Solver::Apopt, Solver::Bpopt, Solver::Ipopt, Solver::Cpopt].into_iter().find(|s| s.apm_number() == number)
    }

    /// Solver for a name, in any letter case: `ALL`, `APOPT`, `BPOPT`,
    /// `IPOPT` or `CPOPT`.
    pub fn from_name(name: &str) -> Result<Solver> {
        match name.to_uppercase().as_str() {
            "ALL" => Ok(Solver::All),
            "APOPT" => Ok(Solver::Apopt),
            "BPOPT" => Ok(Solver::Bpopt),
            "IPOPT" => Ok(Solver::Ipopt),
            "CPOPT" => Ok(Solver::Cpopt),
            "MINOS" | "SNOPT" => Err(GekkoError::Model(RETIRED.to_string())),
            _ => Err(GekkoError::Model(format!("Solver `{name}` {NOT_FOUND}"))),
        }
    }

    /// True for the solvers that enforce integer variables.
    pub fn handles_integers(self) -> bool {
        matches!(self, Solver::Apopt | Solver::Cpopt)
    }

    /// Name of the file that holds this solver's own options.
    pub(crate) fn option_file(self) -> Option<&'static str> {
        match self {
            Solver::Apopt => Some("apopt.opt"),
            Solver::Ipopt => Some("ipopt.opt"),
            Solver::Cpopt => Some("cpopt.opt"),
            _ => None,
        }
    }
}

impl fmt::Display for Solver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.number())
    }
}

/// Where the model is solved instead of the `apm` executable
/// (`SOLVER_EXTENSION` in Python).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SolverExtension {
    /// Solve with APMonitor (the default).
    #[default]
    Off,
    /// Write the model in AMPL form and solve it with an AMPL solver.
    Ampl,
    /// Write the model as an `.nl` file and run an AMPL-interface solver
    /// on it (the place of `PYOMO` in Python).
    Nl,
}

macro_rules! global_options {
    (
        inputs { $($(#[$idoc:meta])* $iname:ident : $ity:ty = $idef:expr, $ikey:literal;)* }
        outputs { $($(#[$odoc:meta])* $oname:ident : $oty:ty = $odef:expr, $okey:literal;)* }
        inout { $($(#[$xdoc:meta])* $xname:ident : $xty:ty = $xdef:expr, $xkey:literal;)* }
    ) => {
        /// Global options of an application. Each field has the APMonitor
        /// option of the same name in capitals.
        ///
        /// ```
        /// use gekko::prelude::*;
        /// let mut m = Gekko::new();
        /// m.options.imode = 6;
        /// m.options.solver = Solver::Apopt;
        /// m.options.max_time = 30.0;
        /// # m.cleanup();
        /// ```
        #[derive(Clone, Debug, PartialEq)]
        pub struct Options {
            $($(#[$idoc])* pub $iname: $ity,)*
            $($(#[$odoc])* pub $oname: $oty,)*
            $($(#[$xdoc])* pub $xname: $xty,)*
        }

        impl Default for Options {
            fn default() -> Options {
                Options {
                    $($iname: $idef,)*
                    $($oname: $odef,)*
                    $($xname: $xdef,)*
                }
            }
        }

        impl Options {
            /// Names of the options that are sent to APMonitor.
            pub const INPUTS: &'static [&'static str] = &[$($ikey,)*];
            /// Names of the options that APMonitor reports.
            pub const OUTPUTS: &'static [&'static str] = &[$($okey,)*];
            /// Names of the options that are sent and reported.
            pub const INOUT: &'static [&'static str] = &[$($xkey,)*];

            /// The lines for `measurements.dbs`: every input option and
            /// every input/output option as `APM.NAME = value`.
            pub(crate) fn overrides_string(&self) -> String {
                let mut out = String::new();
                $(out.push_str(&format!("APM.{} = {}\n", $ikey, self.$iname.option_text()));)*
                $(out.push_str(&format!("APM.{} = {}\n", $xkey, self.$xname.option_text()));)*
                out
            }

            /// Take the reported options from the `APM` part of `options.json`.
            pub(crate) fn load(&mut self, apm: &Json) {
                $(if let Some(v) = apm.get($okey) { self.$oname.option_read(v); })*
                $(if let Some(v) = apm.get($xkey) { self.$xname.option_read(v); })*
            }

            /// The options that are only sent, as (name, number).
            pub(crate) fn input_values(&self) -> Vec<(&'static str, f64)> {
                vec![$(($ikey, self.$iname.option_number()),)*]
            }

            /// Every option as (name, value text), in alphabetical order.
            pub fn list(&self) -> Vec<(&'static str, String)> {
                let mut all = vec![
                    $(($ikey, self.$iname.option_text()),)*
                    $(($okey, self.$oname.option_text()),)*
                    $(($xkey, self.$xname.option_text()),)*
                ];
                all.sort_by(|a, b| a.0.cmp(b.0));
                all
            }
        }
    };
}

trait OptionValue {
    fn option_text(&self) -> String;
    fn option_number(&self) -> f64 {
        self.option_text().parse().unwrap_or(f64::NAN)
    }
    fn option_read(&mut self, value: &Json);
}

impl OptionValue for i64 {
    fn option_text(&self) -> String {
        self.to_string()
    }
    fn option_read(&mut self, value: &Json) {
        if let Some(v) = value.as_f64() {
            *self = v as i64;
        }
    }
}

impl OptionValue for f64 {
    fn option_text(&self) -> String {
        float_repr(*self)
    }
    fn option_read(&mut self, value: &Json) {
        if let Some(v) = value.as_f64() {
            *self = v;
        }
    }
}

impl OptionValue for Solver {
    fn option_text(&self) -> String {
        self.apm_number().to_string()
    }
    fn option_read(&mut self, value: &Json) {
        if let Some(Some(solver)) = value.as_f64().map(|v| Solver::from_apm_number(v as i64)) {
            *self = solver;
        }
    }
}

impl OptionValue for SolverExtension {
    // APMonitor does not use this option: Python writes 0 for the default
    fn option_text(&self) -> String {
        match self {
            SolverExtension::Off => "0".to_string(),
            SolverExtension::Ampl => "1".to_string(),
            SolverExtension::Nl => "2".to_string(),
        }
    }
    fn option_read(&mut self, _value: &Json) {}
}

global_options! {
    inputs {
        /// AUTO_COLD: cycles after which a failed application is cold started.
        auto_cold: i64 = 0, "AUTO_COLD";
        /// BNDS_CHK: 1 checks that values are within bounds.
        bnds_chk: i64 = 1, "BNDS_CHK";
        /// CSV_READ: how much of the data file is read (0 none, 1 values, 2 values and options).
        csv_read: i64 = 2, "CSV_READ";
        /// CSV_WRITE: which result files are written (0 none, 1 results, 2 results at all nodes).
        csv_write: i64 = 1, "CSV_WRITE";
        /// CTRL_UNITS: time units of the model (1 s, 2 min, 3 h, 4 d, 5 y).
        ctrl_units: i64 = 1, "CTRL_UNITS";
        /// CV_TYPE: control objective (1 dead band, l1-norm; 2 setpoint, squared error; 3 derivative form).
        cv_type: i64 = 1, "CV_TYPE";
        /// CV_WGT_SLOPE: slope of the CV weight over the horizon.
        cv_wgt_slope: f64 = 0.0, "CV_WGT_SLOPE";
        /// CV_WGT_START: time point where CV weights start.
        cv_wgt_start: i64 = 0, "CV_WGT_START";
        /// DBS_LEVEL: 1 writes the full options file.
        dbs_level: i64 = 1, "DBS_LEVEL";
        /// DBS_READ: 1 reads options from the options file.
        dbs_read: i64 = 1, "DBS_READ";
        /// DBS_WRITE: 1 writes options after the solve.
        dbs_write: i64 = 1, "DBS_WRITE";
        /// DIAGLEVEL: amount of diagnostic output, 0 to 10.
        diaglevel: i64 = 0, "DIAGLEVEL";
        /// EV_TYPE: estimation objective (1 dead band, l1-norm; 2 squared error; 3 approximate absolute value).
        ev_type: i64 = 1, "EV_TYPE";
        /// EV_WGT_SLOPE: slope of the estimation weight over the horizon.
        ev_wgt_slope: f64 = 0.0, "EV_WGT_SLOPE";
        /// FILTER: measurement filter factor, 0 to 1.
        filter: f64 = 1.0, "FILTER";
        /// FRZE_CHK: 1 checks measurements for a frozen value.
        frze_chk: i64 = 1, "FRZE_CHK";
        /// HIST_HOR: number of history points kept.
        hist_hor: i64 = 0, "HIST_HOR";
        /// HIST_UNITS: time units of the history (0 same as model).
        hist_units: i64 = 0, "HIST_UNITS";
        /// ICD_CALC: 1 calculates initial conditions of differential states.
        icd_calc: i64 = 0, "ICD_CALC";
        /// IMODE: 1 steady-state simulation, 2 steady-state estimation, 3 steady-state
        /// optimization, 4 dynamic simulation, 5 dynamic estimation, 6 dynamic control,
        /// 7 sequential simulation, 8 sequential estimation, 9 sequential control.
        imode: i64 = 3, "IMODE";
        /// LINEAR: 1 states that the model is linear.
        linear: i64 = 0, "LINEAR";
        /// MAX_ITER: iteration limit of the solver.
        max_iter: i64 = 250, "MAX_ITER";
        /// MAX_MEMORY: memory allowed, as a power of 10 of megabytes.
        max_memory: i64 = 4, "MAX_MEMORY";
        /// MAX_TIME: time limit of a run in seconds.
        max_time: f64 = 1.0e20, "MAX_TIME";
        /// MEAS_CHK: 1 checks measurements against validity limits.
        meas_chk: i64 = 1, "MEAS_CHK";
        /// MV_DCOST_SLOPE: slope of the MV move cost over the horizon.
        mv_dcost_slope: f64 = 0.1, "MV_DCOST_SLOPE";
        /// MV_STEP_HOR: time points held between MV moves.
        mv_step_hor: i64 = 1, "MV_STEP_HOR";
        /// MV_TYPE: 0 holds an MV between time points, 1 interpolates.
        mv_type: i64 = 0, "MV_TYPE";
        /// NODES: collocation nodes per time step, 2 to 6.
        nodes: i64 = 2, "NODES";
        /// OTOL: objective tolerance.
        otol: f64 = 1.0e-6, "OTOL";
        /// REDUCE: depth of the presolve that removes variables and equations.
        reduce: i64 = 0, "REDUCE";
        /// REQCTRLMODE: requested controller mode (1 simulate, 2 predict, 3 control).
        reqctrlmode: i64 = 3, "REQCTRLMODE";
        /// REPLAY: row of the replay file to use, 0 for none.
        replay: i64 = 0, "REPLAY";
        /// RTOL: equation tolerance.
        rtol: f64 = 1.0e-6, "RTOL";
        /// SCALING: 1 scales variables and equations.
        scaling: i64 = 1, "SCALING";
        /// SENSITIVITY: 1 writes a sensitivity analysis.
        sensitivity: i64 = 0, "SENSITIVITY";
        /// SEQUENTIAL: 1 solves simulation and optimization in sequence.
        sequential: i64 = 0, "SEQUENTIAL";
        /// SOLVER: the solver.
        solver: Solver = Solver::Cpopt, "SOLVER";
        /// SOLVER_EXTENSION: solve somewhere other than APMonitor.
        solver_extension: SolverExtension = SolverExtension::Off, "SOLVER_EXTENSION";
        /// SPC_CHART: statistical process control chart selection.
        spc_chart: i64 = 0, "SPC_CHART";
        /// SPECS: 1 reads specifications from the model files.
        specs: i64 = 1, "SPECS";
        /// STREAM_LEVEL: detail of stream reporting for flowsheets.
        stream_level: i64 = 0, "STREAM_LEVEL";
        /// TIME_SHIFT: time points the solution is shifted each cycle.
        time_shift: i64 = 1, "TIME_SHIFT";
        /// WEB: 1 writes web pages of the results.
        web: i64 = 0, "WEB";
        /// WEB_MENU: 1 shows the menu on the web pages.
        web_menu: i64 = 1, "WEB_MENU";
        /// WEB_PLOT_FREQ: seconds between plot updates.
        web_plot_freq: i64 = 1, "WEB_PLOT_FREQ";
        /// WEB_REFRESH: seconds between page refreshes.
        web_refresh: i64 = 10, "WEB_REFRESH";
        /// WSL_EXE: executable used under Windows Subsystem for Linux (0 Linux, 1 Windows).
        wsl_exe: i64 = 1, "WSL_EXE";
    }
    outputs {
        /// APPINFO: application information code of the last solve.
        appinfo: i64 = 0, "APPINFO";
        /// APPINFOCHG: change of APPINFO from the solve before.
        appinfochg: i64 = 0, "APPINFOCHG";
        /// APPSTATUS: 1 when the last solve succeeded.
        appstatus: i64 = 1, "APPSTATUS";
        /// CTRLMODE: controller mode in effect.
        ctrlmode: i64 = 1, "CTRLMODE";
        /// ITERATIONS: iterations of the last solve.
        iterations: i64 = 1, "ITERATIONS";
        /// OBJFCNVAL: objective value of the last solve.
        objfcnval: f64 = 0.0, "OBJFCNVAL";
        /// SOLVESTATUS: 1 when the solver reported success.
        solvestatus: i64 = 1, "SOLVESTATUS";
        /// SOLVETIME: seconds the solver took.
        solvetime: f64 = 1.0, "SOLVETIME";
    }
    inout {
        /// BAD_CYCLES: failed cycles in a row.
        bad_cycles: i64 = 0, "BAD_CYCLES";
        /// COLDSTART: 1 or 2 restarts the application from its initial values.
        coldstart: i64 = 0, "COLDSTART";
        /// CTRL_HOR: time points of the control horizon.
        ctrl_hor: i64 = 1, "CTRL_HOR";
        /// CTRL_TIME: time step of the control horizon.
        ctrl_time: f64 = 60.0, "CTRL_TIME";
        /// CYCLECOUNT: number of solves so far.
        cyclecount: i64 = 0, "CYCLECOUNT";
        /// PRED_HOR: time points of the prediction horizon.
        pred_hor: i64 = 1, "PRED_HOR";
        /// PRED_TIME: time step of the prediction horizon.
        pred_time: f64 = 60.0, "PRED_TIME";
    }
}

impl fmt::Display for Options {
    /// Every option as `NAME = value`, one per line, in alphabetical order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<String> = self.list().into_iter().map(|(name, value)| format!("{name} = {value}")).collect();
        write!(f, "{}", lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solver_names_and_numbers() {
        assert_eq!(Solver::from_name("apopt").unwrap(), Solver::Apopt);
        assert_eq!(Solver::from_number(3).unwrap(), Solver::Cpopt);
        assert_eq!(Solver::from_number(5).unwrap(), Solver::Ipopt);
        assert_eq!(Solver::from_number(0).unwrap(), Solver::All);
        assert!(Solver::from_number(4).unwrap_err().to_string().contains("EOPT"));
        assert_eq!(Solver::default(), Solver::Cpopt);
        for solver in [Solver::All, Solver::Apopt, Solver::Bpopt, Solver::Cpopt, Solver::Ipopt] {
            assert_eq!(Solver::from_number(solver.number()).unwrap(), solver);
            assert_eq!(Solver::from_apm_number(solver.apm_number()), Some(solver));
        }
        assert_eq!((Solver::Cpopt.apm_number(), Solver::Ipopt.apm_number()), (4, 3));
        for retired in [6, 7, 8] {
            assert!(Solver::from_number(retired).unwrap_err().to_string().starts_with("Retired solver"));
        }
        assert!(Solver::from_name("SNOPT").unwrap_err().to_string().starts_with("Retired solver"));
        assert!(Solver::from_name("MINOS").unwrap_err().to_string().starts_with("Retired solver"));
        assert!(Solver::from_number(9).unwrap_err().to_string().contains("Solver `9` not found"));
        assert!(Solver::from_name("gurobi").unwrap_err().to_string().contains("not found"));
    }

    #[test]
    fn only_inputs_are_sent() {
        let text = Options::default().overrides_string();
        assert!(text.starts_with("APM.AUTO_COLD = 0\nAPM.BNDS_CHK = 1\n"));
        assert!(text.contains("APM.MAX_TIME = 1e+20\n"));
        assert!(text.contains("APM.SOLVER = 4\n")); // CPOPT in APMonitor's numbers
        assert!(text.ends_with("APM.PRED_TIME = 60.0\n"));
        assert!(!text.contains("OBJFCNVAL"));
        assert_eq!(text.lines().count(), Options::INPUTS.len() + Options::INOUT.len());
    }

    #[test]
    fn display_is_sorted() {
        let text = Options::default().to_string();
        assert!(text.starts_with("APPINFO = 0\nAPPINFOCHG = 0\nAPPSTATUS = 1\nAUTO_COLD = 0"));
    }
}
