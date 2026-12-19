
// todo С этим надо будет разобраться. Перенести, убрать и так далее.
// Модули: реализация разложена по тематике.
//
//   `scope.rs`    — удерживаемый scope, `Scope` и движок структур (`allocStruct`,
//                 `readDynamicStruct`/`writeDynamicStruct`, `readMemory`);
//   `library.rs`  — `Library` и `CallBuilder`;
//   `args.rs`     — типизированные аргументы вызова;
//   `bridge.rs`   — вызов символа и выбор типа результата;
//   `callback.rs` — питоновская функция как C function pointer;
//   `memory.rs`   — блок памяти в куче `Zygote clone` + `readStruct`/`writeStruct`;
//   `structs.rs`  — `Structure` и `StructValue`: движок структур (зеркало
//                 `chillffi/src/ffi/types`);
//   `error.rs`    — `FFIError` → `PyErr`;
//   `errnoPolicy.rs` — глобальный уровень errno-политики (`setGlobalReadErrno`);
//   `pytypes.rs`  — питоновские типы FFI (зеркало `Type` из `chillffi`) + интероп ctypes;
//   `pathResolver.rs` — глобальный резолвер путей (`addGlobalSearchPath`);

// =================================================================================================
mod args;
mod bridge;
mod callback;
mod errnoPolicy;
mod error;
mod library;
mod memory;
mod pathResolver;
mod pytypes;
mod scope;
mod structs;
// =================================================================================================
use crate::callback::PyCallback;
use crate::errnoPolicy::setGlobalReadErrno;
use crate::library::{PyCall, PyLib};
use crate::memory::PyMemory;
use crate::pathResolver::addGlobalSearchPath;
use crate::pytypes::{
  TypedBool, TypedCString, TypedF32, TypedF64, TypedI16, TypedI32, TypedI64, TypedI8, TypedIsize,
  TypedPointer, TypedRawString, TypedString, TypedU16, TypedU32, TypedU64, TypedU8, TypedUsize,
};
use crate::scope::Scope;
use crate::structs::{PyStructure, PyStructValue};
use pyo3::prelude::*;
use pyo3::types::PyModule;
// =================================================================================================

