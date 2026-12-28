The local executables are used when option `remote=False` when creating the Gekko model.

```python
m = GEKKO(remote=False)
```

One executable runs all solvers:

- Windows (64 bit): apm_rust.exe
- Linux (64 bit): apm_rust
- MacOS 11 or newer (Intel and Apple silicon): apm_rust_mac
- Linux ARM (64-bit): apm_rust_aarch64
- Linux ARM (32-bit): apm_rust_arm

Gekko selects the executable for the operating system and processor. Nothing needs to be compiled or configured. `pip install gekko` installs only the executable for the computer it runs on.

## Which executable runs where

| Executable | Operating system | Processor | Needs |
|---|---|---|---|
| `apm_rust.exe` | Windows 10, Windows 11, Windows Server 2016 or newer | 64-bit Intel or AMD (x86-64) | Nothing else |
| `apm_rust` | Linux, kernel 3.2 or newer | 64-bit Intel or AMD (x86-64) | Nothing else. It is statically linked, so the C library of the system is not used |
| `apm_rust_aarch64` | Linux | 64-bit ARM (ARMv8, aarch64) | glibc 2.17 or newer |
| `apm_rust_arm` | Linux | 32-bit ARM with hardware floating point (ARMv6 or newer, armhf) | glibc 2.17 or newer |
| `apm_rust_mac` | MacOS 11 or newer | Intel and Apple silicon, in one file | Nothing else |

The x86-64 executables run on every 64-bit Intel or AMD processor. They do not require AVX or other newer instructions. The Linux x86-64 executable was run on an emulated processor without AVX and gave the same solutions.

In the Windows Subsystem for Linux (WSL), Gekko runs the Linux executable.

## Cloud servers

A virtual machine runs the executable of its operating system and processor type. The size of the instance does not matter.

| Provider | Intel or AMD instances (x86-64) | ARM instances (aarch64) |
|---|---|---|
| Amazon Web Services (EC2) | T2, T3, T3a, M5, M6i, M7i, M7a, C5, C6i, C7i, R5, R6i and similar | T4g, M6g, M7g, C6g, C7g, R7g and other Graviton types |
| Google Cloud (Compute Engine) | E2, N1, N2, N2D, C2, C3, C3D and similar | T2A, C4A (Axion) |
| Microsoft Azure | B, D, E and F series with Intel or AMD processors | Series with a `p` in the name, such as Dpsv5, Dpsv6 and Epsv5 |
| Oracle Cloud | Standard.E and Standard3 shapes | Ampere A1 and A2 shapes |

- Linux on an x86-64 instance uses `apm_rust`. It runs on Amazon Linux 2 and 2023, Ubuntu, Debian, Red Hat Enterprise Linux and others, because it does not use the C library of the system.
- Linux on an ARM instance uses `apm_rust_aarch64`. The distribution needs glibc 2.17 or newer, which Amazon Linux 2 and 2023, Ubuntu 16.04 and newer, Debian 8 and newer and Red Hat Enterprise Linux 7 and newer have. It does not run on a distribution with another C library, such as Alpine Linux.
- Windows Server on an x86-64 instance uses `apm_rust.exe`.
- In a container, the processor type of the host decides. A `python:slim` image (Debian) works on both processor types. An Alpine image works on x86-64 only.
- Serverless functions (AWS Lambda, Google Cloud Functions, Azure Functions) use the same Linux executables. Gekko writes the model files to the temporary folder of the system (`/tmp`), which these services allow.

The T3 instances of AWS are burstable. A long solve can use up the CPU credits of a small T3 instance and then run slower, unless the instance is in unlimited mode. This is a property of the instance type and not of the solver.

These statements come from the format of each file, the libraries it needs and the instructions it uses. The executables were tested on a Linux x86-64 server, on MacOS 27 with Apple silicon, and on Windows and ARM under emulation. The Intel part of the MacOS executable was tested on Apple silicon with Rosetta, not on an Intel Mac. They were not run on each instance type that is listed.

## Other computers

- Raspberry Pi with a 64-bit operating system: `apm_rust_aarch64`. With a 32-bit operating system: `apm_rust_arm`, which also runs on the Raspberry Pi 1 and Zero.
- Windows on ARM, RISC-V, 32-bit Intel and operating systems that are not listed have no executable. Use `GEKKO(remote=True)` on those.

The earlier executables (`apm.exe`, `apm`, `apm_mac`, `apm_aarch64` and `apm_arm`) are no longer distributed. A few model features are not yet in the new executable: some `gekko.chemical` properties and flowsheet objects, and objects such as `vsum`. The error message names the item. Solve those models with `GEKKO(remote=True)`.

Gekko sets the permission to execute on Linux and MacOS when it is missing. If the folder is read-only, set it with `chmod u+x` on the file.

## Solvers

Solvers are selected with `m.options.SOLVER`:

| Value | Solver | Integer variables |
|-------|--------|-------------------|
| 1 | APOPT | Enforced |
| 2 | BPOPT | Enforced in steady state (`IMODE=3`), relaxed in other modes |
| 3 | CPOPT (default) | Enforced |
| 5 | IPOPT | Relaxed |

Use `0` to compare all solvers. It prints a summary and ends with the message `Benchmark Complete`. CPOPT (0.2.0-beta.18) is available only with `remote=False`. Solver 4 is EOPT, which solves inside the Python process without these executables. Its compiled library is in `gekko/gk_eopt/bin` for the same five platforms. Solvers 6 to 8 are retired. Gekko passes the executable the numbers of APMonitor, which are 3 for IPOPT and 4 for CPOPT.

To run another executable, set the environment variable `GEKKO_APM_EXE` to its full path before `m.solve()`:

```python
import os
os.environ['GEKKO_APM_EXE'] = '/path/to/apm'
```

Only executables are distributed in this folder. The source code of APMonitor and of the solvers is not part of Gekko.
