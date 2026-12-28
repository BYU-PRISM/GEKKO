//! The models of the frozen Python fixtures, written in Rust.
//! Keep in step with tools/freeze_fixtures.py.
#![allow(dead_code)]

use gekko::prelude::*;

pub struct Hs71 {
    pub m: Gekko,
    pub x: [Var; 4],
}

pub fn hs71() -> Hs71 {
    hs71_in(Gekko::named("hs71").with_solver(gekko::Solver::Ipopt))
}

/// The hs71 problem in a model that was created by the caller.
pub fn hs71_in(mut m: Gekko) -> Hs71 {
    let eq = m.param(40);
    let x1 = m.var(Init::value(1).lb(1).ub(5));
    let x2 = m.var(Init::value(5).lb(1).ub(5));
    let x3 = m.var(Init::value(5).lb(1).ub(5));
    let x4 = m.var(Init::value(1).lb(1).ub(5));
    m.equation((x1 * x2 * x3 * x4).ge(25));
    m.equation((x1.pow(2) + x2.pow(2) + x3.pow(2) + x4.pow(2)).eq(eq));
    m.minimize(x1 * x4 * (x1 + x2 + x3) + x3);
    m.options.imode = 3;
    Hs71 { m, x: [x1, x2, x3, x4] }
}

pub fn expressions() -> Gekko {
    let mut m = Gekko::named("expressions").with_solver(gekko::Solver::Ipopt);
    let k = m.constant(Init::value(2.5).named("k"));
    let c = m.constant(3);
    let p = m.param(Init::value(1.5).named("Feed Rate"));
    let q = m.param(());
    let x = m.var(Init::value(0.5).lb(-1).ub(1.0).named("x"));
    let y = m.var(Init::new().named("y"));
    let z = m.var(Init::value(2).integer());
    let w = m.var(Init::value(1e-6).lb(-1e20).ub(1e16));
    let i1 = m.intermediate(x + y);
    let i2 = m.intermediate_named("Ratio 1", k * x - c / y);
    m.equation((x + 2).eq(y - 3.5));
    m.equation((2 + x).le(4 - y));
    m.equation((2 * x * 3.0).ge(y / 2));
    m.equation((1 / x + 2.0 / y).eq(x / y));
    m.equation((x.pow(2) + Expr::from(2).pow(y) + Expr::from(-2).pow(x) + x.pow(-2) + x.pow(y)).eq(0));
    m.equation((-x - (-y) + -(x + y)).eq(x.abs()));
    m.equation((x + (-2) - (-3.5) + y * (-1)).eq(0));
    m.equation((x.sin() + y.cos() + x.tan() + x.asin() + x.acos() + x.atan()).eq(0));
    m.equation((x.sinh() + y.cosh() + x.tanh() + x.asinh() + y.acosh() + x.atanh()).eq(0));
    m.equation((x.exp() + y.log() + y.log10() + y.sqrt() + x.abs()).eq(0));
    m.equation((x.erf() + x.erfc() + x.sigmoid()).eq(i1 + i2));
    m.equation(x.lt(5));
    m.equation(y.gt(-5));
    m.equation([Expr::from(x), y.into(), z.into()].into_iter().sum::<Expr>().eq(w + q + p));
    m.equation((1e-6 * x + 1e16 * y + 1.5e-7 * z + 123456789.125 * w + 0.1 * x).eq(100000.0));
    m.obj(x.pow(2));
    m.maximize(y);
    m.raw("! a raw line");
    m
}

pub struct Mpc {
    pub m: Gekko,
    pub u: Mv,
    pub y: Cv,
    pub gain: Fv,
    pub s: Sv,
}

