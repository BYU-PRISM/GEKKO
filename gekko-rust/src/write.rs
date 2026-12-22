//! Writers of the files that APMonitor reads: the model (`.apm`), the data
//! (`.csv`), the variable classes (`.info`), the options
//! (`measurements.dbs`) and the solver's own options.
//!
//! Each writer follows the Python writer of the same name line for line,
//! so that a model gives the same files from either language. Lines end
//! with a line feed on every platform.

use std::fs;

use crate::error::{GekkoError, Result};
use crate::model::{CsvStatus, Gekko};
use crate::value::Change;

fn model_error(text: &str) -> GekkoError {
    GekkoError::Model(text.to_string())
}

/// First 25 characters, as numpy's `%1.25s` format keeps.
fn cell25(text: String) -> String {
    if text.chars().count() > 25 {
        text.chars().take(25).collect()
    } else {
        text
    }
}

impl Gekko {
    /// The text of the model file.
    pub fn model_text(&self) -> String {
        let mut model = String::new();
        if !self.constants.is_empty() {
            model.push_str("Constants\n");
            for c in &self.constants {
                model.push_str(&format!("\t{} = {}\n", c.name, c.value.py()));
            }
            model.push_str("End Constants\n");
        }
        let declaration = |base: &crate::vars::Base| -> String {
            let mut line = format!("\t{}", base.name);
            let mut any = false;
            if base.value.is_scalar() {
                line.push_str(&format!(" = {}", base.value.scalar_num().py()));
                any = true;
            }
            if let Some(upper) = base.upper {
                if any {
                    line.push_str(", ");
                }
                any = true;
                line.push_str(&format!("<= {}", upper.py()));
            }
            if let Some(lower) = base.lower {
                if any {
                    line.push_str(", ");
                }
                line.push_str(&format!(">= {}", lower.py()));
            }
            line.push('\n');
            line
        };
        if !self.params.is_empty() {
            model.push_str("Parameters\n");
            for p in &self.params {
                model.push_str(&declaration(p.base()));
            }
            model.push_str("End Parameters\n");
        }
        if !self.vars.is_empty() {
            model.push_str("Variables\n");
            for v in &self.vars {
                model.push_str(&declaration(v.base()));
            }
            model.push_str("End Variables\n");
        }
        if !self.intermediates.is_empty() {
            model.push_str("Intermediates\n");
            for i in &self.intermediates {
                model.push_str(&format!("\t{}={}\n", i.name, i.equation));
            }
            model.push_str("End Intermediates\n");
        }
        if !self.equations.is_empty() || !self.objectives.is_empty() {
            model.push_str("Equations\n");
            for e in &self.equations {
                model.push_str(&format!("\t{}\n", e.text));
            }
            for o in &self.objectives {
                model.push_str(&format!("\t{}\n", o.text));
            }
            model.push_str("End Equations\n");
        }
        if !self.connections.is_empty() {
            model.push_str("Connections\n");
            for c in &self.connections {
                model.push_str(&format!("\t{c}\n"));
            }
            model.push_str("End Connections\n");
        }
        if !self.objects.is_empty() {
            model.push_str("Objects\n");
            for o in &self.objects {
                model.push_str(&format!("\t{o}\n"));
            }
            model.push_str("End Objects\n");
        }
        if !self.compounds.is_empty() {
            model.push_str("Compounds\n");
            for c in &self.compounds {
                model.push_str(&format!("  {c}\n"));
            }
            model.push_str("End Compounds\n");
        }
        // signs that meet, such as x+-2 from adding a negative number
        let model = model.replace("++", "+").replace("--", "+").replace("+-", "-").replace("-+", "-");
        let mut text = String::from("Model\n");
        text.push_str(&model);
        text.push_str("\nEnd Model");
        if !self.raw.is_empty() {
            text.push('\n');
            for r in &self.raw {
                text.push_str(r);
                text.push('\n');
            }
        }
        text
    }

