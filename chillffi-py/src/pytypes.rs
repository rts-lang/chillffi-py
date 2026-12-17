use crate::args::FfiArgValue;
use crate::memory::PyMemory;
use chillffi::ffi::types::Type as FfiType;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyBool, PyFloat, PyInt, PyModule, PyString, PyType};
// =================================================================================================
// `pytypes.rs` — питоновские типы FFI: зеркало `Type` из `chillffi`
// (`chillffi.I32(-7)`, `chillffi.Pointer(...)`, строковые типы) + интероп
// с `ctypes` (инстансы как аргументы, классы в аннотации результата).
// =================================================================================================
// Числовые типы: `I8..I64`, `Isize`, `U8..U64`, `Usize`, `F32`, `F64`, `Bool`.

/// Реализует типизированный целочисленный pyclass:
/// Python int с проверкой диапазона (выход за границу — ошибка).
macro_rules! typedInt
{
  ($class:ident, $pyName:literal, $rust:ty, $min:expr, $max:expr) =>
  {
    #[doc = concat!("Явно типизированный FFI-аргумент `", $pyName,
                    "` — зеркало `chillffi::ffi::types::Type::", $pyName,
                    "` (как `arg::<", stringify!($rust), ">()` в Rust).\n\n",
                    "Значение — Python int; выход за диапазон — ошибка, не обрезка.")]
    #[pyclass(name = $pyName)]
    pub(crate) struct $class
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
      fn value(&self) -> i128
      {
        self.value as i128
      }

      /// Интероп с кодом, ждущим обычный `int`.
      fn __int__(&self) -> i128
      {
        self.value as i128
      }

      // todo desc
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
    pub(crate) struct $class
    {
      value: $rust
    }

    #[pymethods]
    impl $class
    {
      /// Python `int`|`float`.
      #[new]
      fn new(value: f64) -> Self
      {
        Self { value: value as $rust }
      }

      /// Значение как Python `float` (`f64`).
      #[getter]
      fn value(&self) -> f64
      {
        self.value as f64
      }

      // todo desc
      fn __float__(&self) -> f64
      {
        self.value as f64
      }

      // todo desc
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
pub(crate) struct TypedBool
{
  // todo desc
  value: bool
}

#[pymethods]
impl TypedBool
{
  /// Python `bool`.
  #[new]
  fn new(value: bool) -> Self
  {
    Self { value }
  }

  // todo desc
  #[getter]
  fn value(&self) -> bool
  {
    self.value
  }

  // todo desc
  fn __bool__(&self) -> bool
  {
    self.value
  }

  // todo desc
  fn __repr__(&self) -> String
  {
    format!("chillffi.Bool({})", self.value)
  }
}

// =================================================================================================
// `Pointer`: сырой адрес в пространстве клона (`Value::Pointer`).

/// `Pointer` — один C-аргумент, сырой адрес (`void*`).
///
/// Адрес обязан быть из пространства клона: `scope.alloc()` (Memory) или
/// адрес, возвращённый C-функцией в этом же `with`-блоке (`malloc`/`calloc`/...,
/// читается `.result(Pointer)` как `int`). Адрес хоста в клоне невалиден — изоляция.
///
/// ```python
/// mem = scope.alloc(16)            # память клона
/// libc.memset.arg(Pointer(mem)).arg(65).arg(Usize(16)).result()
/// addr = libc.calloc.arg(4).arg(8).result(Pointer)  # адрес, вернувшийся из C
/// libc.free.arg(Pointer(addr)).result()             # освободить там же
/// ```
#[pyclass(name = "Pointer")]
pub(crate) struct TypedPointer
{
  /// Адрес в пространстве клона; `pub(crate)` — читается в `scope.pointer(addr)`.
  pub(crate) address: usize
}

#[pymethods]
impl TypedPointer
{
  /// Python `int` (адрес клона) или `Memory` (`scope.alloc`).
  #[new]
  fn new(value: &Bound<'_, PyAny>) -> PyResult<Self>
  {
    // Память клона → её адрес (то же, что голый Memory в `arg()`).
    if let Ok(memory) = value.cast::<PyMemory>() {
      return Ok(Self { address: memory.borrow().address });
    }

    let address: i128 = value.extract().map_err(|_|
      PyRuntimeError::new_err(
        "chillffi.Pointer: ожидаю int (адрес клона) или Memory (scope.alloc)"))?;

    if address < 0 {
      return Err(PyRuntimeError::new_err(format!(
        "chillffi.Pointer out of range: {address} отрицательный адрес")));
    }
    Ok(Self { address: address as usize })
  }

  /// Адрес как Python `int`.
  #[getter]
  fn value(&self) -> usize
  {
    self.address
  }

  // todo desc
  fn __int__(&self) -> usize
  {
    self.address
  }

  // todo desc
  fn __repr__(&self) -> String
  {
    format!("chillffi.Pointer(0x{:x})", self.address)
  }
}

// =================================================================================================
// Строковые типы: `CString` / `RawString` / `String` (`ptr`+`len`).

/// `CString` — один C-аргумент, `NUL`-терминированный (`const char*`).
/// Явный тип — как литерал `c"..."` в Rust: `NUL`-терминированные параметры
/// (`strlen`, `strcmp`, printf-fmt). Голый `str` уходит в `String` (ptr+len);
/// сюда же идёт ctypes `c_char_p`. Принимает и `bytes` для не-UTF8 C-строк.
#[pyclass(name = "CString")]
pub(crate) struct TypedCString
{
  // todo desc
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
        PyRuntimeError::new_err("chillffi.CString: ожидаю str или bytes"))?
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

  // todo desc
  fn __repr__(&self) -> String
  {
    format!("chillffi.CString({:?})", self.text.to_string_lossy())
  }
}

/// `RawString` — один C-аргумент, указатель на байты без `NUL` (`uint8_t*`).
/// Голый `bytes` в `arg()` маппится сюда же. Длину C-сторона знает сама —
/// если нужен `(ptr, len)`, это `chillffi.String`.
#[pyclass(name = "RawString")]
pub(crate) struct TypedRawString
{
  // todo desc
  bytes: Vec<u8>
}

#[pymethods]
impl TypedRawString
{
  /// `bytes`.
  #[new]
  fn new(bytes: Vec<u8>) -> Self
  {
    Self { bytes }
  }

  // todo desc
  #[getter]
  fn value(&self) -> Vec<u8>
  {
    self.bytes.clone()
  }

  // todo desc
  fn __repr__(&self) -> String
  {
    format!("chillffi.RawString({:?})", self.bytes)
  }
}

/// `String` — два C-аргумента `(ptr, len)` — `const char*, size_t`.
/// Один питоновский аргумент разворачивается в два C-аргумента силами
/// `chillffi` (`Value::String`). Голый `str` в `arg()` маппится сюда же
/// (как `&str` в Rust): `lib.call("strnlen").arg("hello world")` вместо
/// ручного `arg(mem).arg(len)`. Явный тип — когда вид типа нужен в вызове.
///
/// Только `str` (`utf8`): произвольные байты — это `RawString`/`Memory`.
#[pyclass(name = "String")]
pub(crate) struct TypedString
{
  // todo desc
  text: String
}

#[pymethods]
impl TypedString
{
  /// `str` (`utf8`).
  #[new]
  fn new(text: String) -> Self
  {
    Self { text }
  }

  // todo desc
  #[getter]
  fn value(&self) -> String
  {
    self.text.clone()
  }

  // todo desc
  fn __repr__(&self) -> String
  {
    format!("chillffi.String({:?})", self.text)
  }
}

// =================================================================================================
// Наши типы → `FfiArgValue`.

/// Наши pyclass-значения → `FfiArgValue`. Явный тип перебивает конвертацию
/// по значению: `chillffi.I32(-7)` уходит как `arg::<i32>()`, а не как `i64`.
pub(crate) fn typedArg(object: &Bound<'_, PyAny>) -> PyResult<Option<FfiArgValue>>
{
  return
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
// Классы-скаляры → форма раскладки.

/// Класс нашего типа в списке формы (`[chillffi.I32, chillffi.Pointer]`) →
/// скаляр `FfiType`. Класс сам и есть форма: инстанс сюда не проходит —
/// он значение вызова, а не тип раскладки. Строковых форм нет (`String`/
/// `CString`/`RawString` — только аргументы вызова), их классы не совпадают
/// ни с одной веткой.
pub(crate) fn scalarShapeOf(py: Python<'_>, object: &Bound<'_, PyAny>) -> Option<FfiType>
{
  if !object.is_instance_of::<PyType>() {
    return None;
  }

  let t =
       if object.is(&py.get_type::<TypedI8>())      { FfiType::I8 }
  else if object.is(&py.get_type::<TypedI16>())     { FfiType::I16 }
  else if object.is(&py.get_type::<TypedI32>())     { FfiType::I32 }
  else if object.is(&py.get_type::<TypedI64>())     { FfiType::I64 }
  else if object.is(&py.get_type::<TypedIsize>())   { FfiType::Isize }
  else if object.is(&py.get_type::<TypedU8>())      { FfiType::U8 }
  else if object.is(&py.get_type::<TypedU16>())     { FfiType::U16 }
  else if object.is(&py.get_type::<TypedU32>())     { FfiType::U32 }
  else if object.is(&py.get_type::<TypedU64>())     { FfiType::U64 }
  else if object.is(&py.get_type::<TypedUsize>())   { FfiType::Usize }
  else if object.is(&py.get_type::<TypedF32>())     { FfiType::F32 }
  else if object.is(&py.get_type::<TypedF64>())     { FfiType::F64 }
  else if object.is(&py.get_type::<TypedBool>())    { FfiType::Bool }
  else if object.is(&py.get_type::<TypedPointer>()) { FfiType::Pointer }
  else { return None };

  Some(t)
}

// =================================================================================================
// `ctypes`-инстансы → `FfiArgValue` (интероп).

/// `ctypes`-инстанс → `FfiArgValue`; `None` — `это не ctypes`, идём в обычные ветки.
///
/// Таблица по `_type_` (коду `ctypes._SimpleCData`):
///   '?'→Bool, 'b/B/h/H/i/I/l/L/q/Q'→целые нужной ширины ('l/L' — c_long:
///   64 бита на unix LP64, 32 на Windows), 'f'→F32, 'd'→F64,
///   'z'→CString (None → NULL-указатель), 'P'→Pointer (только NULL).
///
/// Не поддержаны и отклоняются с объяснением: 'c'/'u'/'Z' (в `chillffi` нет
/// wide-string и одиночного c_char), ненулевые 'P' и `_Pointer` (адрес хоста
/// в клоне невалиден — изоляция), `byref()` (туда же), `Array`/`Structure`
/// (упаковка — через `Memory`; структуры по значению — `chillffi.StructValue([...])`).
pub(crate) fn ctypesArg(object: &Bound<'_, PyAny>) -> PyResult<Option<FfiArgValue>>
{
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

  // `.value` есть у всех `_SimpleCData`: `int`/`float`/`bool`/`bytes`/`None`.
  let value: Bound<'_, PyAny> = object.getattr("value")?;

  match code.as_str()
  {
    "?" => Ok(Some(FfiArgValue::Bool(value.extract::<bool>()?))),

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

    "f" => Ok(Some(FfiArgValue::F32(value.extract::<f64>()? as f32))),
    "d" => Ok(Some(FfiArgValue::F64(value.extract::<f64>()?))),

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
          "ctypes c_void_p with a non-zero address: the host address is invalid in the clone \
           (process isolation) - use scope.alloc() (Memory) or an address \
           received from C in this same with-block: chillffi.Pointer(addr)"
        ))
      }
    }

    "c" | "u" | "Z" => Err(PyRuntimeError::new_err(format!(
      "ctypes _type_ '{code}' не поддержан: в chillffi нет одиночного c_char и wide-string \
       — используй chillffi.I8/U8, chillffi.CString(str) или chillffi.RawString(bytes)"
    ))),

    other => Err(PyRuntimeError::new_err(format!(
      "ctypes _type_ '{other}' не поддержан (нужны числовые, bool, c_char_p, c_void_p)"
    )))
  }
}

