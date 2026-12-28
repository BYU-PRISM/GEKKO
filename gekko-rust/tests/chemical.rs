//! Chemical compounds, thermodynamic properties and flowsheet objects.
//!
//! Each model is written in Rust as tools/freeze_chemical.py writes it
//! in Python (keep the two in step). The input files are compared byte
//! for byte with the files Python GEKKO wrote. The models that Python
//! solves with the local apm executable are solved here as well, and
//! every value is compared with the value Python held. Errors are
//! compared with the messages Python gave (tests/fixtures/chem_python).

mod common;

use common::{apm_available, assert_all_values_match, assert_folder_matches, fixture, has_fixture};
use gekko::chemical::{Attached, Flowsheet, ObjectName, Phase, Properties, Thermo};
use gekko::json::Json;
use gekko::prelude::*;

const CONSTANT: [&str; 31] = [
    "mw", "tc", "pc", "vc", "ccf", "mp", "tpt", "tpp", "nbp", "lmv", "ighf", "iggf", "igae", "shf", "sgf", "sae",
    "hfmp", "snhc", "af", "rg", "sp", "dm", "r", "q", "ri", "fp", "lfl", "ufl", "lflt", "uflt", "ait",
];
const TEMPERATURE: [&str; 18] = [
    "sd", "ld", "svp", "lvp", "hvap", "scp", "lcp", "igcp", "svc", "lv", "vv", "sk", "lk", "vk", "st", "sh", "lh", "vh",
];

/// Whether Python solves the fixture with the local executable.
#[derive(Clone, Copy, PartialEq)]
enum Python {
    Solves,
    /// Only the input files are compared.
    DoesNotSolve,
}

/// Compare the input files with Python's, then solve and compare every value.
fn check(mut m: Gekko, name: &str, python: Python) {
    m.remove_files_on_drop(true);
    m.write_files().unwrap();
    assert_folder_matches(&m, name);
    let csv = format!("{name}.csv");
    if !has_fixture(name, &csv) {
        assert!(!m.path().join(&csv).exists(), "{csv} written, Python wrote none");
    }
    // Python's error where the distributed executable lacks a feature of the model
    let local_error = has_fixture(name, "local_error.txt");
    assert_eq!(
        has_fixture(name, "expected.json"),
        python == Python::Solves && !local_error,
        "{name}: fixture and test disagree"
    );
    if python == Python::DoesNotSolve {
        return;
    }
    if !apm_available() {
        eprintln!("{name}: files compared, not solved: no apm executable");
        return;
    }
    if local_error {
        let want = std::fs::read_to_string(common::fixture_dir(name).join("local_error.txt")).unwrap();
        let err = m.run(Disp::Off).unwrap_err();
        assert_eq!(err.to_string(), want.trim_end(), "{name}");
        return;
    }
    m.run(Disp::Off).unwrap();
    assert_all_values_match(&m, name);
}

/// A model with compounds and a flowsheet, as the examples of the
/// documentation start.
fn model(name: &str, compounds: &[&str], level: i64) -> (Gekko, Properties, Flowsheet) {
    let mut m = Gekko::named(format!("chem_{name}")).with_solver(gekko::Solver::Ipopt);
    let mut c = Properties::new(&m);
    for compound in compounds {
        c.compound(&mut m, compound).unwrap();
    }
    let f = Flowsheet::new(&mut m, level);
    (m, c, f)
}

const PROPANE_WATER: [&str; 2] = ["propane", "water"];

fn num(v: impl Into<Num>) -> Option<Num> {
    Some(v.into())
}

fn python_data() -> Json {
    Json::parse(&fixture("chem_python", "data.json")).unwrap()
}

fn python_error(data: &Json, key: &str) -> String {
    data.get("errors").unwrap().get(key).unwrap().get("message").unwrap().as_str().unwrap().to_string()
}

// ------------------------------------------------------------------ thermo

#[test]
fn every_temperature_independent_property() {
    let mut m = Gekko::named("chem_thermo_const").with_solver(gekko::Solver::Ipopt);
    let mut c = Properties::new(&m);
    c.compound(&mut m, "water").unwrap();
    c.compound(&mut m, "hexane").unwrap();
    let props: Vec<Thermo> = CONSTANT.iter().map(|prop| c.thermo(&mut m, prop)).collect();
    // one variable: the solvers need at least one
    let total = m.var(());
    m.equation(total.eq(props[0]["water"] + props[0]["hexane"]));
    for y in &props {
        assert!(y.t.is_none() && !y.temperature_dependent());
        assert!(y.values.iter().all(|(_, q)| q.is_parameter()));
    }
    check(m, "chem_thermo_const", Python::Solves);
}

#[test]
fn every_temperature_dependent_property() {
    let mut m = Gekko::named("chem_thermo_temp").with_solver(gekko::Solver::Ipopt);
    let mut c = Properties::new(&m);
    c.compound(&mut m, "water").unwrap();
    c.compound(&mut m, "hexane").unwrap();
    let t = m.param(310);
    for prop in TEMPERATURE {
        let y = c.thermo_at(&mut m, prop, t);
        assert!(y.temperature_dependent());
        assert_eq!(y.t.unwrap().name(&m), "p1");
        assert!(y.values.iter().all(|(_, q)| q.is_variable()));
    }
    check(m, "chem_thermo_temp", Python::Solves);
}

