"""Freeze reference files from Python GEKKO's ML module for tests/ml.rs.

Development tool only. The Rust crate never runs it and the tests do not
need Python: the files it writes are committed under tests/fixtures.

    python tools/freeze_ml.py              # every case
    python tools/freeze_ml.py gpr_rbf      # cases whose name starts with a word

scikit-learn, scipy, TensorFlow, gpflow and linear-tree are not installed
here. gekko/ML.py is the real module; the trained models given to it are
STAND-INS: small objects defined in this file that carry the attributes
ML.py reads, under the scikit-learn class names. Their numbers are made
with NumPy (a Gaussian process is really fitted: Cholesky factor and
weights of the kernel matrix), so every prediction also has a value that
NumPy computed without GEKKO.

For each case:

    tests/fixtures/ml_<case>/case.json     the model as tools/export_sklearn.py
                                           writes it, the inputs, the call,
                                           and NumPy's value of each output
    tests/fixtures/ml_<case>/ml_<case>.apm ... the files Python GEKKO gave apm
    tests/fixtures/ml_<case>/expected.json the values after the solve
"""
import json
import math
import os
import shutil
import sys
import types

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.environ.get('GEKKO_REPO') or os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, REPO)          # use the GEKKO source of the repository
sys.path.insert(0, HERE)

import numpy as np                 # noqa: E402
from gekko import GEKKO            # noqa: E402
import frozen_solver                # noqa: E402,F401  IPOPT unless a model selects a solver
import gekko.ML as ML              # noqa: E402
import export_sklearn as ex        # noqa: E402

OUT = os.path.join(os.path.dirname(HERE), 'tests', 'fixtures')


# ------------------------------------------------------- stand-in: kernels
# Class names and get_params() as in sklearn.gaussian_process.kernels.
# __call__ is this file's own NumPy evaluation of the kernel.

def _dist2(X, Y, scale):
    d = (X[:, None, :] - Y[None, :, :]) / scale
    return np.sum(d * d, axis=2)


class _Kernel:
    def get_params(self):
        return dict(self.params)

    def __add__(self, other):
        return Sum(self, other)

    def __mul__(self, other):
        return Product(self, other)


class RBF(_Kernel):
    def __init__(self, length_scale=1.0):
        self.params = {'length_scale': length_scale}

    def __call__(self, X, Y=None):
        Y = X if Y is None else Y
        return np.exp(-0.5 * _dist2(X, Y, np.asarray(self.params['length_scale'], dtype=float)))


class Matern(_Kernel):
    def __init__(self, length_scale=1.0, nu=1.5):
        self.params = {'length_scale': length_scale, 'nu': nu}

    def __call__(self, X, Y=None):
        Y = X if Y is None else Y
        d = np.sqrt(_dist2(X, Y, np.asarray(self.params['length_scale'], dtype=float)))
        nu = self.params['nu']
        if nu == 0.5:
            return np.exp(-d)
        if nu == 1.5:
            return (1 + math.sqrt(3) * d) * np.exp(-math.sqrt(3) * d)
        if nu == 2.5:
            return (1 + math.sqrt(5) * d + 5.0 / 3.0 * d * d) * np.exp(-math.sqrt(5) * d)
        raise ValueError('nu')


class ConstantKernel(_Kernel):
    def __init__(self, constant_value=1.0):
        self.params = {'constant_value': constant_value}

    def __call__(self, X, Y=None):
        Y = X if Y is None else Y
        return np.full((len(X), len(Y)), float(self.params['constant_value']))


class WhiteKernel(_Kernel):
    def __init__(self, noise_level=1.0):
        self.params = {'noise_level': noise_level}

    def __call__(self, X, Y=None):
        if Y is None:
            return float(self.params['noise_level']) * np.eye(len(X))
        return np.zeros((len(X), len(Y)))


class RationalQuadratic(_Kernel):
    def __init__(self, length_scale=1.0, alpha=1.0):
        self.params = {'length_scale': length_scale, 'alpha': alpha}

    def __call__(self, X, Y=None):
        Y = X if Y is None else Y
        a = float(self.params['alpha'])
        return (1 + _dist2(X, Y, float(self.params['length_scale'])) / (2 * a)) ** (-a)


class ExpSineSquared(_Kernel):
    def __init__(self, length_scale=1.0, periodicity=1.0):
        self.params = {'length_scale': length_scale, 'periodicity': periodicity}

    def __call__(self, X, Y=None):
        Y = X if Y is None else Y
        d = np.sqrt(_dist2(X, Y, 1.0))
        return np.exp(-2 * np.sin(np.pi * d / float(self.params['periodicity'])) ** 2
                      / float(self.params['length_scale']) ** 2)


class DotProduct(_Kernel):
    def __init__(self, sigma_0=1.0):
        self.params = {'sigma_0': sigma_0}

    def __call__(self, X, Y=None):
        Y = X if Y is None else Y
        return float(self.params['sigma_0']) ** 2 + X @ Y.T


class Sum(_Kernel):
    def __init__(self, k1, k2):
        self.params = {'k1': k1, 'k2': k2}

    def __call__(self, X, Y=None):
        return self.params['k1'](X, Y) + self.params['k2'](X, Y)


