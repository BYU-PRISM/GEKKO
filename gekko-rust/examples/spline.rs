//! A cubic spline through data as part of a model: find the minimum of
//! the curve the data describes.
//!
//!     cargo run --example spline

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let xd: Vec<f64> = linspace(0.0, 10.0, 11);
    let yd: Vec<f64> = xd.iter().map(|x| (x - 6.3).powi(2) + 1.0).collect();

    let mut m = Gekko::new();
    let x = m.var(Init::value(2.0));
    let y = m.var(());
    // bound x to the range of the data
    m.cspline(x, y, &xd, &yd, true)?;
    m.minimize(y);
    m.solve(Disp::Off)?;

    println!("minimum at x = {:.4}, y = {:.4}", m[x].value[0], m[y].value[0]);
    m.cleanup();
    Ok(())
}
