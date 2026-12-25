//!
//! Здесь механизм типизированные аргументы вызова.
//!
//! `FfiArgValue` — Python-объект ⟶ типизированный C-аргумент (`pyToFfiArg`),
//! приклеивание к билдеру — `pushArg` / `pushVariadicArg`.
//! 
// =================================================================================================
use crate::callback::PyCallback;
use crate::memory::PyMemory;
use crate::pytypes::{ctypesArg, typedArg};
use chillffi::ffi::library::{CallBuilder, VariadicCallBuilder};
use chillffi::ffi::types::primitive::{Arg, Callback as FfiCallback, Pointer as FfiPointer, StructValue as FfiStructValue};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::PyAny;
// =================================================================================================

/// Типизированный аргумент, который можно положить в `CallBuilder::arg::<T>`.
///
/// The internal Rust form of what Python passes to a call: `chillffi.I32(-7)`,
/// `chillffi.CString("...")`, `bytes`, `str`.
///
/// How it reaches C is defined by the variants below; how a Python object
/// becomes one of them — `pyToFfiArg`, under the `GIL`, before it is released.
#[derive(Debug, Clone)]
pub enum FfiArgValue
{
  // todo Здесь вопрос `None` должжен быть или нет. В самом `chillffi` он есть, поэтому
  //  например его использует RTS для работы. Поэтому я думаю, что и Python это может быть
  //  важно. Например для проверок или получения значений `None`.
  //  `Just an empty value.`
  
  // -----------------------------------------------------------------------------------------------
  
  U8(u8),
  U16(u16),
  U32(u32),
  U64(u64),
  Usize(usize),

  // -----------------------------------------------------------------------------------------------
  
  I8(i8),
  I16(i16),
  I32(i32),
  I64(i64),
  Isize(isize),

  // -----------------------------------------------------------------------------------------------
  
  F64(f64),
  F32(f32),
  
  // -----------------------------------------------------------------------------------------------
  
  Bool(bool),
  
  // -----------------------------------------------------------------------------------------------

  /// Сырой адрес в пространстве `Zygote clone`.
  Pointer(usize),

  // -----------------------------------------------------------------------------------------------

  /// In C code, one would expect `const char *str, size_t len`.
  String(String),

  /// In C code, one would expect `const char *str`; `\0` terminated.
  CString(std::ffi::CString),

  /// In C code, one would expect `uint8_t *data`;
  /// But without `len` these bytes are useless and `size_t len` is necessary.
  RawString(Vec<u8>),

  // -----------------------------------------------------------------------------------------------

  /// A `callback` registered in the `Zygote clone`: C receives it as a function
  /// pointer, and the handle is its entry in the `callback` registry of the
  /// `Zygote clone`.
  ///
  /// The body of the `Python` function travels into the `Zygote clone` as
  /// bytes (`marshal`/`pickle`) and is executed by the interpreter inherited
  /// from the `Main zygote` — there, next to the data itself.
  Callback(FfiCallback),

  // -----------------------------------------------------------------------------------------------

  /// An ordered list of fields (not named), passed by value: the call gives C
  /// a pointer to a copy of the struct.
  ///
  /// A field width follows the type of its value: `i32` is 4 bytes, `i64` is 8.
  ///
  /// A string field can only be a single pointer (`CString`/`RawString`);
  /// a `ptr`+`len` string is two words and cannot be a field.
  Struct(Vec<Self>)

  // -----------------------------------------------------------------------------------------------
}

// =================================================================================================