/// examples/test_thermo.py and the example of the documentation.
#[test]
fn molecular_weight_and_vapor_pressure() {
    let mut m = Gekko::named("chem_thermo_docs").with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let mut c = Properties::new(&m);
    c.compound(&mut m, "water").unwrap();
    c.compound(&mut m, "hexane").unwrap();
    c.compound(&mut m, "heptane").unwrap();
    let mw = c.thermo(&mut m, "mw");
    let t = m.param(310);
    let vp = c.thermo_at(&mut m, "lvp", t);
    assert_eq!((mw.name.as_str(), mw.prop.as_str()), ("thermo_1", "mw"));
    assert_eq!((mw.units, mw.property), (Some("kg/kmol"), Some("Molecular Weight")));
    assert_eq!((vp.name.as_str(), vp.units, vp.property), ("thermo_2", Some("Pa "), Some("Liquid Vapor Pressure")));
    let compounds: Vec<&str> = vp.values.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(compounds, ["water", "hexane", "heptane"]);
    assert!(mw.get("octane").is_none());
    m.write_files().unwrap();
    assert_folder_matches(&m, "chem_thermo_docs");
    if !apm_available() {
        return;
    }
    m.run(Disp::Off).unwrap();
    assert_all_values_match(&m, "chem_thermo_docs");
    // the values the Python example prints
    common::like(&m[mw["water"]].value, &[18.01527977], "mw of water");
    common::like(&m[mw["heptane"]].value, &[100.20194244], "mw of heptane");
    common::like(&m[vp["hexane"]].value, &[33115.182972], "vapor pressure of hexane");
    common::like(&m[vp.t.unwrap()].value, &[310.0], "temperature");
}

/// Every kind of temperature argument, names in upper case and compound
/// names of every form.
#[test]
fn temperature_of_every_kind() {
    let mut m = Gekko::named("chem_thermo_inputs").with_solver(gekko::Solver::Ipopt);
    let mut c = Properties::new(&m);
    for name in ["ethyl acetate", "64-17-5", "74-98-6", "n-butane", "Butane", "water", "water"] {
        c.compound(&mut m, name).unwrap();
    }
    let k = m.constant(Init::value(320).named("k"));
    let tp = m.param(305.5);
    let tfv = m.fv(310);
    let tmv = m.mv(315);
    let tv = m.var(Init::value(320).lb(280).ub(400));
    let tsv = m.sv(325);
    let tcv = m.cv(330);
    let ti = m.intermediate(tv + 5);
    m.equation(tv.eq(322));
    m.equation(tsv.eq(325));
    m.equation(tcv.eq(330));
    let default = c.thermo(&mut m, "lvp");
    assert!(default.t.unwrap().is_variable(), "a variable is made for the default temperature");
    let upper = c.thermo_at(&mut m, "LVP", 350);
    assert_eq!((upper.prop.as_str(), upper.units), ("lvp", Some("Pa ")));
    c.thermo_at(&mut m, "Lcp", 290.5);
    let given = c.thermo_at(&mut m, "hvap", tp);
    assert_eq!(given.t.unwrap().name(&m), m[tp].name(), "a parameter is connected as it is");
    c.thermo_at(&mut m, "ld", tfv);
    c.thermo_at(&mut m, "lv", tmv);
    let given = c.thermo_at(&mut m, "igcp", tv);
    assert_eq!(given.t.unwrap().name(&m), m[tv].name(), "a variable is connected as it is");
    c.thermo_at(&mut m, "lk", tsv);
    c.thermo_at(&mut m, "st", tcv);
    c.thermo_at(&mut m, "lh", k);
    c.thermo_at(&mut m, "vh", ti);
    c.thermo_at(&mut m, "vv", tv + 10);
    c.thermo_at(&mut m, "vk", 2 * tp - 300);
    let mw = c.thermo_at(&mut m, "MW", tv);
    assert!(mw.t.is_none(), "the temperature is not used for a constant property");
    // of a repeated compound the name gives the last one, as Python's dictionary does
    assert_eq!(mw.values.len(), 7);
    assert_eq!(mw["water"].name(&m), mw.values[6].1.name(&m));
    c.thermo(&mut m, "Tc");
    check(m, "chem_thermo_inputs", Python::Solves);
}

/// examples/test_chemical.py: the boiling point of water.
#[test]
fn boiling_point_of_water() {
    let mut m = Gekko::named("chem_boil").with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let mut c = Properties::new(&m);
    c.compound(&mut m, "propane").unwrap();
    c.compound(&mut m, "water").unwrap();
    let t = m.var(310);
    let vp = c.thermo_at(&mut m, "lvp", t);
    let atm = 101325;
    m.equation(vp["water"].eq(atm));
    let f = Flowsheet::new(&mut m, 1);
    let v = f.vessel(&mut m, 3, true);
    assert_eq!(v.name, "vesselm2");
    m.options.solver = Solver::Apopt;
    m.options.diaglevel = 0;
    m.write_files().unwrap();
    assert_folder_matches(&m, "chem_boil");
    if !apm_available() {
        return;
    }
    m.run(Disp::Off).unwrap();
    assert_all_values_match(&m, "chem_boil");
    assert!((m[t].value[0] - 373.15).abs() < 0.1, "water boils at {} K", m[t].value[0]);
}

