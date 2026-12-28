//! Solver extensions.
//!
//! * The AMPL text is compared byte for byte with the text Python GEKKO's
//!   AMPLPY converter built for the same model (tests/fixtures/ext_ampl,
//!   made by tools/freeze_extension.py with a stand-in for the amplpy
//!   library), and the messages for models that cannot be converted with
//!   the messages Python gave.
//! * The `.nl` text is compared with files that were written by hand from
//!   the description of the format (tests/fixtures/ext_nl). No program
//!   that reads `.nl` files was available to check them.
//! * Solving is tested with stand-ins for a solver and for the AMPL
//!   program (Python scripts in tests/fixtures/ext_fake, used when
//!   `python` is found), and with a real solver when one is on `PATH`.

mod common;
mod models;

use std::path::PathBuf;
use std::process::{Command, Stdio};

use common::{fixture, fixture_dir, like};
use gekko::extension::{
    find_executable, read_sol, solve_with_converter, AmplConverter, Converter, NlConverter, PrebuiltObject,
    StatusClass,
};
use gekko::prelude::*;

// ------------------------------------------------------------------ models
// Keep in step with tools/freeze_extension.py.

fn linear() -> Gekko {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    let x = m.var(());
    let y = m.var(());
    m.equations([(3 * x + 2 * y).eq(1), (x + 2 * y).eq(0)]);
    m
}

fn expressions() -> Gekko {
    let mut m = Gekko::named("expressions").with_solver(gekko::Solver::Ipopt);
    let k = m.constant(Init::value(2.5).named("k"));
    let c = m.constant(3);
    let p = m.param(Init::value(1.5).named("Feed Rate"));
    let q = m.param(());
    let r = m.param(Init::value(5.0).lb(1).ub(9));
    let f = m.fv(Init::value(2.0).lb(0).ub(3));
    m[f].status = Some(1);
    let u = m.mv(Init::value(1).lb(0));
    m[u].status = Some(1);
    let x = m.var(Init::value(0.5).lb(-1).ub(1.0).named("x"));
    let y = m.var(Init::new().named("y"));
    let z = m.var(Init::value(2).integer());
    let w = m.var(Init::value(1e-6).lb(-1e20).ub(1e16));
    let s = m.sv(1.5);
    let cv = m.cv(Init::value(2.5).ub(10));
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
    m.equation(((x + y).sigmoid() + (x.exp() * 2).sigmoid()).eq(f * u + s + cv + r));
    m.equation(x.lt(5));
    m.equation(y.gt(-5));
    m.equation([Expr::from(x), y.into(), z.into()].into_iter().sum::<Expr>().eq(w + q + p));
    m.equation((1e-6 * x + 1e16 * y + 1.5e-7 * z + 123456789.125 * w + 0.1 * x).eq(100000.0));
    m.obj(x.pow(2));
    m.maximize(y);
    m
}

fn signs() -> Gekko {
    let mut m = Gekko::named("signs").with_solver(gekko::Solver::Ipopt);
    let x = m.var(Init::value(1).named("x"));
    let y = m.var(Init::value(2).named("y"));
    m.equation(
        ((-x).sigmoid() + (-2.5 * x).sigmoid() + x.sigmoid() * x.sigmoid() + y.sigmoid().sigmoid()).ge(x - (-y)),
    );
    m.equation((x + (-2) - (-3) + (-y)).eq(-x));
    m.equation((-x + (-2) * y - 1e-5).eq(0));
    m.equation(x.gt(y));
    m.equation(x.lt(y));
    m.equation(Expr::from(3).gt(x));
    m.equation(x.ge(0));
    m.equation(Expr::from(2).le(x));
    m.equation(x.eq(y));
    m.equation(Expr::from(1).eq(y));
    m.minimize(x + (-2) - (-3) + y.pow(2));
    m.maximize(-x);
    m.obj(5);
    m.obj(-(-x));
    m
}

struct Objects {
    m: Gekko,
    x: Var,
    y: Var,
}

fn objects() -> Objects {
    let mut m = Gekko::named("objects").with_solver(gekko::Solver::Ipopt);
    let x = m.var(Init::value(-2.0).named("x"));
    let y = m.var(Init::value(3).named("y"));
    let p = m.param(1.5);
    let a = m.abs2(x);
    let sg = m.sign2(x);
    let mx = m.max2(x, y);
    let mn = m.min2(x * 2, p);
    let s = m.sum([Expr::from(x), y.into(), p.into(), x * y]);
    let z = m.var(());
    m.pwl(y, z, &[0.0, 1.0, 2.5, 4.0], &[1.0, 3.0, 2.0, 6.0], false).unwrap();
    let i2 = m.if2(x, y, p);
    m.equation((z + a + sg + mx + mn + s + i2).eq(0));
    m.minimize((x - 1).pow(2));
    Objects { m, x, y }
}

fn integer() -> Gekko {
    let mut m = Gekko::named("integer").with_solver(gekko::Solver::Ipopt);
    let x = m.var(Init::value(1.3).lb(0).ub(10).integer());
    let b = m.var(Init::value(0).lb(0).ub(1).integer().named("pick"));
    let y = m.var(Init::value(2.5).lb(0));
    let n = m.param(Init::value(3).integer());
    m.equation((x + 2 * y).le(8.5));
    m.equation(y.le(6 * b));
    m.equation((x * y).ge(n));
    m.maximize(x + y - 4 * b);
    m
}

struct Dropped {
    m: Gekko,
    f: Fv,
    q: Param,
    x: Var,
    g: Var,
}

fn dropped() -> Dropped {
    let mut m = Gekko::named("dropped").with_solver(gekko::Solver::Ipopt);
    let f = m.fv(Init::value(3.3).lb(1).ub(5));
    m[f].status = Some(1);
    let u = m.mv(Init::value(4.4).free_initial());
    m[u].status = Some(1);
    let q = m.param(5.0);
    let x = m.var(Init::value(1.0).lb(0).ub(2));
    let g = m.var(Init::value(2).free_initial());
    let h = m.var(7);
    m[x].lower = Some((-3).into());
    m[x].upper = Some(7.5.into());
    m.fix(x, Some(2.0.into()), None).unwrap();
    m.fix(h, None, None).unwrap();
    m.free(q, None).unwrap();
    m.connection(Connection::new(g).to(x)).unwrap();
    m.equation((x + g + h).eq(f * u + q));
    m.minimize((g - 1).pow(2));
    Dropped { m, f, q, x, g }
}

// ------------------------------------------------------- AMPL text and Python

/// Write the AMPL file as Python's `m.generate_ampl_file` does and compare
/// it with the file Python wrote.
fn assert_ampl_file(mut m: Gekko, name: &str) {
    m.remove_files_on_drop(true);
    let path = m.path().join("model.mod");
    m.generate_ampl_file(&path).unwrap();
    let rust = std::fs::read_to_string(&path).unwrap();
    assert!(!rust.contains('\r'), "{name}: lines end with a line feed");
    assert_eq!(rust, fixture("ext_ampl", &format!("{name}.mod")), "{name}.mod");
}

#[test]
fn ampl_text_of_hs71_matches_python() {
    assert_ampl_file(models::hs71().m, "hs71");
}

#[test]
fn ampl_text_of_linear_equations_matches_python() {
    assert_ampl_file(linear(), "linear");
}

#[test]
fn ampl_text_of_signs_relations_and_objectives_matches_python() {
    assert_ampl_file(signs(), "signs");
}

#[test]
fn ampl_text_of_objects_matches_python() {
    assert_ampl_file(objects().m, "objects");
}

#[test]
fn ampl_text_of_integer_model_matches_python() {
    assert_ampl_file(integer(), "integer");
}

