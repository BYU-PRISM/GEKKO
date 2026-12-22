// Converted from an APMonitor model by gekko::apm2gekko.
#![allow(unused_variables)]

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();

    // Parameters
    let p1 = m.param(Init::value(40).named("p1"));

    // Variables
    let v1 = m.var(Init::value(1).lb(1).ub(5).named("v1"));
    let v2 = m.var(Init::value(5).lb(1).ub(5).named("v2"));
    let v3 = m.var(Init::value(5).lb(1).ub(5).named("v3"));
    let v4 = m.var(Init::value(1).lb(1).ub(5).named("v4"));

    // Equations
    m.equation((v1 * v2 * v3 * v4).ge(25));
    m.equation(p1.eq(v1.pow(2) + v2.pow(2) + v3.pow(2) + v4.pow(2)));
    m.minimize(v1 * v4 * (v1 + v2 + v3) + v3);

    println!("run_directory = {}", m.path().display());
    m.solve(Disp::On)?;
    Ok(())
}
