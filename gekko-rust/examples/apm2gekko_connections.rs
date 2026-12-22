// Converted from an APMonitor model by gekko::apm2gekko.
#![allow(unused_variables)]

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();

    // Parameters
    let f = m.param(Init::value(0.5).named("f"));
    let u = m.param(Init::value(0.0).lb(-5.0).ub(5.0).named("u"));

    // Variables
    let x = m.var(Init::value(1.0).named("x"));
    let y = m.var(Init::value(2.0).named("y"));
    let z = m.var(Init::value(0.0).named("z"));
    let w = m.var(Init::value(3.0).named("w"));

    // Equations
    m.equation(x.dt().eq(-x + u));
    m.equation(y.dt().eq(-y + f));
    m.equation(z.dt().eq(x - z));
    m.equation(w.dt().eq(-w));
    m.minimize(u.pow(2));

    // Connections
    m.connection(Connection::new("p(1).n(1).y").to(Target::Calculated))?;
    m.connection(Connection::new("p(3).n(end).z").to("0.25"))?;
    m.connection(Connection::new("p(3).n(end).z").to(Target::Fixed))?;
    m.connection(Connection::new("p(end).n(end).x").to("0.5"))?;
    m.connection(Connection::new("p(end).n(end).x").to(Target::Fixed))?;
    m.connection(Connection::new("p(1).n(1).z").to(Target::Calculated))?;
    m.connection(Connection::new("p(end).n(end).w").to(Target::Calculated))?;
    m.connection(Connection::new("p(2).n(end).w").to(Target::Calculated))?;
    m.connection(Connection::new("p(1).n(1).w").to("3"))?;
    m.connection(Connection::new("p(1).n(1).w").to(Target::Fixed))?;
    m.connection(Connection::new("f").to("p(end).n(end).y"))?;

    println!("run_directory = {}", m.path().display());
    m.solve(Disp::On)?;
    Ok(())
}
