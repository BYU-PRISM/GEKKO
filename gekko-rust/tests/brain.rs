//! `gekko::brain`: every network of tools/freeze_brain.py is built again
//! from the numbers in its `data.json`. The files given to APMonitor for
//! each `learn` and `think` are compared with the files Python gave it,
//! then the step is solved and every value is compared with Python's.

mod common;

use common::{apm_available, assert_all_values_match, fixture, fixture_dir, like, written};
use gekko::brain::{Brain, Layer, LayerType, Learn, Rng};
use gekko::json::Json;
use gekko::prelude::*;

const ACTIVATIONS: [&str; 7] = ["linear", "relu", "tanh", "sigmoid", "gaussian", "bent", "leaky"];

fn matrix(json: &Json) -> Vec<Vec<f64>> {
    json.as_array().unwrap().iter().map(|row| row.as_f64_vec().unwrap()).collect()
}

fn count(json: &Json, key: &str) -> usize {
    json.get(key).and_then(Json::as_f64).unwrap_or(0.0) as usize
}

/// The network a fixture describes, in a model with the fixture's name.
fn build(name: &str, data: &Json) -> Brain {
    let mut b = Brain::builder()
        .model(Gekko::named(name).with_solver(gekko::Solver::Ipopt))
        .bfgs(data.get("bfgs") == Some(&Json::Bool(true)))
        .explicit(data.get("explicit") == Some(&Json::Bool(true)))
        .seed(7)
        .build()
        .unwrap();
    b.m.remove_files_on_drop(true);
    b.input_layer(count(data, "inputs"));
    for layer in data.get("layers").unwrap().as_array().unwrap() {
        b.layer(Layer {
            linear: count(layer, "linear"),
            relu: count(layer, "relu"),
            tanh: count(layer, "tanh"),
            sigmoid: count(layer, "sigmoid"),
            gaussian: count(layer, "gaussian"),
            bent: count(layer, "bent"),
            leaky: count(layer, "leaky"),
            ltype: LayerType::Dense,
        })
        .unwrap();
    }
    b.output_layer(count(data, "outputs")).unwrap();
    b
}

/// Compare every input file of one step with the file of the model.
///
/// One difference is accepted, in the options file only: Python's brain
/// sets `FSTATUS` to the integers 0 and 1 and writes `FSTATUS = 0`, this
/// crate holds FSTATUS as a real number and writes `FSTATUS = 0.0`.
fn assert_step_files(m: &Gekko, folder: &str) {
    let dir = fixture_dir(folder);
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).unwrap_or_else(|err| panic!("{}: {err}", dir.display())) {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_string_lossy().to_string();
        if !path.is_file() || file.ends_with(".json") {
            continue;
        }
        let python = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        let rust = written(m, &file);
        if file == "measurements.dbs" {
            let (r, p): (Vec<&str>, Vec<&str>) = (rust.lines().collect(), python.lines().collect());
            assert_eq!(r.len(), p.len(), "{folder}: number of option lines");
            for (r, p) in r.iter().zip(&p) {
                if r == p {
                    continue;
                }
                let (rn, rv) = r.split_once(" = ").unwrap();
                let (pn, pv) = p.split_once(" = ").unwrap();
                let numeric_only = rn.ends_with(".FSTATUS") || ["APM.CTRL_TIME", "APM.PRED_HOR", "APM.FILTER"].contains(&rn);
                assert!(rn == pn && numeric_only, "{folder}: option line differs\n  rust:   {r}\n  python: {p}");
                assert_eq!(rv.parse::<f64>().unwrap(), pv.parse::<f64>().unwrap(), "{folder}: {rn}");
            }
        } else {
            assert_eq!(rust, python, "{folder}/{file}");
        }
        checked += 1;
    }
    assert!(checked >= 4, "{folder}: only {checked} files compared");
}