#[test]
fn ampl_text_leaves_out_what_python_leaves_out() {
    // an FV or MV with STATUS 1 is a param; fix, free and connections are not written
    assert_ampl_file(dropped().m, "dropped");
}

/// Every function and every kind of declaration. The model has `erf`,
/// which AMPL does not have: Python's stand-in accepted the statement, so
/// the statements are compared, and the file is refused as Python with
/// the real AMPL refuses it.
#[test]
fn ampl_statements_of_every_expression_match_python() {
    let mut m = expressions();
    m.remove_files_on_drop(true);
    let statements = m.ampl_statements().unwrap();
    let text: String = statements.iter().map(|s| format!("{s}\n")).collect();
    assert_eq!(text, fixture("ext_ampl", "expressions.mod"));
    let err = m.generate_ampl_file(m.path().join("model.mod")).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Couldn't convert the GEKKO model into an equivalent AMPLPY model. One of the functions in the GEKKO model may not be convertible to AMPL, or the conversion was done incorrectly. \nLine 28: \"subject to constraint13: ((erf(x)+erfc(x))+(1/(1+exp(-x))))=(i1+ratio_1);\""
    );
    assert!(!m.path().join("model.mod").exists());
}

fn python_errors() -> gekko::json::Json {
    gekko::json::Json::parse(&fixture("ext_ampl", "errors.json")).unwrap()
}

fn python_error(name: &str) -> String {
    python_errors().get(name).and_then(|v| v.as_str()).unwrap_or_else(|| panic!("{name} not frozen")).to_string()
}

/// The models of `refused` in tools/freeze_extension.py.
fn refused_models() -> Vec<(&'static str, Gekko)> {
    let mut out = Vec::new();
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.set_time([0, 1]);
    let x = m.var(());
    m.equation(x.dt().eq(1));
    out.push(("time_set", m));
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    let x = m.var(());
    m.equation(x.dt().eq(1));
    out.push(("derivative", m));
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.var(());
    m.raw("x = 1");
    out.push(("raw", m));
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    let x = m.var(());
    m.vsum(x);
    out.push(("vsum", m));
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    let x = m.var(());
    let y = m.var(());
    m.cspline(x, y, &[1.0, 2.0, 3.0, 4.0], &[1.0, 4.0, 9.0, 16.0], false).unwrap();
    out.push(("cspline", m));
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    let x = m.var(());
    let y = m.var(());
    m.pwl(x, y, &[1.0, 2.0], &[1.0, 4.0], false).unwrap();
    out.push(("pwl_two_points", m));
    out
}

#[test]
fn ampl_refusals_have_the_messages_of_python() {
    for (name, mut m) in refused_models() {
        m.remove_files_on_drop(true);
        let want = python_error(name);
        assert_eq!(m.ampl_statements().unwrap_err().to_string(), want, "{name}: statements");
        let path = m.path().join("model.mod");
        assert_eq!(m.generate_ampl_file(&path).unwrap_err().to_string(), want, "{name}: file");
        // the same through a solve; the model is checked before the AMPL program is looked for
        m.options.solver_extension = SolverExtension::Ampl;
        m.extension.solver = Some("ipopt".to_string());
        assert_eq!(m.solve(Disp::Off).unwrap_err().to_string(), want, "{name}: solve");
    }
}

#[test]
fn nl_refusals() {
    for (name, mut m) in refused_models() {
        m.remove_files_on_drop(true);
        let got = m.nl_text().unwrap_err().to_string();
        let want = match name {
            "time_set" => "Differential equations are not supported by the NL solver extension, so the model could not be converted. Make sure `m.time` is not defined when using the NL solver extension.".to_string(),
            "derivative" => "Differential equations are not supported by the NL solver extension, so the model could not be converted.".to_string(),
            "vsum" => "The vsum object could not be converted to NL equivalent. It may not implemented within the module or entirely incompatible with the NL format.".to_string(),
            "cspline" => "The cspline object could not be converted to NL equivalent. It may not implemented within the module or entirely incompatible with the NL format.".to_string(),
            // the same reason and the same words as Python
            other => python_error(other),
        };
        assert_eq!(got, want, "{name}");
        m.options.solver_extension = SolverExtension::Nl;
        m.extension.solver = Some("ipopt".to_string());
        assert_eq!(m.solve(Disp::Off).unwrap_err().to_string(), want, "{name}: solve");
    }
}

/// The messages of Python's base converter, as frozen. A model with
/// compounds cannot be made through the public interface of this file's
/// crate; its refusal is tested in src/extension/mod.rs.
#[test]
fn messages_of_the_base_converter_are_those_of_python() {
    assert_eq!(python_error("raw"), "Cannot convert a GEKKO model containing raw .apm syntax");
    assert_eq!(python_error("compounds"), "Cannot convert a GEKKO model using compounds");
}

#[test]
fn a_solver_must_be_named() {
    for extension in [SolverExtension::Ampl, SolverExtension::Nl] {
        let mut m = linear();
        m.remove_files_on_drop(true);
        m.options.solver_extension = extension;
        let err = m.solve(Disp::Off).unwrap_err().to_string();
        assert!(err.starts_with(&python_error("solver_not_a_string")), "{err}");
        assert!(err.contains("m.extension.solver"), "{err}");
    }
}

#[test]
fn extension_names_and_numbers() {
    assert_eq!(SolverExtension::from_name("ampl").unwrap(), SolverExtension::Ampl);
    assert_eq!(SolverExtension::from_name("AMPLPY").unwrap(), SolverExtension::Ampl);
    assert_eq!(SolverExtension::from_name("Pyomo").unwrap(), SolverExtension::Nl);
    assert_eq!(SolverExtension::from_name("nl").unwrap(), SolverExtension::Nl);
    assert_eq!(SolverExtension::from_name("GEKKO").unwrap(), SolverExtension::Off);
    assert_eq!(SolverExtension::from_name("cplex").unwrap_err().to_string(), python_error("library_not_recognized"));
    for (number, extension) in [(0, SolverExtension::Off), (1, SolverExtension::Ampl), (2, SolverExtension::Nl)] {
        assert_eq!(SolverExtension::from_number(number).unwrap(), extension);
        assert_eq!(extension.number(), number);
    }
    assert_eq!(SolverExtension::from_number(3).unwrap_err().to_string(), python_error("library_not_recognized"));
    // the option is written for APMonitor as Python writes it
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m.options.solver_extension = SolverExtension::Nl;
    assert!(m.options.list().contains(&("SOLVER_EXTENSION", "2".to_string())));
}

/// Where Python's text does not work in AMPL, the Rust text differs.
#[test]
fn ampl_text_where_python_fails() {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x = m.var(Init::value(1).named("x"));
    // Python leaves `sigmd` in an objective, which AMPL does not know
    m.minimize(x.sigmoid() + (-2));
    // a value that was loaded from a solution is one number in a list:
    // Python writes `[1.25]`, which AMPL does not read
    m[x].value.set(vec![1.25]);
    assert_eq!(m.ampl_statements().unwrap(), vec!["var x := 1.25;", "minimize objective1:((1/(1+exp(-x)))+-2);"]);
    // an array of values is written as Python writes it and refused as AMPL refuses it
    m[x].value.set(vec![1.0, 2.5]);
    assert_eq!(m.ampl_statements().unwrap()[0], "var x := [1.0, 2.5];");
    let err = m.generate_ampl_file(m.path().join("model.mod")).unwrap_err().to_string();
    assert!(err.ends_with("\nLine 1: \"var x := [1.0, 2.5];\""), "{err}");
}

/// An equation given as text is converted with the steps Python makes on
/// the text of every equation.
#[test]
fn ampl_text_of_an_equation_given_as_text() {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m.var(Init::value(1).named("x"));
    m.var(Init::value(1).named("y"));
    m.equation_text("sigmd((x+-2))+x--3<y");
    assert_eq!(m.ampl_statements().unwrap()[2], "subject to constraint1: (1/(1+exp(-(x-2))))+x+3<=y;");
    m.equation_text("$x=y");
    assert_eq!(m.ampl_statements().unwrap_err().to_string(), python_error("derivative"));
}

