// Converted from an APMonitor model by gekko::apm2gekko.
#![allow(unused_variables)]

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();

    // Constants
    let k = m.constant(Init::value(0.5).named("k"));

    // Parameters
    let u = m.param(Init::value(2).named("u"));

    // Variables
    let x = m.var(Init::value(0).named("x"));
    let y = m.var(Init::value(1).lb(0).named("y"));
    let int_n = m.var(Init::value(2).lb(0).ub(10).integer().named("n"));

    // Intermediates
    let rate = m.intermediate_named("rate", k * (u - x));
    let half = m.intermediate_named("half", rate / 2);

    // Equations
    m.equation(x.dt().eq(rate));
    m.equation((2 * y.dt() + y).eq((-x).exp() + u.sqrt() / (1 + x.pow(2)))); // the second state
    m.equation(int_n.eq(2 + Expr::from(0).cos() - 1));
    m.equation((y.dt() + x.dt()).le(half * 100));
    m.minimize((y - 1).pow(2) + u.log() + x.sin() * x.tan() + (u + 10).log10());

    println!("run_directory = {}", m.path().display());
    m.solve(Disp::On)?;
    Ok(())
}