/// Replay a fixture. With `by_parts` the files of every step are written
/// and compared before the solve; without it `learn` and `think` are
/// called as a user calls them and the values are compared.
fn replay(name: &str, by_parts: bool) {
    let data = Json::parse(&fixture(name, "data.json")).unwrap();
    let mut b = build(name, &data);
    for step in data.get("steps").unwrap().as_array().unwrap() {
        let kind = step.get("kind").unwrap().as_str().unwrap();
        if kind == "weights" {
            b.set_weights(&matrix(step.get("values").unwrap())).unwrap();
            continue;
        }
        let folder = format!("{name}/{}", step.get("folder").unwrap().as_str().unwrap());
        let inputs = matrix(step.get("inputs").unwrap());
        let obj = step.get("obj").and_then(Json::as_f64).unwrap_or(2.0) as i64;
        let gap = step.get("gap").and_then(Json::as_f64).unwrap_or(0.0);
        let solved = if by_parts {
            if kind == "learn" {
                b.prepare_learn(&inputs, &matrix(step.get("outputs").unwrap()), obj, gap).unwrap();
            } else {
                b.prepare_think(&inputs).unwrap();
            }
            b.m.write_files().unwrap();
            assert_step_files(&b.m, &folder);
            if !apm_available() {
                eprintln!("{folder}: files compared, not solved: no apm executable");
                // without a solution the next step would not start as Python's did
                return;
            }
            b.m.run(Disp::Off)
        } else if kind == "learn" {
            b.learn(&inputs, &matrix(step.get("outputs").unwrap()), Learn::default().obj(obj).gap(gap).disp(false))
        } else {
            b.think(&inputs).map(|_| ())
        };
        if let Some(error) = step.get("error") {
            // Python could not solve this network either
            let err = solved.expect_err("Python reported an error for this step");
            assert!(err.to_string().contains(error.as_str().unwrap()), "{folder}: {err}");
            return;
        }
        solved.unwrap_or_else(|err| panic!("{folder}: {err}"));
        assert_all_values_match(&b.m, &folder);
        if kind == "think" {
            let want = matrix(common::expected(&folder).get("think").unwrap());
            let got = b.result();
            assert_eq!(got.len(), want.len());
            for (g, w) in got.iter().zip(&want) {
                like(g, w, &format!("{folder} think"));
            }
        }
    }
}

fn check(name: &str) {
    replay(name, true);
    if apm_available() {
        replay(name, false);
    }
}

#[test]
fn explicit_network_learns_and_thinks_like_python() {
    check("brain_explicit");
}

#[test]
fn implicit_network_learns_and_thinks_like_python() {
    check("brain_implicit");
}

#[test]
fn leaky_nodes_explicit() {
    check("brain_leaky_explicit");
}

#[test]
fn leaky_nodes_implicit() {
    check("brain_leaky_implicit");
}

#[test]
fn l1_norm_with_dead_band_and_two_outputs() {
    check("brain_l1");
}

#[test]
fn each_activation_explicit() {
    for act in ACTIVATIONS {
        check(&format!("brain_act_{act}_explicit"));
    }
}

#[test]
fn each_activation_implicit() {
    for act in ACTIVATIONS {
        check(&format!("brain_act_{act}_implicit"));
    }
}

fn small(seed: u64) -> Brain {
    let mut b = Brain::builder().seed(seed).build().unwrap();
    b.m.remove_files_on_drop(true);
    b.input_layer(2);
    b.layer(Layer::new().tanh(3)).unwrap();
    b.output_layer(1).unwrap();
    b
}

fn weight_values(b: &Brain) -> Vec<f64> {
    b.weights().iter().flatten().map(|w| b.m[*w].value[0]).collect()
}

#[test]
fn a_new_brain_has_pythons_settings() {
    let b = small(1);
    assert_eq!(b.m.options.max_iter, 4000);
    assert_eq!(b.m.options.otol, 1e-4);
    assert_eq!(b.m.options.rtol, 1e-4);
    assert_eq!(b.m.solver_options, vec!["hessian_approximation limited-memory".to_string()]);
    assert!(b.is_explicit());
    assert_eq!(b.layer_sizes(), vec![2, 3, 1]);
    assert_eq!(b.weights().iter().map(Vec::len).collect::<Vec<_>>(), vec![6, 3]);
    assert_eq!(b.biases().iter().map(Vec::len).collect::<Vec<_>>(), vec![3, 1]);
    assert_eq!((b.input.len(), b.output.len()), (2, 1));
    let mut plain = Brain::builder().bfgs(false).explicit(false).build().unwrap();
    plain.m.remove_files_on_drop(true);
    assert!(plain.m.solver_options.is_empty());
    assert!(!plain.is_explicit());
}

#[test]
fn starting_weights_are_random_in_range_and_repeat_for_a_seed() {
    let (a, b, c) = (small(11), small(11), small(12));
    let (wa, wb, wc) = (weight_values(&a), weight_values(&b), weight_values(&c));
    assert_eq!(wa, wb, "the same seed gives the same weights");
    assert_ne!(wa, wc, "another seed gives other weights");
    assert!(wa.iter().all(|w| (-1.0..1.0).contains(w)), "{wa:?}");
    assert!(wa.windows(2).any(|pair| pair[0] != pair[1]));
    // biases start at zero
    assert!(a.biases().iter().flatten().all(|v| a.m[*v].value[0] == 0.0));
    // two brains without a seed do not start equal
    let (mut d, mut e) = (Brain::new(), Brain::new());
    for brain in [&mut d, &mut e] {
        brain.m.remove_files_on_drop(true);
        brain.input_layer(2);
        brain.layer(Layer::new().linear(4)).unwrap();
    }
    assert_ne!(weight_values(&d), weight_values(&e));
}