#[test]
fn objects_and_their_connections_are_read() {
    let o = objects();
    let mut m = o.m;
    m.remove_files_on_drop(true);
    let connections: Vec<String> =
        ["x = sum_5.x[1]", "y = sum_5.x[2]", "v9 = sum_5.y", "y = pwl6.x"].iter().map(|s| s.to_string()).collect();
    let object = PrebuiltObject::parse("sum_5 = sum(4)", &connections);
    assert_eq!(object.name, "sum_5");
    assert_eq!(object.kind, "sum");
    assert_eq!(object.many("x").unwrap(), ["x".to_string(), "y".to_string()]);
    assert_eq!(object.one("y").unwrap(), "v9");
    assert!(object.one("z").is_err());
    let _ = (o.x, o.y);
}

// ----------------------------------------------------------------- NL text

/// The model of tests/fixtures/ext_nl/lin.nl.
fn nl_linear() -> Gekko {
    let mut m = Gekko::named("lin").with_solver(gekko::Solver::Ipopt);
    let x = m.var(Init::value(1).lb(0));
    let y = m.var(Init::value(2.5).lb(0).ub(10));
    let z = m.var(());
    let c = m.constant(Init::value(2).named("two"));
    let p = m.param(4);
    m.equation((3 * x + c * y).le(12));
    m.equation((x - y + z / 4).eq(p - 1));
    m.equation((2 * (x + z) - 6).ge(-y));
    m.maximize(x + 2 * y - 7);
    m.minimize(0.5 * z);
    m
}

/// The model of tests/fixtures/ext_nl/mixed.nl.
fn nl_mixed() -> Gekko {
    let mut m = Gekko::named("mixed").with_solver(gekko::Solver::Ipopt);
    let n = m.var(Init::value(2).lb(0).ub(10).integer());
    let b = m.var(Init::value(0).lb(0).ub(1).integer().named("pick"));
    let y = m.var(Init::value(2.5).lb(0));
    let k = m.var(Init::value(1).lb(-5).ub(5).integer());
    let w = m.var(Init::value(1.5).ub(8));
    let t = m.var(Init::value(3).lb(1).ub(4).integer());
    let lim = m.param(Init::value(3).integer());
    m.equation((n * y + t.pow(2)).ge(lim));
    m.equation((y + 2 * k).le(6 * b + 8.5));
    m.equation((n + k + b).eq(4));
    m.maximize(y * t - w.exp() - 4 * b + k);
    m
}

/// The model of tests/fixtures/ext_nl/feat.nl.
fn nl_features() -> Gekko {
    let mut m = Gekko::named("feat").with_solver(gekko::Solver::Ipopt);
    let f = m.fv(Init::value(2.0).lb(0).ub(3));
    m[f].status = Some(1);
    let g = m.fv(1.5);
    let x = m.var(Init::value(0.5).lb(-1).ub(1).named("x"));
    let y = m.var(Init::value(2).named("y"));
    let h = m.var(7);
    m.fix(h, None, None).unwrap();
    let i = m.intermediate(x * y + g);
    m.equation((x.sigmoid() + i.sqrt()).eq(f));
    m.equation((x.asinh() - (2 * y).log10() / 3).le(h));
    let a = m.abs2(x);
    m.minimize((y - a).pow(2) + f);
    m
}

fn assert_nl(mut m: Gekko, name: &str) {
    m.remove_files_on_drop(true);
    let rust = m.nl_text().unwrap();
    let want = fixture("ext_nl", &format!("{name}.nl"));
    if rust != want {
        for (i, (r, w)) in rust.lines().zip(want.lines()).enumerate() {
            assert_eq!(r, w, "{name}.nl line {}\n--- rust\n{rust}", i + 1);
        }
    }
    assert_eq!(rust, want, "{name}.nl");
}

#[test]
fn nl_text_of_a_linear_model() {
    assert_nl(nl_linear(), "lin");
}

#[test]
fn nl_text_of_hs71() {
    assert_nl(models::hs71().m, "hs71");
}

#[test]
fn nl_text_of_an_integer_model() {
    assert_nl(nl_mixed(), "mixed");
}

#[test]
fn nl_text_of_functions_an_intermediate_and_an_object() {
    assert_nl(nl_features(), "feat");
}

/// The counts of the header agree with the rest of the file, whatever the
/// model: checked for every model of this file.
#[test]
fn nl_header_counts_agree_with_the_segments() {
    let all: Vec<Gekko> = vec![
        nl_linear(),
        models::hs71().m,
        nl_mixed(),
        nl_features(),
        linear(),
        signs(),
        objects().m,
        integer(),
        dropped().m,
    ];
    for mut m in all {
        m.remove_files_on_drop(true);
        let name = m.name().to_string();
        let text = m.nl_text().unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let numbers = |line: &str| -> Vec<usize> {
            line.split('\t').next().unwrap().split_whitespace().map(|n| n.parse().unwrap()).collect()
        };
        assert!(lines[0].starts_with("g3 1 1 0\t# problem "), "{name}");
        let counts = numbers(lines[1]);
        let (n_var, n_con, n_obj, n_eq) = (counts[0], counts[1], counts[2], counts[4]);
        let nonlinear = numbers(lines[2]);
        let nonzeros = numbers(lines[7]);
        let starts = |prefix: char| -> Vec<&str> {
            lines[10..]
                .iter()
                .copied()
                .filter(|l| l.starts_with(prefix) && l[1..].chars().next().map_or(false, |c| c.is_ascii_digit()))
                .collect()
        };
        assert_eq!(starts('C').len(), n_con, "{name}: C segments");
        assert_eq!(starts('O').len(), n_obj, "{name}: O segments");
        // nonlinear constraints come first: the others are `n0`
        for (i, line) in lines.iter().enumerate() {
            if let Some(number) = line.strip_prefix('C') {
                let number: usize = number.parse().unwrap();
                assert_eq!(lines[i + 1] == "n0", number >= nonlinear[0], "{name}: C{number}");
            }
        }
        let jacobian: usize = starts('J').iter().map(|l| l.split(' ').nth(1).unwrap().parse::<usize>().unwrap()).sum();
        assert_eq!(jacobian, nonzeros[0], "{name}: Jacobian nonzeros");
        let gradient: usize = starts('G').iter().map(|l| l.split(' ').nth(1).unwrap().parse::<usize>().unwrap()).sum();
        assert_eq!(gradient, nonzeros[1], "{name}: gradient nonzeros");
        let at = |segment: &str| lines.iter().position(|l| *l == segment).unwrap_or_else(|| panic!("{name}: {segment}"));
        let x = at(&format!("x{n_var}"));
        let r = at("r");
        let b = at("b");
        let k = at(&format!("k{}", n_var - 1));
        assert_eq!(r - x - 1, n_var, "{name}: first guesses");
        assert_eq!(b - r - 1, n_con, "{name}: constraint bounds");
        assert_eq!(k - b - 1, n_var, "{name}: variable bounds");
        assert_eq!(lines[r + 1..b].iter().filter(|l| l.starts_with("4 ")).count(), n_eq, "{name}: equations");
        // the column counts add up, and the last one is below the total
        let sums: Vec<usize> = lines[k + 1..k + n_var].iter().map(|l| l.parse().unwrap()).collect();
        assert!(sums.windows(2).all(|pair| pair[0] <= pair[1]), "{name}: k");
        assert!(sums.last().map_or(true, |last| *last <= nonzeros[0]), "{name}: k");
        // variables within a J or G segment are in increasing order
        let mut previous: Option<usize> = None;
        for line in &lines[k + n_var..] {
            if line.starts_with('J') || line.starts_with('G') {
                previous = None;
                continue;
            }
            let variable: usize = line.split(' ').next().unwrap().parse().unwrap();
            assert!(variable < n_var && previous.map_or(true, |p| p < variable), "{name}: {line}");
            previous = Some(variable);
        }
    }
}

