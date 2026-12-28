//! `gekko::ml`: every case of tools/freeze_ml.py is built again from the
//! JSON in its `case.json`. The files given to APMonitor are compared with
//! the files Python's `ML.py` gave it for the same numbers, then the model
//! is solved and every value is compared with Python's and with the value
//! NumPy computed for the trained model.
//!
//! scikit-learn is not installed where the fixtures were frozen: the
//! Python side is the real `gekko/ML.py` given stand-in objects that carry
//! the attributes it reads.

mod common;

use common::{apm_available, assert_all_values_match, assert_folder_matches, fixture, fixture_dir, like};
use gekko::json::Json;
use gekko::ml::{
    invert, invert_lower, Bootstrap, Conformist, Delta, DeltaArgs, DenseLayer, GekkoDecisionTree, GekkoGpr,
    GekkoGradientBooster, GekkoLinearRegression, GekkoLinearTree, GekkoNnSklearn, GekkoNnTf, GekkoRandomForest,
    GekkoScaledModel, GekkoSvr, Kernel, LinearTreeNode, MlModel, Prediction, Predictor, Scaler, TreeData,
};
use gekko::prelude::*;

/// Cases where Python GEKKO does not predict what the trained model
/// predicts (suspected defects of `ML.py`, kept so that both give the same
/// model): the three kernels that `Gekko_GPR_Kernel.build` flattens into
/// other kernels, and scikit-learn's `logistic` activation.
const PYTHON_DIFFERS_FROM_MODEL: [&str; 4] =
    ["ml_gpr_sum_times", "ml_gpr_times_sum", "ml_gpr_times_product", "ml_nn_sk_logistic"];

fn case(name: &str) -> Json {
    Json::parse(&fixture(name, "case.json")).unwrap()
}

/// Build the model of a case in `m` as tools/freeze_ml.py builds it and
/// return the outputs in the order of the frozen `y` variables.
fn build(m: &mut Gekko, case: &Json) -> Vec<Var> {
    let model = MlModel::from_json(case.get("model").unwrap()).unwrap();
    let inputs = case.get("inputs").unwrap().as_f64_vec().unwrap();
    let x: Vec<Expr> = inputs.iter().map(|v| m.param(Init::value(*v)).into()).collect();
    let args = case.get("args").unwrap();
    let outs: Vec<Expr> = match case.get("call").unwrap().as_str().unwrap() {
        "predict" => model.predict_dyn(m, &x).unwrap().into_vec(),
        "std" => {
            let (pred, std) = model.predict_std_dyn(m, &x).unwrap();
            let mut outs = pred.into_vec();
            outs.extend(std.into_vec());
            outs
        }
        "proba" => match &model {
            MlModel::DecisionTree(tree) => {
                let (pred, proba) = tree.predict_proba(m, &x).unwrap();
                vec![pred.into(), proba.into()]
            }
            other => panic!("proba of {}", other.type_name()),
        },
        "conds" => {
            let (pred, conds) = match &model {
                MlModel::DecisionTree(tree) => tree.predict_conds(m, &x).unwrap(),
                MlModel::LinearTree(tree) => tree.predict_conds(m, &x).unwrap(),
                other => panic!("conds of {}", other.type_name()),
            };
            let mut outs: Vec<Expr> = vec![pred.into()];
            outs.extend(conds.into_iter().map(Expr::from));
            outs
        }
        "delta" => match &model {
            MlModel::Delta(delta) => {
                let pi = args.get("PI").unwrap().as_f64().unwrap();
                let delta_args = DeltaArgs {
                    conf: args.get("conf").unwrap().as_f64().unwrap(),
                    pi: Num::Int(pi as i64),
                    // the value the Python run used (no SciPy there: see tools/freeze_ml.py)
                    t: Some(args.get("t").unwrap().as_f64().unwrap()),
                };
                // the value computed here is the same to the digits that matter
                let own = delta.t_value(delta_args.conf).unwrap();
                assert!((own - delta_args.t.unwrap()).abs() < 1e-7, "t computed {own}, Python used {:?}", delta_args.t);
                let (pred, u) = delta.predict_std(m, &x, delta_args).unwrap();
                vec![pred.into(), u.into()]
            }
            other => panic!("delta of {}", other.type_name()),
        },
        other => panic!("unknown call {other}"),
    };
    assert_eq!(outs.len(), case.get("outputs").unwrap().as_f64().unwrap() as usize, "number of outputs");
    let ys: Vec<Var> = outs.iter().map(|_| m.var(())).collect();
    for (y, o) in ys.iter().zip(&outs) {
        m.equation(y.eq(o));
    }
    ys
}

/// One frozen case: same files, same solution.
fn replay(name: &str) {
    let case = case(name);
    let mut m = Gekko::named(name).with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let ys = build(&mut m, &case);
    let names: Vec<String> = ys.iter().map(|y| m.name_in_model(*y).unwrap().to_string()).collect();
    let python_names: Vec<String> =
        case.get("output_names").unwrap().as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    assert_eq!(names, python_names, "{name}: names of the output variables");
    m.write_files().unwrap();
    assert_folder_matches(&m, name);
    if !apm_available() {
        eprintln!("{name}: files compared, not solved (no apm executable)");
        return;
    }
    m.solve(Disp::Off).unwrap();
    assert_all_values_match(&m, name);
    // against the trained model itself, as NumPy evaluates it
    let numpy = case.get("numpy").unwrap().as_f64_vec().unwrap();
    let got: Vec<f64> = ys.iter().map(|y| m[*y].value[0]).collect();
    if PYTHON_DIFFERS_FROM_MODEL.contains(&name) {
        let worst = got.iter().zip(&numpy).map(|(g, w)| (g - w).abs()).fold(0.0, f64::max);
        assert!(worst > 1e-2, "{name}: expected the difference Python has from the trained model, got {worst}");
    } else {
        like(&got, &numpy, &format!("{name} against NumPy"));
    }
}

