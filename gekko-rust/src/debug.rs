//! Checks of a model and its options (`debug=3` in Python's `m.solve`).

use crate::error::{GekkoError, Result};
use crate::json::Json;
use crate::model::{CsvStatus, Gekko};
use crate::vars::VarSlot;

/// Names that APMonitor reserves for functions and objects.
const ILLEGAL: [&str; 21] = [
    "abs", "arx", "cos", "erf", "exp", "log", "pwl", "sin", "sum", "tan", "abs2", "abs3", "max2", "max3", "min2",
    "min3", "sqrt", "asin", "acos", "atan", "vsum",
];

impl Gekko {
    /// Store a message and print it, as Python prints its warnings.
    fn notice(&mut self, message: impl Into<String>) {
        let message = message.into();
        println!("{message}");
        self.warn(message);
    }

    /// Check that no name is used twice and none is reserved
    /// (`m.name_check`).
    pub fn name_check(&mut self) -> Result<()> {
        let mut names: Vec<String> = Vec::new();
        names.extend(self.constants.iter().map(|c| c.name.clone()));
        names.extend(self.params.iter().map(|p| p.base().name.clone()));
        names.extend(self.vars.iter().map(|v| v.base().name.clone()));
        names.extend(self.intermediates.iter().map(|i| i.name.clone()));
        names.extend(self.objects.iter().map(|o| o.split('=').next().unwrap_or("").trim().to_string()));
        let mut seen = std::collections::HashSet::new();
        for name in names {
            if !seen.insert(name.clone()) {
                return Err(GekkoError::Model(format!("{name} is used multiple times")));
            }
            if ILLEGAL.contains(&name.as_str()) {
                return Err(GekkoError::Model(format!("{name} is an illegal name (reserved function name)")));
            }
            if name.starts_with("obj") {
                self.notice(format!(
                    "Warning: {name} is added to the objective function (name starts with 'obj')"
                ));
            }
            if name.starts_with("slk") {
                self.notice(format!(
                    "Warning: {name} is a slack variable (name starts with 'slk') -- lower bound of zero"
                ));
            }
        }
        Ok(())
    }

    /// Compare the options that were sent with the options APMonitor
    /// reports in `options.json` (`m.verify_input_options`). Returns the
    /// names that differ; each is also added to the warnings.
    pub fn verify_input_options(&mut self) -> Result<Vec<String>> {
        let text = std::fs::read_to_string(self.path.join("options.json"))?;
        let data = Json::parse(&text)?;
        let mut wrong: Vec<String> = Vec::new();
        let apm = data.get("APM");
        for (name, value) in self.options.input_values() {
            if name == "CSV_READ" && self.csv_status == CsvStatus::None {
                continue;
            }
            // SOLVER_EXTENSION is an option of this front end, not of APMonitor
            let Some(reported) = apm.and_then(|a| a.get(name)).and_then(Json::as_f64) else { continue };
            if reported != value {
                wrong.push(name.to_string());
            }
        }
        let otol = self.options.otol;
        let like = |sent: f64, reported: f64| sent + otol >= reported && sent - otol <= reported;
        let mut check = |name: &str, typed: bool, options: Vec<(&'static str, String)>| {
            if !typed {
                return;
            }
            let Some(entry) = data.get(name) else { return };
            for (option, sent) in options {
                // BIAS is sent and calculated: it is not an input only
                if option == "BIAS" {
                    continue;
                }
                let (Ok(sent), Some(reported)) = (sent.parse::<f64>(), entry.get(option).and_then(Json::as_f64)) else {
                    continue;
                };
                if !like(sent, reported) {
                    wrong.push(format!("{name}.{option}"));
                }
            }
        };
        for p in &self.params {
            check(&p.base().name, p.type_name().is_some(), p.options());
        }
        for v in &self.vars {
            check(&v.base().name, v.type_name().is_some(), v.options());
        }
        for name in &wrong {
            self.notice(format!("{name} was not written correctly"));
        }
        Ok(wrong)
    }

    /// Look for options that have no effect in the selected mode
    /// (`m.gk_logic_tree`). Returns the warnings.
    pub fn gk_logic_tree(&mut self) -> Vec<String> {
        let mut found: Vec<&str> = Vec::new();
        let o = &self.options;
        if o.csv_read == 1 {
            found.push("Warning: Variables will not be initialized with CSV_READ=1");
        } else if o.csv_read == 0 {
            found.push("Warning: Non-scalar Variable and Parameter values will not be used with CSV_READ=0");
        }
        if o.cyclecount > 1 && o.time_shift != 0 {
            found.push("Warning: All variables were time shifted on subsequent resolves");
        }
        let cvs: Vec<&crate::vars::CvData> =
            self.vars.iter().filter_map(|v| if let VarSlot::Cv(d) = v { Some(d) } else { None }).collect();
        let last_time = self.time().last().copied().unwrap_or(0.0);
        if o.imode % 3 == 0 {
            // control modes
            if o.cv_type == 1 {
                for cv in cvs.iter().filter(|cv| cv.status == Some(1)) {
                    if cv.sp.is_some() {
                        found.push("Warning: Use SPHI and SPLO (not SP) when CV_TYPE is 1");
                        break;
                    }
                    if cv.wsp.is_some() {
                        found.push("Warning: Use WSPHI and WSPLO (not WSP) when CV_TYPE is 1");
                        break;
                    }
                }
            } else if o.cv_type == 2 {
                for cv in cvs.iter().filter(|cv| cv.status == Some(1)) {
                    if cv.sphi.is_some() || cv.splo.is_some() {
                        found.push("Warning: Use SP (not SPHI and SPLO) when CV_TYPE is 2");
                        break;
                    }
                    if cv.wsphi.is_some() || cv.wsplo.is_some() {
                        found.push("Warning: Use WSP (not WSPHI and WSPLO) when CV_TYPE is 2");
                        break;
                    }
                }
            }
            if o.imode > 5 {
                for cv in cvs.iter().filter(|cv| cv.status == Some(1)) {
                    if cv.tr_init.is_some_and(|t| t > 0) && cv.tau.is_some_and(|tau| tau > last_time) {
                        found.push("Warning: Trajectory time constant (TAU) longer than time horizon and TR_INIT not 0");
                    }
                    if cv.tr_open.is_some() && o.cv_type != 1 {
                        found.push("Warning: TR_OPEN only for CV_TYPE=1");
                    }
                }
            }
        }
        if (o.imode + 1) % 3 == 0 {
            // estimation modes
            for cv in &cvs {
                if cv.status == Some(1) {
                    found.push("Warning: STATUS of CVs has no effect in estimation. Use FSTATUS.");
                }
                if cv.meas_gap.is_some() && o.ev_type != 1 {
                    found.push("Warning: MEAS_GAP only for EV_TYPE=1");
                }
            }
        }
        let unused_measurement = |meas: Option<f64>, fstatus: Option<f64>| meas.is_some() && fstatus == Some(0.0);
        for v in &self.vars {
            if v.sv().is_some_and(|d| unused_measurement(d.meas, d.fstatus)) {
                found.push("Warning: MEAS not used when FSTATUS = 0");
            }
        }
        for p in &self.params {
            if p.fv().is_some_and(|d| unused_measurement(d.meas, d.fstatus)) {
                found.push("Warning: MEAS not used when FSTATUS = 0");
            }
        }
        let found: Vec<String> = found.into_iter().map(str::to_string).collect();
        for message in &found {
            self.notice(message.clone());
        }
        found
    }
}
