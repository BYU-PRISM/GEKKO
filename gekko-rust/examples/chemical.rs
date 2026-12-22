//! Thermodynamic properties and a flowsheet (`gekko.chemical` in Python).
//!
//! Two small models from the examples of Python GEKKO:
//! the boiling point of water (`examples/test_chemical.py`) and a mixer of
//! two feed streams (`examples/test_mixer.py`).
//!
//! ```text
//! cargo run --example chemical
//! ```

use gekko::chemical::{Flowsheet, Properties};
use gekko::prelude::*;

fn boiling_point() -> Result<(), GekkoError> {
    let mut m = Gekko::new();
    m.remove_files_on_drop(true);
    let mut c = Properties::new(&m);
    c.compound(&mut m, "propane")?;
    c.compound(&mut m, "water")?;

    // molecular weight: one parameter for each compound
    let mw = c.thermo(&mut m, "mw");

    // liquid vapor pressure: one variable for each compound, at temperature T
    let t = m.var(310.0);
    let vp = c.thermo_at(&mut m, "lvp", t);
    let atm = 101325; // Pa
    m.equation(vp["water"].eq(atm));

    m.options.solver = Solver::Apopt;
    m.solve(Disp::Off)?;

    println!("Boiling Point of Water");
    println!("{:.2} K", m[t].value[0]);
    for (compound, value) in &mw.values {
        println!("{} of {compound}: {} {}", mw.property.unwrap(), m[*value].value[0], mw.units.unwrap());
    }
    let pressure = m[vp["propane"]].value[0];
    println!(
        "{} of propane at {:.2} K: {pressure:.0} {}",
        vp.property.unwrap(),
        m[t].value[0],
        vp.units.unwrap().trim()
    );
    Ok(())
}

fn mixer() -> Result<(), GekkoError> {
    let mut m = Gekko::new();
    m.remove_files_on_drop(true);
    let f = Flowsheet::new(&mut m, 1);
    let mut p = Properties::new(&m);
    p.compound(&mut m, "Butane")?;
    p.compound(&mut m, "Propane")?;

    // feed streams of variables
    let feed1 = f.stream(&mut m, false)?;
    let feed2 = f.stream(&mut m, false)?;

    // mass flows of each feed
    let m_feed1 = f.massflows(&mut m, &feed1)?;
    let m_feed2 = f.massflows(&mut m, &feed2)?;

    // mixer, with the feeds as its inlets
    let mx = f.mixer(&mut m, 2);
    f.connect(&mut m, &feed1, &mx.inlet[0]);
    f.connect(&mut m, &feed2, &mx.inlet[1]);
    m.options.solver = Solver::Apopt;

    // mass flows of the outlet
    let mf = f.massflows(&mut m, &mx.outlet)?;

    // mass flow of each compound in the feeds (kg/sec)
    let mi = [50, 150];
    for (i, flow) in mi.into_iter().enumerate() {
        m.fix(m_feed1.mdoti[i], Some(flow.into()), None)?;
        m.fix(m_feed2.mdoti[i], Some(flow.into()), None)?;
    }
    // pressure (Pa) and temperature (K) of the feeds
    for (feed, t) in [(&feed1, 300), (&feed2, 305)] {
        m.fix(feed.p.expect("stream level 1"), Some(101325.into()), None)?;
        m.fix(feed.t.expect("stream level 1"), Some(t.into()), None)?;
    }

    m.solve(Disp::Off)?;

    println!("The total massflow out is {}", m[mf.mdot].value[0]);
    for (compound, mdot) in m.compounds().iter().zip(&mf.mdoti) {
        println!("  {compound}: {}", m[*mdot].value[0]);
    }
    Ok(())
}

fn main() -> Result<(), GekkoError> {
    boiling_point()?;
    println!();
    mixer()
}