/// A name that is not in the list is not an error before the solve, as in
/// Python: the object is written and APMonitor reports the error.
#[test]
fn unknown_property() {
    let data = python_data();
    let mut m = Gekko::named("chem_unknown").with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let mut c = Properties::new(&m);
    c.compound(&mut m, "water").unwrap();
    let y = c.thermo(&mut m, "xyz");
    assert_eq!((y.units, y.property), (None, None));
    assert!(y.t.is_none());
    // Python's dictionary has the compound only: no units, no property, no T
    let keys: Vec<&str> =
        data.get("unknown_keys").unwrap().as_array().unwrap().iter().map(|k| k.as_str().unwrap()).collect();
    assert_eq!(y.values.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), keys);
    let t = m.param(300);
    c.thermo_at(&mut m, "XyZ", t);
    assert!(Properties::property_info("xyz").is_none());
    m.write_files().unwrap();
    assert_folder_matches(&m, "chem_unknown");
    assert!(!has_fixture("chem_unknown", "expected.json"));
    if !apm_available() {
        return;
    }
    let err = m.run(Disp::Off).unwrap_err();
    assert!(matches!(err, GekkoError::Apm(_)), "{err:?}");
    assert_eq!(err.to_string(), python_error(&data, "solve_unknown_property").trim_end());
}

#[test]
fn unknown_compound_is_an_error_of_the_solve() {
    if !apm_available() {
        return;
    }
    let data = python_data();
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let mut c = Properties::new(&m);
    c.compound(&mut m, "unobtainium").unwrap();
    c.thermo(&mut m, "mw");
    let err = m.solve(Disp::Off).unwrap_err();
    assert_eq!(err.to_string(), python_error(&data, "solve_unknown_compound").trim_end());
}

/// Units, description and kind of every property are the ones Python gives.
#[test]
fn property_table_matches_python() {
    let data = python_data();
    let properties = data.get("properties").unwrap().members();
    assert_eq!(properties.len(), 49);
    let names: Vec<&str> = properties.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(Properties::property_names().collect::<Vec<_>>(), names);
    assert_eq!(names, [&CONSTANT[..], &TEMPERATURE[..]].concat());
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let mut c = Properties::new(&m);
    c.compound(&mut m, "water").unwrap();
    let t = m.param(300);
    for (i, (name, python)) in properties.iter().enumerate() {
        let units = python.get("units").unwrap().as_str().unwrap();
        let property = python.get("property").unwrap().as_str().unwrap();
        let td = matches!(python.get("temperature_dependent"), Some(Json::Bool(true)));
        let info = Properties::property_info(&name.to_uppercase()).unwrap();
        assert_eq!(
            (info.name, info.units, info.property, info.temperature_dependent),
            (name.as_str(), units, property, td)
        );
        let y = c.thermo_at(&mut m, name, t);
        assert_eq!(y.name, format!("thermo_{}", i + 1));
        assert_eq!((y.units, y.property, y.t.is_some()), (Some(units), Some(property), td), "{name}");
        assert_eq!(y["water"].is_variable(), td, "{name}");
    }
}

#[test]
fn compounds_come_before_properties() {
    let data = python_data();
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let mut c = Properties::new(&m);
    c.compound(&mut m, "water").unwrap();
    c.compound(&mut m, "water").unwrap();
    c.thermo(&mut m, "mw");
    let err = c.compound(&mut m, "hexane").unwrap_err();
    assert!(matches!(err, GekkoError::Model(_)));
    assert_eq!(err.to_string(), python_error(&data, "compound_after_thermo"));
    assert!(!m.model_text().contains("hexane"));
    // as in Python each `Properties` keeps its own record, and flowsheet objects do not count
    let f = Flowsheet::new(&mut m, 1);
    f.pump(&mut m);
    let mut other = Properties::new(&m);
    other.compound(&mut m, "hexane").unwrap();
    assert!(m.model_text().ends_with("Compounds\n  water\n  water\n  hexane\nEnd Compounds\n\nEnd Model"));
    assert_eq!(m.compounds(), ["water", "water", "hexane"]);
}

// --------------------------------------------------------------- flowsheet

/// examples/test_mixer.py
#[test]
fn mixer_of_two_feeds() {
    let mut m = Gekko::named("chem_mixer").with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let f = Flowsheet::new(&mut m, 1);
    let mut p = Properties::new(&m);
    p.compound(&mut m, "Butane").unwrap();
    p.compound(&mut m, "Propane").unwrap();
    let feed1 = f.stream(&mut m, false).unwrap();
    let feed2 = f.stream(&mut m, false).unwrap();
    let m_feed1 = f.massflows(&mut m, &feed1.name).unwrap();
    let m_feed2 = f.massflows(&mut m, &feed2.name).unwrap();
    let mx = f.mixer(&mut m, 2);
    f.connect(&mut m, &feed1, &mx.inlet[0]);
    f.connect(&mut m, &feed2, &mx.inlet[1]);
    m.options.solver = Solver::Apopt;
    let mf = f.massflows(&mut m, &mx.outlet).unwrap();
    let mi = [50, 150];
    for (i, flow) in mi.into_iter().enumerate() {
        m.fix(m_feed1.mdoti[i], num(flow), None).unwrap();
        m.fix(m_feed2.mdoti[i], num(flow), None).unwrap();
    }
    m.fix(feed1.p.unwrap(), num(101325), None).unwrap();
    m.fix(feed2.p.unwrap(), num(101325), None).unwrap();
    m.fix(feed1.t.unwrap(), num(300), None).unwrap();
    m.fix(feed2.t.unwrap(), num(305), None).unwrap();

    assert_eq!((feed1.name.as_str(), feed2.name.as_str()), ("feed1", "feed2"));
    assert_eq!(feed1.phase, Some(Phase::Liquid));
    assert_eq!(mx.inlet, ["mixer5.inlet[1]", "mixer5.inlet[2]"]);
    assert_eq!(mx.outlet, "mixer5.outlet");
    assert!(matches!(&mf.stream, Attached::Name(name) if name == "mixer5.outlet"));
    assert!(mf.stream.object().is_none());

    m.write_files().unwrap();
    assert_folder_matches(&m, "chem_mixer");
    if !apm_available() {
        return;
    }
    m.run(Disp::Off).unwrap();
    assert_all_values_match(&m, "chem_mixer");
    // "The total massflow out is 400"
    common::like(&m[mf.mdot].value, &[400.0], "total mass flow out");
    common::like(&[m[mf.mdoti[0]].value[0], m[mf.mdoti[1]].value[0]], &[100.0, 300.0], "mass flow of each compound");
}

