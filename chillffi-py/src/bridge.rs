//!
//! Здесь описан механизм вызова символа и диспетчер типа результата.
//!
//! Библиотека грузится в удерживаемый `scope` на каждый вызов,
//! аргументы идут через typed `.arg::<T>()`.
//! 
//! Токен результата приходит из финализатора `.result(...)` и всегда явный.
//! 
//! `Expect` — единый интерфейс над обычным и вариативным билдером.
//! 
// =================================================================================================
use crate::args::{FfiArgValue, pushArg, pushVariadicArg, valueToArg};
use crate::error::toPyErr;
use crate::scope::ScopeSlot;
use chillffi::ffi::errors::FFIError;
use chillffi::ffi::library::{CallBuilder, Library, VariadicCallBuilder};
use chillffi::ffi::scope::{FFIScope, Scope as ChillScope};
use chillffi::ffi::types::Type as FfiType;
use chillffi::ffi::types::primitive::{Arg as FfiArg, Pointer as FfiPointer, StructValue as FfiStructValue};
use pyo3::prelude::*;
use pyo3::types::PyAny;
// =================================================================================================

/// Результат вызова до конвертации; в Python конвертируется после `detach`.
#[derive(Debug)]
pub enum RetVal
{
  Int(i64),
  UInt(u64),
  Float(f64),
  Bool(bool),
  None
}