class Product(_Kernel):
    def __init__(self, k1, k2):
        self.params = {'k1': k1, 'k2': k2}

    def __call__(self, X, Y=None):
        return self.params['k1'](X, Y) * self.params['k2'](X, Y)


class Exponentiation(_Kernel):
    def __init__(self, kernel, exponent):
        self.params = {'kernel': kernel, 'exponent': exponent}

    def __call__(self, X, Y=None):
        return self.params['kernel'](X, Y) ** self.params['exponent']


# ML.py compares types with instances made from `gp.kernels.<Class>(...)`
ML.gp = types.SimpleNamespace(kernels=types.SimpleNamespace(
    RBF=RBF, Matern=Matern, ConstantKernel=ConstantKernel, WhiteKernel=WhiteKernel,
    RationalQuadratic=RationalQuadratic, ExpSineSquared=ExpSineSquared, DotProduct=DotProduct,
    Sum=Sum, Product=Product, Exponentiation=Exponentiation))


# -------------------------------------------------------- stand-in: models

class GaussianProcessRegressor:
    """Fitted as scikit-learn fits a fixed kernel: L_ L_' = K + alpha I,
    alpha_ = K^-1 y."""

    def __init__(self, kernel, X, y, alpha=1e-8, normalize_y=False):
        X = np.array(X)
        y = np.array(y, dtype=float)
        self.normalize_y = normalize_y
        if normalize_y:
            self._y_train_mean = np.mean(y, axis=0)
            self._y_train_std = np.std(y, axis=0)
            y = (y - self._y_train_mean) / self._y_train_std
        self.kernel_ = kernel
        self.X_train_ = X
        K = kernel(X.astype(float)) + alpha * np.eye(len(X))
        self.L_ = np.linalg.cholesky(K)
        self.alpha_ = np.linalg.solve(K, y)

    def numpy_predict(self, x):
        x = np.array([x], dtype=float)
        X = self.X_train_.astype(float)
        ks = self.kernel_(x, X)[0]
        std_y = float(np.reshape(self._y_train_std, 1)[0]) if self.normalize_y else 1.0
        mean_y = float(np.reshape(self._y_train_mean, 1)[0]) if self.normalize_y else 0.0
        mean = float(ks @ self.alpha_) * std_y + mean_y
        v = np.linalg.solve(self.L_, ks)
        var = float(self.kernel_(x)[0, 0] - v @ v)
        return mean, math.sqrt(max(var, 0.0)) * std_y


class SVR:
    def __init__(self, kernel, support_vectors, dual_coef, intercept, gamma=0.5, degree=3, coef0=0.0, epsilon=0.1):
        self.kernel = kernel
        self.support_vectors_ = np.array(support_vectors, dtype=float)
        self.dual_coef_ = np.array([dual_coef], dtype=float)
        self.intercept_ = np.array([intercept], dtype=float)
        self._gamma = gamma
        self.degree = degree
        self.coef0 = coef0
        self.epsilon = epsilon

    def numpy_predict(self, x):
        x = np.array(x, dtype=float)
        total = 0.0
        for a, sv in zip(self.dual_coef_[0], self.support_vectors_):
            if self.kernel == 'rbf':
                k = math.exp(-self._gamma * float(np.sum((x - sv) ** 2)))
            elif self.kernel == 'poly':
                k = (self._gamma * float(x @ sv) + self.coef0) ** self.degree
            elif self.kernel == 'linear':
                k = float(x @ sv)
            else:
                k = math.tanh(self._gamma * float(x @ sv) + self.coef0)
            total += a * k
        return total + float(self.intercept_[0])


def _activate(name, z):
    if name == 'relu':
        return np.maximum(z, 0)
    if name in ('sigmoid', 'logistic'):
        return 1 / (1 + np.exp(-z))
    if name == 'tanh':
        return np.tanh(z)
    if name == 'softsign':
        return z / (np.abs(z) + 1)
    if name == 'exponential':
        return np.exp(z)
    if name == 'softplus':
        return np.log(np.exp(z) + 1)
    if name == 'elu':
        return np.where(z > 0, z, np.exp(z) - 1)
    if name == 'selu':
        return 1.05070098 * np.where(z > 0, z, 1.67326324 * (np.exp(z) - 1))
    return z


class MLPRegressor:
    def __init__(self, coefs, intercepts, activation, dtype=float):
        self.coefs_ = [np.array(w, dtype=dtype) for w in coefs]
        self.intercepts_ = [np.array(b, dtype=dtype) for b in intercepts]
        self.hidden_layer_sizes = tuple(len(b) for b in intercepts[:-1])
        self.n_features_in_ = self.coefs_[0].shape[0]
        self.n_outputs_ = self.coefs_[-1].shape[1]
        self.activation = activation

    def numpy_predict(self, x):
        a = np.array(x, dtype=float)
        for k, (w, b) in enumerate(zip(self.coefs_, self.intercepts_)):
            a = a @ w.astype(float) + b.astype(float)
            if k < len(self.coefs_) - 1:
                a = _activate(self.activation, a)      # scikit-learn's meaning of the name
        return [float(v) for v in a]


