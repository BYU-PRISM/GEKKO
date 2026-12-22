// Converted from an APMonitor model by gekko::apm2gekko.
#![allow(unused_variables)]

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();

    // Constants
    let k = m.constant(Init::value(2.5).named("k"));
    let i0 = m.constant(Init::value(3).named("i0"));

    // Parameters
    let feed_rate = m.param(Init::value(1.5).named("feed_rate"));
    let p2 = m.param(Init::value(0).named("p2"));

    // Variables
    let x = m.var(Init::value(0.5).lb(-1).ub(1.0).named("x"));
    let y = m.var(Init::value(0).named("y"));
    let int_v3 = m.var(Init::value(2).integer().named("v3"));
    let v4 = m.var(Init::value(1e-6).lb(-1e20).ub(1e16).named("v4"));

    // Intermediates
    let i1 = m.intermediate_named("i1", x + y);
    let ratio_1 = m.intermediate_named("ratio_1", k * x - i0 / y);

    // Equations
    m.equation((x + 2).eq(y - 3.5));
    m.equation((2 + x).le(4 - y));
    m.equation((2 * x * 3.0).ge(y / 2));
    m.equation((1 / x + 2.0 / y).eq(x / y));
    m.equation((x.pow(2) + Expr::from(2).pow(y) + Expr::from(-2).pow(x) + x.pow(-2) + x.pow(y)).eq(0));
    m.equation((-x - -y + -(x + y)).eq(x.abs()));
    m.equation((x - 2 + 3.5 + y * -1).eq(0));
    m.equation((x.sin() + y.cos() + x.tan() + x.asin() + x.acos() + x.atan()).eq(0));
    m.equation((x.sinh() + y.cosh() + x.tanh() + x.asinh() + y.acosh() + x.atanh()).eq(0));
    m.equation((x.exp() + y.log() + y.log10() + y.sqrt() + x.abs()).eq(0));
    m.equation((x.erf() + x.erfc() + x.sigmoid()).eq(i1 + ratio_1));
    m.equation(x.lt(5));
    m.equation(y.gt(-5));
    m.equation((0 + x + y + int_v3).eq(v4 + p2 + feed_rate));
    m.equation((1e-6 * x + 1e16 * y + 1.5e-7 * int_v3 + 123456789.125 * v4 + 0.1 * x).eq(100000.0));
    m.minimize(x.pow(2));
    m.maximize(y);
    m.raw("! a raw line");

    println!("run_directory = {}", m.path().display());
    m.solve(Disp::On)?;
    Ok(())
}