#[test]
fn free_stream_and_reserve() {
    let (mut m, _c, f) = model("streams", &PROPANE_WATER, 1);
    let s = f.stream(&mut m, false).unwrap();
    let r = f.reserve(&mut m, false).unwrap();
    m.options.solver = Solver::Apopt;
    assert_eq!((s.name.as_str(), r.name.as_str()), ("feed1", "reserve2"));
    assert!(s.ndot.is_variable() && r.n.is_variable() && s.p.unwrap().is_variable());
    assert_eq!((s.x.len(), r.x.len()), (2, 2));
    assert_eq!(m[s.x[0]].value[0], 0.5);
    assert_eq!(r.phase, Some(Phase::Liquid));
    check(m, "chem_streams", Python::Solves);
}

/// A stream and a reserve of parameters leave nothing to solve: APMonitor
/// answers the same to Python.
#[test]
fn fixed_stream_and_reserve() {
    let (mut m, _c, f) = model("fixed", &["propane", "water", "hexane"], 1);
    m.remove_files_on_drop(true);
    let s = f.stream(&mut m, true).unwrap();
    let r = f.reserve(&mut m, true).unwrap();
    m.options.solver = Solver::Apopt;
    assert!(s.ndot.is_parameter() && r.n.is_parameter() && r.t.unwrap().is_parameter());
    assert!(s.x.iter().chain(&r.x).all(|x| x.is_parameter()));
    assert_eq!(m[s.x[2]].value[0], 1.0 / 3.0);
    assert_eq!(m.counts().equations, 0, "no equation for the last fraction of parameters");
    m.write_files().unwrap();
    assert_folder_matches(&m, "chem_fixed");
    assert!(!has_fixture("chem_fixed", "expected.json"));
    if !apm_available() {
        return;
    }
    let err = m.run(Disp::Off).unwrap_err();
    assert!(err.to_string().starts_with("@error: Solution Not Found"), "{err}");
}

#[test]
fn flash_with_a_vapor_inlet() {
    let (mut m, _c, f) = model("flash", &PROPANE_WATER, 1);
    let fl = f.flash(&mut m).unwrap();
    assert_eq!(f.set_phase(&mut m, &fl.inlet, "vapor").unwrap(), Phase::Vapor);
    assert_eq!(f.set_phase(&mut m, &fl.liquid, "Liquid").unwrap(), Phase::Liquid);
    m.options.solver = Solver::Apopt;
    assert_eq!(fl.name, "flash1");
    assert_eq!(
        (fl.inlet.as_str(), fl.vapor.as_str(), fl.liquid.as_str()),
        ("flash1.inlet", "flash1.outlet_vap", "flash1.outlet_liq")
    );
    assert!(fl.n.is_none() && fl.reserve.is_none());
    assert!(fl.p.is_parameter() && fl.t.is_variable() && fl.q.is_parameter());
    assert_eq!(fl.gamma.len(), 2);
    check(m, "chem_flash", Python::Solves);
}

/// Python does not solve this one: the local apm executable stops with an
/// access violation on a flash column. The files are compared.
#[test]
fn flash_column() {
    let (mut m, _c, f) = model("flash_column", &PROPANE_WATER, 1);
    let fl = f.flash_column(&mut m).unwrap();
    m.options.solver = Solver::Apopt;
    assert_eq!(fl.name, "flash_column1");
    assert_eq!(fl.inlet, "flash_column1.feed");
    assert_eq!(fl.reserve.as_deref(), Some("flash_column1.holdup.reserve"));
    assert_eq!(fl.vapor, "flash_column1.flash.outlet_vap");
    assert_eq!(fl.liquid, "flash_column1.flash.outlet_liq");
    assert!(fl.n.unwrap().is_parameter());
    check(m, "chem_flash_column", Python::DoesNotSolve);
}