class _Tensor:
    def __init__(self, a):
        self.a = a

    def numpy(self):
        return self.a


class KerasLayer:
    def __init__(self, name, weights=None, bias=None, activation='linear', dtype=np.float32):
        self.name = name
        self.activation = activation
        self.weights = [] if weights is None else [_Tensor(np.array(weights, dtype=dtype)),
                                                    _Tensor(np.array(bias, dtype=dtype))]

    def get_config(self):
        return {'name': self.name, 'activation': self.activation}


class KerasModel:
    def __init__(self, layers):
        self.layers = layers

    def numpy_predict(self, x):
        a = np.array(x, dtype=float)
        for layer in self.layers:
            if layer.weights:
                a = _activate(layer.activation,
                              a @ layer.weights[0].numpy().astype(float) + layer.weights[1].numpy().astype(float))
        return float(a[0])


class LinearRegression:
    def __init__(self, coef, intercept):
        self.coef_ = np.array([coef], dtype=float)
        self.intercept_ = np.array([intercept], dtype=float)

    def numpy_predict(self, x):
        return float(np.array(x, dtype=float) @ self.coef_[0] + self.intercept_[0])


class Tree:
    """The arrays of sklearn.tree._tree.Tree from a nested description:
    {'f': feature, 't': threshold, 'l': left, 'r': right} or
    {'v': value, 'n': samples}. Nodes are numbered depth first, left first."""

    def __init__(self, spec):
        self.spec = spec
        rows = []

        def add(node):
            i = len(rows)
            rows.append(None)
            if 'v' in node:
                rows[i] = (-1, -1, -2, -2.0, node['v'], node['n'])
                return i, node['n']
            left, nl = add(node['l'])
            right, nr = add(node['r'])
            rows[i] = (left, right, node['f'], node['t'], 0.5 * (node_value(node['l']) + node_value(node['r'])),
                       nl + nr)
            return i, nl + nr

        def node_value(node):
            return node['v'] if 'v' in node else 0.5 * (node_value(node['l']) + node_value(node['r']))

        add(spec)
        self.children_left = np.array([r[0] for r in rows], dtype=np.int64)
        self.children_right = np.array([r[1] for r in rows], dtype=np.int64)
        self.feature = np.array([r[2] for r in rows], dtype=np.int64)
        self.threshold = np.array([r[3] for r in rows], dtype=float)
        self.value = np.array([r[4] for r in rows], dtype=float).reshape(-1, 1, 1)
        self.n_node_samples = np.array([r[5] for r in rows], dtype=np.int64)

    def leaf(self, x):
        node = self.spec
        while 'v' not in node:
            node = node['l'] if x[node['f']] <= node['t'] else node['r']
        return node


class DecisionTreeRegressor:
    def __init__(self, spec):
        self.tree_ = Tree(spec)

    def numpy_predict(self, x):
        return float(self.tree_.leaf(x)['v'])

    def numpy_proba(self, x):
        return self.tree_.leaf(x)['n'] / int(self.tree_.n_node_samples[0])


class RandomForestRegressor:
    def __init__(self, specs):
        self.estimators_ = [DecisionTreeRegressor(s) for s in specs]

    def numpy_predict(self, x):
        return float(np.mean([e.numpy_predict(x) for e in self.estimators_]))


class GradientBoostingRegressor:
    def __init__(self, f0, learning_rate, specs):
        self.init_ = types.SimpleNamespace(constant_=np.array([[f0]], dtype=float))
        self.learning_rate = learning_rate
        self.estimators_ = np.array([[DecisionTreeRegressor(s)] for s in specs], dtype=object)

    def numpy_predict(self, x):
        return float(self.init_.constant_[0][0] + self.learning_rate * sum(e[0].numpy_predict(x) for e in self.estimators_))


class LinearTreeRegressor:
    """summary() as lineartree gives it: split nodes have col, th and
    children, leaves have a fitted linear model."""

    def __init__(self, spec):
        self.spec = spec
        self.nodes = {}

        def add(node):
            i = len(self.nodes)
            self.nodes[i] = None
            if 'coef' in node:
                self.nodes[i] = {'loss': 0.0, 'samples': 10, 'models': types.SimpleNamespace(
                    coef_=np.array(node['coef'], dtype=float), intercept_=np.float64(node['b']))}
            else:
                left = add(node['l'])
                right = add(node['r'])
                self.nodes[i] = {'col': node['f'], 'th': node['t'], 'loss': 0.0, 'samples': 20,
                                 'children': (left, right), 'models': None}
            return i

        add(spec)

    def summary(self):
        return self.nodes

    def numpy_predict(self, x):
        node = self.spec
        while 'coef' not in node:
            node = node['l'] if x[node['f']] <= node['t'] else node['r']
        return float(np.array(node['coef']) @ np.array(x, dtype=float) + node['b'])


class StandardScaler:
    def __init__(self, mean, scale):
        self.mean_ = np.array(mean, dtype=float)
        self.scale_ = np.array(scale, dtype=float)

    def forward(self, x):
        return (np.array(x, dtype=float) - self.mean_) / self.scale_

    def back(self, y):
        return np.array(y, dtype=float) * self.scale_ + self.mean_

    def back_std(self, s):
        return np.array(s, dtype=float) * self.scale_