/// `RetVal` ⟶ Python: `int`/`float`/`bool`/`None`.
pub fn retValToPython(py: Python<'_>, outcome: Result<RetVal, FFIError>) -> PyResult< Py<PyAny> >
{
  match outcome
  {
    Ok(RetVal::Float(value)) => Ok(value.into_pyobject(py)?.into_any().unbind()),
    Ok(RetVal::Int(value)) => Ok(value.into_pyobject(py)?.into_any().unbind()),
    Ok(RetVal::UInt(value)) => Ok(value.into_pyobject(py)?.into_any().unbind()),
    // `bool` в `pyo3` `0.30` конвертируется в `Borrowed<PyBool>`
    // (синглтон `Py_True`/`Py_False`) — нужен `to_owned()` перед `unbind()`.
    Ok(RetVal::Bool(value)) => Ok(pyo3::types::PyBool::new(py, value).to_owned().into_any().unbind()),
    Ok(RetVal::None) => Ok(py.None()),
    Err(error) => Err(toPyErr(error))
  }
}

// =================================================================================================

/// Вызов по адресу в удерживаемом `scope` (`Scope::callPointer` /  `Scope::callPointerErrno`):
/// адрес приходит извне — вернулся из предыдущего вызова (`signal()`, `calloc`)
/// или прочитан из памяти, `dlopen` не участвует.
/// 
/// Токен результата — тот же, что у `dispatch`.
pub fn callPointerWithScope(
  slot: &ScopeSlot,
  address: usize,
  args: Vec<FfiArgValue>,
  expect: &str,
  errno: bool
) -> Result<RetVal, FFIError>
{
  if !slot.isOpen() {
    return Err(FFIError::Other("scope is closed.".to_string()));
  }

  let ffiArgs: Vec<FfiArg> = args.iter().map(valueToArg).collect();
  let expect: String = expect.to_string();

  slot.withScope(move |ffiScope: &FFIScope|
  {
    let scope: ChillScope<'_> = ffiScope.scope();

    macro_rules! typedCall
    {
      ($resultType:ty) =>
      {
        if errno { scope.callPointerErrno::<$resultType>(address, ffiArgs.clone()) }
        else     { scope.callPointer::<$resultType>(address, ffiArgs.clone()) }
      };
    }

    match expect.as_str()
    {
      "void" => typedCall!(()).map(|_| RetVal::None),
      "f64" | "double" => typedCall!(f64).map(RetVal::Float),
      "f32" | "float" => typedCall!(f32).map(|value| RetVal::Float(f64::from(value))),
      // todo `long` — это `i64` только на Unix; в `MSVC` `long` 32 бита. Так задумано?
      "i64" | "long" => typedCall!(i64).map(RetVal::Int),
      "i32" | "int" => typedCall!(i32).map(|value| RetVal::Int(i64::from(value))),
      "i16" => typedCall!(i16).map(|value| RetVal::Int(i64::from(value))),
      "i8" => typedCall!(i8).map(|value| RetVal::Int(i64::from(value))),
      "isize" => typedCall!(isize).map(|value| RetVal::Int(value as i64)),
      "u64" => typedCall!(u64).map(RetVal::UInt),
      "u32" => typedCall!(u32).map(|value| RetVal::UInt(u64::from(value))),
      "u16" => typedCall!(u16).map(|value| RetVal::UInt(u64::from(value))),
      "u8" => typedCall!(u8).map(|value| RetVal::UInt(u64::from(value))),
      "usize" => typedCall!(usize).map(|value| RetVal::UInt(value as u64)),
      // Адрес, который вернул C (`signal()`/`calloc`/...) — читается как
      // `Pointer`, наружу Python `int`.
      "pointer" | "ptr" => typedCall!(FfiPointer).map(|value| RetVal::UInt(value.0 as u64)),
      "bool" => typedCall!(bool).map(RetVal::Bool),
      other => Err(FFIError::Other(format!(
        "unknown ret type `{other}`: expected `f64|f32|i64|i32|i16|i8|isize|u64|u32|u16|u8|usize|pointer|bool|void`."
      )))
    }
  })?
}

// =================================================================================================

/// Загружает библиотеку в удерживаемом `scope` и зовёт её метод.
/// 
/// Один и тот же `scope` на всём протяжении `with`-блока (Scope Retention) —
/// вызовы внутри блока живут в одном `Zygote clone`.
pub fn callExternalWithScope(
  slot: &ScopeSlot,
  libraryPath: &str,
  methodName: &str,
  args: Vec<FfiArgValue>,
  fixedArgs: Option<usize>,
  expect: &str,
  errno: bool
) -> Result<RetVal, FFIError>
{
  let expect: String = expect.to_string();
  withBuilder(slot, libraryPath, methodName, args, fixedArgs, errno,
    move |builder| dispatch(builder, &expect))
}

/// `.resultStruct(fields)`: тот же вызов, но финализатор возвращает структуру
/// по значению (`CallBuilder::resultStruct` / `VariadicCallBuilder::resultStruct`).
pub fn callExternalStructWithScope(
  slot: &ScopeSlot,
  libraryPath: &str,
  methodName: &str,
  args: Vec<FfiArgValue>,
  fixedArgs: Option<usize>,
  errno: bool,
  fields: Vec<FfiType>
) -> Result<FfiStructValue, FFIError>
{
  withBuilder(slot, libraryPath, methodName, args, fixedArgs, errno,
    move |builder| builder.resultStruct(&fields))
}

/// Общая сборка цепочки:
/// 
/// - Библиотека в удерживаемом scope;
/// 
/// - Фиксированные аргументы ⟶
/// 
/// - consuming `.variadic()` при заданной границе ⟶
/// 
/// - `errno`-флаг.
/// 
/// Билдер заимствует локальные `scope`/`lib` — наружу не выходит: финализатор
/// применяется здесь же, внутри заимствования (замыкание получает готовый билдер).
/// 
/// Всё исполняется на потоке скоупа (`ScopeSlot::withScope`):
/// с другого потока вызов — ошибка, а не вызов в чужой `Zygote clone`.
fn withBuilder<R>(
  slot: &ScopeSlot,
  libraryPath: &str,
  methodName: &str,
  args: Vec<FfiArgValue>,
  fixedArgs: Option<usize>,
  errno: bool,
  finalize: impl FnOnce(Expect<'_, '_>) -> Result<R, FFIError> + Send + 'static
) -> Result<R, FFIError>
where
  R: Send + 'static
{
  // -----------------------------------------------------------------------------------------------
  // Проверка открытого `скоупа`.
  
  if !slot.isOpen() {
    return Err(FFIError::Other("scope is closed.".to_string()));
  }

  // -----------------------------------------------------------------------------------------------
  // Граница фиксированной части вариативного вызова.
  
  let split: usize = fixedArgs.unwrap_or(args.len());
  if fixedArgs.is_some() && split >= args.len()
  {
    return Err(FFIError::Other(
      "variadic call needs at least one argument after the fixed ones.".to_string()
    ));
  }

  // -----------------------------------------------------------------------------------------------
  // Владельческие копии для `move`-замыкания.

  let libraryPath: String = libraryPath.to_string();
  let methodName: String = methodName.to_string();

  slot.withScope(move |ffiScope: &FFIScope|
  {
    let scope: ChillScope<'_> = ffiScope.scope();
    // Библиотека грузится на каждый вызов: `dlopen` `Zygote clone` кэширует по пути,
    // на стороне хоста — только реестр.
    let library: Library<'_> = scope.load(&libraryPath)?;
    let mut builder: CallBuilder<'_, '_> = library.call(&methodName);

    for arg in &args[..split] {
      builder = pushArg(builder, arg);
    }
    let errnoBuilder: Expect<'_, '_> = match fixedArgs
    {
      Some(_) =>
      {
        let mut variadic: VariadicCallBuilder<'_, '_> = builder.variadic();
        for arg in &args[split..] {
          variadic = pushVariadicArg(variadic, arg);
        }
        Expect::Variadic(if errno { variadic.errno() } else { variadic })
      }
      None => Expect::Normal(if errno { builder.errno() } else { builder })
    };
    finalize(errnoBuilder)
  })?

  // -----------------------------------------------------------------------------------------------
}

// =================================================================================================

/// Единый интерфейс над обычным и вариативным билдером.
/// 
/// У обоих одинаковые финализаторы `.result::<T>()` / `.void()`.
enum Expect<'a, 'g>
{
  /// Обычный билдер вызова по символу.
  Normal(CallBuilder<'a, 'g>),
  
  /// Вариативный билдер `.variadic()`.
  Variadic(VariadicCallBuilder<'a, 'g>)
}

impl<'a, 'g> Expect<'a, 'g>
{
  /// Читает результат заявленным `T`.
  fn result<T: chillffi::ffi::types::primitive::FfiPrimitive>(self) -> Result<T, FFIError>
  {
    match self
    {
      Expect::Normal(builder) => builder.result::<T>(),
      Expect::Variadic(builder) => builder.result::<T>()
    }
  }

  /// Запускает вызов и выбрасывает результат `void`.
  fn void(self) -> Result<(), FFIError>
  {
    match self
    {
      Expect::Normal(builder) => builder.void(),
      Expect::Variadic(builder) => builder.void()
    }
  }

  /// Финализатор структуры по значению (`.resultStruct(&[Type])`):
  /// раскладка возвращаемого буфера объявлена вызывающим.
  fn resultStruct(self, fields: &[FfiType]) -> Result<FfiStructValue, FFIError>
  {
    match self
    {
      Expect::Normal(builder) => builder.resultStruct(fields),
      Expect::Variadic(builder) => builder.resultStruct(fields)
    }
  }
}

/// Выбирает тип результата по токену из `.result(...)` и запускает вызов.
///
/// Токен приходит строкой — например:
///
/// - `"i32"`;
/// - Rласс нашего типа `chillffi.I32`;
/// - Rласс `ctypes` `ctypes.c_int32`.
///
/// Все эти формы к этому моменту уже сведены к одному токену-строке.
fn dispatch(builder: Expect<'_, '_>, expect: &str) -> Result<RetVal, FFIError>
{
  match expect
  {
    "f64" | "double" => builder.result::<f64>().map(RetVal::Float),
    "f32" | "float" => builder.result::<f32>().map(|value| RetVal::Float(f64::from(value))),
    
    //
    "i64" | "long" => builder.result::<i64>().map(RetVal::Int),
    "i32" | "int" => builder.result::<i32>().map(|value| RetVal::Int(i64::from(value))),
    "i16" => builder.result::<i16>().map(|value| RetVal::Int(i64::from(value))),
    "i8" => builder.result::<i8>().map(|value| RetVal::Int(i64::from(value))),
    "isize" => builder.result::<isize>().map(|value| RetVal::Int(value as i64)),
    
    //
    "u64" => builder.result::<u64>().map(RetVal::UInt),
    "u32" => builder.result::<u32>().map(|value| RetVal::UInt(u64::from(value))),
    "u16" => builder.result::<u16>().map(|value| RetVal::UInt(u64::from(value))),
    "u8" => builder.result::<u8>().map(|value| RetVal::UInt(u64::from(value))),
    "usize" => builder.result::<usize>().map(|value| RetVal::UInt(value as u64)),
    
    // Адрес, который вернул C (`malloc`/`calloc`/...) —
    // читается как `Pointer`, наружу Python `int`.
    "pointer" | "ptr" => builder.result::<FfiPointer>().map(|value| RetVal::UInt(value.0 as u64)),
    
    //
    "bool" => builder.result::<bool>().map(RetVal::Bool),
    
    //
    "void" => builder.void().map(|_| RetVal::None),
    
    //
    other => Err(FFIError::Other(format!(
      "unknown ret type `{other}`: expected `f64|f32|i64|i32|i16|i8|isize|u64|u32|u16|u8|usize|pointer|bool|void`."
    )))
  }
}

// =================================================================================================
