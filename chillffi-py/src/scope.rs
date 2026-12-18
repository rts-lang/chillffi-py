//!
//! Здесь механизм удержания FFI-`скоупа` и его питоновская обёртка.
//!
// todo Выглядит как оправдание и ссылка на другие проекты.
//! `ScopeSlot` — ленивый слот. Как в `chillffi` и в RTS, клон привязан к `потоку`: стек зигот
//! `chillffi` thread-local, каждый вызов уходит в клон на вершине стека текущего `потока`.
//! 
//! Поэтому клон создаётся на `потоке` первой операции `скоупа`, работать с ним можно только
//! с этого `потока` и только когда `скоуп` — самый внутренний из открытых на нём.
//! 
//! Нарушение — ошибка, а не молчаливый вызов в чужой клон.
//! 
//! Для параллельной работы на каждом `потоке` открывают свой `Scope`.
//! 
// todo Хз чё тут по списку. Зачем он тут?
//! `Scope` — `#[pyclass]`:
//! - вход/выход `with`-блока;
//! - `addSearchPath`;
//! - `lastErrno`;
//! - `alloc`;
//! - `callback`.
// todo Хз, это же итак логично? хотя мб и нет. Но какую зиготу? main?
//! Зиготу поднимает сам `chillffi`.
//! 
// =================================================================================================
use crate::callback::{PyCallback, buildCallbackSendable, parseCallbackSignature};
use crate::error::toPyErr;
use crate::library::{PyCall, PyLib};
use crate::memory::PyMemory;
use crate::pytypes::TypedPointer;
use crate::structs::{argsFromPy, shapeFromPy, structValueToPython};
use chillffi::ffi::callback::sendable::Sendable;
use chillffi::ffi::errors::FFIError;
use chillffi::ffi::library::Library;
use chillffi::ffi::scope::{FFIScope, Scope as ChillScope};
use chillffi::ffi::types::Type as FfiType;
use chillffi::ffi::types::primitive::Callback as FfiCallback;
use chillffi::ffi::types::primitive::StructValue as FfiStructValue;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyBytes};
use std::cell::{Ref, RefCell, RefMut};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use chillffi::ffi::allocatedMemory::AllocatedMemory;
// =================================================================================================

// todo Каких zygote? main?
/// Клон, который `FFIScope::enter` положил в `thread-local` стек `зигот` этого `потока`.
struct BoundScope
{
  // todo desc
  id: u64,

  // todo desc
  ffiScope: FFIScope,
  
  // todo desc
  closed: Arc<AtomicBool>
}

// todo Каких zygote? main?
/// Стек `скоупов` `потока`. При завершении `потока` его клоны добивает `thread-local` стек `зигот`
/// `chillffi`, а `FFIScope::drop` лезет в тот же стек и к этому моменту может найти его
/// уже разрушенным (тогда процесс падает), поэтому здесь `FFIScope` не дропаем.
struct ThreadScopes(Vec<BoundScope>);

impl Drop for ThreadScopes
{
  fn drop(&mut self) -> ()
  {
    for bound in self.0.drain(..) {
      std::mem::forget(bound);
    }
  }
}

thread_local!
{
  // todo Какой clone? `Zygote clone`?
  /// `Скоупы` этого `потока` в том же порядке, что и стек зигот `chillffi`: ядро шлёт каждый
  /// вызов в `клон` на вершине своего стека, поэтому работать можно только с вершиной.
  static BoundScopes: RefCell<ThreadScopes> = const { RefCell::new(ThreadScopes(Vec::new())) };
}

// todo desc
static NextScopeId: AtomicU64 = AtomicU64::new(1);

/// Снимает с вершины закрытые `скоупы`: клон умирает на потоке, где лежит его стек.
fn sweepClosed(stack: &mut Vec<BoundScope>) -> ()
{
  while stack.last().is_some_and(|top: &BoundScope| top.closed.load(Ordering::SeqCst)) {
    stack.pop();
  }
}

