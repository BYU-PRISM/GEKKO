// Converted from an APMonitor model by gekko::apm2gekko.
#![allow(unused_variables)]

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();

    // Parameters
    let a = m.param(Init::value(1.5).named("a"));
    let b = m.param(Init::value(-2).named("b"));
    let c = m.param(Init::value(0.001).named("c"));

    // Variables
    let x = m.var(Init::value(0.5).lb(0).ub(10).named("x"));
    let y = m.var(Init::value(2.0).named("y"));
    let z = m.var(Init::value(3).ub(100.0).named("z"));

    // Equations
    m.equation((-x.pow(2) + y).eq(Expr::from(2).pow(x.pow(0.5)) - (y - z) - (y + z)));
    m.equation((x - (y - z) * -a / b).le(100));
    m.equation((-(x + y) * (a - b) / (c + 1)).gt(-550.0));
    m.equation((x / y / z * 2 * 3).eq(6 * x + 2.0));
    m.equation(((x + y).pow(a + 1) + (y - z).abs()).lt(1000.0));
    m.equation((x.pow(-2) + 0.5 * y - -z).eq(x - 3.5 + 8));
    m.equation(x.eq(y + -z - -3));
    m.minimize(6 + x);
    m.minimize(-y.pow(2));

    println!("run_directory = {}", m.path().display());
    m.solve(Disp::On)?;
    Ok(())
}