macro_rules! cases {
    ($($name:ident),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                replay(concat!("ml_", stringify!($name)));
            }
        )*

        const CASES: &[&str] = &[$(concat!("ml_", stringify!($name))),*];
    };
}

cases! {
    gpr_rbf, gpr_rbf_std, gpr_rbf_aniso, gpr_matern_iso, gpr_matern_aniso, gpr_const_rbf_white, gpr_rq_ess_dot,
    gpr_exponentiation, gpr_exponentiation_nested, gpr_int, gpr_sum_times, gpr_times_sum, gpr_times_product,
    svr_rbf, svr_rbf_std, svr_poly, svr_linear, svr_sigmoid,
    nn_sk_tanh, nn_sk_relu, nn_sk_identity_two_outputs, nn_sk_logistic, nn_sk_no_hidden, nn_sk_float32,
    nn_sk_sum_long_text, nn_sk_sum_over_limit, nn_sk_sum_many_terms,
    nn_tf_relu, nn_tf_sigmoid, nn_tf_tanh, nn_tf_softsign, nn_tf_exponential, nn_tf_softplus, nn_tf_elu, nn_tf_selu,
    nn_tf_linear,
    linear_regression, linear_regression_std,
    tree_if2, tree_if2_proba, tree_if2_conds, tree_if3, tree_if3_proba,
    forest_if2, forest_if3, booster_if2, booster_if3,
    linear_tree_if2, linear_tree_if2_conds, linear_tree_if3,
    scaled_standard_gpr_std, scaled_minmax_gpr, scaled_minmax_gpr_std, scaled_nn_two_outputs, scaled_x_only_svr,
    scaled_y_only_svr_std, scaled_none_svr_std, scaled_tree_std,
    delta, delta_confidence, delta_prediction,
    bootstrap, bootstrap_std, conformist, conformist_std,
}

#[test]
fn every_frozen_case_has_a_test() {
    let root = fixture_dir("");
    let mut found: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with("ml_"))
        .collect();
    found.sort();
    let mut listed: Vec<String> = CASES.iter().map(|name| name.to_string()).collect();
    listed.sort();
    assert_eq!(found, listed);
}

#[test]
fn every_json_type_is_frozen_at_least_once() {
    fn types(json: &Json, out: &mut Vec<String>) {
        match json {
            Json::Object(_) => {
                if json.get("format").and_then(Json::as_str) == Some("gekko-ml") {
                    out.push(json.get("type").unwrap().as_str().unwrap().to_string());
                }
                for (_, value) in json.members() {
                    types(value, out);
                }
            }
            Json::Array(items) => items.iter().for_each(|item| types(item, out)),
            _ => {}
        }
    }
    let mut seen = Vec::new();
    for name in CASES {
        types(case(name).get("model").unwrap(), &mut seen);
    }
    for kind in [
        "gpr", "svr", "nn_sklearn", "nn_tf", "scaled", "linear_regression", "decision_tree", "random_forest",
        "gradient_booster", "linear_tree", "delta", "bootstrap", "conformist",
    ] {
        assert!(seen.iter().any(|s| s == kind), "no frozen case for {kind}");
    }
}

// ------------------------------------------------- without Python's fixtures

fn f(v: f64) -> Num {
    Num::Float(v)
}

fn row(values: &[f64]) -> Vec<Num> {
    values.iter().map(|v| f(*v)).collect()
}

fn rows(values: &[&[f64]]) -> Vec<Vec<Num>> {
    values.iter().map(|r| row(r)).collect()
}

fn text_of(m: &mut Gekko, item: impl Into<Expr>) -> String {
    let expr: Expr = item.into();
    m.text(&expr)
}

fn inputs(m: &mut Gekko, values: &[f64]) -> Vec<Expr> {
    values.iter().map(|v| m.param(Init::value(*v)).into()).collect()
}

fn new_model() -> Gekko {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m
}