#[test]
fn mass_and_mass_flow() {
    let (mut m, _c, f) = model("mass", &PROPANE_WATER, 1);
    let ms = f.mass(&mut m, ()).unwrap();
    let r = f.reserve(&mut m, false).unwrap();
    let ms2 = f.mass(&mut m, &r.name).unwrap();
    let mf = f.massflow(&mut m, "").unwrap();
    let s = f.stream(&mut m, true).unwrap();
    let mf2 = f.massflow(&mut m, &s.name).unwrap();
    m.options.solver = Solver::Apopt;
    // a reserve or stream of parameters is made when none is named
    assert_eq!((ms.name.as_str(), ms.reserve.name()), ("mass1", "reserve2"));
    assert!(ms.reserve.object().unwrap().n.is_parameter());
    assert!(matches!(&ms2.reserve, Attached::Name(name) if name == "reserve3"));
    assert_eq!((mf.name.as_str(), mf.stream.name()), ("massflow5", "feed6"));
    assert!(mf.stream.object().unwrap().ndot.is_parameter());
    assert!(mf.mdoti.is_empty() && mf.mdot.is_variable());
    assert_eq!(mf2.stream.object_name(), "feed7");
    check(m, "chem_mass", Python::Solves);
}

#[test]
fn flows_of_each_compound() {
    let (mut m, _c, f) = model("flows", &["propane", "water", "hexane"], 1);
    let mfs = f.massflows(&mut m, ()).unwrap();
    let s = f.stream(&mut m, true).unwrap();
    f.massflows(&mut m, &s.name).unwrap();
    let nfs = f.molarflows(&mut m, ()).unwrap();
    let s2 = f.stream(&mut m, true).unwrap();
    f.molarflows(&mut m, &s2).unwrap(); // the object in place of its name
    m.options.solver = Solver::Apopt;
    assert_eq!((mfs.mdoti.len(), nfs.ndoti.len()), (3, 3));
    assert_eq!(m[mfs.mdoti[0]].value[0], 1.0 / 3.0);
    assert!(nfs.ndoti.iter().all(|n| n.is_variable()));
    assert_eq!(nfs.stream.name(), "feed6");
    check(m, "chem_flows", Python::Solves);
}

/// Objects with values that the caller gives: parameters, variables,
/// numbers and expressions.
#[test]
fn values_given_by_the_caller() {
    let (mut m, _c, f) = model("presets", &PROPANE_WATER, 1);
    let total = m.var(20.0);
    let ms = f.mass_with(&mut m, total, ()).unwrap(); // a variable
    assert_eq!(ms.m.name(&m), m[total].name());
    let r = f.reserve(&mut m, false).unwrap();
    let ms = f.mass_with(&mut m, 2 * total, &r.name).unwrap(); // an expression
    assert!(ms.m.is_variable());
    assert_ne!(ms.m.name(&m), m[total].name());
    let mdot = m.param(3.0); // a parameter
    let s = f.stream(&mut m, false).unwrap();
    let mf = f.massflow_with(&mut m, mdot, &s.name).unwrap();
    assert!(mf.mdot.is_parameter());
    let mdoti = vec![Expr::from(m.var(30.0)), Expr::from(m.var(14.0))];
    let s = f.stream(&mut m, false).unwrap();
    f.massflows_with(&mut m, Some(Expr::from(44.0)), mdoti, &s.name).unwrap(); // a number
    let a = m.param(0.25);
    let s = f.stream(&mut m, false).unwrap();
    let nf = f.molarflows_with(&mut m, vec![a.into(), 3 * a], &s.name).unwrap();
    assert!(nf.ndoti[0].is_parameter() && nf.ndoti[1].is_variable());
    m.options.solver = Solver::Apopt;
    check(m, "chem_presets", Python::Solves);
}

/// One of each unit operation.
#[test]
fn unit_operations() {
    let (mut m, _c, f) = model("units", &PROPANE_WATER, 1);
    let mx = f.mixer(&mut m, 2);
    let mx3 = f.mixer(&mut m, 3);
    let pid = f.pid(&mut m);
    let pump = f.pump(&mut m);
    let reactor = f.reactor(&mut m, 2).unwrap();
    let recovery = f.recovery(&mut m).unwrap();
    let spl = f.splitter(&mut m, 2);
    let spl4 = f.splitter(&mut m, 4);
    let spl1 = f.splitter(&mut m, 1);
    let stage = f.stage(&mut m, 2);
    let lag = f.stream_lag(&mut m);
    let vessel = f.vessel(&mut m, 3, false);
    let vesselm = f.vessel(&mut m, 1, true);
    let reactor1 = f.reactor(&mut m, 1).unwrap();
    m.options.solver = Solver::Apopt;

    assert_eq!((mx.name.as_str(), mx.inlet.len(), mx3.inlet.len()), ("mixer1", 2, 3));
    assert_eq!(mx3.inlet[2], "mixer2.inlet[3]");
    assert_eq!(pid.name, "pid3");
    assert!(pid.co.is_variable() && pid.pv.is_variable() && pid.i.is_variable());
    assert!(pid.sp.is_parameter() && pid.kc.is_parameter() && pid.tau_i.is_parameter() && pid.tau_d.is_parameter());
    assert_eq!(
        (pump.name.as_str(), pump.inlet.as_str(), pump.outlet.as_str()),
        ("pump4", "pump4.inlet", "pump4.outlet")
    );
    assert_eq!(reactor.name, "reactor5");
    assert_eq!(reactor.inlet, ["reactor5.inlet[1]", "reactor5.inlet[2]"]);
    assert_eq!((reactor.reserve.as_str(), reactor.outlet.as_str()), ("reactor5.acc", "reactor5.outlet"));
    assert!(
        reactor.r.is_variable() && reactor.v.is_parameter() && reactor.q.is_parameter() && reactor.qr.is_parameter()
    );
    assert_eq!(reactor.rx.len(), 2);
    assert_eq!(recovery.outlet, ["recovery6.outlet[1]", "recovery6.outlet[2]"]);
    assert_eq!((recovery.split.len(), m[recovery.split[0]].value[0]), (2, 1.0));
    assert_eq!(spl.outlet.len(), 2);
    assert!(spl.split[0].is_parameter() && spl.split[1].is_variable(), "the last split fraction is a variable");
    assert_eq!((spl4.split.len(), m[spl4.split[3]].value[0]), (4, 0.25));
    assert_eq!(spl1.outlet.len(), 2, "a splitter has two outlets or more");
    assert_eq!(stage.name, "stage_210");
    assert_eq!((stage.l_in.as_str(), stage.v_out.as_str()), ("stage_210.l_in", "stage_210.v_out"));
    assert!(stage.q.is_some() && stage.dp_in_liq.is_some() && stage.dp_in_vap.is_some());
    assert_eq!((lag.name.as_str(), m[lag.tau].value[0]), ("stream_lag11", 1.0));
    assert_eq!((vessel.name.as_str(), vessel.inlet.len()), ("vessel12", 3));
    assert_eq!((vesselm.name.as_str(), vesselm.reserve.as_str()), ("vesselm13", "vesselm13.acc"));
    assert_eq!(reactor1.inlet, ["reactor14.inlet[1]"]);
    check(m, "chem_units", Python::Solves);
}