    /// Write the model file `<name>.apm`.
    pub(crate) fn build_model(&mut self) -> Result<()> {
        let text = self.model_text();
        fs::write(self.path.join(format!("{}.apm", self.name)), text)?;
        Ok(())
    }

    /// Write the data file `<name>.csv` with the time points of a dynamic
    /// model and every value that changed since the last solve.
    pub(crate) fn write_csv(&mut self) -> Result<()> {
        let imode = self.options.imode;
        let mut columns: Vec<(String, Vec<String>)> = Vec::new();
        let mut length = 1usize;
        let mut first_array = false;
        if imode > 3 {
            match &self.time {
                Some(time) => {
                    length = time.len();
                    columns.push(("time".to_string(), (0..time.len()).map(|i| time.cell(i)).collect()));
                }
                None => {
                    return Err(model_error("Set the time points with set_time() for a dynamic mode (IMODE>3)."));
                }
            }
            first_array = true;
        } else if self.time.is_some() {
            self.warn("Warning: model time only used for dynamic modes (IMODE>3)");
        }
        let n_vars = self.vars.len();
        for k in 0..(n_vars + self.params.len()) {
            // measurement and its place in the column, read before the value is borrowed
            let (is_cv, meas, fdelay) = if k < n_vars {
                match &self.vars[k] {
                    crate::vars::VarSlot::Var(_) => (false, None, 0),
                    crate::vars::VarSlot::Sv(d) => (false, d.meas, 0),
                    crate::vars::VarSlot::Cv(d) => (true, d.meas, d.fdelay.unwrap_or(0)),
                }
            } else {
                (false, self.params[k - n_vars].fv().and_then(|d| d.meas), 0)
            };
            let base = if k < n_vars { self.vars[k].base_mut() } else { self.params[k - n_vars].base_mut() };
            if base.value.change == Change::No {
                continue;
            }
            if !first_array {
                length = base.value.len();
                if (imode == 1 || imode == 3) && length > 1 {
                    return Err(model_error("This steady-state IMODE only allows scalar values."));
                } else if imode == 2 && length == 1 {
                    // the first value may be a scalar while the measured
                    // values are longer: scalars go in the model file
                    continue;
                }
            }
            let mut cells: Vec<String>;
            match base.value.change.clone() {
                Change::All => {
                    if base.value.is_scalar() || base.value.len() == 1 {
                        base.value.expand(length);
                    } else if base.value.len() != length {
                        return Err(model_error(
                            "Data arrays must have the same length, and match time discretization in dynamic problems",
                        ));
                    }
                    cells = (0..base.value.len()).map(|i| base.value.cell(i)).collect();
                }
                Change::Some(changed) => {
                    if base.value.is_scalar() || base.value.len() == 1 {
                        base.value.expand(length);
                    }
                    cells = vec![" ".to_string(); base.value.len()];
                    for i in changed {
                        if i < cells.len() {
                            cells[i] = base.value.cell(i);
                        }
                    }
                }
                Change::No => unreachable!(),
            }
            base.value.change = Change::No;
            // a text in place of a number makes APMonitor read the measurement
            if meas.is_some() {
                let row = if (imode == 5 || imode == 8) && is_cv {
                    // in estimation the measurement is at the end of the
                    // horizon, moved back by the delay
                    cells.len() as i64 - 1 - fdelay
                } else {
                    0
                };
                if row < 0 || row as usize >= cells.len() {
                    return Err(model_error("The measurement delay FDELAY is longer than the horizon."));
                }
                cells[row as usize] = "measurement".to_string();
            }
            // values fixed through a connection replace the initial values
            for (pos, value) in &base.override_csv {
                if *pos >= cells.len() {
                    return Err(model_error(&format!(
                        "A value of {} is fixed at step {}, past the end of its {} values.",
                        base.name,
                        pos,
                        cells.len()
                    )));
                }
                cells[*pos] = value.py();
            }
            if cells.len() != length {
                return Err(model_error(
                    "All variable value arrays must be the same length (and match the length of model time in dynamic problems).",
                ));
            }
            columns.push((base.name.clone(), cells));
            first_array = true;
            // the measurement is used once
            if meas.is_some() {
                if k < n_vars {
                    if let Some(d) = self.vars[k].sv_mut() {
                        d.meas = None;
                    }
                } else if let Some(d) = self.params[k - n_vars].fv_mut() {
                    d.meas = None;
                }
            }
        }
        if !first_array {
            self.csv_status = CsvStatus::None;
            return Ok(());
        }
        let mut text = columns.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(",");
        text.push('\n');
        let rows = columns.iter().map(|(_, cells)| cells.len()).max().unwrap_or(0);
        for row in 0..rows {
            let line: Vec<String> = columns.iter().map(|(_, cells)| cell25(cells[row].clone())).collect();
            text.push_str(&line.join(","));
            text.push('\n');
        }
        fs::write(self.path.join(format!("{}.csv", self.name)), text)?;
        self.csv_status = CsvStatus::Generated;
        Ok(())
    }

