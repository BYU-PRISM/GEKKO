//! Solve on the public APMonitor server instead of a local executable.
//! The model files are sent to the server over https.
//!
//!     cargo run --example remote --features remote

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::builder().remote(true).build()?;
    println!("server: {}", m.server());
    let x1 = m.var(Init::value(1).lb(1).ub(5));
    let x2 = m.var(Init::value(5).lb(1).ub(5));
    let x3 = m.var(Init::value(5).lb(1).ub(5));
    let x4 = m.var(Init::value(1).lb(1).ub(5));
    m.equation((x1 * x2 * x3 * x4).ge(25));
    m.equation((x1.pow(2) + x2.pow(2) + x3.pow(2) + x4.pow(2)).eq(40));
    m.minimize(x1 * x4 * (x1 + x2 + x3) + x3);
    m.solve(Disp::Off)?;
    for (name, x) in [("x1", x1), ("x2", x2), ("x3", x3), ("x4", x4)] {
        println!("{name} = {:.6}", m[x].value[0]);
    }
    println!("objective = {:.6}", m.options.objfcnval);
    m.cleanup();
    Ok(())
}
