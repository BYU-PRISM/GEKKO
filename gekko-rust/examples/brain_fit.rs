//! Fit a small neural network to a curve with `gekko::brain`.
//!
//! Run with `cargo run --example brain_fit` (needs an `apm` executable:
//! set `APM_EXE` to its path).

use gekko::brain::{Brain, Layer, Learn};
use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    // Seeded: the starting weights, and so the fit, are the same at every run.
    // Training starts from random weights and finds a local solution: with
    // another seed the solver may stop at a poor fit or find none, as in
    // Python. `Brain::shake` moves the weights for another try.
    let mut b = Brain::builder().seed(1).build()?;
    b.input_layer(1);
    b.layer(Layer::new().tanh(3))?;
    b.output_layer(1)?;

    // one row per input and per output, one column per data set
    let x: Vec<f64> = (0..21).map(|i| i as f64 / 20.0).collect();
    let y: Vec<f64> = x.iter().map(|v| (3.0_f64 * v).sin()).collect();
    b.learn(&[x], &[y], Learn::default().disp(false))?;

    let test = vec![0.1, 0.45, 0.8];
    let predicted = b.think(&[test.clone()])?;
    for (x, p) in test.iter().zip(&predicted[0]) {
        println!("x = {x:.2}   network {p:8.5}   sin(3x) {:8.5}", (3.0_f64 * x).sin());
    }
    b.m.cleanup();
    Ok(())
}