pub fn mpc() -> Mpc {
    let mut m = Gekko::named("mpc").with_solver(gekko::Solver::Ipopt);
    m.set_time(linspace(0.0, 20.0, 11));
    let u = m.mv(Init::value(0.0).lb(0.0).ub(100.0).named("u"));
    m[u].status = Some(1);
    m[u].dcost = Some(0.1);
    m[u].dmax = Some(20.0);
    let y = m.cv(Init::value(0.0).named("y"));
    m[y].status = Some(1);
    m[y].sp = Some(40.0);
    m[y].tr_init = Some(1);
    m[y].tau = Some(2.0);
    let d = m.fv(Init::value(0.8).lb(0.1).ub(2.0).named("gain"));
    let s = m.sv(Init::value(0.0).named("s"));
    m.equation((5 * y.dt()).eq(-y + d * u));
    m.equation(s.eq(y * 2));
    m.options.imode = 6;
    m.options.cv_type = 2;
    m.options.nodes = 3;
    Mpc { m, u, y, gain: d, s }
}

pub struct Estimation {
    pub m: Gekko,
    pub k: Fv,
    pub y: Cv,
}

pub fn estimation() -> Estimation {
    let mut m = Gekko::named("estimation").with_solver(gekko::Solver::Ipopt);
    m.set_time([0, 1, 2, 3, 4, 5]);
    let k = m.fv(Init::value(1.0).lb(0.1).ub(10.0).named("k"));
    m[k].status = Some(1);
    let u = m.param(Init::value([0, 1, 1, 1, 1, 1]).named("u"));
    let y = m.cv(Init::value([0.0, 0.33, 0.55, 0.70, 0.80, 0.86]).named("y"));
    m[y].fstatus = Some(1.0);
    m[y].meas_gap = Some(0.01);
    m.equation((2.0 * y.dt()).eq(-y + k * u));
    m.options.imode = 5;
    m.options.ev_type = 2;
    Estimation { m, k, y }
}

pub struct Connections {
    pub m: Gekko,
    pub x: Var,
    pub y: Var,
    pub z: Var,
    pub w: Var,
    pub f: Fv,
    pub u: Mv,
}

pub fn connections() -> Connections {
    let mut m = Gekko::named("connections").with_solver(gekko::Solver::Ipopt);
    m.set_time(linspace(0.0, 1.0, 6));
    let x = m.var(Init::value(1.0).named("x"));
    let y = m.var(Init::value(2.0).free_initial().named("y"));
    let z = m.var(Init::value(0.0).named("z"));
    let f = m.fv(Init::value(0.5).named("f"));
    m[f].status = Some(1);
    let w = m.var(Init::value(3.0).named("w"));
    let u = m.mv(Init::value(0.0).lb(-5.0).ub(5.0).named("u"));
    m[u].status = Some(1);
    m.equation(x.dt().eq(-x + u));
    m.equation(y.dt().eq(-y + f));
    m.equation(z.dt().eq(x - z));
    m.equation(w.dt().eq(-w));
    m.fix(z, Some(0.25.into()), Some(3.into())).unwrap();
    m.fix_final(x, Some(0.5.into())).unwrap();
    m.free_initial(z).unwrap();
    m.free_final(w).unwrap();
    m.free(w, Some(2.into())).unwrap();
    m.fix_initial(w, Some(3.into())).unwrap();
    m.connection(Connection::new(f).to(y).pos2(Pos::End)).unwrap();
    m.minimize(u.pow(2));
    m.options.imode = 6;
    Connections { m, x, y, z, w, f, u }
}

pub struct Integer {
    pub m: Gekko,
    pub x: [Var; 4],
}

pub fn integer() -> Integer {
    let mut m = Gekko::named("integer").with_solver(gekko::Solver::Ipopt);
    let x1 = m.var(Init::value(1).lb(1).ub(5));
    let x2 = m.var(Init::value(5).lb(1).ub(5));
    let x3 = m.var(Init::value(5).lb(1).ub(5).integer());
    let x4 = m.var(Init::value(1).lb(1).ub(5).integer());
    let b = m.param(Init::value(2).integer());
    m.equation((x1 * x2 * x3 * x4).ge(25));
    m.equation((x1.pow(2) + x2.pow(2) + x3.pow(2) + x4.pow(2)).eq(40));
    m.minimize(x1 * x4 * (x1 + x2 + x3) + x3 + b);
    m.options.solver = Solver::Apopt;
    m.solver_option("minlp_maximum_iterations", 500);
    m.solver_option("minlp_gap_tol", 0.01);
    m.solver_option("nlp_maximum_iterations", 50);
    Integer { m, x: [x1, x2, x3, x4] }
}