class MinMaxScaler:
    def __init__(self, data_min, data_max):
        self.data_min_ = np.array(data_min, dtype=float)
        self.data_max_ = np.array(data_max, dtype=float)

    def forward(self, x):
        return (np.array(x, dtype=float) - self.data_min_) / (self.data_max_ - self.data_min_)

    def back(self, y):
        return np.array(y, dtype=float) * (self.data_max_ - self.data_min_) + self.data_min_

    def back_std(self, s):
        return np.array(s, dtype=float) * (self.data_max_ - self.data_min_)


ML.StandardScaler = StandardScaler
ML.MinMaxScaler = MinMaxScaler


# ------------------------------------- stand-in: scipy.stats.t.isf for Delta
# Student's t by numerical integration of its density and bisection: slow
# and independent of the continued fraction the Rust module uses.

def _t_sf(t, df):
    n = 20000
    x = np.linspace(0.0, t, n + 1)
    c = math.exp(math.lgamma((df + 1) / 2) - math.lgamma(df / 2)) / math.sqrt(df * math.pi)
    f = c * (1 + x * x / df) ** (-(df + 1) / 2)
    area = (t / n) / 3 * (f[0] + f[-1] + 4 * np.sum(f[1:-1:2]) + 2 * np.sum(f[2:-1:2]))
    return 0.5 - float(area)


def t_isf(q, df):
    lo, hi = 0.0, 200.0
    for _ in range(200):
        mid = 0.5 * (lo + hi)
        if _t_sf(mid, df) > q:
            lo = mid
        else:
            hi = mid
    return 0.5 * (lo + hi)


T_USED = {}


def _isf(q, df):
    T_USED['t'] = t_isf(q, df)
    return T_USED['t']


ML.ss = types.SimpleNamespace(t=types.SimpleNamespace(isf=_isf))


# -------------------------------------------------------------------- cases
# A case builds (Gekko_* object, exported JSON, NumPy value of each output)
# for a GEKKO model `m` and the inputs `x` (numbers).

CASES = {}


def case(inputs, call='predict', **args):
    def register(fn):
        CASES[fn.__name__] = (fn, inputs, call, args)
        return fn
    return register


XT1 = [[0.0], [0.4], [0.9], [1.5], [2.0]]
YT1 = [0.1, 0.5, 0.8, 0.3, -0.2]
XT2 = [[0.0, 1.0], [0.5, 0.2], [1.0, 0.8], [1.5, 0.1], [2.0, 1.2], [0.3, 0.6]]
YT2 = [0.2, 0.7, 1.1, 0.4, -0.3, 0.6]


def gpr_case(kernel, X, y, std, normalize_y=False, alpha=1e-6):
    def build(m, x):
        gpr = GaussianProcessRegressor(kernel, X, y, alpha=alpha, normalize_y=normalize_y)
        mean, sd = gpr.numpy_predict(x)
        return ML.Gekko_GPR(gpr, m), ex.export_model(gpr), [mean, sd] if std else [mean]
    return build


def add_gpr(name, kernel, X, y, inputs, std=False, **kw):
    fn = gpr_case(kernel, X, y, std, **kw)
    fn.__name__ = name
    case(inputs, 'std' if std else 'predict')(fn)


add_gpr('gpr_rbf', RBF(np.float64(0.7)), XT1, YT1, [0.65])
add_gpr('gpr_rbf_std', RBF(np.float64(0.7)), XT1, YT1, [0.65], std=True)
add_gpr('gpr_rbf_aniso', RBF(np.array([0.8, 1.3])), XT2, YT2, [0.7, 0.5], std=True, normalize_y=True)
add_gpr('gpr_matern_iso',
        Matern(np.float64(0.9), nu=0.5) + Matern(np.float64(1.1), nu=1.5) + Matern(np.float64(0.6), nu=2.5),
        XT1, YT1, [1.2], std=True)
add_gpr('gpr_matern_aniso',
        Matern(np.array([0.9, 1.4]), nu=0.5) + Matern(np.array([1.1, 0.7]), nu=1.5)
        + Matern(np.array([0.6, 1.9]), nu=2.5),
        XT2, YT2, [0.7, 0.5], std=True)
add_gpr('gpr_const_rbf_white',
        ConstantKernel(np.float64(1.7)) * RBF(np.float64(0.6)) + WhiteKernel(np.float64(0.05)),
        XT2, YT2, [1.1, 0.4], std=True, normalize_y=True)
add_gpr('gpr_rq_ess_dot',
        RationalQuadratic(length_scale=np.float64(0.8), alpha=np.float64(1.5))
        + ExpSineSquared(length_scale=np.float64(1.2), periodicity=np.float64(3.0)) * DotProduct(np.float64(0.5)),
        XT2, YT2, [0.9, 0.3], std=True, alpha=1e-4)
add_gpr('gpr_exponentiation', Exponentiation(RBF(np.float64(0.9)) + ConstantKernel(np.float64(0.2)), 2),
        XT1, YT1, [0.65], std=True)
