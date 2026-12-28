//! Writers of the files that APMonitor reads: the model (`.apm`), the data
//! (`.csv`), the variable classes (`.info`), the options
//! (`measurements.dbs`) and the solver's own options.
//!
//! Each writer follows the Python writer of the same name line for line,
//! so that a model gives the same files from either language. Lines end
//! with a line feed on every platform.

use std::fs;

use crate::error::{GekkoError, Result};
use crate::model::{CsvStatus, Gekko, InputLayout, Observed};
use crate::options::{Solver, SolverExtension};
use crate::value::{Change, Value};
use crate::vars::{ParamSlot, VarSlot};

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
            model_error("Solver options only available for APOPT(1), CPOPT(3) and IPOPT(5)")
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
        let imode = self.options.imode;
        let steady = imode == 1 || imode == 3;
        // The distributed executable keeps nothing between solves. After a
        // successful solve the values that did not change are supplied again.
        let eligible = self.supplies_inputs_again();
        let identity = (self.path.clone(), self.name.clone());
        let previous = if eligible { self.input_layout.clone().filter(|layout| layout.identity == identity) } else { None };
        let observed = if eligible && imode == 2 { self.observations(previous.as_ref()) } else { Observed::new() };
        if previous.is_some() {
            self.options.appstatus = 0;
            self.options.solvestatus = 0;
        }
        match &previous {
            Some(layout) if steady => self.write_inputs(true, &observed, layout)?,
            _ => self.build_model()?,
        }
        // new measurements stay marked as changed until a solve has used them
        let pending: Vec<usize> = (0..self.vars.len())
            .filter(|&k| {
                let base = self.vars[k].base();
                base.value.change == Change::All && observed.contains_key(&base.name)
            })
            .collect();
        let written = match &previous {
            Some(layout) if imode == 2 || (imode >= 4 && (layout.imode == 1 || layout.imode == 3)) => {
                self.write_inputs(false, &observed, layout)
            }
            _ => self.write_csv(),
        };
        for k in pending {
            self.vars[k].base_mut().value.change = Change::All;
        }
        written?;
        self.generate_dbs_file()?;
        self.write_solver_options()?;
        let counts = (self.vars.len(), self.params.len());
        match &previous {
            // a steady model that grew: name the classes of the new items
            Some(layout) if steady && self.options.cyclecount >= 1 && layout.counts != counts => {
                fs::write(self.path.join(format!("{}.info", self.name)), self.info_text())?;
            }
            _ => self.write_info()?,
        }
        self.staged_inputs = eligible.then_some(observed);
        Ok(())
    }

    /// True when a repeated solve has to supply its inputs again: a local
    /// solve of files that this crate wrote, with the distributed executable.
    fn supplies_inputs_again(&self) -> bool {
        let imode = self.options.imode;
        !self.remote
            && self.options.solver_extension == SolverExtension::Off
            && self.options.solver != Solver::All
            && self.apm_exe.is_none()
            && std::env::var_os("GEKKO_APM_EXE").map_or(true, |v| v.is_empty())
            && (self.options.csv_read == 2 || imode == 1 || imode == 3)
            && (1..=9).contains(&imode)
    }

    /// The measured values of the controlled variables of a regression
    /// (`_rust_observations` in Python). The solve replaces them with the
    /// fitted values, so they are kept for the next solve.
    fn observations(&self, previous: Option<&InputLayout>) -> Observed {
        let mut observed = Observed::new();
        for v in &self.vars {
            let (VarSlot::Cv(_), Some(d)) = (v, v.sv()) else { continue };
            let base = v.base();
            if d.fstatus != Some(1.0) || d.meas.is_some() || !base.override_csv.is_empty() {
                continue;
            }
            let value = &base.value;
            if value.change == Change::All {
                if !value.is_scalar() && !value.is_empty() && value.iter().all(|x| x.is_finite()) {
                    observed.insert(base.name.clone(), (value.to_vec(), value.int));
                }
            } else if let Some((data, int)) = previous.and_then(|layout| layout.observed.get(&base.name)) {
                let (mut data, mut int) = (data.clone(), *int);
                if let Change::Some(changed) = &value.change {
                    int = false;
                    for &i in changed {
                        if i < data.len() && i < value.len() {
                            data[i] = value[i];
                        }
                    }
                }
                observed.insert(base.name.clone(), (data, int));
            }
        }
        observed
    }

    /// Write the model file (`write_model`) or the data file with the
    /// values that did not change since the last solve
    /// (`_rust_write_inputs` in Python). The values of the model are left
    /// as they were.
    fn write_inputs(&mut self, write_model: bool, observed: &Observed, previous: &InputLayout) -> Result<()> {
        let mode = self.options.imode;
        let steady = mode == 1 || mode == 3;
        let size = if mode > 3 {
            match &self.time {
                Some(time) => time.len(),
                // the writer reports the missing time points
                None => return self.write_csv(),
            }
        } else if mode == 2 {
            self.vars
                .iter()
                .map(|v| &v.base().value)
                .chain(self.params.iter().map(|p| &p.base().value))
                .find(|value| value.change != Change::No && value.len() > 1)
                .map_or(previous.size, |value| value.len())
        } else {
            1
        };
        let connected = !self.connections.is_empty();
        let adjusted = self.params.iter().any(|p| p.fv().is_some_and(|d| d.status.unwrap_or(0) != 0));
        // (variable or parameter, position, value for the file)
        let mut staged: Vec<(bool, usize, Value)> = Vec::new();
        for (k, p) in self.params.iter().enumerate() {
            let base = p.base();
            let value = &base.value;
            // an FV that the solver does not adjust has one value
            let fixed = match p {
                ParamSlot::Fv(d) => {
                    d.status.unwrap_or(0) == 0
                        && (d.fstatus.unwrap_or(0.0) == 0.0 || steady)
                        && (mode == 2 || (!connected && (write_model || !base.name.starts_with("int_"))))
                        && base.override_csv.is_empty()
                        && (d.meas.is_none() || write_model)
                }
                _ => false,
            };
            if (p.type_name().is_some() && !fixed) || (!write_model && value.change == Change::All) || value.is_scalar() {
                continue;
            }
            let scalar = |x: f64, int: bool| Value { data: vec![x], scalar: true, int, change: value.change.clone() };
            if fixed && write_model && value.change == Change::No {
                // a new measurement alone: it is the value of a steady model
                if let Some((fstatus, meas)) = p.fv().and_then(|d| d.fstatus.zip(d.meas)) {
                    if fstatus > 0.0 && fstatus <= 1.0 && meas.is_finite() {
                        staged.push((false, k, scalar(meas, false)));
                        continue;
                    }
                }
            }
            if value.is_empty() {
                continue;
            }
            let uniform = value.iter().all(|x| *x == value[0]);
            if write_model && fixed && value.len() == 1 {
                staged.push((false, k, scalar(value[0], value.int)));
                continue;
            }
            if (fixed && !uniform) || (write_model && value.change == Change::All && value.len() > 1) {
                continue;
            }
            if value.len() != size && !uniform {
                return Err(model_error(&format!("Supply a new profile for {} after the horizon change", base.name)));
            }
            staged.push((
                false,
                k,
                if write_model {
                    scalar(value[0], value.int)
                } else {
                    let data = if uniform { vec![value[0]; size] } else { value.to_vec() };
                    Value { data, scalar: false, int: value.int, change: Change::All }
                },
            ));
        }
        if !write_model {
            for (k, v) in self.vars.iter().enumerate() {
                let base = v.base();
                let Some((data, int)) = observed.get(&base.name) else { continue };
                if base.value.change == Change::All {
                    continue;
                }
                if data.len() != size {
                    if mode == 2 && !adjusted {
                        // a prediction has nothing to fit: leave out the
                        // measurements of the earlier data
                        continue;
                    }
                    return Err(model_error(&format!("Supply new measurements for {} after the horizon change", base.name)));
                }
                staged.push((true, k, Value { data: data.clone(), scalar: false, int: *int, change: Change::All }));
            }
        }
        for (is_var, k, value) in staged.iter_mut() {
            let base = if *is_var { self.vars[*k].base_mut() } else { self.params[*k].base_mut() };
            std::mem::swap(&mut base.value, value);
        }
        let written = if write_model { self.build_model() } else { self.write_csv() };
        for (is_var, k, value) in staged {
            let base = if is_var { self.vars[k].base_mut() } else { self.params[k].base_mut() };
            base.value = value;
        }
        written
    }

    /// Add one of the solver's own options, written as `name value`.
    pub fn solver_option(&mut self, name: &str, value: impl std::fmt::Display) {
        self.solver_options.push(format!("{name} {value}"));
    }
}
