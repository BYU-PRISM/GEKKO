//! Simulation of a differential equation: a first-order response to a
//! step in the input.
//!
//!     cargo run --example simulation

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();
    m.set_time(linspace(0.0, 10.0, 21));

    let mut step = vec![0.0; 21];
    for value in &mut step[4..] {
        *value = 2.0;
    }
    let u = m.param(step);
    let tau = m.constant(2.0);
    let y = m.var(0.0);
    m.equation((tau * y.dt()).eq(-y + u));

    m.options.imode = 4; // simulation
    m.solve(Disp::Off)?;

    for (i, t) in m.time().iter().enumerate().step_by(2) {
        println!("t = {t:>4.1}  u = {:.1}  y = {:.4}", m[u].value[i], m[y].value[i]);
    }
    m.cleanup();
    Ok(())
}