add_gpr('gpr_exponentiation_nested',
        ConstantKernel(np.float64(0.5)) * Exponentiation(DotProduct(np.float64(1.0)), 2) + RBF(np.float64(0.5)),
        XT1, YT1, [0.65], alpha=1e-4)
# fixed hyperparameters keep the Python type they were given: integers
add_gpr('gpr_int', ConstantKernel(2) * RBF(1) + WhiteKernel(1), [[0], [1], [3], [4]], [1.0, 2.0, 0.5, 0.0],
        [2.0], std=True)
# products of sums: ML.py flattens these into another kernel (see the report)
add_gpr('gpr_sum_times', (ConstantKernel(np.float64(0.5)) + RBF(np.float64(0.9))) * Matern(np.float64(1.2), nu=1.5),
        XT1, YT1, [0.65])
add_gpr('gpr_times_sum', RBF(np.float64(0.9)) * (ConstantKernel(np.float64(0.5)) + Matern(np.float64(1.2), nu=1.5)),
        XT1, YT1, [0.65])
add_gpr('gpr_times_product',
        RBF(np.float64(0.9)) * Product(ConstantKernel(np.float64(0.5)), Matern(np.float64(1.2), nu=1.5)),
        XT1, YT1, [0.65])

SV2 = [[0.1, 0.9], [0.8, 0.3], [1.4, 1.1]]
DUAL = [0.75, -1.0, 0.4]


def add_svr(name, std=False, **kw):
    def build(m, x):
        svr = SVR(support_vectors=SV2, dual_coef=DUAL, intercept=0.35, **kw)
        value = svr.numpy_predict(x)
        return ML.Gekko_SVR(svr, m), ex.export_model(svr), [value, svr.epsilon] if std else [value]
    build.__name__ = name
    case([0.6, 0.7], 'std' if std else 'predict')(build)


add_svr('svr_rbf', kernel='rbf', gamma=0.8)
add_svr('svr_rbf_std', kernel='rbf', gamma=np.float64(0.8), std=True, epsilon=0.25)
add_svr('svr_poly', kernel='poly', gamma=0.5, degree=3, coef0=1.0)
add_svr('svr_linear', kernel='linear')
add_svr('svr_sigmoid', kernel='sigmoid', gamma=0.5, coef0=0.0)

W1 = [[0.4, -0.7, 0.2], [0.9, 0.3, -0.5]]
B1 = [0.1, -0.2, 0.3]
W2 = [[0.6, -0.4], [0.3, 0.8], [-0.9, 0.5]]
B2 = [0.05, -0.15]
W3 = [[1.2], [-0.7]]
B3 = [0.25]


def add_mlp(name, coefs, intercepts, activation, inputs, dtype=float):
    def build(m, x):
        mlp = MLPRegressor(coefs, intercepts, activation, dtype=dtype)
        return ML.Gekko_NN_Sklearn(mlp, m), ex.export_model(mlp), mlp.numpy_predict(x)
    build.__name__ = name
    case(inputs)(build)


add_mlp('nn_sk_tanh', [W1, W2, W3], [B1, B2, B3], 'tanh', [0.5, -0.3])
add_mlp('nn_sk_relu', [W1, W3[:1] * 3], [B1, B3], 'relu', [0.5, -0.3])
add_mlp('nn_sk_identity_two_outputs', [W1, W2], [B1, B2], 'identity', [0.5, -0.3])
# scikit-learn's name for the sigmoid is not known to ML.py: see the report
add_mlp('nn_sk_logistic', [W1, W2, W3], [B1, B2, B3], 'logistic', [0.5, -0.3])
add_mlp('nn_sk_no_hidden', [W1], [B1], 'tanh', [0.5, -0.3])
add_mlp('nn_sk_float32', [W1, W2, W3], [B1, B2, B3], 'tanh', [0.5, -0.3], dtype=np.float32)
# m.sum of a NumPy array is an expression up to 1000 terms and 15000
# characters, and a sum object past either limit
_rng = np.random.RandomState(3)
_WIDE = _rng.uniform(-1, 1, size=(460, 1)).tolist()
add_mlp('nn_sk_sum_long_text', [_WIDE], [[0.5]], 'identity', [round(0.001 * k, 3) for k in range(460)])
# 480 terms: fewer than 1000, but the text passes 15000 characters and m.sum makes a sum object
_WIDER = _rng.uniform(-1, 1, size=(480, 1)).tolist()
add_mlp('nn_sk_sum_over_limit', [_WIDER], [[0.5]], 'identity', [round(0.001 * k, 3) for k in range(480)])
add_mlp('nn_sk_sum_many_terms', [[[0.5]] * 1001], [[0.25]], 'identity', [round(0.001 * k, 3) for k in range(1001)])


def add_keras(name, activation, inputs=(0.5, -0.3)):
    def build(m, x):
        model = KerasModel([
            KerasLayer('input_layer'),
            KerasLayer('dense', W1, B1, activation),
            KerasLayer('dropout'),
            KerasLayer('dense_1', W2, B2, activation),
            KerasLayer('dense_2', W3, B3, 'linear'),
        ])
        return ML.Gekko_NN_TF(model, m), ex.export_model(model), [model.numpy_predict(x)]
    build.__name__ = name
    case(list(inputs))(build)