/// Python does not solve this one: the local apm executable stops with an
/// access violation on the index-1 stage. The files are compared.
#[test]
fn stage_in_index_1_form() {
    let (mut m, _c, f) = model("stage1", &PROPANE_WATER, 1);
    let s = f.stage(&mut m, 1);
    f.stage(&mut m, 3);
    m.options.solver = Solver::Apopt;
    assert_eq!((s.name.as_str(), s.l_out.as_str(), s.v_in.as_str()), ("stage_11", "stage_11.l_out", "stage_11.v_in"));
    assert!(s.q.is_none() && s.dp_in_liq.is_none() && s.dp_in_vap.is_none());
    check(m, "chem_stage1", Python::DoesNotSolve);
}

#[test]
fn mixer_into_splitter() {
    let (mut m, _c, f) = model("connect", &PROPANE_WATER, 1);
    let mix = f.mixer(&mut m, 2);
    let spl = f.splitter(&mut m, 2);
    f.connect(&mut m, &mix.outlet, &spl.inlet);
    m.options.solver = Solver::Apopt;
    check(m, "chem_connect", Python::Solves);
}

/// Stream level 0: flows and compositions, no pressure or temperature.
#[test]
fn stream_level_0() {
    let (mut m, _c, f) = model("level0", &PROPANE_WATER, 0);
    assert_eq!((f.stream_level(), m.options.stream_level), (0, 0));
    let s = f.stream(&mut m, false).unwrap();
    let r = f.reserve(&mut m, false).unwrap();
    let mx = f.mixer(&mut m, 2);
    f.connect(&mut m, &s, &mx.inlet[0]);
    f.splitter(&mut m, 2);
    f.massflows(&mut m, ()).unwrap();
    f.molarflows(&mut m, ()).unwrap();
    f.recovery(&mut m).unwrap();
    f.stream_lag(&mut m);
    f.pump(&mut m);
    f.mass(&mut m, ()).unwrap();
    m.options.solver = Solver::Apopt;
    assert!(s.p.is_none() && s.t.is_none() && s.phase.is_none());
    assert!(r.p.is_none() && r.t.is_none() && r.phase.is_none());
    check(m, "chem_level0", Python::Solves);
}

/// Two feeds into a mixer and a splitter, with the mass flows of each outlet.
#[test]
fn connected_process() {
    let (mut m, _c, f) = model("process", &["butane", "propane", "pentane"], 1);
    m.remove_files_on_drop(true);
    let feed1 = f.stream(&mut m, false).unwrap();
    let feed2 = f.stream(&mut m, false).unwrap();
    let mf1 = f.massflows(&mut m, &feed1).unwrap();
    let mf2 = f.massflows(&mut m, &feed2).unwrap();
    let mx = f.mixer(&mut m, 2);
    f.connect(&mut m, &feed1, &mx.inlet[0]);
    f.connect(&mut m, &feed2, &mx.inlet[1]);
    let spl = f.splitter(&mut m, 3);
    f.connect(&mut m, &mx.outlet, &spl.inlet);
    let out: Vec<_> = spl.outlet.iter().map(|o| f.massflows(&mut m, o).unwrap()).collect();
    for (i, (a, b)) in [(10, 40), (20, 25), (30, 5)].into_iter().enumerate() {
        m.fix(mf1.mdoti[i], num(a), None).unwrap();
        m.fix(mf2.mdoti[i], num(b), None).unwrap();
    }
    m.fix(feed1.p.unwrap(), num(202650), None).unwrap();
    m.fix(feed2.p.unwrap(), num(202650), None).unwrap();
    m.fix(feed1.t.unwrap(), num(290), None).unwrap();
    m.fix(feed2.t.unwrap(), num(310), None).unwrap();
    m[spl.split[0]].value.set(0.5);
    m[spl.split[1]].value.set(0.3);
    m.equation(out[0].mdot.ge(0));
    m.options.solver = Solver::Apopt;
    m.write_files().unwrap();
    assert_folder_matches(&m, "chem_process");
    if !apm_available() {
        return;
    }
    if has_fixture("chem_process", "local_error.txt") {
        // the distributed executable does not have the mixer and splitter yet
        let want = std::fs::read_to_string(common::fixture_dir("chem_process").join("local_error.txt")).unwrap();
        assert_eq!(m.run(Disp::Off).unwrap_err().to_string(), want.trim_end());
        return;
    }
    m.run(Disp::Off).unwrap();
    assert_all_values_match(&m, "chem_process");
    // 130 kg/sec in, split 0.5, 0.3 and the rest
    let flows: Vec<f64> = out.iter().map(|o| m[o.mdot].value[0]).collect();
    common::like(&flows, &[65.0, 39.0, 26.0], "mass flow of each outlet");
    common::like(&m[spl.split[2]].value, &[0.2], "the last split fraction");
}