#[test]
fn the_structs_build_what_the_json_builds() {
    // the same SVR from JSON text and from the struct
    let text = r#"{"format": "gekko-ml", "version": 1, "type": "svr", "kernel": "rbf",
        "dual_coef": [0.5, -1.25], "intercept": 0.3, "gamma": 0.7,
        "support_vectors": [[0.1, 0.2], [0.9, 0.4]], "degree": 3, "coef0": 0.0, "epsilon": 0.1}"#;
    let from_json = GekkoSvr::from_json_str(text).unwrap();
    let by_hand = GekkoSvr {
        kernel: gekko::ml::SvrKernel::Rbf,
        dual_coef: row(&[0.5, -1.25]),
        intercept: f(0.3),
        gamma: f(0.7),
        support_vectors: rows(&[&[0.1, 0.2], &[0.9, 0.4]]),
        degree: Num::Int(3),
        coef0: f(0.0),
        epsilon: f(0.1),
    };
    let mut written = Vec::new();
    for svr in [&from_json, &by_hand] {
        let mut m = Gekko::named("ml_same").with_solver(gekko::Solver::Ipopt);
        m.remove_files_on_drop(true);
        let x = inputs(&mut m, &[0.4, 0.6]);
        let (y, eps) = svr.predict_std(&mut m, &x).unwrap();
        m.obj(y + eps);
        m.write_files().unwrap();
        written.push(common::written(&m, "ml_same.apm"));
    }
    assert_eq!(written[0], written[1]);
    assert!(written[0].contains("i0=((0.5)*(exp(((-0.7)*(((((p1-0.1))^(2))+(((p2-0.2))^(2))))))))\n"), "{}", written[0]);
    assert!(written[0].contains("i2=((i0+i1)+0.3)"));
    assert!(written[0].contains("i3=0.1"));
}

#[test]
fn integers_stay_integers() {
    let mut m = new_model();
    let x = inputs(&mut m, &[0.5]);
    let json = r#"{"type": "linear_regression", "coef": [2], "intercept": 1}"#;
    let y = GekkoLinearRegression::from_json_str(json).unwrap().predict(&mut m, &x).unwrap();
    assert_eq!(m[y].equation(), "(((p1)*(2))+1)");
    let json = r#"{"type": "linear_regression", "coef": [2.0], "intercept": 1.0}"#;
    let y = GekkoLinearRegression::from_json_str(json).unwrap().predict(&mut m, &x).unwrap();
    assert_eq!(m[y].equation(), "(((p1)*(2.0))+1.0)");
    let y = GekkoLinearRegression::new(vec![Num::Int(3)], 0.5).predict(&mut m, &x).unwrap();
    assert_eq!(m[y].equation(), "(((p1)*(3))+0.5)");
}

#[test]
fn a_gpr_without_l_inv_inverts_the_cholesky_factor() {
    // the frozen case holds both l and l_inv: the inverse computed here from
    // l is NumPy's inverse to rounding
    let case = case("ml_gpr_rbf_std");
    let model = case.get("model").unwrap();
    let full = GekkoGpr::from_json(model).unwrap();
    let without: Vec<(String, Json)> =
        model.members().iter().filter(|(key, _)| key.as_str() != "l_inv").map(|(k, v)| (k.to_string(), v.clone())).collect();
    let own = GekkoGpr::from_json(&Json::Object(without)).unwrap();
    assert_eq!(own.l_inv.len(), full.l_inv.len());
    let mut largest: f64 = 0.0;
    for (a, b) in own.l_inv.iter().zip(&full.l_inv) {
        for (x, y) in a.iter().zip(b) {
            largest = largest.max((x.as_f64() - y.as_f64()).abs() / y.as_f64().abs().max(1.0));
        }
    }
    assert!(largest < 1e-9, "relative difference {largest}");
    // and neither is needed for the mean
    let none: Vec<(String, Json)> = model
        .members()
        .iter()
        .filter(|(key, _)| key.as_str() != "l_inv" && key.as_str() != "l")
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    let mean_only = GekkoGpr::from_json(&Json::Object(none)).unwrap();
    let mut m = new_model();
    let x = inputs(&mut m, &case.get("inputs").unwrap().as_f64_vec().unwrap());
    mean_only.predict(&mut m, &x).unwrap();
    let err = mean_only.predict_std(&mut m, &x).unwrap_err();
    assert!(err.to_string().contains("needs l_inv"), "{err}");
}

fn model_with_two_inputs() -> (Gekko, Vec<Expr>) {
    let mut m = new_model();
    let x = inputs(&mut m, &[0.3, 0.6]);
    (m, x)
}

#[test]
fn delta_computes_its_matrix_and_students_t() {
    let case = case("ml_delta_prediction");
    let model = case.get("model").unwrap();
    let frozen = Delta::from_json(model).unwrap();
    let without: Vec<(String, Json)> =
        model.members().iter().filter(|(key, _)| key.as_str() != "g").map(|(k, v)| (k.to_string(), v.clone())).collect();
    let own = Delta::from_json(&Json::Object(without)).unwrap();
    assert!(own.g.is_none());
    let (g, numpy) = (own.covariance().unwrap(), frozen.covariance().unwrap());
    for (a, b) in g.iter().zip(&numpy) {
        for (x, y) in a.iter().zip(b) {
            assert!((x.as_f64() - y.as_f64()).abs() < 1e-13, "{x:?} {y:?}");
        }
    }
    // 7 points and 2 features: 5 degrees of freedom
    // (published tables: 2.571 and 2.015)
    assert!((own.t_value(0.95).unwrap() - 2.570582).abs() < 1e-6);
    assert!((own.t_value(0.9).unwrap() - 2.015048).abs() < 1e-6);
    // without a given t the model is built with the computed one
    let (mut m, x) = model_with_two_inputs();
    let (_, u) = own.predict_std(&mut m, &x, DeltaArgs { conf: 0.95, pi: Num::Int(1), t: None }).unwrap();
    let text = m[u].equation().to_string();
    assert!(text.starts_with("((0.89970364"), "{text}");
    assert!(text.contains("*(sqrt((1+"), "{text}");
    assert_eq!(DeltaArgs::default(), DeltaArgs { conf: 0.9, pi: Num::Int(0), t: None });
}

