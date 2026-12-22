"""Export a trained scikit-learn (or Keras, or linear-tree) model to the JSON
that `gekko::ml` reads (format "gekko-ml", version 1).

NOT RUN AGAINST SCIKIT-LEARN. scikit-learn, TensorFlow and linear-tree were
not installed where this tool was written. It was written against the
attributes that gekko/ML.py itself reads from a trained model (`alpha_`,
`X_train_`, `L_`, `kernel_`, `dual_coef_`, `support_vectors_`, `coefs_`,
`intercepts_`, `tree_`, `estimators_`, ...), and it was executed only on
stand-in objects that carry those attributes under the scikit-learn class
names (tools/freeze_ml.py). Check the first export of each model type
against Python GEKKO before relying on it.

Development tool only. The Rust crate never runs it.

Use from Python:

    from export_sklearn import export_model, export_scaled, save
    save(export_model(gpr), 'gpr.json')
    save(export_scaled(export_model(svr), scaler_x, scaler_y), 'svr_scaled.json')

or from a shell, with models stored by pickle or joblib:

    python export_sklearn.py model.pkl -o model.json
    python export_sklearn.py model.pkl --scaler-x sx.pkl --scaler-y sy.pkl -o model.json

Numbers keep their Python type: an `int` is written without a decimal
point and read by Rust as an integer, exactly as ML.py would pass it into
the model text. Arrays are written with `tolist()`.

The model type is chosen by the class name, so nothing is imported from
scikit-learn here:

    GaussianProcessRegressor   -> "gpr"
    SVR                        -> "svr"
    MLPRegressor               -> "nn_sklearn"
    LinearRegression (and any linear model with 2-D coef_) -> "linear_regression"
    DecisionTreeRegressor      -> "decision_tree"
    RandomForestRegressor      -> "random_forest"
    GradientBoostingRegressor  -> "gradient_booster"
    LinearTreeRegressor        -> "linear_tree"
    a Keras model (has .layers)-> "nn_tf"
    StandardScaler / MinMaxScaler -> scalers of "scaled"

The schema is documented in the module documentation of src/ml.rs.
"""
import json
import sys

FORMAT = 'gekko-ml'
VERSION = 1


def _num(v):
    """A Python int or float from a Python or NumPy scalar."""
    if hasattr(v, 'item'):
        v = v.item()
    if isinstance(v, bool):
        return int(v)
    if not isinstance(v, (int, float)):
        raise TypeError('not a number: %r' % (v,))
    return v


def _list(a):
    """Nested lists of Python numbers from an array or a sequence."""
    if hasattr(a, 'tolist'):
        a = a.tolist()
    if isinstance(a, (list, tuple)):
        return [_list(v) for v in a]
    return _num(a)


def _dtype(a):
    """'float32' for single precision arrays, else 'float64'."""
    return 'float32' if str(getattr(a, 'dtype', '')) == 'float32' else 'float64'


def _head(kind):
    return {'format': FORMAT, 'version': VERSION, 'type': kind}


# ------------------------------------------------------------------ kernels

def export_kernel(kernel):
    """A kernel of sklearn.gaussian_process.kernels, read as ML.py reads it:
    by its class and its get_params()."""
    name = type(kernel).__name__
    p = kernel.get_params()
    if name == 'RBF':
        return {'type': 'rbf', 'length_scale': _list(p['length_scale'])}
    if name == 'Matern':
        return {'type': 'matern', 'length_scale': _list(p['length_scale']), 'nu': _num(p['nu'])}
    if name == 'ConstantKernel':
        return {'type': 'constant', 'constant_value': _num(p['constant_value'])}
    if name == 'WhiteKernel':
        return {'type': 'white', 'noise_level': _num(p['noise_level'])}
    if name == 'RationalQuadratic':
        return {'type': 'rational_quadratic', 'alpha': _num(p['alpha']), 'length_scale': _num(p['length_scale'])}
    if name == 'ExpSineSquared':
        return {'type': 'exp_sine_squared', 'periodicity': _num(p['periodicity']),
                'length_scale': _num(p['length_scale'])}
    if name == 'DotProduct':
        return {'type': 'dot_product', 'sigma_0': _num(p['sigma_0'])}
    if name == 'Sum':
        return {'type': 'sum', 'k1': export_kernel(p['k1']), 'k2': export_kernel(p['k2'])}
    if name == 'Product':
        return {'type': 'product', 'k1': export_kernel(p['k1']), 'k2': export_kernel(p['k2'])}
    if name == 'Exponentiation':
        return {'type': 'exponentiation', 'kernel': export_kernel(p['kernel']), 'exponent': _num(p['exponent'])}
    raise ValueError('kernel %s is not supported by gekko/ML.py' % name)


# ------------------------------------------------------------------- models