#[test]
fn nl_text_of_objects() {
    let o = objects();
    let mut m = o.m;
    m.remove_files_on_drop(true);
    let text = m.nl_text().unwrap();
    // abs, sign (if x >= 0 then 1 else -1), max and min of two
    assert!(text.contains("\no16\no15\nv"), "abs\n{text}");
    assert!(text.contains("\no35\no28\nv") && text.contains("\nn0\nn1\nn-1\n"), "sign\n{text}");
    assert!(text.contains("\no12\n2\nv"), "max\n{text}");
    assert!(text.contains("\no11\n2\nv"), "min\n{text}");
    // the piecewise linear function through (0,1) (1,3) (2.5,2) (4,6):
    // if y <= 1 then 2*(y-0)+1 else if y <= 2.5 then -2/3*(y-1)+3 else 8/3*(y-2.5)+2
    let y = m.name_in_model(o.y).unwrap().to_string();
    let mut converter = NlConverter::new();
    converter.convert(&m).unwrap();
    let place = converter.variable_names().iter().position(|n| *n == y).unwrap();
    let v = format!("v{place}");
    let third = format!("{}", -2.0 / 3.0);
    let pwl = [
        "o16", "o35", "o23", &v, "n1", "o0", "o2", "n2", &v, "n1", "o35", "o23", &v, "n2.5", "o0", "o2",
        &format!("n{third}"), "o1", &v, "n1", "n3", "o0", "o2", "n2.6666666666666665", "o1", &v, "n2.5", "n2",
    ]
    .join("\n");
    assert!(text.contains(&pwl), "pwl\n{pwl}\n---\n{text}");
    // twelve constraints as in Python's text; the sum object is linear and so comes last
    let names = converter.constraint_names();
    assert_eq!(names.len(), 12);
    assert_eq!(names[names.len() - 1], "constraint10");
    let _ = o.x;
}

/// What Python's converters leave out is kept in the `.nl` file: an FV or
/// MV with STATUS 1 and a freed parameter are variables, a fixed variable
/// has equal bounds, and connected variables are equal.
#[test]
fn nl_text_keeps_status_fix_free_and_connections() {
    let d = dropped();
    let mut m = d.m;
    m.remove_files_on_drop(true);
    let mut converter = NlConverter::new();
    converter.convert(&m).unwrap();
    let names: Vec<String> = converter.variable_names().iter().map(|n| n.to_string()).collect();
    // nonlinear in the constraints: p1*p2; in the objective: v2; then the linear ones
    assert_eq!(names, ["p1", "p2", "v2", "p3", "v1", "v3"]);
    assert_eq!(converter.constraint_names(), ["constraint1", "connection1"]);
    let text = converter.nl_text("dropped");
    let lines: Vec<&str> = text.lines().collect();
    let b = lines.iter().position(|l| *l == "b").unwrap();
    assert_eq!(&lines[b + 1..b + 7], ["0 1 5", "3", "3", "3", "4 2", "4 7"]);
    let x = lines.iter().position(|l| *l == "x6").unwrap();
    assert_eq!(&lines[x + 1..x + 7], ["0 3.3", "1 4.4", "2 2", "3 5", "4 2", "5 7"]);
    // v1 + v2 + v3 - p1*p2 - p3 = 0 and v2 - v1 = 0
    assert!(text.contains("C0\no16\no2\nv0\nv1\nC1\nn0\n"), "{text}");
    assert!(text.contains("J0 6\n0 0\n1 0\n2 1\n3 -1\n4 1\n5 1\nJ1 2\n2 1\n4 -1\n"), "{text}");
    assert!(text.contains("r\n4 0\n4 0\n"), "{text}");
    let _ = (d.f, d.q, d.x, d.g);
}

#[test]
fn nl_refuses_what_it_cannot_write() {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x = m.var(Init::value(1).named("x"));
    m.equation_text("x=1");
    let err = m.nl_text().unwrap_err();
    assert!(matches!(err, GekkoError::Unsupported(_)));
    assert_eq!(
        err.to_string(),
        "An equation given as text cannot be converted to an .nl file: `x=1`. Write it with m.equation and the model's variables."
    );

    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x2 = m.var(());
    m.equation(x2.erf().eq(0.5));
    assert_eq!(
        m.nl_text().unwrap_err().to_string(),
        "The function erf cannot be written to an .nl file: the format has no operator for it."
    );

    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x3 = m.var(());
    m.equation((x3 + Expr::text("abs2_1.y")).eq(0));
    assert!(m.nl_text().unwrap_err().to_string().starts_with("Text in an expression cannot be converted"));

    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let p = m.param(vec![1.0, 2.0, 3.0]);
    let x4 = m.var(());
    m.equation(x4.eq(p));
    assert_eq!(
        m.nl_text().unwrap_err().to_string(),
        "p1 has 3 values. Only a model with one value for each parameter and variable can be converted."
    );

    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x5 = m.var(());
    m.fix_final(x5, Some(1.0.into())).unwrap();
    assert!(m.nl_text().unwrap_err().to_string().contains("is at a position of the time horizon"));
    let _ = x;
}

/// A sum of many terms is a deep tree: it is written without deep
/// recursion, as one linear constraint.
#[test]
fn nl_text_of_a_long_sum() {
    let handle = std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| {
            let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
            m.remove_files_on_drop(true);
            let x = m.array(20_000, |m| m.var(1.0));
            m.equation(x.iter().sum::<Expr>().eq(5));
            m.minimize(x.iter().map(|v| 2 * *v).sum::<Expr>());
            let text = m.nl_text().unwrap();
            assert!(text.contains(" 20000 1 1 0 1\t"));
            assert!(text.contains("\nJ0 20000\n0 1\n1 1\n"));
            assert!(text.contains("\nG0 20000\n0 2\n1 2\n"));
            assert!(text.contains("\nr\n4 5\n"));
            assert_eq!(m.ampl_statements().unwrap().len(), 20_002);
        })
        .unwrap();
    handle.join().unwrap();
}

// ------------------------------------------------------------ .sol reading

#[test]
fn sol_file_is_read() {
    let sol = read_sol(&fixture("ext_sol", "hs71.sol")).unwrap();
    assert_eq!(sol.message, "Ipopt 3.14.11: Optimal Solution Found");
    assert_eq!(sol.dual, [-0.5522936593964782, 0.16146856538964834]);
    assert_eq!(sol.primal, [1.0, 4.742999643576966, 3.8211499789790613, 1.379408293215364]);
    assert_eq!((sol.objective, sol.solve_result_num), (0, 0));
}

#[test]
fn sol_file_without_duals_with_other_line_endings_and_a_result_number() {
    // as written on Windows, with a suffix section after the result line
    let raw = std::fs::read_to_string(fixture_dir("ext_sol").join("infeasible.sol")).unwrap();
    let sol = read_sol(&raw).unwrap();
    assert!(sol.message.starts_with("Ipopt 3.14.11: Converged to a locally infeasible point."));
    assert!(sol.dual.is_empty());
    assert_eq!(sol.primal, [1.5, -0.25]);
    assert_eq!(sol.solve_result_num, 200);
    assert_eq!(gekko::extension::solve_result_name(sol.solve_result_num), "infeasible");
    assert_eq!(StatusClass::of_solve_result("infeasible"), StatusClass::Error);
    assert_eq!(StatusClass::of_solve_result("solved?"), StatusClass::Warning);
}