/// Состояние питоновского `Scope`, разделяемое со всеми его библиотеками.
/// 
/// Сам `FFIScope` не `Send`: он лежит в `BoundScopes` `потока`, где скоуп впервые понадобился.
pub struct ScopeSlot
{
  id: u64,

  /// `Поток`, на котором `скоуп` вошёл в `FFIScope::enter` (первая операция).
  /// 
  /// `None` — клон ещё не создан.
  owner: Mutex<Option<ThreadId>>,

  /// `scope`-уровень `errno`-политики: `Some(v)` — переопределение для всех
  /// вызовов `скоупа`. Приоритет уровней — `errnoPolicy.rs`.
  readErrno: Mutex<Option<bool>>,

  /// `LastErrno` ядра — thread-local `потока` скоупа.
  /// 
  /// Сюда копируется после каждой операции, чтобы `scope.lastErrno()` читался из любого места.
  lastErrno: Mutex<Option<i32>>,

  /// `GetLastError` ядра. Только Windows: на Unix метода `lastOsError` нет.
  #[cfg(windows)]
  lastOsError: Mutex<Option<u32>>,

  /// После выхода из `with` `скоуп` закрыт: вызовы библиотек — ошибка.
  /// 
  /// Флаг общий с записью в `BoundScopes`: по нему `клон` снимается со стека.
  // todo Какой clone? `Zygote clone`?
  closed: Arc<AtomicBool>
}

impl ScopeSlot
{
  // todo desc
  fn new() -> Self
  {
    ScopeSlot
    {
      id: NextScopeId.fetch_add(1, Ordering::Relaxed),
      owner: Mutex::new(None),
      readErrno: Mutex::new(None),
      lastErrno: Mutex::new(None),
      #[cfg(windows)]
      lastOsError: Mutex::new(None),
      closed: Arc::new(AtomicBool::new(false))
    }
  }

  /// Первая операция `скоупа` входит в `FFIScope::enter` на текущем `потоке`,
  /// следующие проверяют, что `скоуп` зовут с того же `потока`.
  fn bind(&self, stack: &mut Vec<BoundScope>) -> Result<(), FFIError>
  {
    sweepClosed(stack);
    let mut owner: std::sync::MutexGuard<'_, Option<ThreadId>> =
      self.owner.lock().expect("owner mutex poisoned");
    match *owner
    {
      None =>
      {
        let ffiScope: FFIScope = FFIScope::enter()?;
        stack.push(BoundScope { id: self.id, ffiScope, closed: self.closed.clone() });
        *owner = Some(thread::current().id());
        Ok(())
      }
      Some(thread) if thread == thread::current().id() => Ok(()),
      Some(_) => Err(FFIError::Other(
        "scope belongs to another thread: use it on the thread where it was first used \
         (open a separate Scope on each thread)".to_string()
      ))
    }
  }

