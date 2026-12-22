//! Hock-Schittkowski problem 71: a nonlinear program with one inequality
//! and one equality constraint.
//!
//!     cargo run --example hs71

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();
    let x1 = m.var(Init::value(1).lb(1).ub(5));
    let x2 = m.var(Init::value(5).lb(1).ub(5));
    let x3 = m.var(Init::value(5).lb(1).ub(5));
    let x4 = m.var(Init::value(1).lb(1).ub(5));
    m.equation((x1 * x2 * x3 * x4).ge(25));
    m.equation((x1.pow(2) + x2.pow(2) + x3.pow(2) + x4.pow(2)).eq(40));
    m.minimize(x1 * x4 * (x1 + x2 + x3) + x3);
    m.options.imode = 3; // steady-state optimization
    m.solve(Disp::Off)?;

    for (name, x) in [("x1", x1), ("x2", x2), ("x3", x3), ("x4", x4)] {
        println!("{name} = {:.6}", m[x].value[0]);
    }
    println!("objective = {:.6}", m.options.objfcnval);
    m.cleanup();
    Ok(())
}