// todo Если это setup - тогда почему оно не называется setup?
// todo «Единственная» неверно: функция ещё добавляет `__version__`, функции и все классы?
// todo А ещё эти 2 абзаца дубликаты друг друга?
/// Едиственная задача `setup` — сообщить `chillffi`, чем поднимать `Main zygote`
/// (`host` — интерпретатор, у `chillffi` нет своего `main()`/`ctor` здесь).
/// 
/// `Main zygote` поднимается здесь же, при первом `import` (`chillffi::init`);
/// одна на процесс; из Python её не видно и не достать.
#[pymodule(name = "chillffi")]
fn chillffiPy(py: Python<'_>, module: &Bound<'_, PyModule>) -> PyResult<()>
{
  // Замороженные сборки (`PyInstaller`/`cx_Freeze`/`Nuitka`) пока не поддерживаются:
  // в них `sys.executable` — это `exe` приложения, а не интерпретатор, так что
  // команда `Main zygote` (`exe -I -c bootstrap`) не имеет смысла: загрузчик `PyInstaller`
  // игнорирует флаги и просто перезапускает всё приложение.
  // 
  // Падаем сразу с понятной ошибкой.
  let frozen: bool = py.import("sys").ok()
    .and_then(|sys| sys.getattr("frozen").ok())
    .and_then(|v| v.is_truthy().ok())
    .unwrap_or(false);

  if frozen
  {
    return Err(pyo3::exceptions::PyRuntimeError::new_err(
      "chillffi: frozen builds (PyInstaller/cx_Freeze/Nuitka) are not supported yet: \
       `sys.executable` is the bundled executable, not a Python interpreter, \
       so the `Main zygote` cannot be started. See README (`Frozen builds`) for details."
    ));
  }

  // `Main zygote` = этот же интерпретатор в изолированном режиме: он dlopen-ит
  // этот же `.so` и входит в цикл `Main zygote`. Один и тот же `.so` у хоста и
  // у `Main zygote` — обязателен для колбэков (`moduleBase()` + `offset`).
  let soFile: Option<String> = module.getattr("__file__").ok().and_then(|v| v.extract().ok());
  let exe: Option<String> = py.import("sys").ok()
    .and_then(|sys| sys.getattr("executable").ok())
    .and_then(|v| v.extract().ok());

  // todo Ветки `else` нет: если нет `__file__` или `sys.executable`,
  //  `chillffi::init` не вызывается и ошибки тоже нет? Это нужно?
  if let (Some(soPath), Some(exe)) = (soFile, exe)
  {
    // `Main zygote` = тот же интерпретатор: грузит этот же `.so` как модуль,
    // а `chillffi::init` в `PyInit` видит маркер в окружении и не возвращается.
    //
    // `ctypes` прогружается заранее: первая загрузка C-extension в `Zygote clone`
    // падает (`DLL load failed while importing _ctypes: The handle is invalid`),
    // а загруженный до `Zygote clone` модуль клонируется уже в памяти.
    let bootstrap: String = format!(
      "import ctypes; import importlib.util as u; s = u.spec_from_file_location('chillffi', {soPath:?}); m = u.module_from_spec(s); s.loader.exec_module(m)"
    );
    let command: (std::ffi::OsString, Vec<std::ffi::OsString>) = (
      std::ffi::OsString::from(exe),
      vec![
        std::ffi::OsString::from("-I"),
        std::ffi::OsString::from("-c"),
        std::ffi::OsString::from(bootstrap)
      ]
    );
    // `GIL` отпущен: в `Main zygote` цикл не возвращается, а трэмплину колбэка
    // нужен `PyGILState_Ensure` (как раньше при вызове через `ctypes`).
    // todo как и раньше? как раньше? это по сути надо убрать.
    py.detach(move || chillffi::init(Some(command)))
    .map_err(|error| pyo3::exceptions::PyRuntimeError::new_err(format!("chillffi: {error}")))?;
  }

  module.add("__version__", env!("CARGO_PKG_VERSION"))?;

  // Настройки уровня модуля: резолв пути и errno-политика применяются
  // на самих вызовах (`Scope::load` ядра / `PyCall::finish`).
  module.add_function(wrap_pyfunction!(addGlobalSearchPath, module)?)?;
  module.add_function(wrap_pyfunction!(setGlobalReadErrno, module)?)?;

  module.add_class::<Scope>()?;
  module.add_class::<PyLib>()?;
  module.add_class::<PyCall>()?;
  module.add_class::<PyCallback>()?;
  module.add_class::<PyMemory>()?;

  // todo А зачем уточнение что это зеркало? лишнее оправдание по сути?
  // Движок структур — зеркало `chillffi/src/ffi/types` (`structs.rs`):
  // `Structure` (вложенная форма раскладки) и `StructValue` (структура по значению).
  module.add_class::<PyStructure>()?;
  module.add_class::<PyStructValue>()?;

  // todo А зачем уточнение что это зеркало? лишнее оправдание по сути?
  // Типы FFI — зеркало `chillffi::ffi::types::Type` (`pytypes.rs`):
  // числовые, `Pointer` и строковые; принимают ctypes-значения (`c_int32` и т.д.).
  module.add_class::<TypedI8>()?;
  module.add_class::<TypedI16>()?;
  module.add_class::<TypedI32>()?;
  module.add_class::<TypedI64>()?;
  module.add_class::<TypedIsize>()?;
  module.add_class::<TypedU8>()?;
  module.add_class::<TypedU16>()?;
  module.add_class::<TypedU32>()?;
  module.add_class::<TypedU64>()?;
  module.add_class::<TypedUsize>()?;
  module.add_class::<TypedF32>()?;
  module.add_class::<TypedF64>()?;
  module.add_class::<TypedBool>()?;
  module.add_class::<TypedPointer>()?;
  module.add_class::<TypedCString>()?;
  module.add_class::<TypedRawString>()?;
  module.add_class::<TypedString>()?;
  
  //
  Ok(())
}

// =================================================================================================
