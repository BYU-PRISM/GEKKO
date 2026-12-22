//! Optimal control: the fishing rate that gives the largest profit over
//! ten years. The final value of the integral is connected to a
//! parameter that the objective uses.
//!
//!     cargo run --example fishing

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();
    m.set_time(linspace(0.0, 10.0, 101));
    let (price, cost, growth, capacity, u_max) = (1, 17.5, 0.71, 80.5, 20);

    let u = m.mv(Init::value(1).lb(0).ub(1)); // fishing rate
    m[u].status = Some(1);
    let x = m.var(70); // fish population
    m.equation(x.dt().eq(growth * x * (1 - x / capacity) - u * u_max));

    let j = m.var(0); // profit so far
    let jf = m.fv(()); // profit at the end
    m[jf].status = Some(1);
    m.connection(Connection::new(jf).to(j).pos2(Pos::End))?;
    m.equation(j.dt().eq((price - cost / x) * u * u_max));
    m.maximize(jf);

    m.options.imode = 6;
    m.options.nodes = 3;
    m.options.solver = Solver::Ipopt;
    m.solve(Disp::Off)?;

    println!("profit = {:.4}", m[jf].value[0]);
    println!("fish at the end = {:.4}", m[x].value[100]);
    m.cleanup();
    Ok(())
}
