//! Reading the solution: `results.json` and `options.json`.

use std::fs;

use crate::error::{GekkoError, Result};
use crate::json::Json;
use crate::model::Gekko;
use crate::vars::{ParamSlot, VarSlot};

/// Values of option `name` from one variable's entry in `options.json`.
/// APMonitor writes a horizon option as one value under `name` or as
/// `name[0]`, `name[1]`, ... (PRED starts at 0, DPRED at 1).
fn indexed_option(entry: &Json, name: &str) -> Vec<f64> {
    if let Some(value) = entry.get(name) {
        return value.as_f64_vec().unwrap_or_default();
    }
    let prefix = format!("{name}[");
    let mut indexed: Vec<(i64, f64)> = Vec::new();
    for (key, value) in entry.members() {
        if let Some(rest) = key.strip_prefix(&prefix) {
            if let Some(number) = rest.strip_suffix(']') {
                if let (Ok(i), Some(v)) = (number.parse::<i64>(), value.as_f64()) {
                    indexed.push((i, v));
                }
            }
        }
    }
    indexed.sort_by_key(|(i, _)| *i);
    indexed.into_iter().map(|(_, v)| v).collect()
}

fn number(entry: &Json, name: &str) -> Option<f64> {
    entry.get(name).and_then(Json::as_f64)
}

fn is_name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Replace `Inf`, `+Inf` and `-Inf` that stand alone with `NaN`.
pub(crate) fn replace_inf(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut copied = 0;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 3] == b"Inf" {
            let after_ok = i + 3 == bytes.len() || !is_name_char(bytes[i + 3]);
            let mut start = i;
            if start > 0 && (bytes[start - 1] == b'+' || bytes[start - 1] == b'-') {
                start -= 1;
            }
            let before_ok = start == 0 || !is_name_char(bytes[start - 1]);
            // a sign that follows a name character is not part of the token
            let (start, before_ok) = if before_ok {
                (start, true)
            } else {
                (i, i == 0 || !is_name_char(bytes[i - 1]))
            };
            if after_ok && before_ok && start >= copied {
                out.push_str(&text[copied..start]);
                out.push_str("NaN");
                copied = i + 3;
                i += 3;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[copied..]);
    out
}

impl Gekko {
    /// Make `results.json` standard JSON apart from `NaN`: values that
    /// are not finite are written by APMonitor as `Inf`.
    pub(crate) fn sanitize_results_json(&mut self) -> Result<()> {
        let path = self.path.join("results.json");
        let Ok(text) = fs::read_to_string(&path) else {
            return Ok(()); // reported when the results are loaded
        };
        let fixed = replace_inf(&text);
        if fixed != text {
            fs::write(&path, fixed)?;
        }
        Ok(())
    }

    /// Load the solution values into the parameters, intermediates and
    /// variables of the model.
    pub fn load_results(&mut self) -> Result<Json> {
        let path = self.path.join("results.json");
        let text = fs::read_to_string(&path).map_err(|_| {
            // no results file: apm did not finish this solve
            GekkoError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!(
                    "'results.json' not found in {}. The solver did not return a solution. Show the solver output with m.solve(Disp::On).",
                    self.path.display()
                ),
            ))
        })?;
        let data = Json::parse(&text)?;
        let mut missing: Vec<String> = Vec::new();
        for p in &mut self.params {
            let base = p.base_mut();
            match data.get(&base.name).and_then(Json::as_f64_vec) {
                Some(values) => base.value.load(values),
                None => missing.push(base.name.clone()),
            }
        }
        for i in &mut self.intermediates {
            match data.get(&i.name).and_then(Json::as_f64_vec) {
                Some(values) => i.value.load(values),
                None => missing.push(i.name.clone()),
            }
        }
        for v in &mut self.vars {
            let base = v.base_mut();
            match data.get(&base.name).and_then(Json::as_f64_vec) {
                Some(values) => base.value.load(values),
                None => missing.push(base.name.clone()),
            }
        }
        for name in missing {
            self.warn(format!("{name} not found in results file"));
        }
        Ok(data)
    }

    /// Load the options that APMonitor reports: the global ones and those
    /// of each FV, MV, SV and CV.
    pub fn load_json(&mut self) -> Result<Json> {
        let path = self.path.join("options.json");
        let text = fs::read_to_string(&path)?;
        let data = Json::parse(&text)?;
        if let Some(apm) = data.get("APM") {
            self.options.load(apm);
        }
        for p in &mut self.params {
            let Some(entry) = data.get(&p.base().name) else { continue };
            match p {
                ParamSlot::Param(_) => {}
                ParamSlot::Fv(d) => {
                    d.lstval = number(entry, "LSTVAL");
                    d.newval = number(entry, "NEWVAL");
                }
                ParamSlot::Mv(d) => {
                    d.fv.lstval = number(entry, "LSTVAL");
                    d.fv.newval = number(entry, "NEWVAL");
                    d.aws = number(entry, "AWS").map(|v| v as i64);
                    d.dpred = indexed_option(entry, "DPRED");
                    d.nxtval = number(entry, "NXTVAL");
                    d.pred = indexed_option(entry, "PRED");
                }
            }
        }
        for v in &mut self.vars {
            let Some(entry) = data.get(&v.base().name) else { continue };
            match v {
                VarSlot::Var(_) => {}
                VarSlot::Sv(d) => {
                    d.model = number(entry, "MODEL");
                    d.pred = indexed_option(entry, "PRED");
                }
                VarSlot::Cv(d) => {
                    d.sv.model = number(entry, "MODEL");
                    d.sv.pred = indexed_option(entry, "PRED");
                    d.lstval = number(entry, "LSTVAL");
                    d.bias = number(entry, "BIAS");
                }
            }
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inf_tokens_become_nan() {
        assert_eq!(replace_inf("[1.0, +Inf, -Inf, Inf]"), "[1.0, NaN, NaN, NaN]");
        assert_eq!(replace_inf("\"Info\": 1, \"xInf\": 2"), "\"Info\": 1, \"xInf\": 2");
        assert_eq!(replace_inf("Inf"), "NaN");
        assert_eq!(replace_inf("[-Inf]"), "[NaN]");
        assert_eq!(replace_inf("no change"), "no change");
    }

    #[test]
    fn horizon_options_are_read_in_index_order() {
        let entry = Json::parse("{\"PRED[0]\": 1.0, \"PRED[10]\": 3.0, \"PRED[2]\": 2.0, \"DPRED\": 5.0}").unwrap();
        assert_eq!(indexed_option(&entry, "PRED"), vec![1.0, 2.0, 3.0]);
        assert_eq!(indexed_option(&entry, "DPRED"), vec![5.0]);
        assert!(indexed_option(&entry, "OSTATUS").is_empty());
    }
}
