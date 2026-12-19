<img src="logo.svg" width="148" align="left" hspace="18" alt="chillffi logo">

### chillffi-py
A Framework for Simple, Isolated, Dynamic FFI in Python

[![PyPI](https://img.shields.io/pypi/v/chillffi.svg?include_prereleases)](https://pypi.org/project/chillffi/)
[![Python](https://img.shields.io/badge/Python-%3C3.15%2C_%3E%3D3.10-blue.svg?logo=python&logoColor=white)](https://pypi.org/project/chillffi/)
[![License: FCL](https://img.shields.io/badge/License-FCL-brightgreen.svg)](https://github.com/rts-lang/chillffi-py/blob/main/LICENSE.md)
<!-- todo [![Contributing](https://img.shields.io/badge/Contributing-Guidelines-blueviolet.svg)](https://github.com/rts-lang/chillffi-py/blob/main/CONTRIBUTING.md) -->
<!-- todo [![Security](https://img.shields.io/badge/Security-Policy-slategray.svg)](https://github.com/rts-lang/chillffi-py/blob/main/SECURITY.md) -->

---

`chillffi` allows dynamically loading `C ABI-compatible libraries`
and calling their functions at runtime, `isolating each FFI call in a separate process`.
If third-party native code crashes or corrupts memory,
the failure is contained within the isolated process,
keeping your main Python application running.

---

This implementation is built from the Rust version of [`chillffi`](https://github.com/rts-lang/chillffi) via PyO3.

Why this way and not via the C version: the C version imposes manual control,
so one would have to write wrappers, memory handling and other things,
which is inconvenient for integration and maintenance.

---

### ✨ Features

All features are taken from the [original](https://github.com/rts-lang/chillffi#-features) features in `chillffi`,
however their statuses may differ due to the peculiarities of Python.

| Feature                                                                         | Status                                                                                                    |
|---------------------------------------------------------------------------------|-----------------------------------------------------------------------------------------------------------|
| Native FFI execution                                                            | ✅ Not a VM, not large in size, and does not require large dependencies.                                  |
| IPC                                                                             | ✅ `ipc-channel` provides serialization and is implemented for different platforms.                       |
| Startup speed                                                                   | ✅ The Zygote model does not retain garbage and uses a fast `fork` for each FFI.                          |
| Multithreading and async             | ✅ Does not break with multithreading and async.                                                          |
| [Crash isolation](chillffi-py-examples/examples/isolation/main.py)              | ✅ A separate process for FFI that does not break your Runtime.                                           |
| [Scope](chillffi-py-examples/examples/simple/main.py)                           | ✅ Scope for FFI execution areas (`with chillffi.Scope()`);<br/>so that they are short and do not escape. |
| [Retained Scope](chillffi-py-examples/examples/retainedScope/main.py)           | ✅ Temporary retention of the FFI scope for dynamic systems.                                              |
| [Dynamic loading](chillffi-py-examples/examples/library/main.py)                | ✅ `libffi` is simple, stable, cross-platform, and small in size.                                         |
| [Path resolver](chillffi-py-examples/examples/paths/main.py)                    | ✅ Global, scope-level, and direct path resolver for libraries.                                           |
| Static FFI                                                                      | ❌ Not available from Python (Rust only).                                                                 |
| [Dynamic FFI](chillffi-py-examples/examples/library/main.py)                    | ✅ On-the-fly function calls without the need to compile static C bindings.                               |
| [Static structures](chillffi-py-examples/examples/reprStruct/main.py)           | ✅ `ctypes.Structure` subclasses (`mem.readStruct()` / `mem.writeStruct()`).                              |
| [Dynamic structures](chillffi-py-examples/examples/dynamicStruct/main.py)       | ✅ Reading and writing structures with arbitrary layouts.                                                 |
| [Pointer-based structures](chillffi-py-examples/examples/dynamicStruct/main.py) | ✅ Support for passing structures through pointers.                                                       |
| [By-value structures](chillffi-py-examples/examples/byValueStruct/main.py)      | ✅ Support for passing structures by value.                                                               |
| [Allocation handling](chillffi-py-examples/examples/memory/main.py)             | ✅ Allocation of a memory region for FFI.                                                                 |
| [Callbacks](chillffi-py-examples/examples/callback/main.py)                     | ✅ Passing Python closures as C functions.                                                                |
| [Signals](chillffi-py-examples/examples/callPointer/main.py)                    | ✅ Working with signals and calling pointers (`scope.pointer()`).                                         |
| [Errno Policy](chillffi-py-examples/examples/errno/main.py)                     | ✅ Configuring `errno` reading at the call, scope, or global level.                                       |
| [String data types](chillffi-py-examples/examples/strings/main.py)              | ✅ String (`str`), CString (`chillffi.CString`), RawString (`bytes`).                                     |
| [Variadic arguments](chillffi-py-examples/examples/variadic/main.py)            | ✅ Support for variable arguments in function calls.                                                      |
| Sandbox (FS protection)                                                         | ⏳ [#45](https://github.com/rts-lang/chillffi/issues/45).                                                 |
| Libraries from bytes                                                            | ⏳ [#42](https://github.com/rts-lang/chillffi/issues/42).                                                 |

The repository provides a `workspace` to separate the Python examples and tests from `cdynlib` in Rust.

The examples demonstrate specific `features` by analogy with the Rust version.

- `cargo ex <example>`: Run a specific example with its output;
- `cargo exs`: Run all examples in a row, briefly;
- `cargo exv`: Run all examples in a row, but with the full output from each.

The tests are needed to verify the internal operation.

- `cargo test <test>`: Run a specific example with its output;
- `cargo test`: Run all tests, briefly;
- `cargo testv`: Run all tests, but with the full output of each.

---

### 📦 Installation

Wheels are built in `CI` and published to [PyPI](https://pypi.org/project/chillffi/).

```bash
pip install --pre chillffi
```

The latest PyPI release is currently a pre-release, so the `--pre` flag is required.
Once a stable release is published, it can be omitted.


The extension is compiled via PyO3 with the stable `abi3` ABI (`abi3-py310`),
so one wheel per platform covers all supported Python versions (`3.10` – `3.14`).

We only support what the original `chillffi` supports:

| Platforms         | Wheels                                                             |
| ----------------- | ------------------------------------------------------------------ |
| Linux (glibc)     | ✅ `manylinux_2_17` (x86_64 & ARM64)                                 |
| Linux (musl)      | ✅ `musllinux_1_2` (x86_64 & ARM64)                                  |
| macOS             | ✅ macOS 15 / 26 (Intel & Apple Silicon)                             |
| Windows (MSVC)    | ✅ Windows Server 2025 (x86_64) and Windows 11 ARM                    |
| Windows (GNU)     | ❌ `libffi-sys` has no vendored build for this toolchain              |
| WASM              | ⏳ [#43](https://github.com/rts-lang/chillffi/issues/43)              |

You can read more about this [here](https://github.com/rts-lang/chillffi#-installation).

---

### ❄️ Frozen builds

Frozen builds (`PyInstaller`, `cx_Freeze`, `Nuitka`) are not supported yet.

`chillffi-py` starts its `Main zygote` by re-executing the interpreter (`sys.executable -I -c ...`),
but in a frozen application `sys.executable` is the bundled executable, not a Python
interpreter: the bootloader ignores `-I`/`-c` and simply restarts the whole application,
so the `Main zygote` cannot start.

`import chillffi` in a frozen bundle fails fast with a clear error instead of silently
misbehaving.

You can read more about this [here](https://github.com/rts-lang/chillffi-py/issues/23).
