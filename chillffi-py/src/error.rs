//!
//! Здесь механизм перевода ошибок `chillffi` в ошибки Python.
//!
// todo Заявлена «единственная точка», но то же самое есть в `retValToPython` (bridge.rs) и `toTypeErr` (structs.rs)?
//! `toPyErr` — единственная точка конвертации `FFIError` → `PyRuntimeError`.
//!
// =================================================================================================
use chillffi::ffi::errors::FFIError;
use pyo3::PyErr;
use pyo3::exceptions::PyRuntimeError;
// =================================================================================================

/// `FFIError` → `PyRuntimeError`: `Debug`-форма ошибки в сообщении.
pub fn toPyErr(error: FFIError) -> PyErr
{
  PyRuntimeError::new_err(format!("chillffi: {error:?}"))
}

// =================================================================================================
