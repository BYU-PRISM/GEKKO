//! Use a trained regression model as part of an optimization problem with
//! `gekko::ml`.
//!
//! The model is plain data in the JSON form that `tools/export_sklearn.py`
//! writes from a trained scikit-learn model. Here it is a support vector
//! regressor with three support vectors, wrapped with the scalers of its
//! inputs and output.
//!
//! Run with `cargo run --example ml_surrogate` (needs an `apm` executable:
//! set `APM_EXE` to its path).

use gekko::ml::{MlModel, Predictor};
use gekko::prelude::*;

const MODEL: &str = r#"{
  "format": "gekko-ml", "version": 1, "type": "scaled",
  "model": {
    "format": "gekko-ml", "version": 1, "type": "svr", "kernel": "rbf",
    "dual_coef": [1.0, -0.6, 0.8], "intercept": 0.2, "gamma": 0.5,
    "support_vectors": [[-1.0, -0.5], [0.0, 0.5], [1.0, 1.0]],
    "degree": 3, "coef0": 0.0, "epsilon": 0.1
  },
  "scaler_x": {"type": "standard", "mean": [5.0, 20.0], "scale": [2.0, 8.0]},
  "scaler_y": {"type": "minmax", "data_min": [10.0], "data_max": [50.0]}
}"#;

fn main() -> Result<(), GekkoError> {
    let model = MlModel::from_json_str(MODEL)?;
    let mut m = Gekko::new();
    let x1 = m.var(Init::value(5).lb(1).ub(9));
    let x2 = m.var(Init::value(20).lb(4).ub(36));

    // the prediction and its uncertainty are intermediates of the model
    let (y, u) = model.predict_std_dyn(&mut m, &[x1.into(), x2.into()])?;
    let (y, u) = (y.one()?, u.one()?);
    let cost = m.intermediate(&y + 2 * &u);
    m.minimize(cost);
    m.solve(Disp::Off)?;

    println!("type of model: {}", model.type_name());
    println!("x1 = {:.4}, x2 = {:.4}", m[x1].value[0], m[x2].value[0]);
    println!("prediction + 2 * uncertainty = {:.4}", m[cost].value[0]);
    m.cleanup();
    Ok(())
}
