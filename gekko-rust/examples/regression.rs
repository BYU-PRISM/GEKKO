//! Parameter estimation from data: fit `y = a * exp(b * x)`.
//!
//!     cargo run --example regression

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let xm = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    let ym = [0.1, 0.2, 0.3, 0.5, 0.8, 2.0];

    let mut m = Gekko::new();
    let x = m.param(xm);
    let a = m.fv(0.1);
    let b = m.fv(0.5);
    m[a].status = Some(1);
    m[b].status = Some(1);
    let y = m.cv(ym);
    m[y].fstatus = Some(1.0); // the data is used
    m.equation(y.eq(a * (b * x).exp()));

    m.options.imode = 2; // regression
    m.options.ev_type = 2; // squared error
    m.solve(Disp::Off)?;

    println!("a = {:.5}, b = {:.5}", m[a].value[0], m[b].value[0]);
    for (i, measured) in ym.iter().enumerate() {
        println!("x = {:.0}  measured = {measured:.3}  model = {:.3}", xm[i], m[y].value[i]);
    }
    m.cleanup();
    Ok(())
}