  /// Выполняет `body` на клоне `скоупа` и возвращает результат. Звать нужно с `потока скоупа`,
  /// пока `скоуп` — самый внутренний из открытых на нём: ядро шлёт вызов в вершину стека.
  pub fn withScope<R>(&self, body: impl FnOnce(&FFIScope) -> R) -> Result<R, FFIError>
  {
    if self.closed.load(Ordering::SeqCst) {
      return Err(FFIError::Other("scope is closed".to_string()));
    }
    let outcome: Result<Result<R, FFIError>, std::thread::AccessError> =
      BoundScopes.try_with(|cell: &RefCell<ThreadScopes>|
      {
        {
          let mut scopes: RefMut<'_, ThreadScopes> = cell.borrow_mut();
          self.bind(&mut scopes.0)?;
        }
        let scopes: Ref<'_, ThreadScopes> = cell.borrow();
        let top: &BoundScope = match scopes.0.last()
        {
          Some(top) if top.id == self.id => top,
          _ => return Err(FFIError::Other(
            "scope is not the innermost on this thread: close the scopes opened after it first".to_string()
          ))
        };
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
        {
          let value: R = body(&top.ffiScope);
          #[cfg(windows)]
          let captured: (Option<i32>, Option<u32>) =
            (ChillScope::lastErrno(), ChillScope::lastOsError());
          #[cfg(not(windows))]
          let captured: (Option<i32>,) = (ChillScope::lastErrno(),);
          (value, captured)
        }))
        {
          Ok((value, captured)) =>
          {
            *self.lastErrno.lock().expect("errno mutex poisoned") = captured.0;
            #[cfg(windows)]
            {
              *self.lastOsError.lock().expect("errno mutex poisoned") = captured.1;
            }
            Ok(value)
          }
          Err(payload) => Err(FFIError::Other(panicPayload(payload)))
        }
      });
    outcome.unwrap_or_else(|_| Err(FFIError::Other("thread is shutting down".to_string())))
  }

  /// `scope`-уровень `errno`-политики (`Scope::setReadErrno` в `chillffi`).
  pub fn setReadErrno(&self, enabled: bool) -> ()
  {
    *self.readErrno.lock().expect("errno mutex poisoned") = Some(enabled);
  }

  /// Чтение уровня `скоупа` для резолва политики в `PyCall::finish`:
  /// `None` — не переопределён, решает глобальный дефолт
  /// (`chillffi.setGlobalReadErrno`, `errnoPolicy.rs`).
  pub fn readErrno(&self) -> Option<bool>
  {
    *self.readErrno.lock().expect("errno mutex poisoned")
  }

  /// `Errno` последней операции на клоне этого `скоупа` (не `thread-local` вызывающего).
  pub fn lastErrno(&self) -> Option<i32>
  {
    *self.lastErrno.lock().expect("errno mutex poisoned")
  }

  /// `GetLastError` последней операции на клоне этого скоупа.
  /// 
  /// Только Windows — на Unix метода нет.
  #[cfg(windows)]
  pub fn lastOsError(&self) -> Option<u32>
  {
    *self.lastOsError.lock().expect("errno mutex poisoned")
  }

  pub fn isOpen(&self) -> bool
  {
    !self.closed.load(Ordering::SeqCst)
  }

  // todo Какой clone? `Zygote clone`?
  /// Закрывает `скоуп`: `клон` умирает, когда `скоуп` оказывается на вершине стека своего `потока` —
  /// сразу, если он самый внутренний, иначе после закрытия вложенных. С чужого `потока` клон
  /// снять нельзя: явное закрытие (`strict`) — ошибка, а `скоуп`, убранный `GC`, закрывается
  /// и ждёт ближайшей операции `потока`-владельца.
  fn exitBlock(&self, strict: bool) -> Result<(), FFIError>
  {
    if self.closed.load(Ordering::SeqCst) {
      return Ok(());
    }
    let owner: Option<ThreadId> = *self.owner.lock().expect("owner mutex poisoned");
    let onOwnerThread: bool = owner.is_none_or(|thread: ThreadId| thread == thread::current().id());
    if strict && !onOwnerThread
    {
      return Err(FFIError::Other(
        "scope belongs to another thread: close it on the thread where it was first used".to_string()
      ));
    }
    self.closed.store(true, Ordering::SeqCst);
    if owner.is_some() && onOwnerThread
    {
      let _ = BoundScopes.try_with(|cell: &RefCell<ThreadScopes>|
      {
        if let Ok(mut scopes) = cell.try_borrow_mut() {
          sweepClosed(&mut scopes.0);
        }
      });
    }
    Ok(())
  }
}

// todo desc
fn panicPayload(payload: Box<dyn std::any::Any + Send>) -> String
{
  if let Some(message) = payload.downcast_ref::<&str>() {
    return (*message).to_string();
  }
  if let Some(message) = payload.downcast_ref::<String>() {
    return message.clone();
  }
  "scope call panicked".to_string()
}