pub struct Simulation {
    pub m: Gekko,
    pub y: Var,
}

pub fn simulation() -> Simulation {
    let mut m = Gekko::named("simulation").with_solver(gekko::Solver::Ipopt);
    m.set_time(linspace(0.0, 5.0, 11));
    let k = m.param(0.3);
    let mut step = vec![0.0; 11];
    for value in &mut step[4..] {
        *value = 2.0;
    }
    let u = m.param(Init::value(step).named("u"));
    let y = m.var(Init::value(5.0).named("y"));
    m.equation(y.dt().eq(-k * y + u));
    m.options.imode = 4;
    Simulation { m, y }
}

pub struct Cycle {
    pub m: Gekko,
    pub u: Mv,
    pub y: Cv,
    pub k: Fv,
    pub d: Param,
}

/// A controller that is solved several times. `cycle_step` makes the
/// changes before each solve.
pub fn cycle() -> Cycle {
    let mut m = Gekko::named("cycle").with_solver(gekko::Solver::Ipopt);
    m.set_time(linspace(0.0, 10.0, 6));
    let u = m.mv(Init::value(1.0).lb(0.0).ub(10.0).named("u"));
    m[u].status = Some(1);
    m[u].dcost = Some(0.05);
    let y = m.cv(Init::value(2.0).named("y"));
    m[y].status = Some(1);
    m[y].sp = Some(5.0);
    m[y].fstatus = Some(1.0);
    let k = m.fv(Init::value(1.5).named("k"));
    m[k].fstatus = Some(1.0);
    let d = m.param(Init::value(0.0).named("d"));
    m.equation((3 * y.dt()).eq(-y + k * u + d));
    m.options.imode = 6;
    m.options.cv_type = 2;
    Cycle { m, u, y, k, d }
}

pub const CYCLE_STEPS: usize = 5;

pub fn cycle_step(t: &mut Cycle, step: usize) {
    let m = &mut t.m;
    match step {
        1 => {}
        2 => {
            m[t.y].meas = Some(2.4);
            m[t.k].meas = Some(1.6);
            m[t.y].sp = Some(6.0);
        }
        3 => {
            m[t.u].value.set_at(2, 3.0);
            m[t.u].value.set_at(4, 3.5);
            m[t.d].value.set(vec![0.25; 6]);
            m.meas(t.y, 2.6).unwrap();
        }
        4 => {}
        5 => {
            m[t.d].value.set(0.5);
            m.options.time_shift = 0;
        }
        _ => unreachable!(),
    }
}

pub struct Regression {
    pub m: Gekko,
    pub a: Fv,
    pub b: Fv,
    pub x: Param,
    pub y: Cv,
}

/// Steady-state estimation with data (IMODE 2).
pub fn regression() -> Regression {
    let mut m = Gekko::named("regression").with_solver(gekko::Solver::Ipopt);
    let a = m.fv(Init::value(0.5).lb(-10.0).ub(10.0).named("a"));
    m[a].status = Some(1);
    let b = m.fv(Init::value(0.0).named("b"));
    m[b].status = Some(1);
    let x = m.param(Init::value([0.0, 1.0, 2.0, 3.0, 4.0, 5.0]).named("x"));
    let y = m.cv(Init::value([0.1, 0.9, 2.2, 2.8, 4.1, 5.2]).named("y"));
    m[y].fstatus = Some(1.0);
    m.equation(y.eq(a * x + b));
    m.options.imode = 2;
    m.options.ev_type = 2;
    Regression { m, a, b, x, y }
}

