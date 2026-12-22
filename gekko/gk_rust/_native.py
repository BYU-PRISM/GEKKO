"""Load the compiled Rust engine for this platform from ``gekko/gk_rust/bin``.

The engine is one file per platform and works with every CPython version from 3.9
(stable ABI). Importing this module replaces it with the compiled module.
"""
import importlib.machinery
import importlib.util
import os
import platform
import sys


def _library():
    machine = platform.machine().lower()
    if sys.platform == 'win32':
        # the process decides, not the machine: x64 Python also runs on Windows ARM
        if sys.maxsize > 2**32 and 'arm64' not in sys.version.lower():
            return 'gekko_rs_win_amd64.pyd'
    elif sys.platform == 'darwin':
        return 'gekko_rs_macos_universal2.so'
    elif sys.platform.startswith('linux'):
        if sys.maxsize < 2**32:
            if machine.startswith(('arm', 'aarch64')):
                return 'gekko_rs_linux_armhf.so'
        elif machine in ('x86_64', 'amd64'):
            return 'gekko_rs_linux_x86_64.so'
        elif machine in ('aarch64', 'arm64'):
            return 'gekko_rs_linux_aarch64.so'
    return None


def _load():
    if sys.version_info < (3, 9) or sys.implementation.name != 'cpython':
        raise ImportError('The Rust engine (SOLVER_EXTENSION = "RUST") needs CPython 3.9 or newer.')
    name = _library()
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'bin', name) if name else None
    if path is None or not os.path.isfile(path):
        # no compiled engine for this platform: use one built from source, if installed
        try:
            from gekko_rust import _native as module
        except ImportError:
            raise ImportError(
                'Gekko has no compiled Rust engine for ' + sys.platform + ' ' + platform.machine() +
                '. Build it from https://github.com/abe-mart/gekko-rust, or remove '
                'm.options.SOLVER_EXTENSION = "RUST" to solve with the APMonitor executable.')
        return module
    loader = importlib.machinery.ExtensionFileLoader(__name__, path)
    spec = importlib.util.spec_from_file_location(__name__, path, loader=loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


sys.modules[__name__] = _load()