/// A step in the molar flow of a feed through a stream lag, over time.
#[test]
fn stream_lag_over_time() {
    let (mut m, _c, f) = model("dynamic", &PROPANE_WATER, 0);
    m.set_time([0, 1, 2, 3, 4, 5, 6, 8, 10]);
    let feed = f.stream(&mut m, true).unwrap();
    m[feed.ndot].value.set([1, 1, 2, 2, 2, 2, 2, 2, 2]);
    let lag = f.stream_lag(&mut m);
    m[lag.tau].value.set(2.0);
    f.connect(&mut m, &feed, &lag.inlet);
    let out = f.molarflows(&mut m, &lag.outlet).unwrap();
    m.options.imode = 4;
    m.options.solver = Solver::Apopt;
    assert!(out.ndoti[0].dt().is_some() && feed.ndot.dt().is_none());
    check(m, "chem_dynamic", Python::Solves);
}

// ------------------------------------------------------------------ errors

#[test]
fn phase_must_be_solid_liquid_or_vapor() {
    let data = python_data();
    let (mut m, _c, f) = model("errors", &PROPANE_WATER, 1);
    m.remove_files_on_drop(true);
    let err = f.set_phase(&mut m, "feed1", "plasma").unwrap_err();
    assert!(matches!(err, GekkoError::Model(_)));
    assert_eq!(err.to_string(), python_error(&data, "phase_unknown"));
    assert_eq!(err.to_string(), python_error(&data, "phase_not_text"));
    assert_eq!("gas".parse::<Phase>().unwrap_err().to_string(), python_error(&data, "phase_unknown"));
    assert_eq!(m.counts().connections, 0, "nothing is connected for a phase that is not one");
    // Python returns the text it was given, and `liquid` for None
    let returned: Vec<String> = data
        .get("phase_returned")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap().to_lowercase())
        .collect();
    assert_eq!(f.set_phase(&mut m, "feed1", "VAPOR").unwrap().as_str(), returned[0]);
    assert_eq!(Phase::Liquid.to_string(), returned[1]);
    f.set_phase(&mut m, "feed1", "solid").unwrap();
    assert!(m.model_text().contains(
        "Connections\n\tfeed1.sfrc=0\n\tfeed1.lfrc=0\n\tfeed1.vfrc=1\n\tfeed1.sfrc=1\n\tfeed1.lfrc=0\n\tfeed1.vfrc=0\nEnd Connections\n"
    ));
}

#[test]
fn a_list_has_one_item_for_each_compound() {
    let data = python_data();
    let (mut m, _c, f) = model("errors", &PROPANE_WATER, 1);
    m.remove_files_on_drop(true);
    let three = vec![Expr::from(1.0), Expr::from(2.0), Expr::from(3.0)];
    let err = f.massflows_with(&mut m, None, three.clone(), ()).unwrap_err();
    assert!(matches!(err, GekkoError::Model(_)));
    assert_eq!(err.to_string(), python_error(&data, "list_length"));
    let err = f.molarflows_with(&mut m, three, ()).unwrap_err();
    assert_eq!(err.to_string(), python_error(&data, "list_length"));
    let err = f.cxnl(&mut m, vec![Expr::from(1.0)], 0.5, "", true).unwrap_err();
    assert_eq!(err.to_string(), python_error(&data, "cxnl_length"));
}

#[test]
fn flash_needs_stream_level_1() {
    let data = python_data();
    let (mut m, _c, f) = model("errors", &PROPANE_WATER, 0);
    m.remove_files_on_drop(true);
    let err = f.flash(&mut m).unwrap_err();
    assert!(matches!(err, GekkoError::Model(_)));
    assert_eq!(err.to_string(), python_error(&data, "flash_level0"));
    let err = f.flash_column(&mut m).unwrap_err();
    assert_eq!(err.to_string(), python_error(&data, "flash_column_level0"));
    // as in Python the objects were added before the error
    let objects: Vec<&str> = data
        .get("objects_after_flash_error")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o.as_str().unwrap())
        .collect();
    assert!(m.model_text().contains(&format!("Objects\n\t{}\nEnd Objects\n", objects.join("\n\t"))));
    assert_eq!((m.counts().parameters, m.counts().variables), (0, 0));
}

