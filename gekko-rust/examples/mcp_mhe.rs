use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::named("gekko_model");
    m.set_time([0, 1, 2, 3, 4]);

    let k = m.fv(Init::value(0.8).lb(0.1).ub(2.0));
    m[k].status = Some(1);
    let y = m.cv([0.0, 0.2, 0.35, 0.5, 0.62]);
    m[y].fstatus = Some(1.0);
    m[y].status = Some(1);
    m[y].meas_gap = Some(0.01);
    let u = m.param([1, 1, 1, 1, 1]);

    m.equation(y.dt().eq(-k * y + u));

    m.options.imode = 5;
    m.options.ev_type = 1;
    println!("run_directory = {}", m.path().display());
    m.solve(Disp::On)?;

    println!("estimated_k = {}", m[k].value[0]);
    Ok(())
}