pub const REGRESSION_STEPS: usize = 2;

pub fn regression_step(t: &mut Regression, step: usize) {
    if step == 2 {
        t.m[t.y].value.set([0.2, 1.1, 2.0, 3.1, 3.9, 4.9]);
    }
}

// ------------------------------------------------------------------ objects

pub fn logic2() -> Gekko {
    let mut m = Gekko::named("logic2").with_solver(gekko::Solver::Ipopt);
    let p = m.param(-2.0);
    let x = m.var(Init::value(1.5).named("x"));
    m.equation(x.eq(1.5));
    let a = m.abs2(p);
    let b = m.abs2(x - 4);
    let s = m.sign2(p);
    let hi = m.max2(x, 3.0 * p);
    let lo = m.min2(x * 2, p);
    let y = m.if2(x - 1, 10, 20);
    m.minimize((a + b + s + hi + lo + y).pow(2));
    m
}

pub fn logic3() -> Gekko {
    let mut m = Gekko::named("logic3").with_solver(gekko::Solver::Ipopt);
    let p = m.param(-2.0);
    let x = m.var(Init::value(1.5).named("x"));
    m.equation(x.eq(1.5));
    let a = m.abs3(p);
    let b = m.abs3(x - 4);
    let s = m.sign3(p);
    let hi = m.max3(x, 3.0 * p);
    let lo = m.min3(x * 2, p);
    let y = m.if3(x - 1, 10, 20);
    let pick = m.sos1(&[Num::from(2), Num::from(5.5), Num::from(9)]);
    m.equation(pick.ge(4));
    m.minimize(pick);
    m.minimize((a + b + s + hi + lo + y).pow(2));
    m
}

pub fn splines() -> Gekko {
    let mut m = Gekko::named("splines").with_solver(gekko::Solver::Ipopt);
    let xd = [3.0, 1.0, 2.0, 4.0, 5.0];
    let yd = [9.0, 1.0, 4.0, 16.0, 25.0];
    let x1 = m.param(2.5);
    let y1 = m.var(());
    m.pwl(x1, y1, &xd, &yd, false).unwrap();
    let x2 = m.var(2.0);
    let y2 = m.var(());
    m.cspline(x2, y2, &xd, &yd, true).unwrap();
    m.equation(x2.eq(3.5));
    let xb = vec![0.0, 1.0, 2.0, 3.0, 4.0];
    let yb = vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    let zb: Vec<Vec<f64>> = xb.iter().map(|i| yb.iter().map(|j| i * i + 0.5 * j).collect()).collect();
    let x3 = m.param(1.5);
    let y3 = m.param(2.5);
    let z3 = m.var(());
    m.bspline(x3, y3, z3, &Bspline::data(xb, yb, zb)).unwrap();
    m
}

pub fn arx() -> Gekko {
    let mut m = Gekko::named("arx").with_solver(gekko::Solver::Ipopt);
    m.set_time(linspace(0.0, 9.0, 10));
    let p = ArxModel {
        a: vec![vec![0.7], vec![0.1]],
        b: vec![vec![vec![0.2, 0.05], vec![0.1, 0.02]]],
        c: vec![0.3],
    };
    let (_y, u) = m.arx(&p).unwrap();
    m[u[0]].value.set(vec![1.0; 10]);
    m[u[1]].value.set(vec![2.0; 10]);
    let mut step = vec![0.0; 10];
    for value in &mut step[3..] {
        *value = 1.0;
    }
    let w = m.param(Init::value(step).named("w"));
    let d = m.var(Init::value(0.0).named("d"));
    m.delay(w, d, 2).unwrap();
    m.options.imode = 4;
    m
}