for _act in ['relu', 'sigmoid', 'tanh', 'softsign', 'exponential', 'softplus', 'elu', 'selu', 'linear']:
    add_keras('nn_tf_' + _act, _act)


@case([1.5, 0.4])
def linear_regression(m, x):
    lr = LinearRegression([0.8, -1.3], 0.45)
    return ML.Gekko_LinearRegression(lr, m), ex.export_model(lr), [lr.numpy_predict(x)]


@case([1.5, 0.4], 'std')
def linear_regression_std(m, x):
    lr = LinearRegression([0.8, -1.3], 0.45)
    return ML.Gekko_LinearRegression(lr, m), ex.export_model(lr), [lr.numpy_predict(x), 0.0]


TREE_A = {'f': 0, 't': 0.5,
          'l': {'v': 1.5, 'n': 6},
          'r': {'f': 1, 't': 1.25, 'l': {'v': -0.75, 'n': 3}, 'r': {'v': 2.25, 'n': 11}}}
TREE_B = {'f': 1, 't': 0.8,
          'l': {'f': 0, 't': 1.4, 'l': {'v': 0.4, 'n': 5}, 'r': {'v': 0.9, 'n': 4}},
          'r': {'v': -1.1, 'n': 7}}


def add_tree(name, call, ifo=2, eps=1e-3, inputs=(0.9, 0.3)):
    def build(m, x):
        dt = DecisionTreeRegressor(TREE_A)
        value = [dt.numpy_predict(x)]
        if call == 'proba':
            value.append(dt.numpy_proba(x))
        if call == 'conds':
            value += [1.0 if dt.tree_.leaf(x) is leaf else 0.0
                      for leaf in (TREE_A['l'], TREE_A['r']['l'], TREE_A['r']['r'])]
        return ML.Gekko_DecisionTree(dt, m, ifo, eps), ex.export_model(dt, ifo=ifo, eps=eps), value
    build.__name__ = name
    case(list(inputs), call)(build)


add_tree('tree_if2', 'predict')
add_tree('tree_if2_proba', 'proba')
add_tree('tree_if2_conds', 'conds')
add_tree('tree_if3', 'predict', ifo=3)
add_tree('tree_if3_proba', 'proba', ifo=3, eps=0.01, inputs=(0.2, 2.0))


def add_forest(name, ifo):
    def build(m, x):
        rf = RandomForestRegressor([TREE_A, TREE_B])
        return ML.Gekko_RandomForest(rf, m, ifo), ex.export_model(rf, ifo=ifo), [rf.numpy_predict(x)]
    build.__name__ = name
    case([0.9, 0.3])(build)


add_forest('forest_if2', 2)
add_forest('forest_if3', 3)


def add_booster(name, ifo):
    def build(m, x):
        gb = GradientBoostingRegressor(0.6, 0.1, [TREE_A, TREE_B])
        return ML.Gekko_GradientBooster(gb, m, ifo), ex.export_model(gb, ifo=ifo), [gb.numpy_predict(x)]
    build.__name__ = name
    case([0.9, 0.3])(build)


add_booster('booster_if2', 2)
add_booster('booster_if3', 3)

LTREE = {'f': 0, 't': 0.5,
         'l': {'coef': [0.5, -0.2], 'b': 0.3},
         'r': {'f': 1, 't': 1.25, 'l': {'coef': [-1.0, 0.4], 'b': 1.1}, 'r': {'coef': [0.2, 0.9], 'b': -0.6}}}


def add_linear_tree(name, call, ifo=2, eps=None):
    def build(m, x):
        lt = LinearTreeRegressor(LTREE)
        value = [lt.numpy_predict(x)]
        if call == 'conds':
            value += [0.0, 1.0, 0.0]
        if eps is None:
            return ML.Gekko_LinearTree(lt, m, ifo), ex.export_model(lt, ifo=ifo), value
        return ML.Gekko_LinearTree(lt, m, ifo, eps), ex.export_model(lt, ifo=ifo, eps=eps), value
    build.__name__ = name
    case([0.9, 0.3], call)(build)


add_linear_tree('linear_tree_if2', 'predict')
add_linear_tree('linear_tree_if2_conds', 'conds', eps=1e-3)
add_linear_tree('linear_tree_if3', 'predict', ifo=3)


def _gpr2(m):
    gpr = GaussianProcessRegressor(ConstantKernel(np.float64(1.7)) * RBF(np.float64(0.6)) + WhiteKernel(np.float64(0.05)),
                                   XT2, YT2, alpha=1e-6)
    return gpr, ML.Gekko_GPR(gpr, m), ex.export_model(gpr)


@case([12.0, 0.03], 'std')
def scaled_standard_gpr_std(m, x):
    gpr, g, e = _gpr2(m)
    sx = StandardScaler([10.0, 0.02], [4.0, 0.05])
    sy = StandardScaler([100.0], [25.0])
    mean, sd = gpr.numpy_predict(sx.forward(x))
    return (ML.Gekko_Scaled_Model(g, sx, sy), ex.export_scaled(e, sx, sy),
            [float(sy.back([mean])[0]), float(sy.back_std([sd])[0])])


