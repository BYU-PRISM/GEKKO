use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::named("gekko_model");
    m.set_time([0, 1, 2, 3, 4, 5]);

    let mv = m.mv(Init::value(0).lb(-2).ub(2));
    m[mv].status = Some(1);
    m[mv].dcost = Some(0.1);
    m[mv].dmax = Some(0.5);

    let cv = m.cv(0);
    m[cv].status = Some(1);
    m[cv].fstatus = Some(1.0);
    m[cv].tau = Some(2.0);
    m[cv].tr_init = Some(1);
    m[cv].sp = Some(1.0);

    m.equation(cv.dt().eq(-cv + mv));

    m.options.imode = 6;
    m.options.cv_type = 2;
    println!("run_directory = {}", m.path().display());
    m.solve(Disp::On)?;

    println!("predicted_cv = {:?}", m[cv].value.to_vec());
    println!("planned_mv = {:?}", m[mv].value.to_vec());
    Ok(())
}