#[test]
fn matrices_are_inverted() {
    let l = [vec![2.0, 0.0], vec![1.0, 4.0]];
    assert_eq!(invert_lower(&l).unwrap(), vec![vec![0.5, 0.0], vec![-0.125, 0.25]]);
    let inv = invert(&[vec![4.0, 7.0], vec![2.0, 6.0]]).unwrap();
    for (got, want) in inv.concat().iter().zip([0.6, -0.7, -0.2, 0.4]) {
        assert!((got - want).abs() < 1e-15);
    }
    assert_eq!(invert(&[vec![1.0, 2.0], vec![2.0, 4.0]]).unwrap_err().to_string(), "Singular matrix");
}

#[test]
fn kernels_write_the_text_of_python() {
    let mut m = Gekko::named("ml_kernel_text").with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x = inputs(&mut m, &[0.3, 0.6]);
    let train = rows(&[&[0.25, 0.5]]);
    let gpr = |kernel: Kernel| GekkoGpr::new(kernel, train.clone(), row(&[2.0]), Vec::new());
    // one length scale: divided once
    let before = m.warnings().len();
    gpr(Kernel::rbf(0.5)).predict(&mut m, &x).unwrap();
    assert_eq!(m.warnings().len(), before);
    m.write_files().unwrap();
    let apm = common::written(&m, "ml_kernel_text.apm");
    assert!(apm.contains("i0=exp((((-((((p1-0.25))^(2))+(((p2-0.5))^(2)))))/(0.5)))"), "{apm}");
    assert!(apm.contains("i1=((((0+((2.0)*(i0))))*(1.0))+0.0)"), "{apm}");
    assert!(apm.contains("i2=i1"), "{apm}");

    // a product of a sum is not the kernel that was trained: warned once per predict
    let wrong = (Kernel::constant(2.0) + Kernel::rbf(1.0)) * Kernel::white(0.5);
    assert!(!wrong.is_flattened_exactly());
    gpr(wrong.clone()).predict(&mut m, &x).unwrap();
    assert_eq!(m.warnings().len(), before + 1);
    assert!(m.warnings()[before].contains("flattens this kernel"));
    assert_eq!(format!("{wrong}"), "Term 1\n  Constant [2.0]\n+\nTerm 2\n  RBF [1.0]\n*\n  White [0.5]\n");

    // kernels this module does not have
    let err = gpr(Kernel::matern(1.0, 3.5)).predict(&mut m, &x).unwrap_err();
    assert_eq!(err.to_string(), "only matern 1/2, 3/2, and 5/2 is supported. please use a different kernel.");
    let err = Kernel::from_json(&Json::parse(r#"{"type": "pairwise"}"#).unwrap()).unwrap_err();
    assert!(err.to_string().contains("kernel \"pairwise\" is not supported"), "{err}");
    // one length scale per input is needed
    let err = gpr(Kernel::Rbf { length_scale: row(&[1.0, 2.0, 3.0]) }).predict(&mut m, &x).unwrap_err();
    assert!(err.to_string().contains("3 length scales for 2 inputs"), "{err}");
}

#[test]
fn kernels_evaluate_to_their_formulas() {
    if !apm_available() {
        eprintln!("kernels: not solved (no apm executable)");
        return;
    }
    // each kernel against its formula, computed here
    let (x, t) = ([0.3, 0.6], [0.25, 0.1]);
    let d2: f64 = x.iter().zip(&t).map(|(a, b)| (a - b) * (a - b)).sum();
    let d = d2.sqrt();
    let dot: f64 = x.iter().zip(&t).map(|(a, b)| a * b).sum();
    let s3 = 3f64.sqrt();
    let s5 = 5f64.sqrt();
    let scaled = |l: [f64; 2]| -> f64 { x.iter().zip(&t).zip(&l).map(|((a, b), l)| ((a - b) / l).powi(2)).sum::<f64>() };
    let aniso = [0.8, 1.6];
    let ra = scaled(aniso).sqrt();
    let cases: Vec<(Kernel, f64)> = vec![
        (Kernel::rbf(0.7), (-d2 / (2.0 * 0.49)).exp()),
        (Kernel::Rbf { length_scale: row(&aniso) }, (-scaled(aniso) / 2.0).exp()),
        (Kernel::matern(0.7, 0.5), (-d / 0.7).exp()),
        (Kernel::matern(0.7, 1.5), (1.0 + s3 * d / 0.7) * (-s3 * d / 0.7).exp()),
        (Kernel::matern(0.7, 2.5), (1.0 + s5 * d / 0.7 + 5.0 * d2 / (3.0 * 0.49)) * (-s5 * d / 0.7).exp()),
        (Kernel::Matern { length_scale: row(&aniso), nu: f(0.5) }, (-ra).exp()),
        (Kernel::Matern { length_scale: row(&aniso), nu: f(1.5) }, (1.0 + s3 * ra) * (-s3 * ra).exp()),
        (
            Kernel::Matern { length_scale: row(&aniso), nu: f(2.5) },
            (1.0 + s5 * ra + 5.0 * ra * ra / 3.0) * (-s5 * ra).exp(),
        ),
        (Kernel::constant(1.7), 1.7),
        (Kernel::white(0.4), 0.0),
        (Kernel::rational_quadratic(0.9, 1.3), (1.0 + d2 / (2.0 * 1.3 * 0.81)).powf(-1.3)),
        (
            Kernel::exp_sine_squared(0.9, 2.5),
            (-2.0 * (std::f64::consts::PI * d / 2.5).sin().powi(2) / 0.81).exp(),
        ),
        (Kernel::dot_product(0.6), 0.36 + dot),
        (Kernel::constant(1.7) * Kernel::rbf(0.7) + Kernel::white(0.4), 1.7 * (-d2 / 0.98).exp()),
        ((Kernel::rbf(0.7) + Kernel::constant(0.5)).pow(2), ((-d2 / 0.98).exp() + 0.5).powi(2)),
        (
            Kernel::dot_product(0.6) * (Kernel::rbf(0.7) + Kernel::constant(0.5)).pow(3),
            (0.36 + dot) * ((-d2 / 0.98).exp() + 0.5).powi(3),
        ),
    ];
    let mut m = new_model();
    let xs = inputs(&mut m, &x);
    let mut outputs = Vec::new();
    for (kernel, want) in &cases {
        assert!(kernel.is_flattened_exactly());
        // alpha 1, not normalized: the prediction is the kernel value
        let gpr = GekkoGpr::new(kernel.clone(), rows(&[&t]), row(&[1.0]), Vec::new());
        let prediction = gpr.predict(&mut m, &xs).unwrap();
        let y = m.var(());
        m.equation(y.eq(prediction));
        outputs.push((y, *want, format!("{kernel}")));
    }
    m.solve(Disp::Off).unwrap();
    for (y, want, kernel) in outputs {
        let got = m[y].value[0];
        assert!((got - want).abs() < 1e-9, "{kernel}: got {got}, formula {want}");
    }
}

#[test]
fn a_gpr_standard_deviation_is_that_of_the_formulas() {
    if !apm_available() {
        eprintln!("gpr std: not solved (no apm executable)");
        return;
    }
    // two training points, a kernel c*rbf + white, normalized outputs
    let train = [[0.0, 0.0], [1.0, 0.5]];
    let (c, l, noise) = (1.5_f64, 0.8_f64, 0.05_f64);
    let k = |a: &[f64; 2], b: &[f64; 2]| c * (-((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)) / (2.0 * l * l)).exp();
    let (k00, k01, k11) = (k(&train[0], &train[0]) + noise, k(&train[0], &train[1]), k(&train[1], &train[1]) + noise);
    // Cholesky factor of the 2 by 2 kernel matrix
    let l00 = k00.sqrt();
    let l10 = k01 / l00;
    let l11 = (k11 - l10 * l10).sqrt();
    let chol = rows(&[&[l00, 0.0], &[l10, l11]]);
    let y = [0.4, -0.3];
    // alpha = K^-1 y
    let det = k00 * k11 - k01 * k01;
    let alpha = [(k11 * y[0] - k01 * y[1]) / det, (k00 * y[1] - k01 * y[0]) / det];
    let (ystd, ymean) = (2.0, 0.25);
    let gpr = GekkoGpr {
        alpha: row(&alpha),
        x_train: rows(&[&train[0], &train[1]]),
        l_inv: GekkoGpr::invert_cholesky(&chol).unwrap(),
        y_train_std: f(ystd),
        y_train_mean: f(ymean),
        kernel: Kernel::constant(c) * Kernel::rbf(l) + Kernel::white(noise),
    };
    let x = [0.4, 0.2];
    let ks = [k(&x, &train[0]), k(&x, &train[1])];
    let mean = (alpha[0] * ks[0] + alpha[1] * ks[1]) * ystd + ymean;
    // var = k(x,x) - ks' K^-1 ks
    let quad = (ks[0] * (k11 * ks[0] - k01 * ks[1]) + ks[1] * (k00 * ks[1] - k01 * ks[0])) / det;
    let std = ((c + noise - quad) * ystd * ystd).sqrt();
    let mut m = new_model();
    let xs = inputs(&mut m, &x);
    let (mean_i, std_i) = gpr.predict_std(&mut m, &xs).unwrap();
    let (pm, ps) = (m.var(()), m.var(()));
    m.equation(pm.eq(mean_i));
    m.equation(ps.eq(std_i));
    m.solve(Disp::Off).unwrap();
    assert!((m[pm].value[0] - mean).abs() < 1e-9, "mean {} formula {mean}", m[pm].value[0]);
    assert!((m[ps].value[0] - std).abs() < 1e-9, "std {} formula {std}", m[ps].value[0]);
}

#[test]
fn networks_write_the_text_of_python() {
    let mut m = Gekko::named("ml_net_text").with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x = inputs(&mut m, &[0.3, 0.6]);
    let net = GekkoNnSklearn::new(
        vec![rows(&[&[0.5, -1.0], &[0.25, 2.0]]), rows(&[&[1.5], &[-0.5]])],
        vec![row(&[0.1, 0.2]), row(&[0.3])],
        "tanh",
    )
    .unwrap();
    let out = net.predict(&mut m, &x).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(text_of(&mut m, out[0].clone()), "i2");
    m.write_files().unwrap();
    let apm = common::written(&m, "ml_net_text.apm");
    assert!(apm.contains("i0=tanh((((0+((0.5)*(p1)))+((0.25)*(p2)))+0.1))"), "{apm}");
    assert!(apm.contains("i1=tanh((((0+((-1.0)*(p1)))+((2.0)*(p2)))+0.2))"), "{apm}");
    assert!(apm.contains("i2=(((0+((1.5)*(i0)))+((-0.5)*(i1)))+0.3)"), "{apm}");
    assert!(m.warnings().is_empty());

    // an activation Python does not know is the identity, with a warning here
    let logistic = GekkoNnSklearn::new(
        vec![rows(&[&[0.5], &[0.25]]), rows(&[&[1.5]])],
        vec![row(&[0.1]), row(&[0.3])],
        "logistic",
    )
    .unwrap();
    let out = logistic.predict(&mut m, &x).unwrap();
    let first = m.warnings().len();
    assert_eq!(first, 1, "{:?}", m.warnings());
    assert!(m.warnings()[0].contains("'logistic' is not known to GEKKO"));
    assert_eq!(text_of(&mut m, out[0].clone()), "i4");

    // sizes are checked
    let err = net.predict(&mut m, &x[..1]).unwrap_err();
    assert!(err.to_string().contains("was given 1 inputs"), "{err}");
    assert!(net.predict_std_dyn(&mut m, &x).is_err());
    let layer = DenseLayer::new(rows(&[&[1.0]]), row(&[0.0]), "relu");
    assert_eq!(layer.activation, "relu");
}

#[test]
fn a_keras_network_skips_dropout_and_input_layers() {
    let text = r#"{"format": "gekko-ml", "version": 1, "type": "nn_tf", "layers": [
        {"name": "input_1"},
        {"name": "dense", "activation": "tanh", "weights": [[0.5, -1.0], [0.25, 2.0]], "bias": [0.5, 0.25]},
        {"name": "dropout_3"},
        {"name": "dense_1", "activation": "linear", "weights": [[1.5, 1.0], [-0.5, 2.0]], "bias": [0.75, 0.0]}]}"#;
    let net = GekkoNnTf::from_json_str(text).unwrap();
    assert_eq!(net.layers.len(), 2);
    assert!(net.float32);
    let (mut m, x) = model_with_two_inputs();
    let all = net.forward(&mut m, &x).unwrap();
    assert_eq!(all.len(), 2);
    let first = net.predict(&mut m, &x).unwrap();
    // predict is the first output node of a second pass
    assert_eq!(text_of(&mut m, all[0].clone()), "i2");
    assert_eq!(text_of(&mut m, first), "i6");
    let none = r#"{"type": "nn_tf", "layers": [{"name": "input_1"}]}"#;
    assert!(GekkoNnTf::from_json_str(none).unwrap_err().to_string().contains("no dense layer"));
}