@case([12.0, 0.03])
def scaled_minmax_gpr(m, x):
    gpr, g, e = _gpr2(m)
    sx = MinMaxScaler([8.0, 0.0], [16.0, 0.1])
    sy = MinMaxScaler([50.0], [150.0])
    mean, _ = gpr.numpy_predict(sx.forward(x))
    return ML.Gekko_Scaled_Model(g, sx, sy), ex.export_scaled(e, sx, sy), [float(sy.back([mean])[0])]


@case([12.0, 0.03], 'std')
def scaled_minmax_gpr_std(m, x):
    gpr, g, e = _gpr2(m)
    sx = MinMaxScaler([8.0, 0.0], [16.0, 0.1])
    sy = MinMaxScaler([50.0], [150.0])
    mean, sd = gpr.numpy_predict(sx.forward(x))
    return (ML.Gekko_Scaled_Model(g, sx, sy), ex.export_scaled(e, sx, sy),
            [float(sy.back([mean])[0]), float(sy.back_std([sd])[0])])


@case([12.0, 0.03])
def scaled_nn_two_outputs(m, x):
    mlp = MLPRegressor([W1, W2], [B1, B2], 'tanh')
    sx = StandardScaler([10.0, 0.02], [4.0, 0.05])
    sy = MinMaxScaler([50.0, -1.0], [150.0, 3.0])
    return (ML.Gekko_Scaled_Model(ML.Gekko_NN_Sklearn(mlp, m), sx, sy), ex.export_scaled(ex.export_model(mlp), sx, sy),
            [float(v) for v in sy.back(mlp.numpy_predict(sx.forward(x)))])


@case([12.0, 0.03])
def scaled_x_only_svr(m, x):
    svr = SVR('rbf', SV2, DUAL, 0.35, gamma=0.8)
    sx = MinMaxScaler([8.0, 0.0], [16.0, 0.1])
    return (ML.Gekko_Scaled_Model(ML.Gekko_SVR(svr, m), sx), ex.export_scaled(ex.export_model(svr), sx),
            [svr.numpy_predict(sx.forward(x))])


@case([0.6, 0.7], 'std')
def scaled_y_only_svr_std(m, x):
    svr = SVR('rbf', SV2, DUAL, 0.35, gamma=0.8, epsilon=0.25)
    sy = StandardScaler([100.0], [25.0])
    return (ML.Gekko_Scaled_Model(ML.Gekko_SVR(svr, m), None, sy), ex.export_scaled(ex.export_model(svr), None, sy),
            [float(sy.back([svr.numpy_predict(x)])[0]), 0.25 * 25.0])


@case([0.6, 0.7], 'std')
def scaled_none_svr_std(m, x):
    svr = SVR('rbf', SV2, DUAL, 0.35, gamma=0.8, epsilon=0.25)
    return (ML.Gekko_Scaled_Model(ML.Gekko_SVR(svr, m)), ex.export_scaled(ex.export_model(svr)),
            [svr.numpy_predict(x), 0.25])


@case([0.9, 0.3], 'std')
def scaled_tree_std(m, x):
    # the second argument of the tree's predict is return_proba
    dt = DecisionTreeRegressor(TREE_A)
    sy = StandardScaler([100.0], [25.0])
    return (ML.Gekko_Scaled_Model(ML.Gekko_DecisionTree(dt, m), None, sy), ex.export_scaled(ex.export_model(dt), None, sy),
            [float(sy.back([dt.numpy_predict(x)])[0]), dt.numpy_proba(x) * 25.0])


XD = [[1.0, 0.2], [1.0, 0.9], [1.0, 1.7], [1.0, 2.4], [1.0, 3.1], [1.0, 3.8], [1.0, 4.4]]


def add_delta(name, call, conf=0.9, PI=0):
    def build(m, x):
        lr = LinearRegression([0.8, -1.3], 0.45)
        X = np.array(XD)
        s = 0.35
        value = [lr.numpy_predict(x)]
        if call == 'delta':
            G = np.linalg.inv(X.T @ X)
            t = t_isf((1 - conf) / 2, len(X) - 2)
            xa = np.array(x, dtype=float)
            value.append(s * t * math.sqrt(PI + float(xa @ G @ xa)))
        return ML.Delta(ML.Gekko_LinearRegression(lr, m), m, X, s), ex.export_delta(ex.export_model(lr), X, s), value
    build.__name__ = name
    if call == 'delta':
        case([1.0, 2.0], call, conf=conf, PI=PI)(build)
    else:
        case([1.0, 2.0], call)(build)


add_delta('delta', 'predict')
add_delta('delta_confidence', 'delta', conf=0.9, PI=0)
add_delta('delta_prediction', 'delta', conf=0.95, PI=1)