/// Динамический аргумент ⟶ типизированный.
/// 
/// `bool` проверяется до `int`: в Python `bool` — подкласс `int`.
/// 
/// Наши типы (`chillffi.I32(...)` и т.д.) и `ctypes`-инстансы проверяются
/// до голых `int`/`float` — явный тип перебивает конвертацию по значению.
pub fn pyToFfiArg(object: Bound<'_, PyAny>) -> PyResult<FfiArgValue>
{
  // -----------------------------------------------------------------------------------------------

  // Получаем `Bool` из `bool`-объекта.
  if object.is_instance_of::<pyo3::types::PyBool>() {
    return Ok(FfiArgValue::Bool(object.extract::<bool>()?));
  }

  // -----------------------------------------------------------------------------------------------
  
  // Структура по значению (`chillffi.StructValue([...])`) ⟶ `Value::Struct`.
  //
  // Вложенные структуры — рекурсивно (поля уже сконвертированы в `#[new]`).
  //
  else if let Ok(structRef) = object.cast::<crate::structs::PyStructValue>() {
    return Ok(FfiArgValue::Struct(structRef.borrow().fields.clone()));
  }
  
  // Зарегистрированный `callback` ⟶ `Value::Function(id)` (`Zygote clone` резолвит в code `pointer`).
  else if let Ok(callbackRef) = object.cast::<PyCallback>() {
    return Ok(FfiArgValue::Callback(callbackRef.borrow().handle));
  }

  // Блок памяти `Zygote clone` (`scope.alloc()`) ⟶ `Value::Pointer(address)`.
  else if let Ok(memoryRef) = object.cast::<PyMemory>() {
    return Ok(FfiArgValue::Pointer(memoryRef.borrow().address));
  }

  // -----------------------------------------------------------------------------------------------

  // Наши типизированные типы ⟶ `FfiArgValue`.
  else if let Some(arg) = typedArg(&object)? {
    return Ok(arg);
  }
  
  // `ctypes`-инстансы: тип берётся из `_type_`:
  //
  // - `c_int32` ⟶ `i32`;
  //
  // - `c_char_p` ⟶ `CString`;
  //
  // - `NULL`-указатели ⟶ `Pointer(0)`.
  //
  // - `Pointer(0)`;
  //
  // Хост-адреса отклоняются — изоляция.
  //
  else if let Some(arg) = ctypesArg(&object)? {
    return Ok(arg);
  }

  // -----------------------------------------------------------------------------------------------
  
  // Голый `int` уходит в C как `i64`, и только если значение не влезает в `i64` —
  // как `u64`; голый `float` — как `f64`.
  //
  // Ширина от значения не зависит: маленький `int` — тоже 64 бита.
  //
  // Своя ширина — только через явный тип: `chillffi.I32(...)`, `chillffi.F32(...)`.
  //
  else if object.is_instance_of::<pyo3::types::PyInt>() {
    return match object.extract::<i64>()
    {
      Ok(value) => Ok(FfiArgValue::I64(value)),
      Err(_) => Ok(FfiArgValue::U64(object.extract::<u64>()?))
    };
  }
  else if object.is_instance_of::<pyo3::types::PyFloat>() {
    return Ok(FfiArgValue::F64(object.extract::<f64>()?));
  }

  // -----------------------------------------------------------------------------------------------
  
  // `bytes` ⟶ `RawString`: один указатель на байты, без `NUL` (бинарные буферы).
  else if let Ok(bytes) = object.extract::<Vec<u8>>() {
    return Ok(FfiArgValue::RawString(bytes));
  }

  // -----------------------------------------------------------------------------------------------
  
  // `str` ⟶ `String` (`ptr`+`len`): один питоновский аргумент,
  // `Zygote clone` развернёт в два C-аргумента (`const char*`, `size_t`).
  //
  // `NUL` внутри легален: длина идёт рядом, `NUL`-терминация не требуется.
  //
  // `NUL`-терминированные параметры — явно `chillffi.CString(...)` (ветка выше).
  //
  else if let Ok(string) = object.extract::<String>() {
    return Ok(FfiArgValue::String(string));
  }

  // -----------------------------------------------------------------------------------------------
  
  Err(PyRuntimeError::new_err(format!(
    "unsupported argument type: {}.",
    object.get_type().name()?
  )))

  // -----------------------------------------------------------------------------------------------
}

/// Один `FfiArgValue` ⟶ typed `builder.arg::<T>`.
/// 
/// Общий макрос для обычного и вариативного билдера — у обоих одинаковый набор `.arg::<T>()`.
macro_rules! pushTyped
{
  ($builder:expr, $arg:expr) =>
  {
    match $arg
    {
      FfiArgValue::U64(value)       => $builder.arg::<u64>(*value),
      FfiArgValue::U32(value)       => $builder.arg::<u32>(*value),
      FfiArgValue::U16(value)       => $builder.arg::<u16>(*value),
      FfiArgValue::U8(value)        => $builder.arg::<u8>(*value),
      FfiArgValue::Usize(value)     => $builder.arg::<usize>(*value),
      FfiArgValue::I64(value)       => $builder.arg::<i64>(*value),
      FfiArgValue::I32(value)       => $builder.arg::<i32>(*value),
      FfiArgValue::I16(value)       => $builder.arg::<i16>(*value),
      FfiArgValue::I8(value)        => $builder.arg::<i8>(*value),
      FfiArgValue::Isize(value)     => $builder.arg::<isize>(*value),
      FfiArgValue::F64(value)       => $builder.arg::<f64>(*value),
      FfiArgValue::F32(value)       => $builder.arg::<f32>(*value),
      FfiArgValue::Bool(value)      => $builder.arg::<bool>(*value),
      FfiArgValue::CString(value)   => $builder.arg::<std::ffi::CString>(value.clone()),
      FfiArgValue::RawString(value) => $builder.arg::<Vec<u8>>(value.clone()),
      FfiArgValue::String(value)    => $builder.arg::<String>(value.clone()),
      FfiArgValue::Callback(value)  => $builder.arg::<FfiCallback>(*value),
      FfiArgValue::Pointer(value)   => $builder.arg::<FfiPointer>(FfiPointer(*value)),
      // Структура по значению: поля ⟶ `Arg` ядра, собираем `StructValue` —
      // раскладку транзитного буфера считает `Zygote clone` (`structLayout`).
      FfiArgValue::Struct(value)    => $builder.arg::<FfiStructValue>(
        FfiStructValue::new(value.iter().map(valueToArg)))
    }
  };
}

/// Приклеивает один аргумент к `CallBuilder` через typed `.arg::<T>()`.
pub fn pushArg<'a, 'g>(
  builder: CallBuilder<'a, 'g>,
  arg: &FfiArgValue
) -> CallBuilder<'a, 'g>
{
  pushTyped!(builder, arg)
}

/// Тот же `pushArg` для вариативной части вызова.
pub fn pushVariadicArg<'a, 'g>(
  builder: VariadicCallBuilder<'a, 'g>,
  arg: &FfiArgValue
) -> VariadicCallBuilder<'a, 'g>
{
  pushTyped!(builder, arg)
}

/// `FfiArgValue` ⟶ публичный `chillffi::Arg`.
/// 
/// Общий конвертер для всех путей:
/// - Поля `StructValue`;
/// - Значения `Scope::writeDynamicStruct`;
/// - Пути через `Scope::callPointer`.
/// 
/// `Struct` — рекурсивно.
pub fn valueToArg(value: &FfiArgValue) -> Arg
{
  match value
  {
    //
    FfiArgValue::U8(value)    => Arg::from(*value),
    FfiArgValue::U16(value)   => Arg::from(*value),
    FfiArgValue::U32(value)   => Arg::from(*value),
    FfiArgValue::U64(value)   => Arg::from(*value),
    FfiArgValue::Usize(value) => Arg::from(*value),
    
    //
    FfiArgValue::I8(value)    => Arg::from(*value),
    FfiArgValue::I16(value)   => Arg::from(*value),
    FfiArgValue::I32(value)   => Arg::from(*value),
    FfiArgValue::I64(value)   => Arg::from(*value),
    FfiArgValue::Isize(value) => Arg::from(*value),
    
    //
    FfiArgValue::F64(value) => Arg::from(*value),
    FfiArgValue::F32(value) => Arg::from(*value),
    
    //
    FfiArgValue::Bool(value) => Arg::from(*value),
    
    //
    FfiArgValue::CString(value)   => Arg::from(value.clone()),
    FfiArgValue::RawString(value) => Arg::from(value.clone()),
    FfiArgValue::String(value)    => Arg::from(value.clone()),

    //
    FfiArgValue::Pointer(value) => Arg::from(FfiPointer(*value)),
    
    //
    FfiArgValue::Callback(value) => Arg::from(*value),

    //
    FfiArgValue::Struct(value) => Arg::from(FfiStructValue::new(value.iter().map(valueToArg)))
  }
}

// =================================================================================================
