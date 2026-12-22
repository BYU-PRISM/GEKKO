//! Model predictive control of a vehicle's speed: the gas pedal position
//! is moved so the speed follows a reference trajectory to the set point.
//!
//!     cargo run --example cruise_control

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();
    m.set_time(linspace(0.0, 20.0, 41));

    let mass = 500;
    let b = m.param(50); // resistance
    let k = m.param(0.8); // gain
    let p = m.mv(Init::value(0).lb(0).ub(100)); // gas pedal, %
    let v = m.cv(0); // speed

    let drag = m.intermediate(-v * b);
    m.equation((mass * v.dt()).eq(drag + k * b * p));

    m.options.imode = 6; // control
    m[p].status = Some(1); // the optimizer moves the pedal
    m[p].dcost = Some(0.1); // smooth pedal movement
    m[p].dmax = Some(20.0); // slow pedal movement
    m[v].status = Some(1); // the set point is in the objective
    m.options.cv_type = 2; // squared error
    m[v].sp = Some(40.0);
    m[v].tr_init = Some(1); // reference trajectory to the set point
    m[v].tau = Some(5.0);

    m.solve(Disp::Off)?;

    println!("{:>6} {:>9} {:>9}", "time", "pedal", "speed");
    for (i, t) in m.time().iter().enumerate().step_by(4) {
        println!("{t:>6.1} {:>9.3} {:>9.3}", m[p].value[i], m[v].value[i]);
    }
    m.cleanup();
    Ok(())
}