def add_bootstrap(name, call):
    def build(m, x):
        models = [LinearRegression([0.8, -1.3], 0.45), LinearRegression([0.7, -1.1], 0.5),
                  LinearRegression([0.95, -1.4], 0.3)]
        svr = SVR('rbf', SV2, DUAL, 0.35, gamma=0.8)
        preds = [mod.numpy_predict(x) for mod in models] + [svr.numpy_predict(x)]
        value = [float(np.mean(preds))]
        if call == 'std':
            value.append(float(np.std(preds, ddof=1)))
        gms = [ML.Gekko_LinearRegression(mod, m) for mod in models] + [ML.Gekko_SVR(svr, m)]
        return (ML.Bootstrap(gms, m), ex.export_bootstrap([ex.export_model(mod) for mod in models] + [ex.export_model(svr)]),
                value)
    build.__name__ = name
    case([0.6, 0.7], call)(build)


add_bootstrap('bootstrap', 'predict')
add_bootstrap('bootstrap_std', 'std')


def add_conformist(name, call):
    def build(m, x):
        svr = SVR('rbf', SV2, DUAL, 0.35, gamma=0.8)
        value = [svr.numpy_predict(x)] + ([0.42] if call == 'std' else [])
        return ML.Conformist(ML.Gekko_SVR(svr, m), m, 0.42), ex.export_conformist(ex.export_model(svr), 0.42), value
    build.__name__ = name
    case([0.6, 0.7], call)(build)


add_conformist('conformist', 'predict')
add_conformist('conformist_std', 'std')


# ------------------------------------------------------------------- driver

def flatten(result):
    """Every GEKKO item a predict call returned, in order."""
    if isinstance(result, (list, tuple, np.ndarray)):
        out = []
        for item in result:
            out += flatten(item)
        return out
    return [result]


def freeze(name, build, inputs, call, args):
    gk = sys.modules['gekko.gekko']
    full = 'ml_' + name
    folder = os.path.join(OUT, full)
    if os.path.isdir(folder):
        shutil.rmtree(folder)
    os.makedirs(folder)
    T_USED.clear()
    m = GEKKO(remote=False, name=full)
    x = [m.Param(value=v) for v in inputs]
    gm, exported, numpy_values = build(m, inputs)
    if call == 'predict':
        result = gm.predict(x)
    elif call == 'std':
        result = gm.predict(x, return_std=True) if isinstance(gm, ML.Gekko_Scaled_Model) or not isinstance(
            gm, ML.Gekko_DecisionTree) else gm.predict(x, True)
    elif call == 'proba':
        result = gm.predict(x, return_proba=True)
    elif call == 'conds':
        result = gm.predict(x, return_conds=True)
    elif call == 'delta':
        result = gm.predict(x, True, args['conf'], args['PI'])
    outs = flatten(result)
    ys = [m.Var() for _ in outs]
    for y, o in zip(ys, outs):
        m.Equation(y == o)
    real_popen = gk.subprocess.Popen

    def popen(*a, **kw):
        for item in sorted(os.listdir(m._path)):
            keep = item.endswith(('.apm', '.csv', '.info', '.opt', '.txt')) or item == 'measurements.dbs'
            if not keep or item == 'results.csv':
                continue
            with open(os.path.join(m._path, item), 'rb') as f:
                data = f.read().replace(b'\r\n', b'\n')
            with open(os.path.join(folder, item), 'wb') as f:
                f.write(data)
        return real_popen(*a, **kw)

    info = {'model': exported, 'inputs': inputs, 'call': call, 'args': args, 'outputs': len(outs),
            'output_names': [str(y.name) for y in ys], 'numpy': numpy_values}
    if 't' in T_USED:
        info['args'] = dict(args, t=T_USED['t'])
    gk.subprocess.Popen = popen
    status = 'solved'
    try:
        m.solve(disp=False)
        expected = {
            'variables': {v.name: [float(q) for q in np.array(v.value, dtype=float).flatten()] for v in m._variables},
            'parameters': {p.name: [float(q) for q in np.array(p.value, dtype=float).flatten()] for p in m._parameters},
            'intermediates': {i.name: [float(q) for q in np.array(i.value, dtype=float).flatten()]
                              for i in m._intermediates},
            'objfcnval': m.options.OBJFCNVAL,
            'appstatus': m.options.APPSTATUS,
        }
        with open(os.path.join(folder, 'expected.json'), 'w', newline='\n') as f:
            json.dump(expected, f, indent=1)
            f.write('\n')
        got = [float(np.array(y.value, dtype=float).flatten()[0]) for y in ys]
        worst = max(abs(g - w) for g, w in zip(got, numpy_values))
        info['numpy_difference'] = worst
        status = 'solved, largest difference from NumPy %.2e' % worst
    except Exception as err:
        if '@error' not in str(err):
            raise
        info['error'] = [line for line in str(err).splitlines() if '@error' in line][0].strip()
        status = 'apm error: ' + info['error']
    finally:
        gk.subprocess.Popen = real_popen
    with open(os.path.join(folder, 'case.json'), 'w', newline='\n') as f:
        json.dump(info, f, indent=1)
        f.write('\n')
    m.cleanup()
    return status


def main():
    only = [a for a in sys.argv[1:] if not a.startswith('--')]
    for name, (build, inputs, call, args) in CASES.items():
        if only and not any(name.startswith(o) for o in only):
            continue
        print('%-28s %s' % (name, freeze(name, build, inputs, call, args)))


if __name__ == '__main__':
    main()
