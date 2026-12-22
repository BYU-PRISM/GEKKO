//! Show a solved model in the browser.
//!
//!     cargo run --example gui
//!
//! The page comes from the folder `gekko/static` of Python GEKKO (see
//! `gekko::gui::find_static`). Without it, the data is still served at
//! `/data` and `/get_options`. Set `GEKKO_GUI_NO_BROWSER=1` to print the
//! address instead of opening a browser, and `GEKKO_GUI_PORT` to choose
//! the port.

use gekko::gui::{Gui, GuiOptions};
use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();
    m.set_time(linspace(0.0, 20.0, 41));
    let b = m.param(Init::value(50).named("b"));
    let k = m.param(Init::value(0.8).named("k"));
    let p = m.mv(Init::value(0).lb(0).ub(100).named("pedal"));
    let v = m.cv(Init::value(0).named("speed"));
    let drag = m.intermediate_named("drag", -v * b);
    m.equation((500 * v.dt()).eq(drag + k * b * p));
    m.options.imode = 6;
    m[p].status = Some(1);
    m[p].dcost = Some(0.1);
    m[p].dmax = Some(20.0);
    m[v].status = Some(1);
    m.options.cv_type = 2;
    m[v].sp = Some(40.0);
    m[v].tr_init = Some(1);
    m[v].tau = Some(5.0);
    m.solve(Disp::Off)?;

    let options = GuiOptions {
        open_browser: std::env::var_os("GEKKO_GUI_NO_BROWSER").is_none(),
        port: std::env::var("GEKKO_GUI_PORT").ok().and_then(|p| p.parse().ok()),
        idle: std::time::Duration::from_secs(
            std::env::var("GEKKO_GUI_IDLE").ok().and_then(|s| s.parse().ok()).unwrap_or(4),
        ),
        ..GuiOptions::default()
    };
    let gui = Gui::open(&m, options)?;
    println!("serving {}", gui.url());

    // solve two more cycles with a new set point: the page follows
    for _ in 0..2 {
        std::thread::sleep(std::time::Duration::from_secs(3));
        m[v].sp = Some(30.0);
        m.solve(Disp::Off)?;
        gui.update(&m)?;
    }
    gui.wait(); // until the page is closed
    m.cleanup();
    Ok(())
}