#[test]
fn sol_file_that_cannot_be_read() {
    let message = |text: &str| read_sol(text).unwrap_err().to_string();
    assert_eq!(message("no solution"), "The .sol file could not be read: no Options line found");
    assert!(message("\nOptions\n3\n1\n1\n0\n1\n0\n2\n2\n1.5\n").contains("the file ends before the values"));
    assert!(message("\nOptions\n3\n1\n1\n0\n1\n0\n1\n1\nabc\n").contains("expected the value of a variable, found `abc`"));
    assert!(message("\nOptions\n3\n1\n1\n0\n1\n0\n1\n1\n2\nend\n").contains("expected 'objno', found 'end'"));
    // no result line: read as solved, as Pyomo reads it
    assert_eq!(read_sol("\nOptions\n3\n1\n1\n0\n1\n0\n1\n1\n2\n").unwrap().solve_result_num, 0);
}

// ------------------------------------------------------------------ solving

/// `python` or `python3`, when one runs.
fn python() -> Option<String> {
    ["python", "python3"].into_iter().map(str::to_string).find(|program| {
        Command::new(program)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    })
}

fn fake(script: &str) -> String {
    fixture_dir("ext_fake").join(script).display().to_string()
}

/// hs71 set up to be "solved" by the stand-in solver, which returns the
/// values of `fake_values.txt` by name.
fn hs71_with_fake_solver(python: &str) -> models::Hs71 {
    let mut h = models::hs71();
    h.m.remove_files_on_drop(true);
    h.m.options.solver_extension = SolverExtension::Nl;
    h.m.extension.launcher = vec![python.to_string()];
    h.m.extension.solver = Some(fake("fake_solver.py"));
    // the solution of hs71, in an order that is not the order of the file
    std::fs::write(
        h.m.path().join("fake_values.txt"),
        "v4 1.379408293215364\nv2 4.742999643576966\nv1 1.0\nv3 3.8211499789790613\n",
    )
    .unwrap();
    h
}

#[test]
fn solve_with_a_stand_in_solver() {
    let Some(python) = python() else {
        eprintln!("solve_with_a_stand_in_solver: skipped, no python to run the stand-in solver");
        return;
    };
    let mut h = hs71_with_fake_solver(&python);
    h.m.solver_options = vec!["max_iter 100".to_string(), "tol 1e-8".to_string()];
    h.m.solve(Disp::Off).unwrap();
    let m = &h.m;
    // the solver was run as `<solver> <name> -AMPL option=value ...`
    let args = std::fs::read_to_string(m.path().join("fake_args.txt")).unwrap();
    assert_eq!(args.lines().collect::<Vec<_>>(), ["hs71", "-AMPL", "max_iter=100", "tol=1e-8"]);
    // the files it works with
    assert!(m.path().join("hs71.nl").is_file());
    assert_eq!(std::fs::read_to_string(m.path().join("hs71.col")).unwrap(), "v1\nv2\nv3\nv4\n");
    assert_eq!(std::fs::read_to_string(m.path().join("hs71.row")).unwrap(), "constraint1\nconstraint2\n");
    assert_eq!(m.output(), "fake solver: 4 variables, 2 constraints\n");
    assert_eq!(std::fs::read_to_string(m.path().join("output.txt")).unwrap(), m.output());
    // the solution is stored as Python's converter stores it
    like(&m[h.x[0]].value, &[1.0], "x1");
    like(&m[h.x[1]].value, &[4.742999643576966], "x2");
    like(&m[h.x[2]].value, &[3.8211499789790613], "x3");
    like(&m[h.x[3]].value, &[1.379408293215364], "x4");
    like(m.value_of("p1").unwrap(), &[40.0], "p1");
    // the objective is calculated from the expression at the solution
    like(&[m.options.objfcnval], &[17.0140172891], "objective");
    assert_eq!((m.options.solvestatus, m.options.appstatus, m.options.appinfo), (1, 1, 0));
    assert!(m.warnings().is_empty(), "{:?}", m.warnings());
    // a second solve starts from the stored values
    h.m.solve(Disp::Off).unwrap();
    like(&[h.m.options.objfcnval], &[17.0140172891], "objective of the second solve");
}

#[test]
fn results_of_a_stand_in_solver() {
    let Some(python) = python() else {
        eprintln!("results_of_a_stand_in_solver: skipped, no python to run the stand-in solver");
        return;
    };
    // infeasible: an error, nothing stored
    let mut h = hs71_with_fake_solver(&python);
    h.m.solver_option("result", 200);
    let err = h.m.solve(Disp::Off).unwrap_err();
    assert!(matches!(err, GekkoError::Apm(_)));
    assert_eq!(err.to_string(), "@error: infeasible - Solver exit code: 200\nfake solver: result 200");
    assert_eq!((h.m.options.solvestatus, h.m.options.appstatus, h.m.options.appinfo), (0, 0, 200));
    assert_eq!(h.m[h.x[1]].value[0], 5.0);
    // a limit: a warning, the values are stored
    h.m.solver_options = vec!["result 400".to_string()];
    h.m.solve(Disp::Off).unwrap();
    assert_eq!(h.m.warnings(), ["WARNING: limit - Solver exit code: 400\nfake solver: result 400"]);
    assert_eq!((h.m.options.solvestatus, h.m.options.appstatus, h.m.options.appinfo), (1, 1, 400));
    like(&h.m[h.x[1]].value, &[4.742999643576966], "x2");
    // no solution file
    h.m.solver_options = vec!["nosol 1".to_string()];
    let err = h.m.solve(Disp::Off).unwrap_err().to_string();
    assert!(err.starts_with("@error: Solver `"), "{err}");
    assert!(err.contains("did not write the solution file hs71.sol (exit code 3)"), "{err}");
    assert!(err.ends_with("fake solver: no solution file"), "{err}");
    assert_eq!(h.m.options.appstatus, 0);
    // a solution file with too few values
    h.m.solver_options = vec!["short 1".to_string()];
    let err = h.m.solve(Disp::Off).unwrap_err();
    assert!(matches!(err, GekkoError::Parse(_)));
    assert_eq!(err.to_string(), "The solution file hs71.sol has 3 values for 4 variables.");
}

/// The mapping of the variables of the file to those of the model, for a
/// model whose variables are not in the order of their declaration.
#[test]
fn a_stand_in_solver_and_the_order_of_the_variables() {
    let Some(python) = python() else {
        eprintln!("a_stand_in_solver_and_the_order_of_the_variables: skipped, no python");
        return;
    };
    let mut m = nl_features();
    m.remove_files_on_drop(true);
    m.options.solver_extension = SolverExtension::Nl;
    m.extension.launcher = vec![python];
    m.extension.solver = Some(fake("fake_solver.py"));
    std::fs::write(m.path().join("fake_values.txt"), "x 0.25\ny 3\np1 1.75\nv4 0.25\ni0 2.25\n").unwrap();
    m.solve(Disp::Off).unwrap();
    assert_eq!(std::fs::read_to_string(m.path().join("feat.col")).unwrap(), "y\nx\ni0\nv4\np1\nv3\n");
    for (name, want) in [("x", 0.25), ("y", 3.0), ("p1", 1.75), ("p2", 1.5), ("v3", 7.0), ("v4", 0.25), ("i0", 2.25)] {
        assert_eq!(m.value_of(name).unwrap(), [want], "{name}");
    }
    // (y - v4)^2 + p1
    assert_eq!(m.options.objfcnval, 2.75 * 2.75 + 1.75);
}

