//!
//! Здесь механизм питоновских типов FFI: зеркало `Type` из `chillffi`
//! (`chillffi.I32(-7)`, `chillffi.Pointer(...)`, строковые типы) + интероп
//! с `ctypes` (инстансы как аргументы, классы в `.result()`).
//! 
// =================================================================================================
use crate::args::FfiArgValue;
use crate::memory::PyMemory;
use chillffi::ffi::types::{Type as FfiType, Type};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyType};
// =================================================================================================
// Числовые типы: `I8..I64`, `Isize`, `U8..U64`, `Usize`, `F32`, `F64`, `Bool`.

/// Реализует типизированный целочисленный `pyclass`:
/// Python `int` с проверкой диапазона (выход за границу — ошибка).
macro_rules! typedInt
{
  ($class:ident, $pyName:literal, $rust:ty, $min:expr, $max:expr) =>
  {
    #[doc = concat!("Явно типизированный FFI-аргумент `", $pyName, "` (`", stringify!($rust), "`).\n\n",
                    "Значение — Python int; выход за диапазон — ошибка, не обрезка.")]
    #[pyclass(name = $pyName)]
    pub struct $class
    {
      value: $rust
    }

    #[pymethods]
    impl $class
    {
      /// Python `int` в диапазоне типа.
      #[new]
      fn new(value: i128) -> PyResult<Self>
      {
        if value < $min || value > $max
        {
          return Err(PyRuntimeError::new_err(format!(
            "chillffi.{} out of range: {} does not fit [{}, {}]",
            $pyName, value, $min, $max
          )));
        }
        Ok(Self { value: value as $rust })
      }

      /// Значение как Python `int`.
      #[getter]
      const fn value(&self) -> i128
      {
        self.value as i128
      }

      /// Интероп с кодом, ждущим обычный `int`.
      const fn __int__(&self) -> i128
      {
        self.value as i128
      }

      /// Отладка: `chillffi.<имя>(<значение>)`.
      fn __repr__(&self) -> String
      {
        format!("chillffi.{}({})", $pyName, self.value as i128)
      }
    }
  };
}

typedInt!(TypedI8,    "I8",    i8,     i8::MIN as i128,    i8::MAX as i128);
typedInt!(TypedI16,   "I16",   i16,    i16::MIN as i128,   i16::MAX as i128);
typedInt!(TypedI32,   "I32",   i32,    i32::MIN as i128,   i32::MAX as i128);
typedInt!(TypedI64,   "I64",   i64,    i64::MIN as i128,   i64::MAX as i128);
typedInt!(TypedIsize, "Isize", isize,  isize::MIN as i128, isize::MAX as i128);
typedInt!(TypedU8,    "U8",    u8,     0,                  u8::MAX as i128);
typedInt!(TypedU16,   "U16",   u16,    0,                  u16::MAX as i128);
typedInt!(TypedU32,   "U32",   u32,    0,                  u32::MAX as i128);
typedInt!(TypedU64,   "U64",   u64,    0,                  u64::MAX as i128);
typedInt!(TypedUsize, "Usize", usize,  0,                  usize::MAX as i128);

/// `F32`/`F64`: Python `float` — это `f64`; `F32` хранит и передаёт `f32`.
macro_rules! typedFloat
{
  ($class:ident, $pyName:literal, $rust:ty) =>
  {
    #[doc = concat!("Явно типизированный FFI-аргумент `", $pyName,
                    "` — как `arg::<", stringify!($rust), ">()` в Rust.\n\n",
                    "Принимает int и float; значение, не влезающее в ", $pyName,
                    ", становится inf (как у ctypes).")]
    #[pyclass(name = $pyName)]
    pub struct $class
    {
      value: $rust
    }

    #[pymethods]
    impl $class
    {
      /// Python `int`|`float`.
      #[new]
      const fn new(value: f64) -> Self
      {
        Self { value: value as $rust }
      }

      /// Значение как Python `float` (`f64`).
      #[getter]
      const fn value(&self) -> f64
      {
        self.value as f64
      }

      /// Интероп с кодом, ждущим обычный `float`.
      const fn __float__(&self) -> f64
      {
        self.value as f64
      }

      /// Отладка: `chillffi.<имя>(<значение>)`.
      fn __repr__(&self) -> String
      {
        format!("chillffi.{}({})", $pyName, self.value as f64)
      }
    }
  };
}