pub fn statespace() -> Gekko {
    let mut m = Gekko::named("statespace").with_solver(gekko::Solver::Ipopt);
    m.set_time(linspace(0.0, 5.0, 11));
    let a = vec![vec![-0.5, 0.0], vec![0.2, -1.0]];
    let b = vec![vec![1.0], vec![0.0]];
    let c = vec![vec![0.0, 1.0]];
    let d = vec![vec![0.0]];
    let (_x, _y, u) = m.state_space(&StateSpace::new(a.clone(), b.clone(), c.clone()).d(d)).unwrap();
    m[u[0]].value.set(vec![1.0; 11]);
    let (_xd, _yd, ud) = m.state_space(&StateSpace::new(a, b, c).dense(true)).unwrap();
    m[ud[0]].value.set(vec![2.0; 11]);
    m.options.imode = 4;
    m
}

pub fn linear() -> Gekko {
    let mut m = Gekko::named("linear").with_solver(gekko::Solver::Ipopt);
    let _x = m.axb(&Axb::dense(vec![vec![1.0, 2.0], vec![3.0, 4.0]], vec![5.0, 11.0])).unwrap();
    let z = m.array(3, |m| m.var(Init::new().lb(0.0)));
    let sparse = Axb::sparse([vec![1.0, 1.0, 2.0], vec![1.0, 3.0, 2.0], vec![1.0, 1.0, 1.0]], [vec![1.0, 2.0], vec![4.0, 3.0]]);
    m.axb_with(&sparse.etype('<'), &z).unwrap();
    let q = Qobj::dense(vec![-1.0, -2.0, -3.0], vec![vec![2.0, 0.0, 0.0], vec![0.0, 2.0, 0.0], vec![0.0, 0.0, 2.0]]);
    m.qobj_with(&q, &z).unwrap();
    let q = Qobj::sparse([vec![1.0, 2.0], vec![1.0, 1.0]], vec![vec![1.0, 2.0], vec![1.0, 2.0], vec![2.0, 2.0]]);
    let w = m.qobj(&q.maximize(true)).unwrap();
    m.equation(w[0].le(3));
    m.equation(w[1].le(2));
    m
}

pub fn sums() -> Gekko {
    let mut m = Gekko::named("sums").with_solver(gekko::Solver::Ipopt);
    m.set_time(linspace(0.0, 4.0, 5));
    let xs: Vec<Var> = (0..3).map(|i| m.var(Init::value(i as f64).named(format!("x{i}")))).collect();
    for (i, xi) in xs.iter().enumerate() {
        m.equation(xi.dt().eq(-*xi + i));
    }
    let mut terms: Vec<Expr> = xs.iter().map(Expr::from).collect();
    terms.push(xs[0] * 2);
    let _total = m.sum(terms);
    let rate = m.param(Init::value([0.0, 1.0, 2.0, 3.0, 4.0]).named("rate"));
    let _area = m.integral(rate * 2);
    let u = m.mv(Init::value(0.0).lb(-1.0).ub(1.0).named("u"));
    m[u].status = Some(1);
    let v = m.var(Init::value(1.0).named("v"));
    m.equation(v.dt().eq(u));
    m.periodic(v).unwrap();
    m.minimize((v - 2).pow(2));
    m.options.imode = 6;
    m
}

pub fn vsum() -> Gekko {
    let mut m = Gekko::named("vsum").with_solver(gekko::Solver::Ipopt);
    let x = m.param(Init::value([1.0, 2.0, 3.0, 4.0]).named("x"));
    let y = m.var(Init::new().named("y"));
    m.equation(y.eq(x * 2));
    let _total = m.vsum(y);
    m.options.imode = 2;
    m
}

// ------------------------------------------- models of the Python e2e tests

pub fn e2e_cruise() -> Gekko {
    let mut m = Gekko::named("e2e_cruise").with_solver(gekko::Solver::Ipopt);
    m.set_time(linspace(0.0, 20.0, 41));
    let mass = 500;
    let b = m.param(50);
    let k = m.param(0.8);
    let p = m.mv(Init::value(0).lb(0).ub(100));
    let v = m.cv(0);
    let i = m.intermediate(-v * b);
    m.equation((mass * v.dt()).eq(i + k * b * p));
    m.options.imode = 6;
    m[p].status = Some(1);
    m[p].dcost = Some(0.1);
    m[p].dmax = Some(20.0);
    m[v].status = Some(1);
    m.options.cv_type = 2;
    m[v].sp = Some(40.0);
    m[v].tr_init = Some(1);
    m[v].tau = Some(5.0);
    m
}