    /// The text of the options file.
    pub fn dbs_text(&self) -> String {
        let mut text = self.options.overrides_string();
        for p in &self.params {
            let name = &p.base().name;
            for (option, value) in p.options() {
                text.push_str(&format!("{name}.{option} = {value}\n"));
            }
        }
        for v in &self.vars {
            let name = &v.base().name;
            for (option, value) in v.options() {
                text.push_str(&format!("{name}.{option} = {value}\n"));
            }
        }
        text
    }

    /// Write the options file `measurements.dbs`.
    pub(crate) fn generate_dbs_file(&mut self) -> Result<()> {
        fs::write(self.path.join("measurements.dbs"), self.dbs_text())?;
        Ok(())
    }

    /// The solver's own options as the text of their file, or `None` when
    /// there are none.
    pub(crate) fn solver_options_file(&self) -> Result<Option<(&'static str, String)>> {
        if self.solver_options.is_empty() {
            return Ok(None);
        }
        let file = self.options.solver.option_file().ok_or_else(|| {
            model_error("Solver options only available for APOPT(1), IPOPT(3) and CPOPT(4)")
        })?;
        let mut text = self.solver_options.join("\n");
        text.push('\n'); // the last option is ignored without it
        Ok(Some((file, text)))
    }

    /// Write the solver's own options to `apopt.opt`, `ipopt.opt` or `cpopt.opt`.
    pub(crate) fn write_solver_options(&mut self) -> Result<()> {
        if self.remote {
            // sent with the model for a remote solve
            self.solver_options_file()?;
            return Ok(());
        }
        if let Some((file, text)) = self.solver_options_file()? {
            fs::write(self.path.join(file), text)?;
        }
        Ok(())
    }

    /// The text of the file that names the FV, MV, SV and CV.
    pub fn info_text(&self) -> String {
        let mut text = String::new();
        for v in &self.vars {
            if let Some(kind) = v.type_name() {
                text.push_str(&format!("{}, {}\n", kind, v.base().name));
            }
        }
        for p in &self.params {
            if let Some(kind) = p.type_name() {
                text.push_str(&format!("{}, {}\n", kind, p.base().name));
            }
        }
        text
    }

    /// Write `<name>.info`. The classes cannot change after declaration,
    /// so the file is written until the first solve succeeds.
    pub(crate) fn write_info(&mut self) -> Result<()> {
        if self.options.cyclecount < 1 {
            fs::write(self.path.join(format!("{}.info", self.name)), self.info_text())?;
        }
        Ok(())
    }

    /// Write every input file without solving, for inspection or for
    /// running `apm` by hand.
    pub fn write_files(&mut self) -> Result<()> {
        self.build_model()?;
        self.write_csv()?;
        self.generate_dbs_file()?;
        self.write_solver_options()?;
        self.write_info()?;
        Ok(())
    }

    /// Add one of the solver's own options, written as `name value`.
    pub fn solver_option(&mut self, name: &str, value: impl std::fmt::Display) {
        self.solver_options.push(format!("{name} {value}"));
    }
}