def export_gpr(model):
    """sklearn.gaussian_process.GaussianProcessRegressor."""
    import numpy as np
    out = _head('gpr')
    out['alpha'] = _list(np.reshape(model.alpha_, len(model.alpha_)))
    out['x_train'] = _list(model.X_train_)
    out['l'] = _list(model.L_)
    # ML.py uses numpy.linalg.inv(L_): stored so that Rust writes the same digits
    out['l_inv'] = _list(np.linalg.inv(model.L_))
    out['normalize_y'] = bool(model.normalize_y)
    if model.normalize_y:
        out['y_train_std'] = _num(np.reshape(model._y_train_std, 1)[0])
        out['y_train_mean'] = _num(np.reshape(model._y_train_mean, 1)[0])
    else:
        out['y_train_std'] = 1.0
        out['y_train_mean'] = 0.0
    out['kernel'] = export_kernel(model.kernel_)
    return out


def export_svr(model):
    """sklearn.svm.SVR."""
    out = _head('svr')
    out['kernel'] = model.kernel
    out['dual_coef'] = _list(model.dual_coef_[0])
    out['intercept'] = _num(model.intercept_[0])
    out['gamma'] = _num(model._gamma)
    out['support_vectors'] = _list(model.support_vectors_)
    out['degree'] = _num(model.degree)
    out['coef0'] = _num(model.coef0)
    out['epsilon'] = _num(model.epsilon)
    return out


def export_mlp(model):
    """sklearn.neural_network.MLPRegressor."""
    out = _head('nn_sklearn')
    out['activation'] = model.activation
    hidden = model.hidden_layer_sizes
    out['hidden_layer_sizes'] = _list(hidden) if hasattr(hidden, '__len__') else [_num(hidden)]
    out['n_in'] = _num(model.n_features_in_)
    out['n_out'] = _num(model.n_outputs_)
    out['dtype'] = _dtype(model.coefs_[0])
    out['coefs'] = [_list(w) for w in model.coefs_]
    out['intercepts'] = [_list(b) for b in model.intercepts_]
    return out


def export_keras(model):
    """A Keras model of Dense layers (and Dropout or Input layers, which
    ML.py skips by their names)."""
    out = _head('nn_tf')
    layers = []
    dtype = 'float32'
    for layer in model.layers:
        item = {'name': layer.name}
        if 'dropout' not in layer.name and 'input' not in layer.name:
            w = layer.weights[0].numpy()
            b = layer.weights[1].numpy()
            dtype = _dtype(w)
            item['activation'] = layer.get_config()['activation']
            item['weights'] = _list(w)
            item['bias'] = _list(b)
        layers.append(item)
    out['dtype'] = dtype
    out['layers'] = layers
    return out


def export_linear(model):
    """sklearn.linear_model.LinearRegression fitted with y of shape (n, 1):
    ML.py reads coef_[0] and intercept_[0]."""
    import numpy as np
    if np.ndim(model.coef_) != 2 or np.ndim(model.intercept_) != 1:
        raise ValueError('fit the model with y of shape (n, 1): gekko/ML.py reads coef_[0] and intercept_[0]')
    out = _head('linear_regression')
    out['coef'] = _list(model.coef_[0])
    out['intercept'] = _num(model.intercept_[0])
    return out


def export_tree_structure(tree):
    """The arrays of sklearn.tree._tree.Tree that ML.py walks."""
    return {
        'children_left': _list(tree.children_left),
        'children_right': _list(tree.children_right),
        'feature': _list(tree.feature),
        'threshold': _list(tree.threshold),
        # ML.py uses value[i].flatten()[0]: one output
        'value': [_num(tree.value[i].flatten()[0]) for i in range(len(tree.children_left))],
        'n_node_samples': _list(tree.n_node_samples),
    }


def _tree_options(out, ifo, eps):
    if ifo is not None:
        out['ifo'] = ifo
    if eps is not None:
        out['eps'] = eps
    return out


def export_decision_tree(model, ifo=None, eps=None):
    """sklearn.tree.DecisionTreeRegressor."""
    out = _head('decision_tree')
    out['tree'] = export_tree_structure(model.tree_)
    return _tree_options(out, ifo, eps)


def export_random_forest(model, ifo=None, eps=None):
    """sklearn.ensemble.RandomForestRegressor."""
    out = _head('random_forest')
    out['estimators'] = [export_tree_structure(e.tree_) for e in model.estimators_]
    return _tree_options(out, ifo, eps)


def export_gradient_booster(model, ifo=None, eps=None):
    """sklearn.ensemble.GradientBoostingRegressor."""
    out = _head('gradient_booster')
    out['f0'] = _num(model.init_.constant_[0][0])
    out['learning_rate'] = _num(model.learning_rate)
    out['estimators'] = [export_tree_structure(e[0].tree_) for e in model.estimators_]
    return _tree_options(out, ifo, eps)


