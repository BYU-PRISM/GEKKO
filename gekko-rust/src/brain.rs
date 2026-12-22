//! Artificial neural networks (`gekko.brain` in Python).
//!
//! A [`Brain`] owns a model (`b.m`), builds a network in it layer by layer
//! and trains it with the model's solver instead of gradient descent.
//!
//! ```no_run
//! use gekko::brain::{Brain, Layer, Learn};
//! use gekko::prelude::*;
//!
//! fn main() -> Result<(), GekkoError> {
//!     let mut b = Brain::new();
//!     b.input_layer(1);
//!     b.layer(Layer::new().tanh(3))?;
//!     b.output_layer(1)?;
//!     let x: Vec<f64> = vec![0.0, 0.25, 0.5, 0.75, 1.0];
//!     let y: Vec<f64> = x.iter().map(|v| (2.0 * v).sin()).collect();
//!     b.learn(&[x], &[y], Learn::default().disp(false))?;
//!     let predicted = b.think(&[vec![0.1, 0.6]])?;
//!     println!("{:?}", predicted[0]);
//!     b.m.cleanup();
//!     Ok(())
//! }
//! ```
//!
//! # Differences from Python
//!
//! * The starting weights are random numbers in [-1, 1] as in Python, from
//!   a small generator in this module. It does not give the numbers of
//!   NumPy. [`BrainBuilder::seed`] makes a network repeatable, and
//!   [`Brain::set_weights`] gives the weights directly.
//! * Data is given as one row per input or output (`&[Vec<f64>]`), the
//!   shape Python has after `numpy.atleast_2d`.
//! * `prepare_learn` and `prepare_think` are the parts of `learn` and
//!   `think` before the solve, for writing the files without solving.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};

use crate::error::{GekkoError, Result};
use crate::expr::{Expr, Operand};
use crate::model::Gekko;
use crate::num::Num;
use crate::solve::SolveArgs;
use crate::value::Series;
use crate::vars::{Cv, Fv, Init, Intermediate, Param, Var};

fn model_error(text: &str) -> GekkoError {
    GekkoError::Model(text.to_string())
}

/// A small random number generator (SplitMix64) with a seed.
///
/// It gives uniform numbers in [0, 1) as `numpy.random.rand()` does, but
/// not the same numbers.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// Generator that gives the same numbers for the same seed.
    pub fn new(seed: u64) -> Rng {
        Rng { state: seed }
    }

    /// Generator with a seed that differs from run to run.
    pub fn from_entropy() -> Rng {
        Rng { state: RandomState::new().build_hasher().finish() }
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// The next number in [0, 1).
    pub fn rand(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Type of a layer (`ltype` in Python). Python names three types and
/// builds only `dense`: the others return the error Python raises.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LayerType {
    /// Every node is connected to every node of the layer before.
    #[default]
    Dense,
    /// Not implemented in GEKKO.
    Convolution,
    /// Not implemented in GEKKO.
    Pool,
}

/// Number of nodes of each activation in one layer (the arguments of
/// `Brain.layer` in Python).
///
/// The nodes are placed in this order: linear, tanh, sigmoid, relu,
/// gaussian, bent, leaky.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Layer {
    /// Nodes with `y = x`.
    pub linear: usize,
    /// Nodes with the smooth rectifier `y = log(1 + exp(x))`.
    pub relu: usize,
    /// Nodes with `y = tanh(x)`.
    pub tanh: usize,
    /// Nodes with `y = 1 / (1 + exp(-x))`.
    pub sigmoid: usize,
    /// Nodes with `y = exp(-x^2)`.
    pub gaussian: usize,
    /// Nodes with the bent identity `y = (sqrt(x^2 + 1) - 1) / 2 + x`.
    pub bent: usize,
    /// Nodes with a leaky rectifier made from two slack variables.
    pub leaky: usize,
    /// Type of the layer.
    pub ltype: LayerType,
}