fn small_tree() -> TreeData {
    //        x0 <= 0.5
    //       /         \
    //   leaf 1.0    x1 <= 0.25
    //               /        \
    //          leaf 2.0    leaf 4.0
    TreeData {
        children_left: vec![1, -1, 3, -1, -1],
        children_right: vec![2, -1, 4, -1, -1],
        feature: vec![0, -2, 1, -2, -2],
        threshold: vec![f(0.5), f(-2.0), f(0.25), f(-2.0), f(-2.0)],
        value: row(&[2.5, 1.0, 3.0, 2.0, 4.0]),
        n_node_samples: vec![Num::Int(10), Num::Int(4), Num::Int(6), Num::Int(1), Num::Int(5)],
    }
}

#[test]
fn trees_predict_the_leaf_that_is_reached() {
    if !apm_available() {
        eprintln!("trees: not solved (no apm executable)");
        return;
    }
    let leaf = |x: [f64; 2]| -> (f64, f64) {
        if x[0] <= 0.5 {
            (1.0, 0.4)
        } else if x[1] <= 0.25 {
            (2.0, 0.1)
        } else {
            (4.0, 0.5)
        }
    };
    for ifo in [2, 3] {
        for point in [[0.2, 0.9], [0.8, 0.1], [0.9, 0.7]] {
            let (value, share) = leaf(point);
            let mut m = new_model();
            let x = inputs(&mut m, &point);
            let tree = GekkoDecisionTree { tree: small_tree(), ifo, eps: f(1e-3) };
            let (pred, proba) = tree.predict_proba(&mut m, &x).unwrap();
            let forest = GekkoRandomForest { estimators: vec![small_tree(), small_tree()], ifo, eps: f(1e-3) };
            let mean = forest.predict(&mut m, &x).unwrap();
            let booster = GekkoGradientBooster { f0: f(0.5), learning_rate: f(0.1), estimators: vec![small_tree(); 3], ifo, eps: f(1e-3) };
            let boosted = booster.predict(&mut m, &x).unwrap();
            let linear = GekkoLinearTree {
                nodes: vec![
                    (0, LinearTreeNode::Split { col: 0, th: f(0.5), children: (1, 2) }),
                    (1, LinearTreeNode::Leaf { coef: row(&[1.0, 2.0]), intercept: f(0.5) }),
                    (2, LinearTreeNode::Leaf { coef: row(&[-1.0, 0.5]), intercept: f(3.0) }),
                ],
                ifo,
                eps: f(1e-3),
            };
            let (lin, conds) = linear.predict_conds(&mut m, &x).unwrap();
            if ifo == 3 {
                m.options.solver = Solver::Apopt;
            }
            m.solve(Disp::Off).unwrap();
            let what = format!("ifo {ifo} at {point:?}");
            assert!((m[pred].value[0] - value).abs() < 1e-6, "{what}: tree {}", m[pred].value[0]);
            assert!((m[proba].value[0] - share).abs() < 1e-6, "{what}: share {}", m[proba].value[0]);
            assert!((m[mean].value[0] - value).abs() < 1e-6, "{what}: forest {}", m[mean].value[0]);
            assert!((m[boosted].value[0] - (0.5 + 0.3 * value)).abs() < 1e-6, "{what}: booster {}", m[boosted].value[0]);
            let want = if point[0] <= 0.5 { point[0] + 2.0 * point[1] + 0.5 } else { -point[0] + 0.5 * point[1] + 3.0 };
            assert!((m[lin].value[0] - want).abs() < 1e-6, "{what}: linear tree {}", m[lin].value[0]);
            let reached: Vec<f64> = conds.iter().map(|c| m[*c].value[0]).collect();
            let want = if point[0] <= 0.5 { [1.0, 0.0] } else { [0.0, 1.0] };
            assert!(reached.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-6), "{what}: conditions {reached:?}");
        }
    }
}