def export_linear_tree(model, ifo=None, eps=None):
    """lineartree.LinearTreeRegressor, read through summary() as ML.py does."""
    out = _head('linear_tree')
    nodes = []
    summary = model.summary()
    for key in summary:
        node = summary[key]
        item = {'id': _num(key)}
        if 'children' in node:
            item['col'] = _num(node['col'])
            item['th'] = _num(node['th'])
            item['children'] = [_num(node['children'][0]), _num(node['children'][1])]
        else:
            item['coef'] = _list(node['models'].coef_)
            item['intercept'] = _num(node['models'].intercept_)
        nodes.append(item)
    out['nodes'] = nodes
    return _tree_options(out, ifo, eps)


def export_scaler(scaler):
    """StandardScaler or MinMaxScaler, or None."""
    if scaler is None:
        return None
    import numpy as np
    name = type(scaler).__name__
    if name == 'StandardScaler':
        return {'type': 'standard', 'mean': _list(np.array([scaler.mean_]).flatten()),
                'scale': _list(np.array([scaler.scale_]).flatten())}
    if name == 'MinMaxScaler':
        return {'type': 'minmax', 'data_min': _list(scaler.data_min_), 'data_max': _list(scaler.data_max_)}
    raise ValueError('scaler %s is not supported by gekko/ML.py' % name)


EXPORTERS = {
    'GaussianProcessRegressor': export_gpr,
    'SVR': export_svr,
    'MLPRegressor': export_mlp,
    'LinearRegression': export_linear,
    'DecisionTreeRegressor': export_decision_tree,
    'RandomForestRegressor': export_random_forest,
    'GradientBoostingRegressor': export_gradient_booster,
    'LinearTreeRegressor': export_linear_tree,
}


def export_model(model, **options):
    """The JSON object (a dict) of a trained model. `ifo` and `eps` may be
    given for the tree models; they are the arguments of the same names
    of the Gekko_* classes."""
    name = type(model).__name__
    if name in EXPORTERS:
        return EXPORTERS[name](model, **options)
    if hasattr(model, 'layers'):
        return export_keras(model)
    if hasattr(model, 'coef_') and hasattr(model, 'intercept_'):
        return export_linear(model)
    raise ValueError('model %s is not supported by gekko/ML.py' % name)


# ----------------------------------------------------------------- wrappers
# Each takes exported models (dicts from export_model), as the Gekko_*
# wrapper classes take Gekko_* models.

def export_scaled(model, scaler_x=None, scaler_y=None):
    """Gekko_Scaled_Model(gmodel, scaler_x, scaler_y)."""
    out = _head('scaled')
    out['model'] = model
    out['scaler_x'] = export_scaler(scaler_x)
    out['scaler_y'] = export_scaler(scaler_y)
    return out


def export_delta(model, X, s):
    """Delta(model, m, X, s). (X'X)^-1 is stored as numpy computes it."""
    import numpy as np
    X = np.asarray(X)
    out = _head('delta')
    out['model'] = model
    out['x'] = _list(X)
    out['g'] = _list(np.linalg.inv(np.dot(X.T, X)))
    out['s'] = _num(s)
    return out


def export_bootstrap(models):
    """Bootstrap(models, m)."""
    out = _head('bootstrap')
    out['models'] = list(models)
    return out


def export_conformist(model, u):
    """Conformist(model, m, u)."""
    out = _head('conformist')
    out['model'] = model
    out['u'] = _num(u)
    return out


def save(data, path):
    """Write an exported model to a file."""
    with open(path, 'w', newline='\n') as f:
        json.dump(data, f, indent=1)
        f.write('\n')


def _load(path):
    try:
        import joblib
        return joblib.load(path)
    except ImportError:
        import pickle
        with open(path, 'rb') as f:
            return pickle.load(f)


def main(argv):
    import argparse
    parser = argparse.ArgumentParser(description='Export a trained model to gekko-ml JSON (version %d).' % VERSION)
    parser.add_argument('model', help='pickle or joblib file of the trained model')
    parser.add_argument('-o', '--output', required=True, help='JSON file to write')
    parser.add_argument('--scaler-x', help='pickle or joblib file of the input scaler')
    parser.add_argument('--scaler-y', help='pickle or joblib file of the output scaler')
    parser.add_argument('--ifo', type=int, choices=[2, 3], help='tree models: if2 or if3')
    parser.add_argument('--eps', type=float, help='tree models: margin at a threshold')
    args = parser.parse_args(argv)
    options = {}
    if args.ifo is not None:
        options['ifo'] = args.ifo
    if args.eps is not None:
        options['eps'] = args.eps
    data = export_model(_load(args.model), **options)
    if args.scaler_x or args.scaler_y:
        data = export_scaled(data,
                             _load(args.scaler_x) if args.scaler_x else None,
                             _load(args.scaler_y) if args.scaler_y else None)
    save(data, args.output)
    print('wrote %s (%s)' % (args.output, data['type']))


if __name__ == '__main__':
    main(sys.argv[1:])