typedFloat!(TypedF32, "F32", f32);
typedFloat!(TypedF64, "F64", f64);

/// `Bool` — явный `arg::<bool>()`.
#[pyclass(name = "Bool")]
pub struct TypedBool
{
  /// Значение `bool`.
  value: bool
}

#[pymethods]
impl TypedBool
{
  /// Python `bool`.
  #[new]
  const fn new(value: bool) -> Self
  {
    Self { value }
  }

  /// Значение как Python `bool`.
  #[getter]
  const fn value(&self) -> bool
  {
    self.value
  }

  /// Интероп с кодом, ждущим обычный `bool`.
  const fn __bool__(&self) -> bool
  {
    self.value
  }

  /// Отладка: `chillffi.Bool(<значение>)`.
  fn __repr__(&self) -> String
  {
    format!("chillffi.Bool({})", self.value)
  }
}

// =================================================================================================

/// `Pointer` — один C-аргумент, сырой адрес (`void*`).
///
/// Адрес обязан быть из пространства `Zygote clone`: `scope.alloc()` (Memory) или
/// адрес, возвращённый C-функцией в этом же `with`-блоке (`malloc`/`calloc`/...,
/// читается `.result(Pointer)` как `int`). Адрес хоста в `Zygote clone` невалиден — изоляция.
///
/// ```python
///  ## Память `Zygote clone`.
/// mem = scope.alloc(16)
/// libc.memset.arg(Pointer(mem)).arg(65).arg(Usize(16)).result()
/// 
/// ## Адрес, вернувшийся из C.
/// addr = libc.calloc.arg(4).arg(8).result(Pointer)
/// 
/// ## Освободить там же.
/// libc.free.arg(Pointer(addr)).result()
/// ```
#[pyclass(name = "Pointer")]
pub struct TypedPointer
{
  /// Адрес в пространстве `Zygote clone`; `pub(crate)` — читается в `scope.pointer(addr)`.
  pub(crate) address: usize
}

#[pymethods]
impl TypedPointer
{
  /// Python `int` (адрес `Zygote clone`) или `Memory` (`scope.alloc`).
  #[new]
  fn new(value: &Bound<'_, PyAny>) -> PyResult<Self>
  {
    // Память `Zygote clone` → её адрес (то же, что голый `Memory` в `arg()`).
    if let Ok(memory) = value.cast::<PyMemory>() {
      return Ok(Self { address: memory.borrow().address });
    }

    let address: i128 = value.extract().map_err(|_|
      PyRuntimeError::new_err(
        "chillffi.Pointer: expected int (a Zygote clone address) or Memory (scope.alloc)"))?;

    if address < 0 {
      return Err(PyRuntimeError::new_err(format!(
        "chillffi.Pointer out of range: {address} is a negative address")));
    }
    Ok(Self { address: address as usize })
  }

  /// Адрес как Python `int`.
  #[getter]
  const fn value(&self) -> usize
  {
    self.address
  }

  /// Интероп с кодом, ждущим обычный `int` (адрес).
  const fn __int__(&self) -> usize
  {
    self.address
  }

  /// Отладка: адрес в `0x`-форме.
  fn __repr__(&self) -> String
  {
    format!("chillffi.Pointer(0x{:x})", self.address)
  }
}

// =================================================================================================
// Строковые типы: `String` / `CString` / `RawString`.

/// `CString` — один C-аргумент, `NUL`-терминированный (`const char*`).
/// 
/// Явный тип — как литерал `c"..."` в Rust: `NUL`-терминированные параметры
/// (`strlen`, `strcmp`, `printf`-fmt).
/// 
/// Голый `str` уходит в `String` (`ptr`+`len`); сюда же идёт `ctypes` `c_char_p`.
/// 
/// Принимает и `bytes` для не-UTF8 C-строк.
#[pyclass(name = "CString")]
pub struct TypedCString
{
  /// `NUL`-терминированные байты.
  text: std::ffi::CString
}

#[pymethods]
impl TypedCString
{
  /// `str` (`utf8`) или `bytes`; `NUL` внутри — ошибка.
  #[new]
  fn new(value: &Bound<'_, PyAny>) -> PyResult<Self>
  {
    let bytes: Vec<u8> = if let Ok(text) = value.extract::<String>() {
      text.into_bytes()
    } else {
      value.extract().map_err(|_|
        PyRuntimeError::new_err("chillffi.CString: expected str or bytes"))?
    };

    let text: std::ffi::CString = std::ffi::CString::new(bytes).map_err(|_|
      PyRuntimeError::new_err("chillffi.CString: interior NUL byte"))?;

    Ok(Self { text })
  }

  /// Байты без `NUL` — как `.value` у `ctypes.c_char_p`.
  #[getter]
  fn value(&self) -> Vec<u8>
  {
    self.text.to_bytes().to_vec()
  }

  /// Отладка: `chillffi.CString("...")`.
  fn __repr__(&self) -> String
  {
    format!("chillffi.CString({:?})", self.text.to_string_lossy())
  }
}

/// `RawString` — один C-аргумент, указатель на байты без `NUL` (`uint8_t*`).
/// 
/// Голый `bytes` в `arg()` маппится сюда же. Длину C-сторона знает сама —
/// если нужен `(ptr, len)`, это `chillffi.String`.
#[pyclass(name = "RawString")]
pub struct TypedRawString
{
  /// Байты без `NUL`.
  bytes: Vec<u8>
}

#[pymethods]
impl TypedRawString
{
  /// `bytes`.
  #[new]
  const fn new(bytes: Vec<u8>) -> Self
  {
    Self { bytes }
  }