#[test]
fn trees_are_checked() {
    let (mut m, x) = model_with_two_inputs();
    // one leaf, no split: Python builds Intermediate(None) and cannot solve
    let stump = TreeData {
        children_left: vec![-1],
        children_right: vec![-1],
        feature: vec![-2],
        threshold: vec![f(-2.0)],
        value: row(&[1.0]),
        n_node_samples: vec![Num::Int(3)],
    };
    let err = GekkoDecisionTree::new(stump).predict(&mut m, &x).unwrap_err();
    assert!(err.to_string().contains("no split"), "{err}");
    // a feature the inputs do not have
    let mut tree = small_tree();
    tree.feature[2] = 5;
    let err = GekkoDecisionTree::new(tree).predict(&mut m, &x).unwrap_err();
    assert!(err.to_string().contains("feature 5, 2 inputs given"), "{err}");
    // a child that points back
    let mut tree = small_tree();
    tree.children_right[2] = 0;
    assert!(GekkoDecisionTree::new(tree).predict(&mut m, &x).is_err());
    // arrays of different lengths
    let json = r#"{"type": "decision_tree", "tree": {"children_left": [1, -1, -1], "children_right": [2, -1, -1],
        "feature": [0, -2, -2], "threshold": [0.5, -2.0], "value": [1.0, 2.0, 3.0], "n_node_samples": [5, 2, 3]}}"#;
    let err = GekkoDecisionTree::from_json_str(json).unwrap_err();
    assert!(err.to_string().contains("arrays of a tree must have one length"), "{err}");
    // defaults of the Python classes
    let json = r#"{"type": "decision_tree", "tree": {"children_left": [1, -1, -1], "children_right": [2, -1, -1],
        "feature": [0, -2, -2], "threshold": [0.5, -2.0, -2.0], "value": [1.0, 2.0, 3.0], "n_node_samples": [5, 2, 3]}}"#;
    let tree = GekkoDecisionTree::from_json_str(json).unwrap();
    assert_eq!((tree.ifo, tree.eps), (2, f(0.001)));
    let linear = GekkoLinearTree::from_json_str(
        r#"{"type": "linear_tree", "nodes": [{"id": 0, "col": 0, "th": 0.5, "children": [1, 2]},
            {"id": 1, "coef": [1.0, 2.0], "intercept": 0.5}, {"id": 2, "coef": [1.0, 2.0], "intercept": 0.5}]}"#,
    )
    .unwrap();
    assert_eq!((linear.ifo, linear.eps), (2, Num::Int(0)));
    assert!(linear.predict_std_dyn(&mut m, &x).is_err());
    let forest = GekkoRandomForest::new(vec![small_tree()]);
    assert!(forest.predict_std_dyn(&mut m, &x).is_err());
    let booster = GekkoGradientBooster::new(0.5, 0.1, vec![small_tree()]);
    assert!(booster.predict_std_dyn(&mut m, &x).is_err());
}