/// Не `_SimpleCData`: `byref()`, `Array`, `Structure`, `POINTER(...)` — свой разбор.
fn nonCdataArg(object: &Bound<'_, PyAny>) -> PyResult<Option<FfiArgValue>>
{
  // `byref(obj)` — `CArgObject`: указатель на память хоста, в клоне невалиден.
  let typeName: String = object.get_type().name()?.to_string();
  if typeName == "CArgObject"
  {
    return Err(PyRuntimeError::new_err(
      "ctypes.byref(...) даёт адрес хоста — в клоне невалиден (изоляция процессов). \
       Память клона: scope.alloc(n) → .arg(mem) / .arg(chillffi.Pointer(mem))"
    ));
  }

  // Дальше нужен `ctypes`: `Array` / `Structure` / `_Pointer`.
  let Ok(ctypes) = object.py().import("ctypes") else { return Ok(None) };

  let isArray: bool = ctypes
    .getattr("Array")
    .and_then(|t| object.is_instance(&t))
    .unwrap_or(false);
  if isArray
  {
    return Err(PyRuntimeError::new_err(
      "ctypes.Array: данные в памяти хоста — в клоне невалидны. \
       Скопируй в память клона: mem = scope.alloc(n); mem.write(bytes)"
    ));
  }

  let isStructure: bool = ctypes
    .getattr("Structure")
    .and_then(|t| object.is_instance(&t))
    .unwrap_or(false);
  if isStructure
  {
    return Err(PyRuntimeError::new_err(
      "ctypes.Structure: инстанс уходит в память хоста, в клоне невалиден. \
       Структуры по значению — chillffi.StructValue([...]); раскладка буфера — \
       Memory.readStruct/writeStruct (examples/byValueStruct, reprStruct)"
    ));
  }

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

    return if target.is_none()
    {
      Ok(Some(FfiArgValue::Pointer(0))) // `NULL`-указатель — легален
    }
    else
    {
      Err(PyRuntimeError::new_err(
        "ctypes.POINTER(...) с ненулевым адресом: адрес хоста невалиден в клоне \
         (изоляция процессов) — используй scope.alloc() / адрес, полученный от C"
      ))
    };
  }

  Ok(None)
}

