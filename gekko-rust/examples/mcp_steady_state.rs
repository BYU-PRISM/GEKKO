use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::named("gekko_model");

    let x = m.var(Init::value(1).lb(0));
    let y = m.var(Init::value(2).lb(0));

    m.equations([
        (x + y).eq(5),
        (x - y).eq(1),
    ]);
    m.minimize((x - 3).pow(2) + (y - 2).pow(2));

    println!("run_directory = {}", m.path().display());
    m.solve(Disp::On)?;

    println!("x = {}", m[x].value[0]);
    println!("y = {}", m[y].value[0]);
    Ok(())
}
