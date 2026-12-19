//!
//! Здесь механизм движка структур: `Structure` и `StructValue`.
//!
//! Три уровня структур ядра:
//!
//! - Форма раскладки — скаляры-классы (`chillffi.I32`, `chillffi.Pointer`, ...)
//!   и вложенная `chillffi.Structure([...])`;
//! 
//! - Динамические — `scope.allocStruct` / `readDynamicStruct` /
//!   `writeDynamicStruct` (`scope.rs`): раскладку считает `Zygote clone` — та же
//!   `ABI`-математика `libffi`, что и у вызовов;
//! 
//! - По значению — `chillffi.StructValue([...])` в `.arg()` и
//!   `.resultStruct([...])` на билдере (`library.rs`).
//!
// =================================================================================================
use crate::args::{FfiArgValue, pyToFfiArg, valueToArg};
use crate::pytypes::scalarShapeOf;
use chillffi::ffi::types::Type as FfiType;
use chillffi::ffi::types::primitive::{Pointer as FfiPointer, StructValue as FfiStructValue};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyBool, PyBytes};
// =================================================================================================

/// Форма раскладки вложенной структуры — аналог `Type::structure([...])` в Rust.
///
/// Скаляры в списке формы — классы нашего типа (`chillffi.I32`,
/// `chillffi.Pointer`, ...), вложенное — `chillffi.Structure([...])`.
/// 
/// Форма нужна движку структур: `scope.allocStruct([...])`,
/// `scope.readDynamicStruct(addr, [...])`, `scope.writeDynamicStruct(...)`,
/// `.resultStruct([...])`.
///
/// ```python
/// shape = [chillffi.Structure([chillffi.I32, chillffi.I32]), chillffi.F32]
/// mem = scope.allocStruct(shape)
/// ```
#[pyclass(name = "Structure")]
pub struct PyStructure
{
  /// Форма в представлении ядра `Type::Struct`.
  pub(crate) t: FfiType
}