// =================================================================================================

// todo выглядит как оправдание к проекту, а не описание? и каких клонов? не уточнено.
/// FFI-`скоуп` — аналог `ffi! { |scope| ... }` из `chillffi`, но с границами,
/// неизвестными на момент компиляции: границы задаёт хост-интерпретатор
/// (`with`-блок).
///
/// Как и в `chillffi`, клон привязан к `потоку`: он создаётся при первой операции `скоупа`
/// и живёт в стеке `клонов` этого `потока`. Звать `скоуп` можно только с этого потока и только
/// пока он самый внутренний из открытых на нём, иначе `RuntimeError`. Для параллельной
/// работы на каждом `потоке` открывают свой `Scope`.
///
/// ```python
/// with chillffi.Scope() as scope:
///     lib = scope.load("libm.so.6")
///     result = lib.sqrt.arg(16.0).result("f64")   # 4.0
/// ```
#[pyclass(name = "Scope")]
pub struct Scope
{
  // todo desc
  slot: Arc<ScopeSlot>
}

#[pymethods]
impl Scope
{
  // todo не уточнено какой клон и зигота.
  /// Вход в блок: кладёт пустой (ленивый) слот. Ничего тяжёлого:
  /// ни `зигота`, ни `клон` не поднимаются — это делает сам `chillffi` при первом вызове.
  #[new]
  fn new() -> Self
  {
    Scope { slot: Arc::new(ScopeSlot::new()) }
  }

  // todo desc
  fn __enter__(slf: Py<Self>) -> Py<Self>
  {
    slf
  }

  // todo не уточнено какой клон.
  /// Слот снимается, `клон` умирает по RAII на `потоке скоупа`.
  fn __exit__(
    &self,
    _excType: &Bound<'_, PyAny>,
    _exc: &Bound<'_, PyAny>,
    _tb: &Bound<'_, PyAny>
  ) -> PyResult<()>
  {
    self.slot.exitBlock(true).map_err(toPyErr)
  }

  /// Явное закрытие без `with`. Повторный вызов безопасен.
  fn close(&self) -> PyResult<()>
  {
    self.slot.exitBlock(true).map_err(toPyErr)
  }