#[test]
fn shake_moves_each_weight_within_the_percent_band() {
    let start: Vec<Vec<f64>> = vec![vec![0.5, -0.25, 1.0, -2.0, 4.0, 0.125], vec![3.0, -3.0, 0.75]];
    let shaken = |seed: u64, percent: f64| {
        let mut b = small(seed);
        b.set_weights(&start).unwrap();
        b.seed(seed);
        b.shake(percent);
        assert!(b.weights().iter().flatten().all(|w| b.m[*w].value.is_scalar() && b.m[*w].value.changed()));
        weight_values(&b)
    };
    let flat: Vec<f64> = start.iter().flatten().copied().collect();
    for percent in [1.0, 10.0, 50.0] {
        let moved = shaken(5, percent);
        for (after, before) in moved.iter().zip(&flat) {
            let change = (after / before - 1.0).abs();
            assert!(change <= percent / 100.0, "{before} -> {after} is more than {percent} percent");
            assert!(change > 0.0, "{before} did not move");
            assert_eq!(after.signum(), before.signum());
        }
        assert_eq!(moved, shaken(5, percent), "the same seed gives the same shake");
        assert_ne!(moved, shaken(6, percent), "another seed gives another shake");
    }
    // biases are not shaken, and zero percent changes nothing
    assert_eq!(shaken(5, 0.0), flat);
    let mut b = small(3);
    b.shake(25.0);
    assert!(b.biases().iter().flatten().all(|v| b.m[*v].value[0] == 0.0));
    // spread: both directions are used
    let mut rng = Rng::new(9);
    let draws: Vec<f64> = (0..200).map(|_| 1.0 - 2.0 * rng.rand()).collect();
    assert!(draws.iter().any(|d| *d > 0.5) && draws.iter().any(|d| *d < -0.5));
}

#[test]
fn errors_carry_pythons_messages() {
    let mut b = small(1);
    assert_eq!(b.layer(Layer::new()).unwrap_err().to_string(), "Need at least one node");
    let err = b.layer(Layer::new().tanh(1).ltype(LayerType::Convolution)).unwrap_err();
    assert_eq!(err.to_string(), "layer type not implemented yet");
    let err = b.output_layer_with(1, LayerType::Pool, "linear").unwrap_err();
    assert_eq!(err.to_string(), "layer type not implemented yet");
    let x = vec![0.0, 1.0];
    let err = b.prepare_think(std::slice::from_ref(&x)).unwrap_err();
    assert_eq!(err.to_string(), "Inconsistent number of inputs");
    let err = b.prepare_learn(&[x.clone(), x.clone()], &[vec![1.0, 2.0, 3.0]], 2, 0.0).unwrap_err();
    assert_eq!(err.to_string(), "Inconsistent number of datasets");
    let err = b.prepare_learn(std::slice::from_ref(&x), std::slice::from_ref(&x), 2, 0.0).unwrap_err();
    assert_eq!(err.to_string(), "Inconsistent number of inputs");
    let err = b.prepare_learn(&[x.clone(), x.clone()], &[x.clone(), x.clone()], 2, 0.0).unwrap_err();
    assert_eq!(err.to_string(), "Inconsistent number of outputs");
    assert!(b.set_weights(&[vec![0.0]]).is_err());
    let mut empty = Brain::builder().seed(1).build().unwrap();
    empty.m.remove_files_on_drop(true);
    assert!(empty.layer(Layer::new().tanh(1)).is_err(), "a layer needs a layer before it");
}

#[test]
fn learn_sets_the_objective_and_frees_the_weights() {
    let mut b = small(1);
    let x = vec![0.0, 0.5, 1.0];
    b.prepare_learn(&[x.clone(), x.clone()], std::slice::from_ref(&x), 1, 0.25).unwrap();
    assert_eq!((b.m.options.imode, b.m.options.ev_type, b.m.options.reduce), (2, 1, 3));
    assert_eq!(b.m[b.output[0]].meas_gap, Some(0.25));
    assert!(b.weights().iter().chain(b.biases()).flatten().all(|w| b.m[*w].status == Some(1)));
    b.prepare_think(&[x.clone(), x]).unwrap();
    assert!(b.weights().iter().chain(b.biases()).flatten().all(|w| b.m[*w].status == Some(0)));
    assert_eq!(b.m.options.imode, 2);
    // integer data keeps its form, as numpy keeps an integer array
    b.prepare_think(&[vec![1, 2], vec![3, 4]]).unwrap();
    assert_eq!(b.m[b.input[0]].value.to_vec(), vec![1.0, 2.0]);
}