#[test]
fn streams_need_a_compound() {
    let data = python_data();
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let f = Flowsheet::new(&mut m, 1);
    assert_eq!(vec![0.5, f.dfrac(&m)], data.get("dfrac").unwrap().as_f64_vec().unwrap());
    let err = f.stream(&mut m, true).unwrap_err();
    assert!(matches!(err, GekkoError::Model(_)));
    assert_eq!(err.to_string(), python_error(&data, "stream_no_compounds"));
    let err = f.reserve(&mut m, false).unwrap_err();
    assert_eq!(err.to_string(), python_error(&data, "reserve_no_compounds"));
    // as in Python the objects and their pressure, temperature and flow were added before the error
    let count = |key: &str| data.get(key).unwrap().as_array().unwrap().len();
    let counts = m.counts();
    assert_eq!(counts.objects, count("objects_after_stream_error"));
    assert_eq!(counts.parameters, count("parameters_after_stream_error"));
    assert_eq!(counts.variables, count("variables_after_stream_error"));
    assert!(m.model_text().contains("Objects\n\tfeed1=Feed\n\treserve2=Reserve\nEnd Objects\n"));
}

#[test]
fn stream_level_option() {
    let data = python_data();
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    for pair in data.get("stream_levels").unwrap().as_array().unwrap() {
        let pair = pair.as_f64_vec().unwrap();
        let f = Flowsheet::new(&mut m, pair[0] as i64);
        assert_eq!(f.stream_level(), pair[0] as i64);
        assert_eq!(m.options.stream_level, pair[1] as i64, "stream_level={}", pair[0]);
    }
}

// ----------------------------------------------------------------- helpers

/// The helpers of Python's `Flowsheet`, as gekko/gk_frontend_test.py uses them.
#[test]
fn connection_helpers() {
    let (mut m, _c, f) = model("helpers", &PROPANE_WATER, 1);
    m.remove_files_on_drop(true);
    assert_eq!(f.dfrac(&m), 0.5);
    let v = m.var(3.0);
    // a variable is used as it is
    let same = f.cxn(&mut m, Some(v.into()), 1.0, "", true);
    assert_eq!(same.name(&m), "v1");
    assert_eq!(m.counts().variables, 1);
    // a variable is made for an expression
    let made = f.cxn(&mut m, Some(v * 2), 1.0, "", true);
    assert_eq!((made.name(&m), m[made].value[0]), ("v2", 1.0));
    assert!(m.model_text().contains("Equations\n\tv2=((v1)*(2))\nEnd Equations\n"));
    // a parameter or a variable is made for nothing
    let created = f.cxn(&mut m, None, 1.5, "pump9.dp", true);
    assert!(created.is_parameter() && created.as_param(&m).is_some() && created.as_var(&m).is_none());
    let created = f.cxn(&mut m, None, 2, "", false);
    assert!(created.is_variable() && created.as_var(&m).is_some());
    assert_eq!(m.counts().connections, 1);
    let list = f.cxnl(&mut m, Vec::new(), 0.25, "x9.y", false).unwrap();
    assert_eq!(list.len(), 2);
    let fv = m.fv(1.0);
    let list = f.cxnl(&mut m, vec![fv.into(), Expr::from(7)], 0.5, "", true).unwrap();
    assert!(list[0].is_parameter() && list[0].as_param(&m).is_none(), "an FV is used as it is");
    assert!(list[1].is_variable());
    assert_eq!(f.add_obj(&mut m, "Mixer", Some(4)), "mixer1");
    assert_eq!(f.add_obj(&mut m, "Stream_Lag", None), "stream_lag2");
    let text = m.model_text();
    assert!(text.contains("\tp1 = 1.5\n"), "{text}");
    assert!(text.contains("\tv3 = 2\n"), "{text}");
    assert!(text.contains("\tv6=7\n"), "{text}");
    assert!(text.contains("Connections\n\tp1=pump9.dp\n\tv4=x9.y[1]\n\tv5=x9.y[2]\nEnd Connections\n"), "{text}");
    assert!(text.contains("Objects\n\tmixer1=Mixer(4)\n\tstream_lag2=Stream_Lag\nEnd Objects\n"), "{text}");
}

/// The handle without a type is used as the typed ones are.
#[test]
fn quantities_in_expressions_and_connections() {
    let (mut m, _c, f) = model("quantities", &PROPANE_WATER, 1);
    m.remove_files_on_drop(true);
    let pump = f.pump(&mut m);
    let s = f.stream(&mut m, false).unwrap();
    let ndot = s.ndot;
    m[pump.dp].value.set(2000.0);
    m[ndot].lower = Some(0.into());
    m[ndot].upper = Some(10.0.into());
    m.equation((pump.dp * 2 + 1.5 * ndot - ndot / 3).le(-ndot));
    m.equation(ndot.pow(2).eq(ndot.sqrt() + 2 * pump.dp));
    m.minimize(ndot);
    m.free(pump.dp, None).unwrap();
    m.fix(ndot, num(2.5), None).unwrap();
    let text = m.model_text();
    assert!(text.contains("\tp1 = 2000.0\n"), "{text}");
    assert!(text.contains("\tv3 = 1.0, <= 10.0, >= 0\n"), "{text}");
    assert!(text.contains("\t((((p1)*(2))+((1.5)*(v3)))-((v3)/(3)))<=(-v3)\n"), "{text}");
    assert!(text.contains("\t((v3)^(2))=(sqrt(v3)+((2)*(p1)))\n"), "{text}");
    assert!(text.contains("\tminimize v3\n"), "{text}");
    assert!(text.contains("\tp1=calculated\n\tv3=2.5\n\tv3=fixed\n"), "{text}");
    assert_eq!(m.name_in_model(ndot), Some("v3"));
}