/// Run the stand-in solver on the model with the given values (lines
/// `name value`; the other variables keep their first guess) and return
/// what its own reader of the `.nl` file calculated at these values: for
/// each constraint its value less its bound, under the name of the
/// constraint followed by `=`, `<=` or `>=`, and the objective.
fn calculated_by_the_stand_in(m: &mut Gekko, python: &str, values: &str) -> Vec<(String, f64)> {
    m.remove_files_on_drop(true);
    m.options.solver_extension = SolverExtension::Nl;
    m.extension.launcher = vec![python.to_string()];
    m.extension.solver = Some(fake("fake_solver.py"));
    std::fs::write(m.path().join("fake_values.txt"), values).unwrap();
    m.solve(Disp::Off).unwrap();
    let text = std::fs::read_to_string(m.path().join("fake_eval.txt")).unwrap();
    text.lines()
        .map(|line| {
            let parts: Vec<&str> = line.split(' ').collect();
            let value: f64 = parts[1].parse().unwrap();
            let bound: f64 = parts.get(3).map_or(0.0, |b| b.parse().unwrap());
            let kind = match parts.get(2) {
                Some(&"4") => "=",
                Some(&"1") => "<=",
                Some(&"2") => ">=",
                _ => "",
            };
            (format!("{}{kind}", parts[0]), value - bound)
        })
        .collect()
}

fn assert_calculated(got: &[(String, f64)], want: &[(&str, f64)], model: &str) {
    assert_eq!(got.len(), want.len(), "{model}: {got:?}");
    for (name, value) in want {
        let found = got.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("{model}: no {name} in {got:?}"));
        assert!((found.1 - value).abs() <= 1e-12 * (1.0 + value.abs()), "{model} {name}: file gives {}, model {value}", found.1);
    }
}

/// The `.nl` files say what the models say. The stand-in solver reads the
/// whole file with its own reader (written in Python from the description
/// of the format) and calculates every constraint and the objective at
/// given values; here the same numbers are calculated from the equations
/// of the model as they are written in this file.
#[test]
fn nl_files_read_by_another_reader_give_the_values_of_the_model() {
    let Some(python) = python() else {
        eprintln!("nl_files_read_by_another_reader_give_the_values_of_the_model: skipped, no python");
        return;
    };
    let sig = |v: f64| 1.0 / (1.0 + (-v).exp());

    // hs71 at (1.5, 2, 3, 4)
    let mut h = models::hs71();
    let got = calculated_by_the_stand_in(&mut h.m, &python, "v1 1.5\nv2 2\nv3 3\nv4 4\n");
    assert_calculated(
        &got,
        &[("constraint1>=", 36.0 - 25.0), ("constraint2=", 2.25 + 4.0 + 9.0 + 16.0 - 40.0), ("objective", 1.5 * 4.0 * 6.5 + 3.0)],
        "hs71",
    );

    // the linear model at x = 1, y = 2.5, z = 4; maximize(x + 2y - 7) and minimize(0.5z) are one objective
    let mut m = nl_linear();
    let got = calculated_by_the_stand_in(&mut m, &python, "v3 4\n");
    assert_calculated(
        &got,
        &[
            ("constraint1<=", 3.0 + 2.0 * 2.5 - 12.0),
            ("constraint2=", 1.0 - 2.5 + 4.0 / 4.0 - (4.0 - 1.0)),
            ("constraint3>=", 2.0 * (1.0 + 4.0) - 6.0 + 2.5),
            ("objective", -(1.0 + 2.0 * 2.5 - 7.0) + 0.5 * 4.0),
        ],
        "lin",
    );

    // the integer model at its first guess with pick = 1
    let mut m = nl_mixed();
    let got = calculated_by_the_stand_in(&mut m, &python, "int_pick 1\n");
    let (n, b, y, k, w, t) = (2.0_f64, 1.0_f64, 2.5_f64, 1.0_f64, 1.5_f64, 3.0_f64);
    assert_calculated(
        &got,
        &[
            ("constraint1>=", n * y + t * t - 3.0),
            ("constraint2<=", y + 2.0 * k - (6.0 * b + 8.5)),
            ("constraint3=", n + k + b - 4.0),
            ("objective", -(y * t - w.exp() - 4.0 * b + k)),
        ],
        "mixed",
    );

    // functions, an intermediate, an FV that is calculated and the abs object
    let mut m = nl_features();
    let got = calculated_by_the_stand_in(&mut m, &python, "x 0.25\ny 3\np1 1.75\nv4 0.3\ni0 2.25\n");
    let (x, y, f, a, i) = (0.25_f64, 3.0_f64, 1.75_f64, 0.3_f64, 2.25_f64);
    assert_calculated(
        &got,
        &[
            ("constraint1=", i - (x * y + 1.5)),
            ("constraint2=", sig(x) + i.sqrt() - f),
            ("constraint3<=", x.asinh() - (2.0 * y).log10() / 3.0 - 7.0),
            ("constraint4=", a - x.abs()),
            ("objective", (y - a).powi(2) + f),
        ],
        "feat",
    );

    // every object, at values that are not a solution
    let mut o = objects();
    let got = calculated_by_the_stand_in(
        &mut o.m,
        &python,
        "x 0.7\ny 1.9\nv3 0.1\nv4 0.2\nv5 0.3\nv6 0.4\nv7 0.5\nv8 0.6\nv9 0.75\nv10 0.8\nv11 0.9\nv12 1.1\nv13 1.3\n",
    );
    let (x, y, p) = (0.7_f64, 1.9_f64, 1.5_f64);
    let (v3, v4, v5, v6, v7, v8, v9, v10, v11, v12, v13) = (0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.75, 0.8, 0.9, 1.1, 1.3);
    assert_calculated(
        &got,
        &[
            ("constraint1=", v6 - x * 2.0),
            ("constraint2=", v8 - x * y),
            ("constraint3=", v11 - (0.5 + 0.5 * v13)),
            ("constraint4=", v12 - ((1.0 - v11) * y + v11 * p)),
            ("constraint5=", v10 + v3 + v4 + v5 + v7 + v9 + v12),
            ("constraint6=", v3 - x.abs()),
            ("constraint7=", v4 - 1.0),
            ("constraint8=", v5 - x.max(y)),
            ("constraint9=", v7 - v6.min(p)),
            ("constraint10=", v9 - (x + y + p + v8)),
            // between the points (1, 3) and (2.5, 2)
            ("constraint11=", v10 - ((2.0 - 3.0) / (2.5 - 1.0) * (y - 1.0) + 3.0)),
            ("constraint12=", v13 - 1.0),
            ("objective", (x - 1.0).powi(2)),
        ],
        "objects",
    );
    // the other branches: x below zero, y below the first point and above the last
    let mut o = objects();
    let got = calculated_by_the_stand_in(&mut o.m, &python, "x -0.7\ny -1\nv4 0.2\nv10 0.8\nv5 0.3\n");
    let want = |name: &str| got.iter().find(|(n, _)| n == name).unwrap().1;
    assert!((want("constraint7=") - (0.2 + 1.0)).abs() < 1e-12);
    assert!((want("constraint8=") - (0.3 + 0.7)).abs() < 1e-12);
    assert!((want("constraint11=") - (0.8 - (2.0 * (-1.0 - 0.0) + 1.0))).abs() < 1e-12);
    let mut o = objects();
    let got = calculated_by_the_stand_in(&mut o.m, &python, "y 5.5\nv10 0.8\n");
    let want = |name: &str| got.iter().find(|(n, _)| n == name).unwrap().1;
    assert!((want("constraint11=") - (0.8 - ((6.0 - 2.0) / (4.0 - 2.5) * (5.5 - 2.5) + 2.0))).abs() < 1e-12);

    // what Python's converters leave out: the FV and the MV are variables, the connection is an equation
    let mut d = dropped();
    let got = calculated_by_the_stand_in(&mut d.m, &python, "p1 3.5\np2 4.25\nv2 2.5\n");
    assert_calculated(
        &got,
        &[("constraint1=", 2.0 + 2.5 + 7.0 - (3.5 * 4.25 + 5.0)), ("connection1=", 2.5 - 2.0), ("objective", 1.5 * 1.5)],
        "dropped",
    );
    assert_eq!(d.m[d.f].value[0], 3.5);

    // signs, relations in both directions, sigmoid; four objectives as one
    let mut m = signs();
    let got = calculated_by_the_stand_in(&mut m, &python, "x 0.75\ny 2.5\n");
    let (x, y) = (0.75_f64, 2.5_f64);
    assert_calculated(
        &got,
        &[
            ("constraint1>=", sig(-x) + sig(-2.5 * x) + sig(x) * sig(x) + sig(sig(y)) - (x + y)),
            ("constraint2=", x - 2.0 + 3.0 - y + x),
            ("constraint3=", -x - 2.0 * y - 1e-5),
            ("constraint4>=", x - y),
            ("constraint5<=", x - y),
            ("constraint6>=", 3.0 - x),
            ("constraint7>=", x),
            ("constraint8<=", 2.0 - x),
            ("constraint9=", x - y),
            ("constraint10=", 1.0 - y),
            ("objective", (x - 2.0 + 3.0 + y * y) + x + 5.0 + x),
        ],
        "signs",
    );

    // every function
    let mut m = Gekko::named("functions").with_solver(gekko::Solver::Ipopt);
    let x = m.var(Init::value(0.5).named("x"));
    let y = m.var(Init::value(2).named("y"));
    m.equation((x.sin() + y.cos() + x.tan() + x.asin() + x.acos() + x.atan()).eq(0));
    m.equation((x.sinh() + y.cosh() + x.tanh() + x.asinh() + y.acosh() + x.atanh()).eq(0));
    m.equation((x.exp() + y.log() + y.log10() + y.sqrt() + x.abs()).eq(0));
    m.equation((x.pow(2) + Expr::from(2).pow(y) + x.pow(-2) + x.pow(y) + 1 / x + 2.0 / y - x / y).le(1));
    m.equation((-x - (-y) + -(x + y)).ge((x * y).abs()));
    m.minimize((x * y).pow(2) / (1 + x) - 3 * y + 4);
    let got = calculated_by_the_stand_in(&mut m, &python, "x 0.4\ny 1.75\n");
    let (x, y) = (0.4_f64, 1.75_f64);
    assert_calculated(
        &got,
        &[
            ("constraint1=", x.sin() + y.cos() + x.tan() + x.asin() + x.acos() + x.atan()),
            ("constraint2=", x.sinh() + y.cosh() + x.tanh() + x.asinh() + y.acosh() + x.atanh()),
            ("constraint3=", x.exp() + y.ln() + y.log10() + y.sqrt() + x.abs()),
            ("constraint4<=", x * x + 2.0_f64.powf(y) + x.powi(-2) + x.powf(y) + 1.0 / x + 2.0 / y - x / y - 1.0),
            ("constraint5>=", -x + y - (x + y) - (x * y).abs()),
            ("objective", (x * y).powi(2) / (1.0 + x) - 3.0 * y + 4.0),
        ],
        "functions",
    );
}