// =================================================================================================
// `.result()`: аннотация цели присваивания — класс нашего типа | класс `ctypes`
// | строковый токен (`inferredExpectToken` достаёт её из кадра вызывающего)
// → токен диспетчера.

/// Класс нашего типа по идентичности → токен `.result()`. Сравнение `is` с
/// классами самих pyclass (`py.get_type`) — без `getattr`: пользовательский
/// код (property, `__getattr__`) не исполняется, самозванка с тем же
/// `__name__` не проходит.
fn ownTypeToken<'py>(py: Python<'py>, object: &Bound<'py, PyAny>) -> Option<&'static str>
{
  if object.is(&py.get_type::<TypedI8>())    { return Some("i8") }
  if object.is(&py.get_type::<TypedI16>())   { return Some("i16") }
  if object.is(&py.get_type::<TypedI32>())   { return Some("i32") }
  if object.is(&py.get_type::<TypedI64>())   { return Some("i64") }
  if object.is(&py.get_type::<TypedIsize>()) { return Some("isize") }
  if object.is(&py.get_type::<TypedU8>())    { return Some("u8") }
  if object.is(&py.get_type::<TypedU16>())   { return Some("u16") }
  if object.is(&py.get_type::<TypedU32>())   { return Some("u32") }
  if object.is(&py.get_type::<TypedU64>())   { return Some("u64") }
  if object.is(&py.get_type::<TypedUsize>()) { return Some("usize") }
  if object.is(&py.get_type::<TypedF32>())   { return Some("f32") }
  if object.is(&py.get_type::<TypedF64>())   { return Some("f64") }
  if object.is(&py.get_type::<TypedBool>())  { return Some("bool") }
  if object.is(&py.get_type::<TypedPointer>()) { return Some("pointer") }

  // Аннотация Python `bool` — тот же `_Bool` регистра, ширины не выбирает.
  if object.is(&py.get_type::<PyBool>()) { return Some("bool") }

  None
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

/// Классы ctypes, читаемые из регистра результата: `(имя, код _type_)`.
/// Код → токен — та же таблица `ctypesExpectToken`; класс берётся по имени
/// из настоящего модуля `ctypes` (сравнение по идентичности). `c_char`/`c_wchar`
/// не читаются как результат (символ ≠ число из регистра), `c_ssize_t`/`c_size_t`
/// — платформенная ширина, как у `c_long`/`c_ulong`.
const CtypesResultTypes: [(&str, &str); 18] =
[
  ("c_bool", "?"),
  ("c_byte", "b"), ("c_ubyte", "B"),
  ("c_short", "h"), ("c_ushort", "H"),
  ("c_int", "i"), ("c_uint", "I"),
  ("c_long", "l"), ("c_ulong", "L"),
  ("c_longlong", "q"), ("c_ulonglong", "Q"),
  ("c_ssize_t", "l"), ("c_size_t", "L"),
  ("c_float", "f"), ("c_double", "d"),
  ("c_char_p", "z"), ("c_wchar_p", "Z"), ("c_void_p", "P")
];

/// Класс ctypes по идентичности с классами настоящего модуля: `(имя, код)` →
/// токен. `getattr` выполняется только на модуле `ctypes` (доверенном, без
/// property/`__getattr__`); подкласс не идентичен классу — не проходит:
/// набор типов точный, а не duck-типизация по `_type_`. Модуля нет
/// (экзотика) — `None`: таблица пуста.
fn ctypesTypeToken<'py>(py: Python<'py>, object: &Bound<'py, PyAny>) -> PyResult<Option<&'static str>>
{
  let ctypes: Bound<'_, PyModule> = match py.import("ctypes")
  {
    Ok(module) => module,
    Err(_) => return Ok(None)
  };

  for (name, code) in CtypesResultTypes
  {
    if let Ok(class) = ctypes.getattr(name)
    {
      if object.is(&class)
      {
        return Ok(ctypesExpectToken(code));
      }
    }
  }

  Ok(None)
}

/// Строковый тип нашего класса по идентичности — имя для отказа: адрес
/// читается через `.result(Pointer)`, байты — из `Memory`.
fn ownStringTypeName<'py>(py: Python<'py>, object: &Bound<'py, PyAny>) -> Option<&'static str>
{
  if object.is(&py.get_type::<TypedCString>())   { return Some("CString") }
  if object.is(&py.get_type::<TypedRawString>()) { return Some("RawString") }
  if object.is(&py.get_type::<TypedString>())    { return Some("String") }

  None
}

/// Известные диспетчеру токены результата. Проверка здесь,
/// чтобы опечатка ловилась на строковой аннотации `"i3"`, а не на вызове.
const ExpectTokens: [&str; 20] =
[
  "f64", "double", "f32", "float",
  "i64", "long", "i32", "int", "i16", "i8", "isize",
  "u64", "u32", "u16", "u8", "usize",
  "pointer", "ptr", "bool", "void"
];

/// Аннотация цели присваивания (объект из `inferredExpectToken`): класс нашего
/// типа (`chillffi.I32`), класс ctypes (`ctypes.c_int32`) или строковый токен
/// (`"i32"` — мост к старой записи). Всё сводится в один токен диспетчера
/// `dispatch`.
///
/// Классы сверяются по идентичности с фиксированным набором (наши pyclass и
/// классы настоящего модуля `ctypes`): подкласс ctypes, класс-самозванка по
/// имени, посторонний объект — отказ. Никакого `getattr` по чужому объекту:
/// сравнение `is` пользовательский код не исполняет.
///
/// Строковые типы результатом не читаются: адрес — аннотация `chillffi.Pointer`,
/// байты — из `Memory`. Значения (`chillffi.I32(5)`) в аннотации не проходят —
/// там нужен тип, не значение.
pub(crate) fn expectToken(py: Python<'_>, object: &Bound<'_, PyAny>) -> PyResult<String>
{
  // 1. Строковый токен: строковая аннотация `"i32"`.
  if let Ok(token) = object.extract::<String>()
  {
    return if ExpectTokens.contains(&token.as_str()) {
      Ok(token)
    } else {
      Err(unknownResultType(&token))
    };
  }

  // 2. Класс нашего типа (`chillffi.I32`) — по идентичности.
  if let Some(token) = ownTypeToken(py, object)
  {
    return Ok(token.to_string());
  }

  // 3. Класс ctypes (`ctypes.c_int32`) — по идентичности с настоящим модулем.
  if let Some(token) = ctypesTypeToken(py, object)?
  {
    return Ok(token.to_string());
  }

  // 4. Форма структуры (`chillffi.Structure([...])`) — не скаляр: её
  //    читает `.resultStruct([...])`.
  if object.cast::<crate::structs::PyStructure>().is_ok()
  {
    return Err(PyRuntimeError::new_err(
      ".result(): chillffi.Structure([...]) is a struct layout, not a scalar result: \
       read it via .resultStruct([...]) (like resultStruct(&[Type]) in Rust)"
    ));
  }

  // 5. Строковые типы — по идентичности: имя известно без `getattr`.
  if let Some(name) = ownStringTypeName(py, object)
  {
    return Err(PyRuntimeError::new_err(format!(
      ".result(): string types ({name}) are not readable as a result: \
       the address goes via .result(Pointer), the bytes are read from Memory"
    )));
  }

  Err(PyRuntimeError::new_err(format!(
    ".result(): in an annotation expected a chillffi class (I32), a ctypes class \
     (c_int32) or a string token ('i32'), got {}. Exact classes only: ctypes \
     subclasses and same-named classes are not resolved",
    object.get_type().name()?
  )))
}

// =================================================================================================

/// Голый `.result()`: тип результата выводится из аннотации цели присваивания —
/// `pid: chillffi.I32 = lib.getpid.result()` (аналог `let pid: i32 = ...result()?`
/// в Rust, где тип из `let` выводит компилятор; в Python его доставляет
/// аннотация). Аннотация — правописание одного из известных C ABI типов:
/// `from __future__ import annotations` роли не играет (читается AST исходника,
/// не `__annotations__`), классы сверяются по идентичности — чтение аннотации
/// не исполняет пользовательский код (см. `resolveAnnotation`, `expectToken`).
///
/// Оркестрация — в Rust, примитивы — API Python (`sys`, `ast`, `linecache`,
/// `executing`) через pyo3, без встроенных Python-исходников. Два пути до
/// узла присваивания:
///   * `executing` — точный узел по байткоду (`f_lasti` → AST): многострочные
///     цепочки, IPython; узел найден — ответ окончательный, фолбэка нет;
///   * без него (не установлен / узел не сопоставился) — разбор исходника
///     кадра через `linecache` + `ast`: привязка по спану текущей инструкции
///     (`f_lasti` → `co_positions()`, PEP 657, 3.11+) — аннотация только того
///     `AnnAssign`, чьё значение и есть этот вызов; на 3.10 позиций нет —
///     строка вызова плюс структурная проверка RHS (best-effort).
///
/// Нет узла или аннотации (REPL/`exec` без исходника, не-присваивание, вызов
/// внутри чужого выражения) — None: голый `.result()` остаётся void, как
/// раньше. Аннотации без ширины (`int`/`float`) — строгий отказ: они не задают
/// чтение регистра C ABI (`int` мог бы значить i32/i64/isize, `float` — f32/f64).
pub(crate) fn inferredExpectToken(py: Python<'_>) -> PyResult<Option<Bound<'_, PyAny>>>
{
  let frame: Bound<'_, PyAny> = match callerFrame(py)?
  {
    Some(frame) => frame,
    None => return Ok(None)
  };

  let annotation: Bound<'_, PyAny> = match assignmentAnnotationNode(py, &frame)?
  {
    Some(node) => resolveAnnotation(py, &frame, &node)?,
    None => return Ok(None)
  };

  if annotation.is(&py.get_type::<PyInt>()) || annotation.is(&py.get_type::<PyFloat>())
  {
    return Err(PyRuntimeError::new_err(
      ".result(): the 'int'/'float' annotation has no width: it does not define the \
       C ABI register read. A precise type: chillffi.I32/I64/Isize/Usize/..., \
       chillffi.F32/F64, ctypes.c_int32/c_double/... or a string token 'i32'/'f64'"
    ));
  }

  Ok(Some(annotation))
}

/// Кадр вызывающего: нативный `.result()` питоновских кадров не создаёт,
/// поэтому `sys._getframe(0)` — верхний кадр стека — ровно тот, в котором
/// написано присваивание. Кадра нет (пустой стек) — выводить не из чего: None.
fn callerFrame(py: Python<'_>) -> PyResult<Option<Bound<'_, PyAny>>>
{
  let sys: Bound<'_, PyModule> = py.import("sys")?;

  match sys.getattr("_getframe")?.call1((0,))
  {
    Ok(frame) => Ok(Some(frame)),
    Err(_) => Ok(None)
  }
}

/// Узел аннотации присваивания кадра: `executing` — точный узел по байткоду,
/// без него — разбор исходника (`linecache` + `ast`).
fn assignmentAnnotationNode<'py>(py: Python<'py>, frame: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>>
{
  match callNodeByExecuting(py, frame)
  {
    // `executing` дал узел вызова — поднимаемся к обёртке: у каждого родителя
    // ответ окончательный (`AnnAssign` — аннотация; `Assign`/`Expr` и прочее — её нет).
    Some(node) => annAssignAnnotation(py, &node),
    None => annotationBySource(py, frame)
  }
}

/// `executing.Source.executing(frame).node` — узел вызова. Библиотека не
/// установлена или узел не сопоставился — None: тихий переход к разбору исходника.
fn callNodeByExecuting<'py>(py: Python<'py>, frame: &Bound<'py, PyAny>) -> Option<Bound<'py, PyAny>>
{
  let executing = py.import("executing").ok()?;

  let node = executing.getattr("Source")
    .and_then(|source| source.call_method1("executing", (frame,)))
    .and_then(|found| found.getattr("node"))
    .ok()?;

  if node.is_none() { return None }
  Some(node)
}

/// Подъём от узла вызова к обёртке присваивания: `AnnAssign` — вернуть
/// аннотацию, но только если вызов — само значение присваивания; обёртки без
/// аннотации (`Assign`, `Expr`, ...) — None; дальше — к родителю (у корня
/// дерева `parent` отсутствует).
fn annAssignAnnotation<'py>(py: Python<'py>, callNode: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>>
{
  let ast: Bound<'_, PyModule> = py.import("ast")?;
  let annAssign: Bound<'_, PyAny> = ast.getattr("AnnAssign")?;
  let noAnnotation: [&Bound<'_, PyAny>; 7] = [
    &ast.getattr("Assign")?, &ast.getattr("AugAssign")?, &ast.getattr("Expr")?,
    &ast.getattr("For")?, &ast.getattr("While")?, &ast.getattr("With")?, &ast.getattr("Return")?
  ];

  let mut node: Option<Bound<'_, PyAny>> = Some(callNode.clone());
  while let Some(current) = node
  {
    if current.get_type().is(&annAssign)
    {
      // Аннотация применяется, только если вызов — само значение присваивания
      // (`pid: chillffi.I32 = lib.getpid.result()`) или узел внутри цепочки,
      // чей внешний вызов — `.result()` (многострочный RHS: `executing` может
      // указать на внутренний `CALL`, а не на узел всего выражения).
      // Вызов внутри чужого выражения (`identity(lib.f.result())`, элемент
      // comprehension) аннотацию обёртки не получает: значение присваивания
      // само не является вызовом `.result()`.
      let value: Option<Bound<'_, PyAny>> = current.getattr("value").ok().filter(|value| !value.is_none());
      let isTarget: bool = match &value
      {
        Some(value) => value.is(callNode) || (isResultCall(&ast, value) && nodeWithin(value, callNode)),
        None => false
      };

      return if isTarget
      {
        current.getattr("annotation").map(Some)
      }
      else
      {
        Ok(None)
      };
    }

    if noAnnotation.iter().any(|wrapper| current.get_type().is(wrapper))
    {
      return Ok(None);
    }

    node = current.getattr("parent").ok();
  }

  Ok(None)
}

/// Разбор исходника кадра: `AnnAssign`, чьё значение и есть вызов.
/// Исходник — весь файл через `linecache`: присваивание бывает
/// многострочным. Любой сбой (нет исходника, файл не читается, дерево не
/// строится) — None: запасной путь не имеет права ломать вызов.
///
/// Привязка — по позиции текущей инструкции кадра (`f_lasti` →
/// `co_positions()`, PEP 657, 3.11+). Спан `CALL` у однострочного вызова
/// совпадает со спаном RHS. У многострочной цепочки (скобки, переносы)
/// инструкция `.result()` покрывает только свою строку, не всё выражение —
/// тогда спан инструкции лежит внутри спана значения, и значение само
/// является вызовом `.result()`. Вложенный вызов (`identity(...result())`,
/// элемент comprehension) внутри чужого RHS не является таким значением
/// и остаётся void. На 3.10 позиций нет — строка вызова плюс структурная
/// проверка: RHS обязан быть цепочкой вызовов, кончающейся `.result()`
/// (best-effort).
fn annotationBySource<'py>(py: Python<'py>, frame: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>>
{
  let Ok(linecache) = py.import("linecache") else { return Ok(None) };
  let Ok(ast) = py.import("ast") else { return Ok(None) };

  let filename: Bound<'_, PyAny> = match frame.getattr("f_code").and_then(|code| code.getattr("co_filename"))
  {
    Ok(filename) => filename,
    Err(_) => return Ok(None)
  };

  let lines: Bound<'_, PyAny> = match linecache.call_method1("getlines", (filename,))
  {
    Ok(lines) => lines,
    Err(_) => return Ok(None)
  };

  if lines.len().map(|count| count == 0).unwrap_or(true) { return Ok(None) }

  // `"".join(lines)` — исходник целиком.
  let source: Bound<'_, PyAny> = match PyString::new(py, "").into_any().call_method1("join", (lines,))
  {
    Ok(source) => source,
    Err(_) => return Ok(None)
  };

  let tree: Bound<'_, PyAny> = match ast.call_method1("parse", (source,))
  {
    Ok(tree) => tree,
    Err(_) => return Ok(None)
  };

  let annAssign: Bound<'_, PyAny> = ast.getattr("AnnAssign")?;

  // Точная привязка (3.11+): спан текущей инструкции == спан значения.
  if let Some(span) = instructionSpan(py, frame)?
  {
    return annotationBySpan(&tree, &annAssign, span);
  }

  // 3.10: позиций нет — строка вызова + структура RHS (best-effort).
  annotationByLine(py, frame, &tree, &annAssign, &ast)
}

/// Точное сопоставление (3.11+): `AnnAssign`, чей спан значения равен спану
/// инструкции, либо (многострочная цепочка) содержит его, и само значение —
/// вызов `.result()`. Несколько «содержащих» кандидатов — None: без точного
/// равенства угадывать нельзя. Вложенный вызов в чужом выражении не проходит
/// проверку `isResultCall` на значении присваивания.
fn annotationBySpan<'py>(tree: &Bound<'py, PyAny>, annAssign: &Bound<'py, PyAny>, span: (i64, i64, i64, i64)) -> PyResult<Option<Bound<'py, PyAny>>>
{
  let ast: Bound<'_, PyModule> = tree.py().import("ast")?;
  let walk = ast.call_method1("walk", (tree,))?.try_iter()?;

  let mut exact: Option<Bound<'py, PyAny>> = None;
  let mut contained: Option<Bound<'py, PyAny>> = None;
  let mut containedCount: usize = 0;

  for node in walk
  {
    let node: Bound<'_, PyAny> = node?;
    if !node.get_type().is(annAssign) { continue }

    let value: Bound<'_, PyAny> = match node.getattr("value") { Ok(value) => value, Err(_) => continue };
    if value.is_none() { continue }

    let valueSpan: (i64, i64, i64, i64) = match (
      value.getattr("lineno").and_then(|bound| bound.extract()),
      value.getattr("end_lineno").and_then(|bound| bound.extract()),
      value.getattr("col_offset").and_then(|bound| bound.extract()),
      value.getattr("end_col_offset").and_then(|bound| bound.extract())
    )
    {
      (Ok(start), Ok(end), Ok(startCol), Ok(endCol)) => (start, end, startCol, endCol),
      _ => continue
    };

    if valueSpan == span
    {
      exact = Some(node);
      break;
    }

    if spanContains(valueSpan, span) && isResultCall(&ast, &value)
    {
      containedCount += 1;
      contained = Some(node);
    }
  }

  let chosen: Option<Bound<'py, PyAny>> = if exact.is_some()
  {
    exact
  }
  else if containedCount == 1
  {
    contained
  }
  else
  {
    None
  };

  match chosen
  {
    Some(node) => node.getattr("annotation").map(Some),
    None => Ok(None)
  }
}

/// `inner` целиком лежит в `outer` (строки и колонки, как у AST / `co_positions`).
fn spanContains(outer: (i64, i64, i64, i64), inner: (i64, i64, i64, i64)) -> bool
{
  let (outerStart, outerEnd, outerCol, outerEndCol) = outer;
  let (innerStart, innerEnd, innerCol, innerEndCol) = inner;

  if innerStart < outerStart || innerEnd > outerEnd
  {
    return false;
  }

  if innerStart == outerStart && innerCol < outerCol
  {
    return false;
  }

  if innerEnd == outerEnd && innerEndCol > outerEndCol
  {
    return false;
  }

  true
}

/// Узел `node` — это `root` или лежит под ним (`executing` проставляет `parent`).
fn nodeWithin(root: &Bound<'_, PyAny>, node: &Bound<'_, PyAny>) -> bool
{
  let mut cursor: Option<Bound<'_, PyAny>> = Some(node.clone());

  while let Some(current) = cursor
  {
    if current.is(root)
    {
      return true;
    }

    cursor = match current.getattr("parent")
    {
      Ok(parent) if !parent.is_none() => Some(parent),
      _ => None
    };
  }

  false
}

/// RHS — вызов метода `result` (внешний вызов цепочки, в том числе многострочной).
fn isResultCall(ast: &Bound<'_, PyModule>, value: &Bound<'_, PyAny>) -> bool
{
  let Ok(call) = ast.getattr("Call") else { return false };
  let Ok(attribute) = ast.getattr("Attribute") else { return false };

  value.get_type().is(&call)
    && value.getattr("func").ok()
      .map(|func|
        func.get_type().is(&attribute)
        && func.getattr("attr").and_then(|name| name.extract::<String>())
          .map(|name| name == "result")
          .unwrap_or(false)
      )
      .unwrap_or(false)
}

/// Best-effort для 3.10 (позиций нет): `AnnAssign`, значение которого —
/// цепочка вызовов, кончающаяся `.result()`, и чьи строки накрывают строку
/// вызова (`frame.f_lineno`). Структурная проверка отсекает чужие RHS
/// (`identity(...result())`, comprehension) — остаётся неоднозначность двух
/// вызовов на одной строке, различить их без позиций нельзя.
fn annotationByLine<'py>(py: Python<'py>, frame: &Bound<'py, PyAny>, tree: &Bound<'py, PyAny>, annAssign: &Bound<'py, PyAny>, ast: &Bound<'py, PyModule>) -> PyResult<Option<Bound<'py, PyAny>>>
{
  let call: Bound<'_, PyAny> = ast.getattr("Call")?;
  let attribute: Bound<'_, PyAny> = ast.getattr("Attribute")?;
  let line: i64 = frame.getattr("f_lineno")?.extract()?;
  let walk = ast.call_method1("walk", (tree,))?.try_iter()?;

  let mut best: Option<Bound<'_, PyAny>> = None;
  for node in walk
  {
    let node: Bound<'_, PyAny> = node?;
    if !node.get_type().is(annAssign) { continue }

    let value: Bound<'_, PyAny> = match node.getattr("value") { Ok(value) => value, Err(_) => continue };
    if value.is_none() { continue }

    // Структурная проверка: RHS — вызов метода `result` (внешний вызов цепочки).
    let isResultChain: bool = value.get_type().is(&call)
      && value.getattr("func").ok()
        .map(|func|
          func.get_type().is(&attribute)
          && func.getattr("attr").and_then(|name| name.extract::<String>())
            .map(|name| name == "result")
            .unwrap_or(false)
        )
        .unwrap_or(false);

    if !isResultChain { continue }

    let (start, end): (i64, i64) = match (
      value.getattr("lineno").and_then(|bound| bound.extract()),
      value.getattr("end_lineno").and_then(|bound| bound.extract())
    )
    {
      (Ok(start), Ok(end)) => (start, end),
      _ => continue
    };

    if start <= line && line <= end
    {
      best = Some(node);
    }
  }

  match best
  {
    Some(node) => node.getattr("annotation").map(Some),
    None => Ok(None)
  }
}

/// Спан текущей инструкции кадра: `f_lasti` → `co_positions()` (PEP 657,
/// 3.11+). Позиций по слоту на инструкцию, CACHE-слоты включены, инструкция
/// занимает 2 байта: индекс — `f_lasti / 2`. CALL-инструкция вызова покрывает
/// выражение целиком — её спан и есть спан RHS. Нет атрибута (3.10), слота
/// или позиция синтетическая (`None`) — None: без точного спана привязки нет.
fn instructionSpan<'py>(py: Python<'py>, frame: &Bound<'py, PyAny>) -> PyResult<Option<(i64, i64, i64, i64)>>
{
  let code: Bound<'_, PyAny> = frame.getattr("f_code")?;

  if !code.hasattr("co_positions")?
  {
    return Ok(None);
  }

  let lasti: i64 = frame.getattr("f_lasti")?.extract()?;

  if lasti < 0
  {
    return Ok(None);
  }

  let positions: Bound<'_, PyAny> = code.call_method0("co_positions")?;

  let entry: Bound<'_, PyAny> = match positions.try_iter()?.nth((lasti / 2) as usize)
  {
    Some(entry) => entry?,
    None => return Ok(None)
  };

  let (lineno, endLineno, col, endCol): (Option<i64>, Option<i64>, Option<i64>, Option<i64>) = entry.extract()?;

  Ok(match (lineno, endLineno, col, endCol)
  {
    (Some(lineno), Some(endLineno), Some(col), Some(endCol)) =>
      Some((lineno, endLineno, col, endCol)),
    _ => None
  })
}

/// Разрешает узел аннотации в объект в контексте кадра — без произвольного
/// `eval` и без исполнения пользовательского кода. Аннотация — правописание
/// ОДНОГО из известных C ABI типов (набор сверяет `expectToken` по
/// идентичности), формами:
///   * строковый токен (`"i32"`) — в диспетчер как есть, резолва нет;
///   * другая строка (`"chillffi.F64"`) — dotted-путь: парсится в узел и
///     проходит тот же строгий резолв (литеральная запись и PEP 563);
///   * имя (`I32` после `from chillffi import I32`) — lookup словарей кадра
///     (`f_locals` → `f_globals` → builtins): доступ по ключу словаря, без
///     hooks;
///   * цепочка атрибутов (`chillffi.I32`, `ctypes.c_int32`) — корень обязан
///     быть настоящим модулем `chillffi`/`ctypes` (сравнение `is`), `getattr`
///     выполняется только на доверенном модуле: property, `__getattr__`
///     (PEP 562) и посторонние объекты не трогаются вовсе.
/// Вызовы, индексации и операторы отбрасываются по форме узла ДО всякого
/// касания объектов. Не разрешили (опечатка, чужой корень, форма вне белого
/// списка) — громкая ошибка: тихий void здесь спрятал бы опечатку.
fn resolveAnnotation<'py>(py: Python<'py>, frame: &Bound<'py, PyAny>, annotation: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>>
{
  let ast: Bound<'_, PyModule> = py.import("ast")?;
  let constant: Bound<'_, PyAny> = ast.getattr("Constant")?;

  // Строковый литерал: токен диспетчера — как есть (быстрый путь, без
  // парса); другая строка — dotted-путь тем же строгим резолвом.
  // Нестроковая константа (`42`) — вне белого списка.
  if annotation.get_type().is(&constant)
  {
    let value: Bound<'_, PyAny> = annotation.getattr("value")?;

    if value.is_instance_of::<PyString>()
    {
      let text: String = value.extract()?;

      if ExpectTokens.contains(&text.as_str())
      {
        return Ok(value);
      }

      return resolveAnnotationText(py, frame, &text);
    }

    return Err(unsupportedAnnotationForm(annotation)?);
  }

  resolveAnnotationNode(py, frame, annotation, &ast)
}

/// Имя или цепочка атрибутов → объект (общий шаг для узла аннотации и
/// текстового dotted-пути). Имя — lookup словарей кадра; цепочка — корень
/// `Name` и только доверенный модуль (`chillffi`/`ctypes`) на пути.
fn resolveAnnotationNode<'py>(py: Python<'py>, frame: &Bound<'py, PyAny>, node: &Bound<'py, PyAny>, ast: &Bound<'py, PyModule>) -> PyResult<Bound<'py, PyAny>>
{
  let name: Bound<'_, PyAny> = ast.getattr("Name")?;
  let attribute: Bound<'_, PyAny> = ast.getattr("Attribute")?;

  // Голое имя: lookup словарей кадра — доступ по ключу, без hooks. Набор
  // типов сверяет `expectToken` — по идентичности, без `getattr`.
  if node.get_type().is(&name)
  {
    let id: String = node.getattr("id")?.extract()?;
    return lookupName(py, frame, &id);
  }

  // Цепочка атрибутов: собираем `attr` от листа к корню, корень — только
  // `Name` (`f().x`, `a[0].b` — отказ по форме: вызов и индексация не
  // исполняются вовсе).
  if node.get_type().is(&attribute)
  {
    let mut attrs: Vec<String> = Vec::new();
    let mut cursor: Bound<'_, PyAny> = node.clone();

    let root: Bound<'_, PyAny> = loop
    {
      if cursor.get_type().is(&attribute)
      {
        attrs.push(cursor.getattr("attr")?.extract()?);
        cursor = cursor.getattr("value")?;
        continue;
      }

      if cursor.get_type().is(&name)
      {
        break cursor;
      }

      return Err(unsupportedAnnotationForm(node)?);
    };

    let rootName: String = root.getattr("id")?.extract()?;
    let mut object: Bound<'_, PyAny> = lookupName(py, frame, &rootName)?;

    // Корень — только настоящий модуль `chillffi`/`ctypes`: сравнение `is`
    // пользовательский код не исполняет, посторонний объект (переменная,
    // инстанс с property, чужой модуль с `__getattr__`) не трогается вовсе.
    let chillffi: Bound<'_, PyModule> = py.import("chillffi")?;
    let ctypes: Bound<'_, PyModule> = py.import("ctypes")?;

    if !object.is(&chillffi) && !object.is(&ctypes)
    {
      return Err(untrustedAnnotationRoot(&rootName, &object)?);
    }

    // `getattr` только на доверенном модуле: у `chillffi`/`ctypes` на этих
    // атрибутах нет ни property, ни модульного `__getattr__`.
    for attr in attrs.iter().rev()
    {
      object = object.getattr(attr.as_str()).map_err(failedToEvaluate)?;
    }

    return Ok(object);
  }

  Err(unsupportedAnnotationForm(node)?)
}

/// Строковая аннотация не-токен (`"chillffi.F64"`): dotted-путь парсится в
/// узел и проходит тот же строгий резолв. Сбой парса — громкий отказ:
/// исполнение не начиналось; форма/имя внутри строки — текст ошибки
/// резолва (тот же строгий путь).
fn resolveAnnotationText<'py>(py: Python<'py>, frame: &Bound<'py, PyAny>, text: &str) -> PyResult<Bound<'py, PyAny>>
{
  let ast: Bound<'_, PyModule> = py.import("ast")?;

  let tree: Bound<'_, PyAny> = match ast.call_method1("parse", (text, "<chillffi.annotation>", "eval"))
  {
    Ok(tree) => tree,
    Err(_) => return Err(unresolvableStringAnnotation(text)?)
  };

  let body: Bound<'_, PyAny> = match tree.getattr("body")
  {
    Ok(body) => body,
    Err(_) => return Err(unresolvableStringAnnotation(text)?)
  };

  let name: Bound<'_, PyAny> = ast.getattr("Name")?;

  // Голое имя в строке: найдено — объект (импортированный тип: `"I32"`);
  // нигде не найдено — строка задумывалась токеном диспетчера: диагноз
  // даёт таблица токенов (опечатка `"i3"`), не NameError про имя.
  if body.get_type().is(&name)
  {
    let id: String = body.getattr("id")?.extract()?;

    return match lookupNameFound(py, frame, &id)?
    {
      Some(object) => Ok(object),
      None => Err(unknownResultType(text))
    };
  }

  resolveAnnotationNode(py, frame, &body, &ast)
}

/// Единый текст «токена нет в таблице» — для строковой аннотации и для
/// `expectToken`: опечатка (`"i3"`) ловится на аннотации, не на вызове.
fn unknownResultType(token: &str) -> PyErr
{
  PyRuntimeError::new_err(format!(
    ".result(): unknown result type '{token}': expected f64|f32|i64|i32|i16|i8|isize|u64|u32|u16|u8|usize|pointer|bool|void"
  ))
}

/// Имя аннотации: `f_locals` → `f_globals` → builtins. builtins нужен, чтобы
/// строгий отказ "no width" выше по стеку сработал и для голых `int`/`float`.
fn lookupNameFound<'py>(py: Python<'py>, frame: &Bound<'py, PyAny>, name: &str) -> PyResult<Option<Bound<'py, PyAny>>>
{
  let locals: Bound<'_, PyAny> = frame.getattr("f_locals")?;
  let globals: Bound<'_, PyAny> = frame.getattr("f_globals")?;

  for space in [locals, globals]
  {
    // Ключа нет (`KeyError`) — «не найдено», пробуем следующее пространство.
    if let Ok(value) = space.get_item(name)
    {
      return Ok(Some(value));
    }
  }

  let builtins: Bound<'_, PyModule> = py.import("builtins")?;

  Ok(builtins.getattr(name).ok())
}

/// Имя аннотации: найденное — объект; нигде не найдено — громкий отказ с
/// текстом, как у `NameError`.
fn lookupName<'py>(py: Python<'py>, frame: &Bound<'py, PyAny>, name: &str) -> PyResult<Bound<'py, PyAny>>
{
  match lookupNameFound(py, frame, name)?
  {
    Some(value) => Ok(value),
    None => Err(PyRuntimeError::new_err(format!(
      "chillffi: failed to evaluate the result annotation: name '{name}' is not defined"
    )))
  }
}

/// Громкий отказ для форм вне белого списка: класс узла (`Call`,
/// `Subscript`, ...) — в сообщении; исполнение при этом не начиналось.
fn unsupportedAnnotationForm(annotation: &Bound<'_, PyAny>) -> PyResult<PyErr>
{
  Ok(PyRuntimeError::new_err(format!(
    "chillffi: unsupported annotation form '{}': only a name (I32), a dotted name \
     (chillffi.I32, ctypes.c_int32) or a string literal ('i32') is resolved - \
     arbitrary expressions are not evaluated",
    annotation.get_type().name()?
  )))
}

/// Громкий отказ постороннего корня цепочки: объект не тронут (исполнение
/// не начиналось), диагноз — по типу корня (безопасный `get_type`).
fn untrustedAnnotationRoot(rootName: &str, object: &Bound<'_, PyAny>) -> PyResult<PyErr>
{
  Ok(PyRuntimeError::new_err(format!(
    ".result(): annotation root '{rootName}' is not the chillffi or ctypes module \
     (got {}): only chillffi.* and ctypes.* names are resolved - foreign objects \
     are not touched",
    object.get_type().name()?
  )))
}

/// Громкий отказ строковой аннотации, не разобравшейся в выражение.
fn unresolvableStringAnnotation(text: &str) -> PyResult<PyErr>
{
  Ok(PyRuntimeError::new_err(format!(
    ".result(): string annotation '{text}' is not a valid result type: expected \
     a token ('i32') or a dotted name (chillffi.I32, ctypes.c_int32)"
  )))
}

/// Обёртка сбоя разрешения (нет имени / нет атрибута) в громкую ошибку:
/// текст исходного исключения (`NameError`, `AttributeError`) внутри —
/// причина видна, отладка не страдает.
fn failedToEvaluate(error: PyErr) -> PyErr
{
  PyRuntimeError::new_err(format!(
    "chillffi: failed to evaluate the result annotation: {error}"
  ))
}

// =================================================================================================