macro_rules! layer_count {
    ($($(#[$doc:meta])* $name:ident),*) => {$(
        $(#[$doc])*
        pub fn $name(mut self, nodes: usize) -> Layer {
            self.$name = nodes;
            self
        }
    )*};
}

impl Layer {
    /// A dense layer without nodes.
    pub fn new() -> Layer {
        Layer::default()
    }

    layer_count!(
        /// Number of linear nodes.
        linear,
        /// Number of smooth rectifier nodes.
        relu,
        /// Number of tanh nodes.
        tanh,
        /// Number of sigmoid nodes.
        sigmoid,
        /// Number of gaussian nodes.
        gaussian,
        /// Number of bent identity nodes.
        bent,
        /// Number of leaky rectifier nodes.
        leaky
    );

    /// Type of the layer.
    pub fn ltype(mut self, ltype: LayerType) -> Layer {
        self.ltype = ltype;
        self
    }

    /// Number of nodes.
    pub fn size(&self) -> usize {
        self.relu + self.tanh + self.sigmoid + self.linear + self.gaussian + self.bent + self.leaky
    }
}

/// Arguments of [`Brain::learn`] (`obj`, `gap` and `disp` in Python).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Learn {
    /// 1 for the L1 norm, 2 for the L2 norm (default).
    pub obj: i64,
    /// Dead band around the outputs, used with `obj` 1.
    pub gap: f64,
    /// Show APMonitor's output (default).
    pub disp: bool,
}

impl Default for Learn {
    fn default() -> Learn {
        Learn { obj: 2, gap: 0.0, disp: true }
    }
}

impl Learn {
    /// The norm of the objective: 1 or 2.
    pub fn obj(mut self, obj: i64) -> Learn {
        self.obj = obj;
        self
    }

    /// Dead band around the outputs for `obj` 1.
    pub fn gap(mut self, gap: f64) -> Learn {
        self.gap = gap;
        self
    }

    /// Show APMonitor's output.
    pub fn disp(mut self, disp: bool) -> Learn {
        self.disp = disp;
        self
    }
}

/// Settings for a new [`Brain`] (the arguments of `Brain(...)` in Python).
#[derive(Debug)]
pub struct BrainBuilder {
    model: Option<Gekko>,
    remote: bool,
    bfgs: bool,
    explicit: bool,
    seed: Option<u64>,
}

impl BrainBuilder {
    /// Build the network in this model instead of a new one (`m=`).
    pub fn model(mut self, m: Gekko) -> BrainBuilder {
        self.model = Some(m);
        self
    }

    /// Solve the new model on the APMonitor server. Off unless set.
    pub fn remote(mut self, remote: bool) -> BrainBuilder {
        self.remote = remote;
        self
    }

    /// Give the solver the option `hessian_approximation limited-memory`.
    /// On unless set.
    pub fn bfgs(mut self, bfgs: bool) -> BrainBuilder {
        self.bfgs = bfgs;
        self
    }

    /// Write the nodes as intermediates (explicit, the default) or as
    /// variables with equations (implicit).
    pub fn explicit(mut self, explicit: bool) -> BrainBuilder {
        self.explicit = explicit;
        self
    }

    /// Seed of the random starting weights and of [`Brain::shake`].
    pub fn seed(mut self, seed: u64) -> BrainBuilder {
        self.seed = Some(seed);
        self
    }

    /// Create the network, and its model unless one was given.
    pub fn build(self) -> Result<Brain> {
        let mut m = match self.model {
            Some(m) => m,
            None => Gekko::builder().remote(self.remote).build()?,
        };
        m.options.max_iter = 4000;
        m.options.otol = 1e-4;
        m.options.rtol = 1e-4;
        if self.bfgs {
            m.solver_options = vec!["hessian_approximation limited-memory".to_string()];
        }
        Ok(Brain {
            m,
            input: Vec::new(),
            output: Vec::new(),
            explicit: self.explicit,
            layers: Vec::new(),
            weights: Vec::new(),
            biases: Vec::new(),
            rng: match self.seed {
                Some(seed) => Rng::new(seed),
                None => Rng::from_entropy(),
            },
        })
    }
}

/// An artificial neural network in a GEKKO model (`Brain` in Python).
#[derive(Debug)]
pub struct Brain {
    /// The model that holds the network.
    pub m: Gekko,
    /// The input parameters, one per node of the input layer.
    pub input: Vec<Param>,
    /// The output variables, one per node of the output layer.
    pub output: Vec<Cv>,
    explicit: bool,
    layers: Vec<Vec<Expr>>,
    weights: Vec<Vec<Fv>>,
    biases: Vec<Vec<Fv>>,
    rng: Rng,
}

impl Default for Brain {
    fn default() -> Brain {
        Brain::new()
    }
}

impl Brain {
    /// A network in a new local model, explicit and with the
    /// limited-memory option.
    ///
    /// # Panics
    /// As [`Gekko::new`]. `Brain::builder().build()` returns the error.
    pub fn new() -> Brain {
        Brain::builder().build().expect("create the model folder")
    }

    /// A network in the model `m`.
    pub fn with_model(m: Gekko) -> Brain {
        Brain::builder().model(m).build().expect("no folder is created for a given model")
    }

    /// Settings for a new network.
    pub fn builder() -> BrainBuilder {
        BrainBuilder { model: None, remote: false, bfgs: true, explicit: true, seed: None }
    }

    /// The weights between the layers: one list per layer after the input
    /// layer, with the weight from node `j` of the layer before to node
    /// `i` at position `i * n_before + j`.
    pub fn weights(&self) -> &[Vec<Fv>] {
        &self.weights
    }

    /// The biases: one list per layer after the input layer.
    pub fn biases(&self) -> &[Vec<Fv>] {
        &self.biases
    }

    /// Number of nodes of each layer, the input layer first.
    pub fn layer_sizes(&self) -> Vec<usize> {
        self.layers.iter().map(|l| l.len()).collect()
    }

    /// The nodes of each layer as expressions, the input layer first.
    pub fn layers(&self) -> &[Vec<Expr>] {
        &self.layers
    }

    /// True for a network of intermediates, false for one of variables
    /// and equations.
    pub fn is_explicit(&self) -> bool {
        self.explicit
    }

    /// Restart the random numbers from a seed.
    pub fn seed(&mut self, seed: u64) {
        self.rng = Rng::new(seed);
    }

    /// Give every weight a value, one list per layer in the order of
    /// [`Brain::weights`]. Python does this with `w.value = [number]` on
    /// the items of `b._weights`.
    pub fn set_weights(&mut self, values: &[Vec<f64>]) -> Result<()> {
        if values.len() != self.weights.len()
            || values.iter().zip(&self.weights).any(|(given, layer)| given.len() != layer.len())
        {
            return Err(model_error("Inconsistent number of weights"));
        }
        for (given, layer) in values.iter().zip(&self.weights) {
            for (value, w) in given.iter().zip(layer) {
                self.m[*w].value.set(vec![*value]);
            }
        }
        Ok(())
    }

    /// The input layer: `size` parameters that take the input data.
    pub fn input_layer(&mut self, size: usize) {
        self.input = (0..size).map(|_| self.m.param(())).collect();
        self.layers.push(self.input.iter().map(|p| Expr::from(*p)).collect());
    }

    /// Add a layer. An error for a layer without nodes
    /// (`Need at least one node`) and for a type other than dense
    /// (`layer type not implemented yet`).
    #[allow(clippy::needless_range_loop)] // the loops of brain.py, node by node
    pub fn layer(&mut self, layer: Layer) -> Result<()> {
        let size = layer.size();
        if size < 1 {
            return Err(model_error("Need at least one node"));
        }
        if layer.ltype != LayerType::Dense {
            return Err(model_error("layer type not implemented yet"));
        }
        // Python fails with this text when there is no layer before
        let previous = self.layers.last().cloned().ok_or_else(|| model_error("list index out of range"))?;
        let n_p = previous.len();
        let m = &mut self.m;

        // weights between the nodes, random in [-1, 1]
        let mut weights = Vec::with_capacity(n_p * size);
        for _ in 0..n_p * size {
            let start = self.rng.rand() * 2.0 - 1.0;
            weights.push(m.fv(Init::value(vec![start])));
        }
        for w in &weights {
            m[*w].status = Some(1);
            m[*w].fstatus = Some(0.0);
        }
        let biases: Vec<Fv> = (0..size).map(|_| m.fv(0)).collect();
        for b in &biases {
            m[*b].status = Some(1);
            m[*b].fstatus = Some(0.0);
        }
        // bias plus the weighted nodes of the layer before, for node i
        let weighted = |i: usize| -> Expr {
            let total: Expr = (0..n_p).map(|j| weights[i * n_p + j] * &previous[j]).sum();
            biases[i] + total
        };
        let mut count = 0;
        let mut nodes: Vec<Expr> = Vec::with_capacity(size);

        if self.explicit {
            let x: Vec<Intermediate> = (0..size).map(|i| m.intermediate(weighted(i))).collect();
            for i in count..count + layer.linear {
                nodes.push(m.intermediate(x[i]).into());
            }
            count += layer.linear;
            for i in count..count + layer.tanh {
                nodes.push(m.intermediate(x[i].tanh()).into());
            }
            count += layer.tanh;
            for i in count..count + layer.sigmoid {
                nodes.push(m.intermediate(1 / (1 + (-x[i]).exp())).into());
            }
            count += layer.sigmoid;
            for i in count..count + layer.relu {
                nodes.push(m.intermediate((1 + x[i].exp()).log()).into());
            }
            count += layer.relu;
            for i in count..count + layer.gaussian {
                nodes.push(m.intermediate((-x[i].pow(2)).exp()).into());
            }
            count += layer.gaussian;
            for i in count..count + layer.bent {
                nodes.push(m.intermediate(((x[i].pow(2) + 1).sqrt() - 1) / 2 + x[i]).into());
            }
            count += layer.bent;
            if layer.leaky > 0 {
                let s: Vec<Var> = (0..layer.leaky * 2).map(|_| m.var(Init::new().lb(0))).collect();
                for i in 0..layer.leaky {
                    m.equation((1.5 * x[i + count] - 0.5 * x[i + count]).eq(s[2 * i] - s[2 * i + 1]));
                }
                for i in 0..layer.leaky {
                    nodes.push(m.intermediate(x[count + i] + s[2 * i]).into());
                }
                for i in 0..layer.leaky {
                    m.obj(s[2 * i] * s[2 * i + 1]);
                }
                for i in 0..layer.leaky {
                    m.equation((s[2 * i] * s[2 * i + 1]).eq(0));
                }
            }
        } else {
            let x: Vec<Var> = (0..size).map(|_| m.var(())).collect();
            for (i, xi) in x.iter().enumerate() {
                m.equation(xi.eq(weighted(i)));
            }
            let y: Vec<Var> = (0..size).map(|_| m.var(())).collect();
            nodes.extend(y.iter().map(|v| Expr::from(*v)));
            let bounds = |m: &mut Gekko, v: Var, lower: Option<Num>, upper: Option<Num>| {
                if lower.is_some() {
                    m[v].lower = lower;
                }
                if upper.is_some() {
                    m[v].upper = upper;
                }
            };
            for i in count..count + layer.linear {
                m.equation(y[i].eq(x[i]));
            }
            count += layer.linear;
            for i in count..count + layer.tanh {
                m.equation(y[i].eq(x[i].tanh()));
            }
            for i in count..count + layer.tanh {
                bounds(m, y[i], Some(Num::Int(-5)), Some(Num::Int(5)));
            }
            count += layer.tanh;
            for i in count..count + layer.sigmoid {
                m.equation(y[i].eq(1 / (1 + (-x[i]).exp())));
            }
            for i in count..count + layer.sigmoid {
                bounds(m, y[i], Some(Num::Int(-8)), Some(Num::Int(8)));
            }
            count += layer.sigmoid;
            for i in count..count + layer.relu {
                m.equation(y[i].eq((1 + x[i].exp()).log()));
            }
            for i in count..count + layer.relu {
                bounds(m, y[i], Some(Num::Int(-10)), None);
            }
            count += layer.relu;
            for i in count..count + layer.gaussian {
                m.equation(y[i].eq((-x[i].pow(2)).exp()));
            }
            for i in count..count + layer.gaussian {
                bounds(m, y[i], Some(Num::Float(-3.5)), Some(Num::Float(3.5)));
            }
            count += layer.gaussian;
            for i in count..count + layer.bent {
                m.equation(y[i].eq(((x[i].pow(2) + 1).sqrt() - 1) / 2 + x[i]));
            }
            count += layer.bent;
            if layer.leaky > 0 {
                let s: Vec<Var> = (0..layer.leaky * 2).map(|_| m.var(Init::new().lb(0))).collect();
                for i in 0..layer.leaky {
                    m.equation((1.5 * x[count + i] - 0.5 * x[count + i]).eq(s[2 * i] - s[2 * i + 1]));
                }
                for i in 0..layer.leaky {
                    m.equation(y[count + i].eq(x[count + i] + s[2 * i]));
                }
                for i in 0..layer.leaky {
                    m.obj(10000 * s[2 * i] * s[2 * i + 1]);
                }
            }
        }
        self.weights.push(weights);
        self.biases.push(biases);
        self.layers.push(nodes);
        Ok(())
    }

    /// The output layer: a dense linear layer of `size` nodes and one
    /// controlled variable per node that takes the measured outputs.
    pub fn output_layer(&mut self, size: usize) -> Result<()> {
        self.output_layer_with(size, LayerType::Dense, "linear")
    }

    /// The output layer with Python's other two arguments. As in Python
    /// the layer is linear whatever `activation` names.
    pub fn output_layer_with(&mut self, size: usize, ltype: LayerType, activation: &str) -> Result<()> {
        let _ = activation;
        self.layer(Layer::new().linear(size).ltype(ltype))?;
        self.output = (0..size).map(|_| self.m.cv(())).collect();
        for o in &self.output {
            self.m[*o].fstatus = Some(1.0);
            self.m[*o].status = Some(1);
        }
        let last = self.layers.last().cloned().unwrap_or_default();
        for (o, node) in self.output.iter().zip(&last) {
            self.m.equation(o.eq(node));
        }
        Ok(())
    }

    /// One array per row, whatever was given as a single number. The
    /// rows must have one length: numpy makes no matrix of anything else.
    fn rows<S: Into<Series> + Clone>(data: &[S]) -> Result<Vec<Series>> {
        let rows: Vec<Series> = data
            .iter()
            .map(|row| {
                let mut series: Series = row.clone().into();
                series.scalar = false;
                series
            })
            .collect();
        if rows.windows(2).any(|pair| pair[0].data.len() != pair[1].data.len()) {
            return Err(model_error("Data arrays must have the same length"));
        }
        Ok(rows)
    }

    fn set_status(&mut self, status: i64) {
        for w in self.weights.iter().chain(&self.biases).flatten() {
            self.m[*w].status = Some(status);
        }
    }

    /// What [`Brain::think`] does before the solve: give the inputs their
    /// values, select steady-state simulation with data (IMODE 2) and hold
    /// every weight and bias.
    pub fn prepare_think<S: Into<Series> + Clone>(&mut self, inputs: &[S]) -> Result<()> {
        let inputs = Brain::rows(inputs)?;
        if inputs.len() != self.input.len() {
            return Err(model_error("Inconsistent number of inputs"));
        }
        for (p, row) in self.input.iter().zip(inputs) {
            self.m[*p].value.set(row);
        }
        self.m.options.imode = 2;
        self.set_status(0);
        Ok(())
    }

    /// Calculate the outputs for input data: one row per input node, one
    /// column per data set. Returns one row per output node.
    pub fn think<S: Into<Series> + Clone>(&mut self, inputs: &[S]) -> Result<Vec<Vec<f64>>> {
        self.prepare_think(inputs)?;
        self.m.solve(SolveArgs { disp: false, debug: 1 })?;
        Ok(self.result())
    }

    /// The values of the outputs after a solve, one row per output node.
    pub fn result(&self) -> Vec<Vec<f64>> {
        self.output.iter().map(|o| self.m[*o].value.to_vec()).collect()
    }

    /// What [`Brain::learn`] does before the solve: give the inputs and
    /// outputs their values, select the objective and let the solver
    /// adjust every weight and bias.
    pub fn prepare_learn<S: Into<Series> + Clone, T: Into<Series> + Clone>(
        &mut self,
        inputs: &[S],
        outputs: &[T],
        obj: i64,
        gap: f64,
    ) -> Result<()> {
        let inputs = Brain::rows(inputs)?;
        let outputs = Brain::rows(outputs)?;
        let sets = |rows: &[Series]| rows.first().map(|r| r.data.len()).unwrap_or(0);
        if sets(&inputs) != sets(&outputs) {
            return Err(model_error("Inconsistent number of datasets"));
        }
        if inputs.len() != self.input.len() {
            return Err(model_error("Inconsistent number of inputs"));
        }
        if outputs.len() != self.output.len() {
            return Err(model_error("Inconsistent number of outputs"));
        }
        for (p, row) in self.input.iter().zip(inputs) {
            self.m[*p].value.set(row);
        }
        for (o, row) in self.output.iter().zip(outputs) {
            self.m[*o].value.set(row);
            if obj == 1 {
                self.m[*o].meas_gap = Some(gap);
            }
        }
        self.m.options.imode = 2;
        self.m.options.ev_type = obj;
        self.m.options.reduce = 3;
        self.set_status(1);
        Ok(())
    }

    /// Train the network: adjust the weights and biases so that the
    /// outputs match `outputs` for `inputs`. Both have one row per node
    /// and one column per data set.
    pub fn learn<S: Into<Series> + Clone, T: Into<Series> + Clone>(
        &mut self,
        inputs: &[S],
        outputs: &[T],
        args: Learn,
    ) -> Result<()> {
        self.prepare_learn(inputs, outputs, args.obj, args.gap)?;
        self.m.solve(SolveArgs { disp: args.disp, debug: 1 })
    }

    /// Change every weight by a random part of up to `percent` percent of
    /// its value, in either direction. A network is not convex: this can
    /// move the next `learn` to another region.
    pub fn shake(&mut self, percent: f64) {
        for w in self.weights.iter().flatten() {
            let value = self.m[*w].value.last();
            let moved = value * (1.0 + (1.0 - 2.0 * self.rng.rand()) * percent / 100.0);
            self.m[*w].value.set(moved);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generator_repeats_for_a_seed_and_stays_in_range() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        let mut c = Rng::new(43);
        let xs: Vec<f64> = (0..1000).map(|_| a.rand()).collect();
        let ys: Vec<f64> = (0..1000).map(|_| b.rand()).collect();
        let zs: Vec<f64> = (0..1000).map(|_| c.rand()).collect();
        assert_eq!(xs, ys);
        assert_ne!(xs, zs);
        assert!(xs.iter().all(|x| (0.0..1.0).contains(x)));
        let mean = xs.iter().sum::<f64>() / 1000.0;
        assert!((mean - 0.5).abs() < 0.05, "mean {mean}");
    }

    #[test]
    fn a_layer_counts_its_nodes() {
        let layer = Layer::new().linear(1).relu(2).tanh(3).sigmoid(4).gaussian(5).bent(6).leaky(7);
        assert_eq!(layer.size(), 28);
        assert_eq!(layer.ltype, LayerType::Dense);
    }
}