#[test]
fn wrappers_take_any_model() {
    let (mut m, x) = model_with_two_inputs();
    let linear = || GekkoLinearRegression::new(row(&[2.0, -1.0]), 0.5);
    let scaled = GekkoScaledModel::new(
        linear(),
        Some(Scaler::Standard { mean: row(&[0.1, 0.2]), scale: row(&[2.0, 4.0]) }),
        Some(Scaler::MinMax { data_min: row(&[1.0]), data_max: row(&[3.0]) }),
    );
    let y = scaled.predict(&mut m, &x).unwrap().one().unwrap();
    assert_eq!(text_of(&mut m, y), "i3");
    let conformist = Conformist::new(scaled, 0.25);
    let (y, u) = conformist.predict_std(&mut m, &x).unwrap();
    assert_eq!(m[u].equation(), "0.25");
    assert_eq!(m[y].equation(), "i7");
    let bootstrap = Bootstrap::new(vec![Box::new(linear()), Box::new(conformist)]);
    let mean = bootstrap.predict(&mut m, &x).unwrap();
    assert!(m[mean].equation().starts_with("((i"), "{}", m[mean].equation());
    // a list of predictions cannot be wrapped, as in Python
    let net = GekkoNnSklearn::new(vec![rows(&[&[0.5, 1.0], &[0.25, 2.0]])], vec![row(&[0.1, 0.2])], "relu").unwrap();
    let err = Conformist::new(net, 0.1).predict(&mut m, &x).unwrap_err();
    assert!(err.to_string().contains("list of predictions"), "{err}");
    // a scaler with too few features
    let short = GekkoScaledModel::new(linear(), Some(Scaler::Standard { mean: row(&[0.1]), scale: row(&[2.0]) }), None);
    assert!(short.predict(&mut m, &x).is_err());
    // Prediction
    assert_eq!(Prediction::Many(x.clone()).into_vec().len(), 2);
    assert!(Prediction::Many(x.clone()).one().is_err());
}