pub fn e2e_fishing() -> Gekko {
    let mut m = Gekko::named("e2e_fishing").with_solver(gekko::Solver::Ipopt);
    m.set_time(linspace(0.0, 10.0, 101));
    let (e, c, r, k, u_max) = (1, 17.5, 0.71, 80.5, 20);
    let u = m.mv(Init::value(1).lb(0).ub(1));
    m[u].status = Some(1);
    let x = m.var(70);
    m.equation(x.dt().eq(r * x * (1 - x / k) - u * u_max));
    let j = m.var(0);
    let jf = m.fv(());
    m[jf].status = Some(1);
    m.connection(Connection::new(jf).to(j).pos2(Pos::End)).unwrap();
    m.equation(j.dt().eq((e - c / x) * u * u_max));
    m.obj(-jf);
    m.options.imode = 6;
    m.options.nodes = 3;
    m.options.solver = Solver::Ipopt;
    m
}

pub fn e2e_benchmark2() -> Gekko {
    let mut m = Gekko::named("e2e_benchmark2").with_solver(gekko::Solver::Ipopt);
    let nt = 101;
    m.set_time(linspace(0.0, 1.0, nt));
    let u = m.mv(Init::value(9).lb(-4).ub(10));
    m[u].status = Some(1);
    m[u].dcost = Some(0.0);
    let t = m.var(0);
    let x1 = m.var(0);
    let x2 = m.var(-1);
    let x3 = m.var(-(5.0_f64.sqrt()));
    let x4 = m.var(0);
    let mut p = vec![0.0; nt];
    p[nt - 1] = 1.0;
    let last = m.param(p);
    m.equation(t.dt().eq(1));
    m.equation(x1.dt().eq(x2));
    m.equation(x2.dt().eq(-x3 * u + 16 * t - 8));
    m.equation(x3.dt().eq(u));
    m.equation(x4.dt().eq(x1.pow(2) + x2.pow(2) + 0.0005 * (x2 + 16 * t - 8 - 0.1 * x3 * u.pow(2)).pow(2)));
    m.obj(x4 * last);
    m.options.imode = 6;
    m.options.nodes = 4;
    m.options.mv_type = 1;
    m.options.solver = Solver::Ipopt;
    m
}

pub fn cov() -> Gekko {
    let mut m = Gekko::named("cov").with_solver(gekko::Solver::Ipopt);
    let xs: Vec<Param> = [1.0, 2.0, 4.0].iter().map(|v| m.param(*v)).collect();
    let p = m.param(3.0);
    let ys: Vec<Expr> = vec![Expr::from(2.0), Expr::from(p), Expr::from(7)];
    m.cov(xs.clone(), ys, 1, None).unwrap();
    let second: Vec<Expr> = vec![xs[0] * 2, xs[1] + 1, Expr::from(xs[2])];
    let first: Vec<Expr> = xs.iter().map(|x| Expr::from(*x)).collect();
    m.cov_matrix(vec![first, second], 0, Some("c")).unwrap();
    m
}

pub fn e2e_benchmark3() -> Gekko {
    let mut m = Gekko::named("e2e_benchmark3").with_solver(gekko::Solver::Ipopt);
    let nt = 101;
    m.set_time(linspace(0.0, 1.0, nt));
    let x1 = m.var(1);
    let x2 = m.var(0);
    let u = m.var(Init::new().lb(0).ub(5));
    let mut last = vec![0.0; nt];
    last[nt - 1] = 1.0;
    let last = m.param(last);
    m.equation(x1.dt().eq(-(u + 0.5 * u.pow(2)) * x1));
    m.equation(x2.dt().eq(u * x1));
    m.obj(-last * x2);
    m.options.imode = 6;
    m
}