  /// Байты как Python `bytes`.
  #[getter]
  fn value(&self) -> Vec<u8>
  {
    self.bytes.clone()
  }

  /// Отладка: `chillffi.RawString(b"...")`.
  fn __repr__(&self) -> String
  {
    format!("chillffi.RawString({:?})", self.bytes)
  }
}

/// `String` — два C-аргумента `(ptr, len)` — `const char*, size_t`.
/// 
/// Один питоновский аргумент разворачивается в два C-аргумента силами
/// `chillffi` (`Value::String`). Голый `str` в `arg()` маппится сюда же
/// (как `&str` в Rust): `lib.call("strnlen").arg("hello world")` вместо
/// ручного `arg(mem).arg(len)`. Явный тип — когда вид типа нужен в вызове.
///
/// Только `str` (`utf8`): произвольные байты — это `RawString`/`Memory`.
#[pyclass(name = "String")]
pub struct TypedString
{
  /// `utf8`-строка.
  text: String
}

#[pymethods]
impl TypedString
{
  /// `str` (`utf8`).
  #[new]
  const fn new(text: String) -> Self
  {
    Self { text }
  }

  /// Строка как Python `str`.
  #[getter]
  fn value(&self) -> String
  {
    self.text.clone()
  }

  /// Отладка: `chillffi.String("...")`.
  fn __repr__(&self) -> String
  {
    format!("chillffi.String({:?})", self.text)
  }
}

// =================================================================================================

/// Наши `pyclass`-значения → `FfiArgValue`. Явный тип перебивает конвертацию
/// по значению: `chillffi.I32(-7)` уходит как `arg::<i32>()`, а не как `i64`.
pub fn typedArg(object: &Bound<'_, PyAny>) -> PyResult<Option<FfiArgValue>>
{
  if let Ok(v) = object.cast::<TypedI8>()             { Ok(Some(FfiArgValue::I8(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedI16>()       { Ok(Some(FfiArgValue::I16(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedI32>()       { Ok(Some(FfiArgValue::I32(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedI64>()       { Ok(Some(FfiArgValue::I64(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedIsize>()     { Ok(Some(FfiArgValue::Isize(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedU8>()        { Ok(Some(FfiArgValue::U8(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedU16>()       { Ok(Some(FfiArgValue::U16(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedU32>()       { Ok(Some(FfiArgValue::U32(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedU64>()       { Ok(Some(FfiArgValue::U64(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedUsize>()     { Ok(Some(FfiArgValue::Usize(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedF32>()       { Ok(Some(FfiArgValue::F32(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedF64>()       { Ok(Some(FfiArgValue::F64(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedBool>()      { Ok(Some(FfiArgValue::Bool(v.borrow().value))) }
  else if let Ok(v) = object.cast::<TypedPointer>()   { Ok(Some(FfiArgValue::Pointer(v.borrow().address))) }
  else if let Ok(v) = object.cast::<TypedCString>()   { Ok(Some(FfiArgValue::CString(v.borrow().text.clone()))) }
  else if let Ok(v) = object.cast::<TypedRawString>() { Ok(Some(FfiArgValue::RawString(v.borrow().bytes.clone()))) }
  else if let Ok(v) = object.cast::<TypedString>()    { Ok(Some(FfiArgValue::String(v.borrow().text.clone()))) }
  else                                                { Ok(None) }
}

// =================================================================================================

/// Скаляр формы раскладки: класс нашего типа (`chillffi.I32`, `chillffi.Pointer`, ...)
/// из списка `[chillffi.I32, chillffi.Pointer]` → `FfiType`.
///
/// Принимает только класс: инстанс (`chillffi.I32(5)`) — значение вызова, а не тип раскладки.
pub fn scalarShapeOf(py: Python<'_>, object: &Bound<'_, PyAny>) -> Option<FfiType>
{
  if !object.is_instance_of::<PyType>() {
    return None;
  }

  let t: Type =
       if object.is(py.get_type::<TypedI8>())      { FfiType::I8 }
  else if object.is(py.get_type::<TypedI16>())     { FfiType::I16 }
  else if object.is(py.get_type::<TypedI32>())     { FfiType::I32 }
  else if object.is(py.get_type::<TypedI64>())     { FfiType::I64 }
  else if object.is(py.get_type::<TypedIsize>())   { FfiType::Isize }
  else if object.is(py.get_type::<TypedU8>())      { FfiType::U8 }
  else if object.is(py.get_type::<TypedU16>())     { FfiType::U16 }
  else if object.is(py.get_type::<TypedU32>())     { FfiType::U32 }
  else if object.is(py.get_type::<TypedU64>())     { FfiType::U64 }
  else if object.is(py.get_type::<TypedUsize>())   { FfiType::Usize }
  else if object.is(py.get_type::<TypedF32>())     { FfiType::F32 }
  else if object.is(py.get_type::<TypedF64>())     { FfiType::F64 }
  else if object.is(py.get_type::<TypedBool>())    { FfiType::Bool }
  else if object.is(py.get_type::<TypedPointer>()) { FfiType::Pointer }
  else { return None };

  Some(t)
}

// =================================================================================================

/// Интероп с `ctypes`: инстанс → `FfiArgValue`.
/// 
/// `None` — это не `ctypes`, значение идёт в обычные ветки `pyToFfiArg`.
///
/// Принимаются простые типы по `_type_` (коду `ctypes._SimpleCData`):
/// 
/// - `'?'` → `Bool`;
/// 
/// - `'b'`, `'B'`, `'h'`, `'H'`, `'i'`, `'I'`, `'l'`, `'L'`, `'q'`, `'Q'` → целые нужной ширины
/// 
///   (`'l'`/`'L'` — `c_long`: `64` бита на unix (`LP64`), `32` на Windows);
/// 
/// - `'f'` → `F32`, `'d'` → `F64`;
/// 
/// - `'z'` → `CString` (`None` → `NULL`-указатель);
/// 
/// - `'P'` → `Pointer` (только `NULL`).
///
/// Отклоняются с объяснением:
/// 
/// - `'c'`, `'u'`, `'Z'`: в `chillffi` нет wide-string и одиночного `c_char`;
/// 
/// - Ненулевые `'P'`, `_Pointer` и `byref()`: адрес хоста в `Zygote clone` невалиден (изоляция);
/// 
/// - `Array` и `Structure`: упаковка — через `Memory`, структуры по значению — `chillffi.StructValue([...])`.
pub fn ctypesArg(object: &Bound<'_, PyAny>) -> PyResult<Option<FfiArgValue>>
{
  // -----------------------------------------------------------------------------------------------
  // `_type_` есть у инстансов `ctypes._SimpleCData` (унаследован от класса).
  
  let code: String = match object.getattr("_type_")
  {
    Ok(code) => match code.extract::<String>()
    {
      // `POINTER(c_int)._type_` — класс pointed-to, не символ — не наш случай.
      Ok(code) if code.len() == 1 => code,
      _ => return nonCdataArg(object)
    },
    Err(_) => return nonCdataArg(object)
  };

  // -----------------------------------------------------------------------------------------------
  // `.value` есть у всех `_SimpleCData`: `int`/`float`/`bool`/`bytes`/`None`.
  
  let value: Bound<'_, PyAny> = object.getattr("value")?;

  match code.as_str()
  {
    // - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -
    
    "?" => Ok(Some(FfiArgValue::Bool(value.extract::<bool>()?))),

    // - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -
    
    "b" => Ok(Some(FfiArgValue::I8(value.extract::<i64>()? as i8))),
    "h" => Ok(Some(FfiArgValue::I16(value.extract::<i64>()? as i16))),
    "i" => Ok(Some(FfiArgValue::I32(value.extract::<i64>()? as i32))),
    "q" => Ok(Some(FfiArgValue::I64(value.extract::<i64>()?))),
    "l" =>
    {
      // `c_long`: `64` бита на unix (`LP64`), `32` на Windows — как там его объявляет `ctypes`.
      if cfg!(target_os = "windows") {
        Ok(Some(FfiArgValue::I32(value.extract::<i64>()? as i32)))
      } else {
        Ok(Some(FfiArgValue::I64(value.extract::<i64>()?)))
      }
    }

    // - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -

    "B" => Ok(Some(FfiArgValue::U8(value.extract::<i64>()? as u8))),
    "H" => Ok(Some(FfiArgValue::U16(value.extract::<i64>()? as u16))),
    "I" => Ok(Some(FfiArgValue::U32(value.extract::<i64>()? as u32))),
    "Q" => Ok(Some(FfiArgValue::U64(value.extract::<u64>()?))),
    "L" =>
    {
      if cfg!(target_os = "windows") {
        Ok(Some(FfiArgValue::U32(value.extract::<i64>()? as u32)))
      } else {
        Ok(Some(FfiArgValue::U64(value.extract::<u64>()?)))
      }
    }

    // - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -

    "f" => Ok(Some(FfiArgValue::F32(value.extract::<f64>()? as f32))),
    "d" => Ok(Some(FfiArgValue::F64(value.extract::<f64>()?))),

    // - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -
    
    // `c_char_p`: `None` → `NULL`, `bytes` → `CString` (один указатель, `NUL` снаружи уже стоит).
    "z" =>
    {
      if value.is_none() {
        Ok(Some(FfiArgValue::Pointer(0)))
      } else
      {
        let bytes: Vec<u8> = value.extract()?;
        let text: std::ffi::CString = std::ffi::CString::new(bytes).map_err(|_|
          PyRuntimeError::new_err("ctypes c_char_p: interior NUL byte"))?;
        Ok(Some(FfiArgValue::CString(text)))
      }
    }

    // - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -

    // `c_void_p`: только `NULL` — ненулевое значение это адрес хоста.
    "P" =>
    {
      if value.is_none() {
        return Ok(Some(FfiArgValue::Pointer(0)));
      }
      let address: u64 = value.extract()?;
      if address == 0 {
        Ok(Some(FfiArgValue::Pointer(0)))
      } else
      {
        Err(PyRuntimeError::new_err(
          "ctypes c_void_p with a non-zero address: a host address is invalid in the Zygote clone \
           (process isolation) — use scope.alloc() (Memory) or an address received from C \
           within the same with block: chillffi.Pointer(addr)"
        ))
      }
    }

    // - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -

    "c" | "u" | "Z" => Err(PyRuntimeError::new_err(format!(
      "ctypes _type_ '{code}' is not supported: chillffi has no single c_char and no wide-string \
       — use chillffi.I8/U8, chillffi.CString(str) or chillffi.RawString(bytes)"
    ))),

    // - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -

    other => Err(PyRuntimeError::new_err(format!(
      "ctypes _type_ '{other}' is not supported (numeric, bool, c_char_p, c_void_p are expected)"
    )))

    // - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -
  }

  // -----------------------------------------------------------------------------------------------
}

/// Не `_SimpleCData`: `byref()`, `Array`, `Structure`, `POINTER(...)` — свой разбор.
fn nonCdataArg(object: &Bound<'_, PyAny>) -> PyResult<Option<FfiArgValue>>
{
  // -----------------------------------------------------------------------------------------------
  // `byref(obj)` — `CArgObject`: указатель на память хоста, в `Zygote clone` невалиден.
  
  let typeName: String = object.get_type().name()?.to_string();
  if typeName == "CArgObject"
  {
    return Err(PyRuntimeError::new_err(
      "ctypes.byref(...) gives a host address — invalid in the Zygote clone (process isolation). \
       Zygote clone memory: scope.alloc(n) → .arg(mem) / .arg(chillffi.Pointer(mem))"
    ));
  }

  // -----------------------------------------------------------------------------------------------
  
  // Дальше нужен `ctypes`: `Array` / `Structure` / `_Pointer`.
  let Ok(ctypes) = object.py().import("ctypes") else { return Ok(None) };

  // -----------------------------------------------------------------------------------------------
  // `ctypes.Array`: данные в памяти хоста — ошибка с подсказкой (`scope.alloc` + `Memory.write`).
  
  let isArray: bool = ctypes
    .getattr("Array")
    .and_then(|t| object.is_instance(&t))
    .unwrap_or(false);
  if isArray
  {
    return Err(PyRuntimeError::new_err(
      "ctypes.Array: the data lives in host memory — invalid in the Zygote clone. \
       Copy it into Zygote clone memory: mem = scope.alloc(n); mem.write(bytes)"
    ));
  }

  // -----------------------------------------------------------------------------------------------
  // `ctypes.Structure`: тоже память хоста — ошибка с подсказкой
  // (`chillffi.StructValue`, `Memory.readStruct`/`writeStruct`).
  // todo Тоже? что значит тоже? кто это поймёт? а ещё упоминания. Надо проще? Тем более если написано - то зачем цитировать?
  
  let isStructure: bool = ctypes
    .getattr("Structure")
    .and_then(|t| object.is_instance(&t))
    .unwrap_or(false);
  if isStructure
  {
    // todo Тут очень странно, если это список - то можно списком. Но вроде нет.
    //  Но я не выделил до конца ` их, потому что слишком нетак написано.
    //  А ещё ссылки на какие-то 2 вещи в конце - они зачем тут?
    return Err(PyRuntimeError::new_err(
      "`ctypes.Structure`: the instance lives in host memory, invalid in the Zygote clone. \
       Structs by value — `chillffi.StructValue([...])`; buffer layout — \
       Memory.readStruct/writeStruct (examples/byValueStruct, reprStruct)."
    ));
  }

  // -----------------------------------------------------------------------------------------------
  // `ctypes.POINTER(...)`: `NULL` → `Pointer(0)`; ненулевой — адрес хоста, ошибка.
  
  let isPointer: bool = ctypes
    .getattr("_Pointer")
    .and_then(|t| object.is_instance(&t))
    .unwrap_or(false);
  if isPointer
  {
    // `ctypes.cast(p, c_void_p).value` — адрес, на который указывает `POINTER(...)`.
    let cast: Bound<'_, PyAny> =
      ctypes.call_method1("cast", (object, ctypes.getattr("c_void_p")?))?;
    let target: Bound<'_, PyAny> = cast.getattr("value")?;

    return if target.is_none() {
      Ok(Some(FfiArgValue::Pointer(0))) // `NULL`-указатель — легален
    } else
    {
      Err(PyRuntimeError::new_err(
        "`ctypes.POINTER(...)` with a non-zero address: a host address is invalid in the `Zygote clone` \
         (process isolation) — use `scope.alloc()` / an address received from C"
      ))
    };
  }

  // -----------------------------------------------------------------------------------------------

  Ok(None)

  // -----------------------------------------------------------------------------------------------
}

// =================================================================================================
// `.result()`: строка | класс нашего типа | класс `ctypes` → токен диспетчера.

/// Класс нашего типа → токен `.result()`.
fn expectTokenOfName(name: &str) -> Option<&'static str>
{
  match name
  {
    "I8" => Some("i8"),
    "I16" => Some("i16"),
    "I32" => Some("i32"),
    "I64" => Some("i64"),
    "Isize" => Some("isize"),
    "U8" => Some("u8"),
    "U16" => Some("u16"),
    "U32" => Some("u32"),
    "U64" => Some("u64"),
    "Usize" => Some("usize"),
    "F32" => Some("f32"),
    "F64" => Some("f64"),
    "Bool" => Some("bool"),
    "Pointer" => Some("pointer"),
    _ => None
  }
}

/// Код `ctypes._type_` класса → токен `.result()`. Результат-тип — то, что читается
/// из регистра: числовые, `bool` и адреса (`'z'/'P'/'Z'` → `pointer`).
fn ctypesExpectToken(code: &str) -> Option<&'static str>
{
  match code
  {
    "?" => Some("bool"),
    "b" => Some("i8"),
    "h" => Some("i16"),
    "i" => Some("i32"),
    "q" => Some("i64"),
    "B" => Some("u8"),
    "H" => Some("u16"),
    "I" => Some("u32"),
    "Q" => Some("u64"),
    "f" => Some("f32"),
    "d" => Some("f64"),
    "z" | "P" | "Z" => Some("pointer"),
    "l" =>
    {
      if cfg!(target_os = "windows") {
        Some("i32")
      } else {
        Some("i64")
      }
    }
    "L" =>
    {
      if cfg!(target_os = "windows") {
        Some("u32")
      } else {
        Some("u64")
      }
    }
    _ => None
  }
}

/// Известные диспетчеру токены результата.
/// 
/// Проверка здесь, чтобы опечатка ловилась на `.result("i3")`, а не на вызове.
const ExpectTokens: [&str; 20] =
[
  "f64", "double", "f32", "float",
  "i64", "long", "i32", "int", "i16", "i8", "isize",
  "u64", "u32", "u16", "u8", "usize",
  "pointer", "ptr", "bool", "void"
];

/// `.result(x)`: x — строковый токен (`"i32"`), класс нашего типа (`chillffi.I32`)
/// или класс `ctypes` (`ctypes.c_int32`). Возвращает токен диспетчера `dispatch`.
///
/// Строковые типы результатом не читаются: адрес — `.result(Pointer)`,
/// байты — из `Memory`. Инстансы наших типов в `.result()` не проходят —
/// там нужен тип, не значение.
pub fn expectToken(object: &Bound<'_, PyAny>) -> PyResult<String>
{
  // -----------------------------------------------------------------------------------------------
  // Строковый токен — как раньше: `.result("i32")`.
  
  if let Ok(token) = object.extract::<String>()
  {
    return if ExpectTokens.contains(&token.as_str()) {
      Ok(token)
    } else {
      Err(PyRuntimeError::new_err(format!(
        ".result(): unknown result type '{token}': expected f64|f32|i64|i32|i16|i8|isize|u64|u32|u16|u8|usize|pointer|bool|void"
      )))
    };
  }

  // -----------------------------------------------------------------------------------------------
  // Класс `ctypes`: `.result(ctypes.c_int32)` — тип из `_type_`.
  
  if let Ok(code) = object.getattr("_type_")
  {
    if let Ok(code) = code.extract::<String>()
    {
      if code.len() == 1
      {
        return ctypesExpectToken(&code)
          .map(|token| token.to_string())
          .ok_or_else(|| {
            PyRuntimeError::new_err(format!(
              ".result(): a ctypes type with _type_ '{code}' is not readable as a result \
               (numeric and bool are; char*/void* is an address — .result(Pointer))"
            ))
          });
      }
    }
  }

  // -----------------------------------------------------------------------------------------------
  // Класс нашего типа: `.result(chillffi.I32)`.
  
  if object.is_instance_of::<PyType>()
  {
    let name: String = object.getattr("__name__")?.extract()?;

    if let Some(token) = expectTokenOfName(&name) {
      return Ok(token.to_string());
    }

    return if matches!(name.as_str(), "CString" | "RawString" | "String")
    {
      Err(PyRuntimeError::new_err(format!(
        ".result(): string types ({name}) are not readable as a result — \
         return the address via .result(Pointer), read bytes from Memory"
      )))
    } else
    {
      Err(PyRuntimeError::new_err(format!(
        ".result(): the chillffi type '{name}' cannot be a result"
      )))
    };
  }

  // -----------------------------------------------------------------------------------------------

  Err(PyRuntimeError::new_err(format!(
    ".result(): expected a string token ('i32'), a chillffi class (I32) or a ctypes class \
     (c_int32), got {}",
    object.get_type().name()?
  )))

  // -----------------------------------------------------------------------------------------------
}

// =================================================================================================