#[test]
fn json_errors_say_what_is_wrong() {
    let error = |text: &str| MlModel::from_json_str(text).unwrap_err().to_string();
    assert!(error("[1, 2]").contains("a model must be a JSON object"));
    assert!(error(r#"{"format": "gekko-ml", "version": 1}"#).contains("\"type\" is missing"));
    assert!(error(r#"{"type": "xgboost"}"#).contains("model type \"xgboost\" is not supported"));
    assert!(error(r#"{"format": "other", "type": "svr"}"#).contains("\"format\" must be \"gekko-ml\""));
    assert!(error(r#"{"format": "gekko-ml", "version": 2, "type": "svr"}"#).contains("version 2 is not supported"));
    assert!(error(r#"{"type": "linear_regression", "coef": [1.0]}"#).contains("\"intercept\" is missing"));
    assert!(error(r#"{"type": "linear_regression", "coef": ["a"], "intercept": 1}"#).contains("\"coef\" must be a number"));
    assert!(error(r#"{"type": "svr", "kernel": "precomputed"}"#).contains("SVR kernel \"precomputed\" is not supported"));
    assert!(error(r#"{"type": "gpr", "alpha": [1.0], "x_train": [[1.0], [2.0]], "kernel": {"type": "rbf", "length_scale": 1.0}}"#)
        .contains("\"alpha\" and \"x_train\" must have one length"));
    assert!(error(r#"{"type": "gpr", "alpha": [1.0], "x_train": [[1.0, 2.0], [2.0]], "kernel": {"type": "rbf", "length_scale": 1.0}}"#)
        .contains("rows of \"x_train\" must have one length"));
    assert!(error(r#"{"type": "scaled", "model": {"type": "linear_regression", "coef": [1], "intercept": 0},
        "scaler_x": {"type": "robust"}}"#)
        .contains("scaler \"robust\" is not supported"));
    assert!(error(r#"{"type": "nn_sklearn", "activation": "relu", "coefs": [[[1.0]]], "intercepts": []}"#)
        .contains("\"coefs\" and \"intercepts\" must have one length"));
    assert!(error(r#"{"type": "nn_sklearn", "activation": "relu", "dtype": "float16", "coefs": [[[1.0]]], "intercepts": [[1.0]]}"#)
        .contains("\"dtype\" must be"));
    assert!(GekkoSvr::from_json_str(r#"{"type": "gpr"}"#).unwrap_err().to_string().contains("expected \"svr\""));
    assert!(MlModel::from_json_str("{").is_err());
    // every type reads its own text
    let linear = r#"{"type": "linear_regression", "coef": [1], "intercept": 0}"#;
    assert!(GekkoScaledModel::from_json_str(&format!(r#"{{"type": "scaled", "model": {linear}}}"#)).is_ok());
    assert!(Conformist::from_json_str(&format!(r#"{{"type": "conformist", "model": {linear}, "u": 0.5}}"#)).is_ok());
    assert!(Bootstrap::from_json_str(&format!(r#"{{"type": "bootstrap", "models": [{linear}, {linear}]}}"#)).is_ok());
    assert!(Delta::from_json_str(&format!(r#"{{"type": "delta", "model": {linear}, "x": [[1.0], [2.0]], "s": 0.5}}"#)).is_ok());
    assert!(Delta::from_json_str(&format!(r#"{{"type": "conformist", "model": {linear}, "u": 0.5}}"#)).is_err());
    // the type is kept
    let model = MlModel::from_json_str(r#"{"type": "linear_regression", "coef": [1], "intercept": 0}"#).unwrap();
    assert_eq!(model.type_name(), "linear_regression");
    assert_eq!((gekko::ml::FORMAT, gekko::ml::VERSION), ("gekko-ml", 1));
}

#[test]
fn the_number_of_inputs_is_checked() {
    let (mut m, x) = model_with_two_inputs();
    let err = GekkoLinearRegression::new(row(&[1.0, 2.0, 3.0]), 0.0).predict(&mut m, &x).unwrap_err();
    assert_eq!(err.to_string(), "Gekko_LinearRegression: 2 inputs given, the model has 3 features");
    let svr = GekkoSvr::from_json_str(
        r#"{"type": "svr", "kernel": "linear", "dual_coef": [1.0], "intercept": 0.0, "support_vectors": [[1.0]]}"#,
    )
    .unwrap();
    assert!(svr.predict(&mut m, &x).unwrap_err().to_string().contains("the model has 1 features"));
    let gpr = GekkoGpr::new(Kernel::rbf(1.0), rows(&[&[1.0, 2.0, 3.0]]), row(&[1.0]), Vec::new());
    assert!(gpr.predict(&mut m, &x).unwrap_err().to_string().contains("the model has 3 features"));
}