pub fn e2e_benchmark4() -> Gekko {
    let mut m = Gekko::named("e2e_benchmark4").with_solver(gekko::Solver::Ipopt);
    let nt = 101;
    m.set_time(linspace(0.0, 1.0, nt));
    let x1 = m.var(1);
    let x2 = m.var(0);
    let t = m.var(Init::value(380).lb(298).ub(398));
    let mut last = vec![0.0; nt];
    last[nt - 1] = 1.0;
    let last = m.param(last);
    let k1 = m.intermediate(4000 * (-2500 / t).exp());
    let k2 = m.intermediate(6.2e5 * (-5000 / t).exp());
    m.equation(x1.dt().eq(-k1 * x1.pow(2)));
    m.equation(x2.dt().eq(k1 * x1.pow(2) - k2 * x2));
    m.obj(last * x2);
    m.options.imode = 6;
    m
}

/// e2e/hw_HIV_test.py: simulate, then fit five parameters to data.
pub struct Hiv {
    pub m: Gekko,
    pub lg10_kr: Vec<Fv>,
    pub h: Var,
    pub i: Var,
    pub v: Var,
    pub lv: Cv,
}

pub fn e2e_hiv() -> Hiv {
    let mut m = Gekko::named("e2e_hiv").with_solver(gekko::Solver::Ipopt);
    m.set_time(linspace(0.0, 15.0, 61));
    let mut lg10_kr = vec![m.fv(3)];
    for value in [0.1_f64, 2e-7, 0.5, 5.0, 100.0] {
        lg10_kr.push(m.fv(value.log10()));
    }
    let kr = m.array(6, |m| m.var(()));
    let h = m.var(1e6);
    let i = m.var(0);
    let v = m.var(1e2);
    let lv = m.cv(2);
    for n in 0..6 {
        m.equation(Expr::from(10).pow(lg10_kr[n]).eq(kr[n]));
    }
    m.equations([
        h.dt().eq(kr[0] - kr[1] * h - kr[2] * h * v),
        i.dt().eq(kr[2] * h * v - kr[3] * i),
        v.dt().eq(-kr[2] * h * v - kr[4] * v + kr[5] * i),
        lv.eq(v.log10()),
    ]);
    m.options.imode = 5;
    m.options.time_shift = 0;
    m.options.ev_type = 2;
    m.options.coldstart = 2;
    m.options.solver = Solver::Apopt;
    m.options.max_iter = 1000;
    m.options.nodes = 2;
    Hiv { m, lg10_kr, h, i, v, lv }
}

pub const HIV_STEPS: usize = 2;

pub fn e2e_hiv_step(t: &mut Hiv, step: usize, log_v: &[f64]) {
    if step == 2 {
        for n in 0..5 {
            let k = t.lg10_kr[n];
            t.m[k].status = Some(1);
            t.m[k].dmax = Some(2.0);
            t.m[k].lower = Some(Num::from(-10));
            t.m[k].upper = Some(Num::from(10));
        }
        t.m[t.lv].fstatus = Some(1.0);
        t.m[t.lv].status = Some(1);
        t.m[t.lv].value.set(log_v.to_vec());
    }
}

pub fn bspline_knots() -> Gekko {
    let mut m = Gekko::named("bspline_knots").with_solver(gekko::Solver::Ipopt);
    let tx = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let ty = vec![0.0, 0.0, 0.0, 0.0, 2.0, 2.0, 2.0, 2.0];
    let c: Vec<f64> = (0..16).map(|i| 0.5 * i as f64 + 0.25 * (i % 4) as f64).collect();
    let x = m.param(0.3);
    let y = m.var(1.2);
    m.equation(y.eq(1.2));
    let z = m.var(());
    m.bspline(x, y, z, &Bspline::knots(tx, ty, c).kx(3).ky(3).sf(0.5)).unwrap();
    m
}
