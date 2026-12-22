//! Solver extension: write a model for AMPL or for an AMPL-interface
//! solver, and solve it with such a solver when one is installed.
//!
//!     cargo run --example solver_extension            (writes the texts)
//!     cargo run --example solver_extension -- ipopt   (solves with ipopt)
//!
//! Python:
//!
//!     m.options.SOLVER_EXTENSION = "PYOMO"
//!     m.options.SOLVER = "ipopt"
//!     m.solve()

use gekko::extension::find_executable;
use gekko::prelude::*;

fn main() -> gekko::Result<()> {
    // Hock-Schittkowski problem 71
    let mut m = Gekko::named("hs71");
    m.remove_files_on_drop(true);
    let x1 = m.var(Init::value(1).lb(1).ub(5));
    let x2 = m.var(Init::value(5).lb(1).ub(5));
    let x3 = m.var(Init::value(5).lb(1).ub(5));
    let x4 = m.var(Init::value(1).lb(1).ub(5));
    m.equation((x1 * x2 * x3 * x4).ge(25));
    m.equation((x1.pow(2) + x2.pow(2) + x3.pow(2) + x4.pow(2)).eq(40));
    m.minimize(x1 * x4 * (x1 + x2 + x3) + x3);

    println!("--- AMPL model (m.generate_ampl_file writes this text)");
    for statement in m.ampl_statements()? {
        println!("{statement}");
    }
    println!("--- .nl file (m.generate_nl_file writes this text)");
    print!("{}", m.nl_text()?);

    let Some(solver) = std::env::args().nth(1) else {
        println!("--- give the name of a solver to solve the model, for example: ipopt");
        return Ok(());
    };
    if find_executable(&solver).is_none() {
        println!("--- solver {solver} not found on PATH");
        return Ok(());
    }
    m.options.solver_extension = SolverExtension::Nl;
    m.extension.solver = Some(solver);
    m.solve(Disp::On)?;
    println!("x = {} {} {} {}", m[x1].value[0], m[x2].value[0], m[x3].value[0], m[x4].value[0]);
    println!("objective = {}", m.options.objfcnval);
    Ok(())
}