  /// Проброс `Scope::addSearchPath` — локальный путь поиска `скоупа`.
  fn addSearchPath(&self, py: Python<'_>, path: String) -> PyResult<()>
  {
    self.checkOpen()?;
    let slot: Arc<ScopeSlot> = self.slot.clone();
    py.detach(move ||
    {
      slot.withScope(move |ffiScope: &FFIScope|
      {
        let scope: ChillScope<'_> = ffiScope.scope();
        scope.addSearchPath(path);
      })
    }).map_err(toPyErr)
  }

  /// Проброс `Scope::setReadErrno` — `scope`-уровень `errno`-политики: каждый
  /// вызов `скоупа` захватывает `errno` (если вызов не перебил флаг сам через
  /// `.errno()`/`.noErrno()`).
  /// 
  /// Захваченный `errno` — `scope.lastErrno()`.
  fn setReadErrno(&self, enabled: bool) -> ()
  {
    self.slot.setReadErrno(enabled);
  }

  // todo не уточнено какой клон.
  /// `Errno` последней операции этого `скоупа` (`клон` один — значение общее,
  /// не привязано к `потоку` Python, который читает).
  fn lastErrno(&self) -> Option<i32>
  {
    self.slot.lastErrno()
  }

  /// Проброс `Scope::lastOsError` — `GetLastError` последней операции, тот же
  /// флаг захвата, что у `lastErrno` (`.errno()` / `setReadErrno`).
  /// 
  /// Только Windows: на Unix метода нет.
  #[cfg(windows)]
  fn lastOsError(&self) -> Option<u32>
  {
    self.slot.lastOsError()
  }

  /// `chillffi` `Scope::alloc` — блок памяти в куче клона (`AllocatedMemory`):
  /// данные живут в клоне, пишутся/читаются через `IPC` (`writeMemory`/`readMemory`)
  ///
  /// Освобождается при сборке объекта или закрытии `скоупа` (`Scope::free`).
  fn alloc(&self, py: Python<'_>, length: usize) -> PyResult<PyMemory>
  {
    self.checkOpen()?;
    let slot: Arc<ScopeSlot> = self.slot.clone();
    let (address, realLength): (usize, usize) = py.detach(move ||
    {
      slot.withScope(move |ffiScope: &FFIScope|
      {
        let scope: ChillScope<'_> = ffiScope.scope();
        let mem: AllocatedMemory = scope.alloc(length)?;
        let pair: (usize, usize) = (mem.address(), mem.length());
        // `AllocatedMemory::drop` отправил бы `Free` немедленно — RAII переносим
        // на `PyMemory::drop` (`free` по сборке объекта / закрытию `скоупа`).
        std::mem::forget(mem);
        Ok(pair)
      })
    }).map_err(toPyErr)?.map_err(toPyErr)?;
    Ok(PyMemory { slot: self.slot.clone(), address, length: realLength })
  }

  // todo не уточнено какой клон.
  /// `chillffi` `Scope::allocAligned` — блок памяти в куче `клона` с заданным
  /// `alignment` (`posix_memalign`): степень двойки, не меньше размера `void*`
  /// (обычно `8` байт на `64-bit`).
  /// 
  /// Нужен там, где `alloc` (обычный `malloc`) не гарантирует выравнивание,
  /// например для `SIMD`-типов вроде `__m128`.
  fn allocAligned(&self, py: Python<'_>, length: usize, alignment: usize) -> PyResult<PyMemory>
  {
    self.checkOpen()?;
    let slot: Arc<ScopeSlot> = self.slot.clone();
    let (address, realLength): (usize, usize) = py.detach(move ||
    {
      slot.withScope(move |ffiScope: &FFIScope|
      {
        let scope: ChillScope<'_> = ffiScope.scope();
        let mem: AllocatedMemory = scope.allocAligned(length, alignment)?;
        let pair: (usize, usize) = (mem.address(), mem.length());
        // RAII переносим на `PyMemory::drop`, как в `alloc`.
        std::mem::forget(mem);
        Ok(pair)
      })
    }).map_err(toPyErr)?.map_err(toPyErr)?;
    Ok(PyMemory { slot: self.slot.clone(), address, length: realLength })
  }

  // todo не уточнено какой клон.
  /// `chillffi` `Scope::allocStruct` — блок памяти `клона` под структуру с
  /// динамической формой (`[chillffi.I32, ...]`).
  /// 
  /// Размер не считается на вызывающем: его считает клон той же ABI-математикой `libffi`
  /// (`ffi_get_struct_offsets` — `padding`, выравнивание, вложенные формы),
  /// как для `readDynamicStruct`/`writeDynamicStruct`.
  ///
  /// ```python
  /// mem = scope.allocStruct([chillffi.I32, chillffi.Pointer])
  /// ```
  fn allocStruct(&self, py: Python<'_>, fields: &Bound<'_, PyAny>) -> PyResult<PyMemory>
  {
    self.checkOpen()?;
    let shape: Vec<FfiType> = shapeFromPy(fields)?;
    let slot: Arc<ScopeSlot> = self.slot.clone();
    let (address, realLength): (usize, usize) = py.detach(move ||
    {
      slot.withScope(move |ffiScope: &FFIScope|
      {
        let scope: ChillScope<'_> = ffiScope.scope();
        let mem: AllocatedMemory = scope.allocStruct(&shape)?;
        let pair: (usize, usize) = (mem.address(), mem.length());
        // RAII переносим на `PyMemory::drop` — как в `alloc` выше.
        std::mem::forget(mem);
        Ok(pair)
      })
    }).map_err(toPyErr)?.map_err(toPyErr)?;
    Ok(PyMemory { slot: self.slot.clone(), address, length: realLength })
  }

  // todo не уточнено какой клон. + ссылка на rust зачем?
  /// `chillffi` `Scope::readDynamicStruct` (статический в Rust) — читает
  /// структуру по адресу `клона` под формой из рантайма. Форма объявляет
  /// вызывающий — поля извлекаются тем типом, под которым их прочитал `клон`.
  /// 
  /// Возвращает `chillffi.StructValue`: `out.get(0)`, вложенное —
  /// `out.getStruct(0)`, размер — `len(out)`.
  ///
  /// ```python
  /// fields = scope.readDynamicStruct(mem.address(), [chillffi.I64, chillffi.I64])
  /// secs, nanos = fields.get(0), fields.get(1)
  /// ```
  fn readDynamicStruct(
    &self,
    py: Python<'_>,
    pointer: &Bound<'_, PyAny>,
    fields: &Bound<'_, PyAny>
  ) -> PyResult<Py<PyAny>>
  {
    self.checkOpen()?;
    let address: usize = addressValue(pointer)?;
    let shape: Vec<FfiType> = shapeFromPy(fields)?;
    let shapeForCall: Vec<FfiType> = shape.clone();
    let slot: Arc<ScopeSlot> = self.slot.clone();
    let list = py.detach(move ||
    {
      slot.withScope(move |_ffiScope: &FFIScope|
      {
        ChillScope::readDynamicStruct(address, &shapeForCall)
      })
    }).map_err(toPyErr)?.map_err(toPyErr)?;
    let structValue: FfiStructValue = FfiStructValue::from(list);
    structValueToPython(py, &structValue, &shape)
  }

  // todo не уточнено какой клон.
  /// `chillffi` `Scope::writeDynamicStruct` — пишет значения полей в структуру
  /// по адресу `клона` под формой из рантайма.
  /// 
  /// Значения — список аргументов (те же, что в `.arg()`);
  /// поле-указатель — `chillffi.Pointer(...)` с адресом `клона`; ширина значения
  /// должна совпадать с типом поля (`chillffi.I32(...)` под `chillffi.I32` —
  /// голый `int` ушёл бы как `i64`).
  ///
  /// ```python
  /// scope.writeDynamicStruct(data.address(), shape, [chillffi.I32(len(values)), chillffi.Pointer(valuesMem)])
  /// ```
  fn writeDynamicStruct(
    &self,
    py: Python<'_>,
    pointer: &Bound<'_, PyAny>,
    fields: &Bound<'_, PyAny>,
    values: &Bound<'_, PyAny>
  ) -> PyResult<()>
  {
    self.checkOpen()?;
    let address: usize = addressValue(pointer)?;
    let shape: Vec<FfiType> = shapeFromPy(fields)?;
    let args: Vec<chillffi::ffi::types::primitive::Arg> = argsFromPy(values)?;
    let slot: Arc<ScopeSlot> = self.slot.clone();
    py.detach(move ||
    {
      slot.withScope(move |_ffiScope: &FFIScope|
      {
        ChillScope::writeDynamicStruct(address, &shape, args)
      })
    }).map_err(toPyErr)?.map_err(toPyErr)
  }

  // todo не уточнено какой клон. + ссылка на rust зачем?
  /// `chillffi` `Scope::readMemory` (статический в Rust) — читает `length`
  /// байт по произвольному адресу `клона`.
  /// 
  /// Для блоков `scope.alloc` есть удобный `Memory.read()`; этот метод —
  /// про адреса, вернувшиеся из C (поле-указатель структуры, `calloc`, ...).
  ///
  /// ```python
  /// valuesPtr = fields.get(1)  # int *values из struct Data
  /// bytesOut = scope.readMemory(valuesPtr, size * 4)
  /// ```
  fn readMemory(&self, py: Python<'_>, pointer: &Bound<'_, PyAny>, length: usize) -> PyResult<Py<PyAny>>
  {
    self.checkOpen()?;
    let address: usize = addressValue(pointer)?;
    let slot: Arc<ScopeSlot> = self.slot.clone();
    let bytes: Vec<u8> = py.detach(move ||
    {
      slot.withScope(move |_ffiScope: &FFIScope|
      {
        ChillScope::readMemory(address, length)
      })
    }).map_err(toPyErr)?.map_err(toPyErr)?;
    Ok(PyBytes::new(py, &bytes).into_any().unbind())
  }

  // todo не уточнено какой клон. + ссылка на rust зачем?
  /// `chillffi` `Scope::writeMemory` (статический в Rust) — пишет байты по
  /// произвольному адресу `клона`.
  /// 
  /// Для блоков `scope.alloc` есть `Memory.write()`.
  fn writeMemory(&self, py: Python<'_>, pointer: &Bound<'_, PyAny>, data: Vec<u8>) -> PyResult<()>
  {
    self.checkOpen()?;
    let address: usize = addressValue(pointer)?;
    let slot: Arc<ScopeSlot> = self.slot.clone();
    py.detach(move ||
    {
      slot.withScope(move |_ffiScope: &FFIScope|
      {
        ChillScope::writeMemory(address, data)
      })
    }).map_err(toPyErr)?.map_err(toPyErr)
  }

  /// `chillffi` `Scope::free` (статический в Rust) — освобождает блок по
  /// адресу: аллокация C (`strdup`, `malloc`), на которую у нас нет `Memory`
  /// и RAII.
  /// 
  /// Блоки `scope.alloc`/`allocStruct` освобождаются сами
  /// (`Memory.drop`), явный `free` — для чужих аллокаций.
  fn free(&self, py: Python<'_>, pointer: &Bound<'_, PyAny>) -> PyResult<()>
  {
    self.checkOpen()?;
    let address: usize = addressValue(pointer)?;
    let slot: Arc<ScopeSlot> = self.slot.clone();
    py.detach(move ||
    {
      slot.withScope(move |_ffiScope: &FFIScope|
      {
        ChillScope::free(address)
      })
    }).map_err(toPyErr)?.map_err(toPyErr)
  }

  // todo Уточнить какую zygote, main?
  /// `chillffi` `Scope::callback` + `callback!` — питоновская функция как C function `pointer`.
  /// 
  /// Тело уезжает в клон байтами (`marshal`/`pickle`) и исполняется тем же интерпретатором,
  /// что поднял `зиготу`, — там же, где живут данные.
  /// 
  /// Сигнатура: `i32(pointer,pointer)`, токены как у `.result()`:
  /// `i8..i64|isize|u8..u64|usize|f32|f64|bool|pointer|void`. // todo Выделить каждые? почему | а не /
  /// 
  /// Подробности — в `examples/callback/main.py`. todo Зачем ссылка кривая?
  fn callback(&self, py: Python<'_>, signature: String, callbackFn: Bound<'_, PyAny>) -> PyResult<PyCallback>
  {
    self.checkOpen()?;
    let (argTypes, returnType): (Vec<(u8, FfiType)>, (u8, FfiType)) = parseCallbackSignature(&signature)?;
    let sendable: Sendable = buildCallbackSendable(py, &callbackFn, argTypes, returnType)?;
    let slot: Arc<ScopeSlot> = self.slot.clone();
    let handle: FfiCallback = py.detach(move ||
    {
      slot.withScope(move |ffiScope: &FFIScope|
      {
        let scope: ChillScope<'_> = ffiScope.scope();
        scope.callback(sendable)
      })
    }).map_err(toPyErr)?;
    Ok(PyCallback { slot: self.slot.clone(), handle, signature })
  }

  // todo не уточнено какой клон.
  /// Старт цепочки вызова по адресу — `chillffi` `Scope::callPointer`, без
  /// `dlopen`/`dlsym`.
  /// 
  /// Адрес живёт в пространстве клона: то, что вернул предыдущий вызов C (`signal()`
  /// возвращает прежний handler, `calloc` — адрес блока), или `Memory`/`chillffi.Pointer`.
  /// 
  /// Адреса хоста в `клоне` невалидны (изоляция процессов) — позвать из питона напрямую нельзя.
  ///
  /// Возвращает тот же `CallBuilder`, что и `lib.имя`:
  ///
  /// ```python
  /// scope.pointer(addr).arg(x).result("i32")      # ~ Scope::callPointer::<i32>
  /// scope.pointer(addr).arg(x).errno().result("i32")  # ~ Scope::callPointerErrno
  /// scope.pointer(addr).arg(x).result()           # ~ Scope::callvPointer (void)
  /// ```
  ///
  /// `errno` читается `scope.lastErrno()`. Вариативной формы у адресных
  /// вызовов в `chillffi` нет — `.variadic()` у `Pointer`-цели отвергается.
  fn pointer(&self, address: &Bound<'_, PyAny>) -> PyResult<PyCall>
  {
    self.checkOpen()?;
    Ok(PyCall::pointer(self.slot.clone(), addressValue(address)?))
  }

  // todo не уточнено какой клон.
  /// Проброс `Scope::load`: резолвит путь (локальный resolver `скоупа` → глобальный → как дано)
  /// и возвращает хэндл библиотеки, привязанный к этому `scope`.
  /// 
  /// Сам `dlopen` не происходит ни здесь, ни вообще на стороне хоста: `клон`
  /// загружает библиотеку лениво при первом вызове и кэширует по пути.
  fn load(&self, py: Python<'_>, libraryPath: String) -> PyResult<PyLib>
  {
    self.checkOpen()?;
    let slot: Arc<ScopeSlot> = self.slot.clone();
    let resolved: String = py.detach(move ||
    {
      slot.withScope(move |ffiScope: &FFIScope|
      {
        let scope: ChillScope<'_> = ffiScope.scope();
        let lib: Library<'_> = scope.load(&libraryPath)?;
        Ok(lib.path().to_string())
      })
    }).map_err(toPyErr)?.map_err(toPyErr)?;
    Ok(PyLib { slot: self.slot.clone(), path: resolved, unloaded: Arc::new(AtomicBool::new(false)) })
  }
}

impl Scope
{
  // todo desc
  fn checkOpen(&self) -> PyResult<()>
  {
    if self.slot.isOpen() {
      Ok(())
    } else
    {
      Err(PyRuntimeError::new_err(
        "scope is closed (the `with` block has exited or close() was called)"
      ))
    }
  }
}

/// Адрес в пространстве клона для `scope.pointer(addr)`:
/// `int` (то, что вернул C — `signal()`/`calloc`, или `Memory.address()`),
/// либо сам `Memory`/`chillffi.Pointer`.
/// 
/// Голый `int` — как `impl Into<usize>` в Rust: валидность адреса —
/// на вызывающем (изоляция переживёт промах).
fn addressValue(object: &Bound<'_, PyAny>) -> PyResult<usize>
{
  if let Ok(v) = object.extract::<usize>() { return Ok(v); }
  if let Ok(m) = object.cast::<PyMemory>() { return Ok(m.borrow().address); }
  if let Ok(p) = object.cast::<TypedPointer>() { return Ok(p.borrow().address); }
  Err(PyRuntimeError::new_err(format!(
    "address: ожидаю int (адрес из пространства клона), Memory или chillffi.Pointer, got {}",
    object.get_type().name()?
  )))
}

impl Drop for Scope
{
  /// Блок, убранный GC без __exit__, закрывается так же.
  fn drop(&mut self) -> ()
  {
    let _ = self.slot.exitBlock(false);
  }
}

// =================================================================================================