#[test]
fn nl_file_is_written_with_its_name_files() {
    let mut m = nl_mixed();
    m.remove_files_on_drop(true);
    let path = m.path().join("out").join("problem.nl");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    m.generate_nl_file(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains('\r'));
    assert_eq!(text, fixture("ext_nl", "mixed.nl"));
    // the names in the order of the file: y, t, n, w, pick, k
    assert_eq!(std::fs::read_to_string(path.with_extension("col")).unwrap(), "v3\nint_v6\nint_v1\nv5\nint_pick\nint_v4\n");
    assert_eq!(std::fs::read_to_string(path.with_extension("row")).unwrap(), "constraint1\nconstraint2\nconstraint3\n");
}

#[test]
fn a_solver_that_is_not_found() {
    let mut m = linear();
    m.remove_files_on_drop(true);
    m.options.solver_extension = SolverExtension::Nl;
    m.extension.solver = Some("gekko_no_such_solver".to_string());
    let err = m.solve(Disp::Off).unwrap_err();
    assert!(matches!(err, GekkoError::Unsupported(_)), "{err:?}");
    assert_eq!(
        err.to_string(),
        "Solver `gekko_no_such_solver` not found. Install it and add its folder to PATH, or give the path of the program in m.extension."
    );
    // the file was written before the solver was looked for
    assert!(m.path().join(format!("{}.nl", m.name())).is_file());
    assert!(find_executable("gekko_no_such_solver").is_none());
}

#[test]
fn the_ampl_program_that_is_not_found() {
    let mut m = linear();
    m.remove_files_on_drop(true);
    m.options.solver_extension = SolverExtension::Ampl;
    m.extension.solver = Some("ipopt".to_string());
    m.extension.ampl = Some("gekko_no_such_ampl".to_string());
    let err = m.solve(Disp::Off).unwrap_err();
    assert!(matches!(err, GekkoError::Unsupported(_)), "{err:?}");
    assert_eq!(
        err.to_string(),
        "AMPL program `gekko_no_such_ampl` not found. Install it and add its folder to PATH, or give the path of the program in m.extension."
    );
    if find_executable("ampl").is_none() {
        // the same with the name `ampl`, which is looked for unless another is given
        m.extension.ampl = None;
        let err = m.solve(Disp::Off).unwrap_err();
        assert!(matches!(err, GekkoError::Unsupported(_)), "{err:?}");
        assert!(err.to_string().starts_with("AMPL program `ampl` not found."), "{err}");
    }
}

#[test]
fn solve_with_a_stand_in_for_ampl() {
    let Some(python) = python() else {
        eprintln!("solve_with_a_stand_in_for_ampl: skipped, no python to run the stand-in");
        return;
    };
    let mut h = models::hs71();
    let m = &mut h.m;
    m.remove_files_on_drop(true);
    m.options.solver_extension = SolverExtension::Ampl;
    m.extension.launcher = vec![python];
    m.extension.ampl = Some(fake("fake_ampl.py"));
    m.extension.solver = Some("ipopt".to_string());
    m.solver_options = vec!["max_iter 100".to_string(), "tol 1e-8".to_string()];
    std::fs::write(
        m.path().join("fake_values.txt"),
        "v1 1.0\nv2 4.742999643576966\nv3 3.8211499789790613\nv4 1.379408293215364\nobjective3 17.0140172891\n",
    )
    .unwrap();
    m.solve(Disp::Off).unwrap();
    // the model file is the one generate_ampl_file writes, and the script names the solver and its options
    assert_eq!(std::fs::read_to_string(m.path().join("hs71.mod")).unwrap(), fixture("ext_ampl", "hs71.mod"));
    let script = std::fs::read_to_string(m.path().join("hs71.run")).unwrap();
    assert_eq!(
        script,
        "model 'hs71.mod';\n\
         option solver 'ipopt';\n\
         option ipopt_options 'max_iter=100 tol=1e-8 ';\n\
         solve;\n\
         printf \"solve_result %s\\n\", solve_result > 'hs71.ampl.out';\n\
         printf \"solve_result_num %d\\n\", solve_result_num > 'hs71.ampl.out';\n\
         printf \"p1 %.17g\\n\", p1 > 'hs71.ampl.out';\n\
         printf \"v1 %.17g\\n\", v1 > 'hs71.ampl.out';\n\
         printf \"v2 %.17g\\n\", v2 > 'hs71.ampl.out';\n\
         printf \"v3 %.17g\\n\", v3 > 'hs71.ampl.out';\n\
         printf \"v4 %.17g\\n\", v4 > 'hs71.ampl.out';\n\
         printf \"objective3 %.17g\\n\", objective3 > 'hs71.ampl.out';\n\
         close 'hs71.ampl.out';\n"
    );
    assert_eq!(m.output(), "fake ampl: solver ipopt, 2 options\n");
    assert_eq!(std::fs::read_to_string(m.path().join("output.txt")).unwrap(), m.output());
    like(&m[h.x[1]].value, &[4.742999643576966], "x2");
    like(&m[h.x[3]].value, &[1.379408293215364], "x4");
    like(m.value_of("p1").unwrap(), &[40.0], "p1");
    assert_eq!(m.options.objfcnval, 17.0140172891);
    assert_eq!((m.options.solvestatus, m.options.appstatus, m.options.appinfo), (1, 1, 0));

    // the results of AMPL, as Python's table treats them
    m.solver_options = vec!["result infeasible".to_string()];
    let err = m.solve(Disp::Off).unwrap_err();
    assert!(matches!(err, GekkoError::Apm(_)));
    assert_eq!(err.to_string(), "@error: infeasible - Solver exit code: 200");
    assert_eq!((m.options.solvestatus, m.options.appstatus, m.options.appinfo), (0, 0, 200));
    m.solver_options = vec!["result limit".to_string()];
    m.solve(Disp::Off).unwrap();
    assert_eq!(m.warnings(), ["WARNING: limit - Solver exit code: 400"]);
    m.solver_options = vec!["result nonsense".to_string()];
    assert_eq!(m.solve(Disp::Off).unwrap_err().to_string(), "@error: nonsense - Solver exit code: 999");
    // AMPL stops at a statement it cannot read
    m.solver_options = vec!["stop 1".to_string()];
    let err = m.solve(Disp::Off).unwrap_err().to_string();
    assert!(err.starts_with("Couldn't convert the GEKKO model into an equivalent AMPLPY model."), "{err}");
    assert!(err.ends_with("fake ampl: syntax error"), "{err}");
    // a value that AMPL did not print
    m.solver_options = vec!["missing v3".to_string()];
    let err = m.solve(Disp::Off).unwrap_err();
    assert!(matches!(err, GekkoError::Parse(_)));
    assert_eq!(err.to_string(), "v3 not found in the solution of the solver extension");
}

