use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::named("gekko_model");
    m.set_time([0, 1, 2, 3, 4, 5]);

    let u = m.mv(Init::value(0).lb(-2).ub(2));
    m[u].status = Some(1);
    let x = m.var(0);

    m.equation(x.dt().eq(-x + u));
    m.minimize((x - 1).pow(2));

    m.options.imode = 6;
    println!("run_directory = {}", m.path().display());
    m.solve(Disp::On)?;

    println!("final_x = {}", m[x].value[m[x].value.len() - 1]);
    Ok(())
}
