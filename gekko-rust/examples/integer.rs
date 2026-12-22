//! Mixed-integer nonlinear program: problem 71 with two integer
//! variables, solved with APOPT.
//!
//!     cargo run --example integer

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();
    m.options.solver = Solver::Apopt; // a solver that handles integers
    m.solver_options = vec![
        "minlp_maximum_iterations 500".to_string(),
        "minlp_gap_tol 0.01".to_string(),
        "nlp_maximum_iterations 50".to_string(),
    ];

    let x1 = m.var(Init::value(1).lb(1).ub(5));
    let x2 = m.var(Init::value(5).lb(1).ub(5));
    let x3 = m.var(Init::value(5).lb(1).ub(5).integer());
    let x4 = m.var(Init::value(1).lb(1).ub(5).integer());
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