/// A model that was made for a remote solve is solved here, with the
/// message Python prints.
#[test]
fn a_remote_model_is_solved_locally() {
    let Some(python) = python() else {
        eprintln!("a_remote_model_is_solved_locally: skipped, no python to run the stand-in solver");
        return;
    };
    let mut m = Gekko::builder().remote(true).name("away").build().unwrap();
    m.remove_files_on_drop(true);
    let x = m.var(Init::value(2).lb(0));
    m.minimize(x.pow(2));
    m.options.solver_extension = SolverExtension::Nl;
    m.extension.launcher = vec![python];
    m.extension.solver = Some(fake("fake_solver.py"));
    m.solve(Disp::Off).unwrap();
    assert_eq!(m.warnings(), ["WARNING: Remote solve not supported by solver extension; defaulted to local solve."]);
    assert!(!m.is_remote());
    assert_eq!(m.options.objfcnval, 4.0);
}

/// A converter can be used by itself, as Python's `solve_with_converter`.
#[test]
fn a_converter_used_directly() {
    let mut m = integer();
    m.remove_files_on_drop(true);
    let mut ampl = AmplConverter::new();
    ampl.convert(&m).unwrap();
    assert_eq!(ampl.text(), fixture("ext_ampl", "integer.mod"));
    assert_eq!(ampl.statements().len(), 8);
    let mut nl = NlConverter::new();
    nl.convert(&m).unwrap();
    // nonlinear in a constraint: the integer and the continuous one; then the binary one
    assert_eq!(nl.variable_names(), ["v3", "int_v1", "int_pick"]);
    assert!(nl.nl_text("integer").contains(" 1 0 0 1 0\t# discrete variables"));
    m.extension.solver = Some("gekko_no_such_solver".to_string());
    assert!(matches!(solve_with_converter(&mut m, &mut nl, false), Err(GekkoError::Unsupported(_))));
}

/// The first solver on `PATH`, to solve for real. None is installed where
/// this crate was written, so this test was skipped there.
fn installed_solver(names: &[&str]) -> Option<String> {
    names.iter().find(|name| find_executable(name).is_some()).map(|name| name.to_string())
}

#[test]
fn hs71_with_an_installed_solver() {
    let Some(solver) = installed_solver(&["ipopt", "bonmin", "couenne", "scip", "conopt", "knitro", "snopt"]) else {
        eprintln!("hs71_with_an_installed_solver: skipped, no AMPL-interface solver on PATH");
        return;
    };
    let mut h = models::hs71();
    h.m.remove_files_on_drop(true);
    h.m.options.solver_extension = SolverExtension::Nl;
    h.m.extension.solver = Some(solver.clone());
    h.m.solve(Disp::Off).unwrap_or_else(|err| panic!("{solver}: {err}"));
    let tol = |got: f64, want: f64, what: &str| {
        assert!((got - want).abs() <= 1e-4 * (1.0 + want.abs()), "{solver} {what}: got {got}, expected {want}");
    };
    tol(h.m[h.x[0]].value[0], 1.0, "x1");
    tol(h.m[h.x[1]].value[0], 4.742999643576966, "x2");
    tol(h.m[h.x[2]].value[0], 3.8211499789790613, "x3");
    tol(h.m[h.x[3]].value[0], 1.379408293215364, "x4");
    tol(h.m.options.objfcnval, 17.0140172891, "objective");
    assert_eq!(h.m.options.appstatus, 1);
}

#[test]
fn integer_model_with_an_installed_solver() {
    let Some(solver) = installed_solver(&["bonmin", "couenne", "scip", "cbc", "highs"]) else {
        eprintln!("integer_model_with_an_installed_solver: skipped, no integer AMPL-interface solver on PATH");
        return;
    };
    // maximize 3x + 2y, x + y <= 4.5, x <= 2.5, integer: x = 2, y = 2
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x = m.var(Init::value(0).lb(0).ub(10).integer());
    let y = m.var(Init::value(0).lb(0).ub(10).integer());
    m.equation((x + y).le(4.5));
    m.equation(x.le(2.5));
    m.maximize(3 * x + 2 * y);
    m.options.solver_extension = SolverExtension::Nl;
    m.extension.solver = Some(solver.clone());
    m.solve(Disp::Off).unwrap_or_else(|err| panic!("{solver}: {err}"));
    like(&m[x].value, &[2.0], "x");
    like(&m[y].value, &[2.0], "y");
    like(&[m.options.objfcnval], &[-10.0], "objective");
}

#[test]
fn hs71_with_ampl_installed() {
    let solver = installed_solver(&["ipopt", "bonmin", "couenne", "conopt", "knitro", "snopt", "minos"]);
    let (Some(_), Some(solver)) = (find_executable("ampl"), solver) else {
        eprintln!("hs71_with_ampl_installed: skipped, no ampl program with a solver on PATH");
        return;
    };
    let mut h = models::hs71();
    h.m.remove_files_on_drop(true);
    h.m.options.solver_extension = SolverExtension::Ampl;
    h.m.extension.solver = Some(solver.clone());
    h.m.solve(Disp::Off).unwrap_or_else(|err| panic!("{solver}: {err}"));
    assert!((h.m[h.x[1]].value[0] - 4.742999643576966).abs() < 1e-3, "{solver}");
    assert!((h.m.options.objfcnval - 17.0140172891).abs() < 1e-3, "{solver}");
}

#[test]
fn a_program_is_found_by_path() {
    let dir = fixture_dir("ext_fake");
    // a file that exists is found by its path, whatever its ending
    let script: PathBuf = dir.join("fake_solver.py");
    assert_eq!(find_executable(&script.display().to_string()), Some(std::path::absolute(&script).unwrap()));
    assert!(find_executable(&dir.join("no_such_program").display().to_string()).is_none());
}
