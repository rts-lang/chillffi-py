//!
//! Это основной файл входа `chillffi-py`: подключение модулей и регистрация классов.
//! 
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

/// Питон-модуль `chillffi`.
///
/// При первом `import` поднимает `Main zygote` (`chillffi::init`): одна на процесс,
/// из Python её не видно и не достать. Затем регистрирует функции и классы модуля.
#[pymodule(name = "chillffi")]
fn setup(py: Python<'_>, module: &Bound<'_, PyModule>) -> PyResult<()>
{
  // Замороженные сборки (`PyInstaller`/`cx_Freeze`/`Nuitka`) пока не поддерживаются:
  // в них `sys.executable` — это `executable` приложения, а не интерпретатор, так что
  // команда `Main zygote` (`executable -I -c bootstrap`) не имеет смысла: загрузчик `PyInstaller`
  // игнорирует флаги и просто перезапускает всё приложение.
  // 
  // Падаем сразу с понятной ошибкой.
  let frozen: bool = py.import("sys").ok()
    .and_then(|sys| sys.getattr("frozen").ok())
    .and_then(|value| value.is_truthy().ok())
    .unwrap_or(false);

  if frozen
  {
    return Err(pyo3::exceptions::PyRuntimeError::new_err(
      "`chillffi`: frozen builds (`PyInstaller`/`cx_Freeze`/`Nuitka`) are not supported yet: \
       `sys.executable` is the bundled executable, not a Python interpreter, \
       so the `Main zygote` cannot be started. See `README.md` (`Frozen builds`) for details."
    ));
  }

  // `Main zygote` = этот же интерпретатор в изолированном режиме: он `dlopen`-ит
  // этот же `.so` и входит в цикл `Main zygote`. Один и тот же `.so` у хоста и
  // у `Main zygote` — обязателен для колбэков (`moduleBase()` + `offset`).
  let soFile: Option<String> = module.getattr("__file__").ok().and_then(|value| value.extract().ok());
  let executable: Option<String> = py.import("sys").ok()
    .and_then(|sys| sys.getattr("executable").ok())
    .and_then(|value| value.extract().ok());

  let (Some(soPath), Some(executable)) = (soFile, executable) else
  {
    return Err(pyo3::exceptions::PyRuntimeError::new_err(
      "`chillffi`: the `Main zygote` cannot be started: `__file__` or `sys.executable` is not available."
    ));
  };
  
  { // `Main zygote` = тот же интерпретатор: грузит этот же `.so` как модуль,
    // а `chillffi::init` в `PyInit` видит маркер в окружении и не возвращается.
    //
    // `ctypes` прогружается заранее: первая загрузка C-extension в `Zygote clone`
    // падает (`DLL load failed while importing _ctypes: The handle is invalid`),
    // а загруженный до `Zygote clone` модуль клонируется уже в памяти.
    let bootstrap: String = format!(
      "import ctypes; import importlib.util as utility; specification = utility.spec_from_file_location('chillffi', {soPath:?}); module = utility.module_from_spec(specification); specification.loader.exec_module(module)"
    );
    let command: (std::ffi::OsString, Vec<std::ffi::OsString>) = (
      std::ffi::OsString::from(executable),
      vec![
        std::ffi::OsString::from("-I"),
        std::ffi::OsString::from("-c"),
        std::ffi::OsString::from(bootstrap)
      ]
    );
    
    // `GIL` отпущен: в `Main zygote` цикл не возвращается,
    // а трэмплину колбэка нужен `PyGILState_Ensure`.
    py.detach(move || chillffi::init(Some(command)))
    .map_err(|error| pyo3::exceptions::PyRuntimeError::new_err(format!("`chillffi`: {error}.")))?;
  }
    
  //
  module.add("__version__", env!("CARGO_PKG_VERSION"))?;

  // Настройки уровня модуля: резолв пути и `errno`-политика применяются
  // на самих вызовах (`Scope::load` ядра / `PyCall::finish`).
  module.add_function(wrap_pyfunction!(addGlobalSearchPath, module)?)?;
  module.add_function(wrap_pyfunction!(setGlobalReadErrno, module)?)?;

  //
  module.add_class::<Scope>()?;
  module.add_class::<PyLib>()?;
  module.add_class::<PyCall>()?;
  module.add_class::<PyCallback>()?;
  module.add_class::<PyMemory>()?;

  // Движок структур.
  module.add_class::<PyStructure>()?; // `Structure`: вложенная форма раскладки.
  module.add_class::<PyStructValue>()?; // `StructValue`: структура по значению.

  //
  module.add_class::<TypedI8>()?;
  module.add_class::<TypedI16>()?;
  module.add_class::<TypedI32>()?;
  module.add_class::<TypedI64>()?;
  module.add_class::<TypedIsize>()?;
  
  //
  module.add_class::<TypedU8>()?;
  module.add_class::<TypedU16>()?;
  module.add_class::<TypedU32>()?;
  module.add_class::<TypedU64>()?;
  module.add_class::<TypedUsize>()?;
  
  //
  module.add_class::<TypedF32>()?;
  module.add_class::<TypedF64>()?;
  
  //
  module.add_class::<TypedBool>()?;
  
  //
  module.add_class::<TypedPointer>()?;
  
  //
  module.add_class::<TypedString>()?;
  module.add_class::<TypedCString>()?;
  module.add_class::<TypedRawString>()?;
  
  //
  Ok(())
}

// =================================================================================================