#[pymethods]
impl PyStructure
{
  /// Список полей: скаляры — классы нашего типа (`chillffi.I32`, `chillffi.Pointer`, ...),
  /// вложенное — `chillffi.Structure([...])`.
  #[new]
  fn new(fields: &Bound<'_, PyAny>) -> PyResult<Self>
  {
    let shape: Vec<FfiType> = shapeFromPy(fields)?;
    Ok(Self { t: FfiType::Struct(shape.into_boxed_slice()) })
  }

  /// Отладка: `chillffi.Structure([...])`.
  fn __repr__(&self) -> String
  {
    typeRepr(&self.t)
  }

  /// Сравнение форм (ядро не даёт `PartialEq` для `Type` наружу — сравниваем канонический `Debug`).
  fn __eq__(&self, other: &Bound<'_, PyAny>) -> PyResult<bool>
  {
    match other.cast::<Self>()
    {
      Ok(o) => Ok(format!("{:?}", self.t) == format!("{:?}", o.borrow().t)),
      Err(_) => Ok(false)
    }
  }
}

// =================================================================================================

/// Рекурсивный repr: `chillffi.Structure([chillffi.I32, ...])`.
fn typeRepr(t: &FfiType) -> String
{
  match t
  {
    FfiType::Struct(fields) => format!(
      "chillffi.Structure([{}])",
      fields.iter().map(typeRepr).collect::<Vec<_>>().join(", ")
    ),
    other => format!("chillffi.{other:?}")
  }
}

/// Python-список формы → `Vec<Type>` ядра. Общий вход для
/// `allocStruct`/`readDynamicStruct`/`writeDynamicStruct`/`.resultStruct`.
/// 
/// Скаляр — класс нашего типа (`chillffi.I32`, `chillffi.Pointer`), вложенная
/// структура — `chillffi.Structure([...])`.
pub fn shapeFromPy(object: &Bound<'_, PyAny>) -> PyResult<Vec<FfiType>>
{
  let mut shape: Vec<FfiType> = Vec::new();
  for item in object.try_iter()?
  {
    let item = item?;

    if let Ok(t) = item.extract::<PyRef<PyStructure>>()
    {
      shape.push(t.t.clone());
      continue;
    }

    if let Some(t) = scalarShapeOf(item.py(), &item)
    {
      shape.push(t);
      continue;
    }

    let name: String = item.get_type().name()
      .map(|n| n.to_string_lossy().into_owned())
      .unwrap_or_else(|_| "?".to_string());
    return Err(PyRuntimeError::new_err(format!(
      "expected a chillffi class (chillffi.I32, chillffi.Pointer) or chillffi.Structure([...]), got {name}"
    )));
  }
  Ok(shape)
}

// =================================================================================================

/// Структура: по значению в `.arg()` и результат `.resultStruct([...])` /
/// `scope.readDynamicStruct(...)` — один класс, как в ядре (`DynamicList` и
/// `StructValue` там — одна representation).
///
/// Построение — список полей, типы inferred из значений (`StructValue::new`
/// в Rust: `Arg::from(10i32)` здесь `chillffi.I32(10)` — голый `int` ушёл бы
/// как `i64` и сломал бы ABI-классификацию):
///
/// ```python
/// point = chillffi.StructValue([chillffi.I32(10), chillffi.I32(32)])
/// lib.pointSum.arg(point).result("i32")
/// ```
///
/// Поле-указатель — `chillffi.Pointer(...)` с адресом `Zygote clone` (`Memory.address()`
/// или адрес, вернувшийся от C). Строка-поле — `chillffi.CString(...)`/
/// `bytes` (один указатель); голый `str` (ptr+len, два C-аргумента) полем
/// быть не может — как в Rust (`Value::String cannot be a field`).
///
/// Чтение — по индексу: `out.get(0)`, вложенное — `out.getStruct(0)`,
/// размер — `len(out)` / `out.isEmpty()`.
#[pyclass(name = "StructValue")]
pub struct PyStructValue
{
  /// Поля в FFI-представлении. Есть всегда: у построенного — из значений,
  /// у полученного — восстановлены по форме (чтобы структуру можно было
  /// передать дальше в `.arg()` с правильными ширинами).
  pub(crate) fields: Vec<FfiArgValue>,

  /// Готовые Python-значения — только у полученного
  /// (`readDynamicStruct`/`.resultStruct`). `get()`/`getStruct()` читают их.
  values: Option<Vec<Py<PyAny>>>
}

#[pymethods]
impl PyStructValue
{
  // ===============================================================================================
  
  /// Построение: список полей, типы inferred из значений.
  /// 
  /// Вложенные структуры — вложенные `chillffi.StructValue([...])`.
  #[new]
  fn new(fields: &Bound<'_, PyAny>) -> PyResult<Self>
  {
    let mut parsed: Vec<FfiArgValue> = Vec::new();
    for item in fields.try_iter()?
    {
      parsed.push(pyToFfiArg(item?)?);
    }
    Ok(Self { fields: parsed, values: None })
  }

  /// Число полей (протокол `len(out)`; у ядра — `len()`).
  const fn __len__(&self) -> usize
  {
    self.fields.len()
  }

  /// Пуста ли структура.
  const fn isEmpty(&self) -> bool
  {
    self.fields.is_empty()
  }

  /// Поле по индексу (прочитанное значение: `int`/`float`/`bool`/`адрес`/`StructValue`).
  fn get(&self, py: Python<'_>, index: isize) -> PyResult<Py<PyAny>>
  {
    let values: &Vec<Py<PyAny>> = self.received()?;
    match values.get(indexMax(index, values.len())?)
    {
      Some(value) => Ok(value.clone_ref(py)),
      None => Err(boundError(index, values.len()))
    }
  }

  /// Вложенное поле-структура по индексу (`getStruct` ядра).
  fn getStruct(&self, py: Python<'_>, index: isize) -> PyResult<Py<Self>>
  {
    let values: &Vec<Py<PyAny>> = self.received()?;
    let i: usize = indexMax(index, values.len())?;
    match values.get(i)
    {
      Some(value) => match value.bind(py).clone().cast_into::<Self>()
      {
        Ok(structValue) => Ok(structValue.unbind()),
        Err(_) => Err(PyRuntimeError::new_err(format!(
          "field {index}: expected Struct, got {}",
          value.bind(py).get_type().name()?
        )))
      },
      None => Err(boundError(index, values.len()))
    }
  }

  /// Отладка: прочитанная — значения, построенная — FFI-поля.
  fn __repr__(&self, py: Python<'_>) -> String
  {
    match &self.values
    {
      // Прочитанная: значения как есть.
      Some(values) =>
      {
        let items: Vec<String> = values.iter()
          .map(|v| v.bind(py).repr().map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|_| "<unrepr>".to_string()))
          .collect();
        format!("chillffi.StructValue([{}])", items.join(", "))
      }
      // Построенная: FFI-поля.
      None => format!("chillffi.StructValue({:?})", self.fields)
    }
  }

  // ===============================================================================================

  // todo Это внутри `#[pymethods]` — станет публичным методом Python? Вынести в обычный `impl`, как `checkOpen`?
  /// Полученная структура (для `get`/`getStruct`).
  fn received(&self) -> PyResult<&Vec<Py<PyAny>>>
  {
    self.values.as_ref().ok_or_else(|| PyRuntimeError::new_err(
      "this StructValue was built in Python (not read from a call): it has no \
       readable values yet — get()/getStruct() work on the result of \
       scope.readDynamicStruct() / .resultStruct()"
    ))
  }

  // ===============================================================================================
}

// =================================================================================================

/// Индекс с проверкой границ (отрицательные — как в ядре: out of bounds).
fn indexMax(index: isize, len: usize) -> PyResult<usize>
{
  if index < 0 || index as usize >= len
  {
    return Err(boundError(index, len));
  }
  Ok(index as usize)
}

/// Ошибка выхода за границы списка полей.
fn boundError(index: isize, len: usize) -> PyErr
{
  PyRuntimeError::new_err(format!("field index {index} out of bounds (len {len})"))
}

// =================================================================================================
// Ядро → Python

/// `StructValue`/`DynamicList` ядра → `PyStructValue` по форме, под которой
/// `Zygote clone` читал поля.
/// 
/// Каждое поле извлекается тем типом, каким его прочитали:
/// `get::<i64>`, `get::<bool>`, `get::<Pointer>`, вложенное — `getStruct`.
/// Одновременно восстанавливаются FFI-поля (передать обратно в `.arg()`).
pub fn structValueToPython(
  py: Python<'_>,
  structValue: &FfiStructValue,
  shape: &[FfiType]
) -> PyResult<Py<PyAny>>
{
  let fields: Vec<FfiArgValue> = structFields(structValue, shape)?;
  let mut values: Vec<Py<PyAny>> = Vec::with_capacity(shape.len());

  for (field, index) in shape.iter().zip(0..)
  {
    values.push(match field
    {
      FfiType::Bool => PyBool::new(py, structValue.get::<bool>(index).map_err(toTypeErr)?)
        .to_owned().into_any().unbind(),

      FfiType::F32 =>
      {
        let v: f32 = structValue.get::<f32>(index).map_err(toTypeErr)?;
        f64::from(v).into_pyobject(py)?.into_any().unbind()
      }
      FfiType::F64 =>
      {
        let v: f64 = structValue.get::<f64>(index).map_err(toTypeErr)?;
        v.into_pyobject(py)?.into_any().unbind()
      }

      // Адрес (Pointer) — как `.result("pointer")`: наружу Python `int`.
      FfiType::Pointer =>
      {
        let v: FfiPointer = structValue.get::<FfiPointer>(index).map_err(toTypeErr)?;
        v.0.into_pyobject(py)?.into_any().unbind()
      }

      // Вложенная структура — рекурсивно по вложенной форме.
      FfiType::Struct(nested) =>
      {
        let inner: FfiStructValue = structValue.getStruct(index).map_err(toTypeErr)?;
        structValueToPython(py, &inner, nested)?
      }

      // Целые: знак по семантике типа (`i64` → `Int`, `u64` → `UInt`), как `dispatch`.
      FfiType::I8 =>
      {
        let v: i8 = structValue.get::<i8>(index).map_err(toTypeErr)?;
        i64::from(v).into_pyobject(py)?.into_any().unbind()
      }
      FfiType::I16 =>
      {
        let v: i16 = structValue.get::<i16>(index).map_err(toTypeErr)?;
        i64::from(v).into_pyobject(py)?.into_any().unbind()
      }
      FfiType::I32 =>
      {
        let v: i32 = structValue.get::<i32>(index).map_err(toTypeErr)?;
        i64::from(v).into_pyobject(py)?.into_any().unbind()
      }
      FfiType::I64 =>
      {
        let v: i64 = structValue.get::<i64>(index).map_err(toTypeErr)?;
        v.into_pyobject(py)?.into_any().unbind()
      }
      FfiType::Isize =>
      {
        let v: isize = structValue.get::<isize>(index).map_err(toTypeErr)?;
        (v as i64).into_pyobject(py)?.into_any().unbind()
      }
      FfiType::U8 =>
      {
        let v: u8 = structValue.get::<u8>(index).map_err(toTypeErr)?;
        u64::from(v).into_pyobject(py)?.into_any().unbind()
      }
      FfiType::U16 =>
      {
        let v: u16 = structValue.get::<u16>(index).map_err(toTypeErr)?;
        u64::from(v).into_pyobject(py)?.into_any().unbind()
      }
      FfiType::U32 =>
      {
        let v: u32 = structValue.get::<u32>(index).map_err(toTypeErr)?;
        u64::from(v).into_pyobject(py)?.into_any().unbind()
      }
      FfiType::U64 =>
      {
        let v: u64 = structValue.get::<u64>(index).map_err(toTypeErr)?;
        v.into_pyobject(py)?.into_any().unbind()
      }
      FfiType::Usize =>
      {
        let v: usize = structValue.get::<usize>(index).map_err(toTypeErr)?;
        (v as u64).into_pyobject(py)?.into_any().unbind()
      }

      //
      // todo Здесь `None` → пустой `bytes`, а в `structFields` то же поле — ошибка. Должно быть одинаково?
      FfiType::None => PyBytes::new(py, &[]).into_any().unbind()
    });
  }

  let received: PyStructValue = PyStructValue { fields, values: Some(values) };
  Ok(Py::new(py, received)?.into_any())
}

// todo desc
// todo Дубль `toPyErr` (error.rs)?
fn toTypeErr(error: chillffi::ffi::errors::FFIError) -> PyErr
{
  PyRuntimeError::new_err(format!("chillffi: {error:?}"))
}

/// FFI-поля прочитанной структуры, восстановленные по форме (ширины — те,
/// под которыми `Zygote clone` читал): `.arg()` примет её обратно без искажений.
fn structFields(structValue: &FfiStructValue, shape: &[FfiType]) -> PyResult<Vec<FfiArgValue>>
{
  let mut fields: Vec<FfiArgValue> = Vec::with_capacity(shape.len());
  for (field, index) in shape.iter().zip(0..)
  {
    fields.push(match field
    {
      FfiType::Bool => FfiArgValue::Bool(structValue.get::<bool>(index).map_err(toTypeErr)?),
      FfiType::F32 => FfiArgValue::F32(structValue.get::<f32>(index).map_err(toTypeErr)?),
      FfiType::F64 => FfiArgValue::F64(structValue.get::<f64>(index).map_err(toTypeErr)?),
      FfiType::Pointer => FfiArgValue::Pointer(structValue.get::<FfiPointer>(index).map_err(toTypeErr)?.0),
      FfiType::Struct(nested) =>
      {
        let inner: FfiStructValue = structValue.getStruct(index).map_err(toTypeErr)?;
        FfiArgValue::Struct(structFields(&inner, nested)?)
      }
      FfiType::I8    => FfiArgValue::I8(structValue.get::<i8>(index).map_err(toTypeErr)?),
      FfiType::I16   => FfiArgValue::I16(structValue.get::<i16>(index).map_err(toTypeErr)?),
      FfiType::I32   => FfiArgValue::I32(structValue.get::<i32>(index).map_err(toTypeErr)?),
      FfiType::I64   => FfiArgValue::I64(structValue.get::<i64>(index).map_err(toTypeErr)?),
      FfiType::Isize => FfiArgValue::Isize(structValue.get::<isize>(index).map_err(toTypeErr)?),
      FfiType::U8    => FfiArgValue::U8(structValue.get::<u8>(index).map_err(toTypeErr)?),
      FfiType::U16   => FfiArgValue::U16(structValue.get::<u16>(index).map_err(toTypeErr)?),
      FfiType::U32   => FfiArgValue::U32(structValue.get::<u32>(index).map_err(toTypeErr)?),
      FfiType::U64   => FfiArgValue::U64(structValue.get::<u64>(index).map_err(toTypeErr)?),
      FfiType::Usize => FfiArgValue::Usize(structValue.get::<usize>(index).map_err(toTypeErr)?),
      FfiType::None  => return Err(PyRuntimeError::new_err(
        "Type.None cannot be a struct field"))
    });
  }
  Ok(fields)
}

/// Построенная в Python структура → `Vec<Arg>` ядра
/// (для `Scope::writeDynamicStruct` — значения полей там идут списком `Arg`).
pub fn argsFromPy(values: &Bound<'_, PyAny>) -> PyResult<Vec<chillffi::ffi::types::primitive::Arg>>
{
  let mut args: Vec<chillffi::ffi::types::primitive::Arg> = Vec::new();
  for item in values.try_iter()?
  {
    args.push(valueToArg(&pyToFfiArg(item?)?));
  }
  Ok(args)
}

// =================================================================================================
