"""
typed — явные типы аргументов: зеркало `Type` из `chillffi` + `ctypes`.

Голые `int`/`float` в `.arg()` конвертируются по значению (i64/u64/f64) — как в RTS
`tokenToFfiArg` у чисел без явного типа. Явная ширина приходит из своих pyclass-типов
(`chillffi.I32(-7)` — это `arg::<i32>()` в Rust) и из ctypes-инстансов
(`ctypes.c_int32(-7)` — то же самое, тип берётся из `_type_`).

Финализатор `.result()` аргументов не принимает: тип результата объявляет аннотация
цели присваивания — `value: chillffi.I32 = ...result()`. Аннотация — правописание
одного из известных C ABI типов (Python-аналог `let x: i32 = ...result()?` в Rust):
строковый токен (`"i32"` — мост к старой записи), класс нашего типа или класс
ctypes — сверка по идентичности (подкласс ctypes и самозванка по имени не проходят);
разрешение — без исполнения пользовательского кода: lookup словарей кадра и
`getattr` только на модулях `chillffi`/`ctypes` (посторонний корень `obj.I32` —
громкий отказ, объект не трогается). Вызов привязан к присваиванию точно: узел
(`executing`) или спан инструкции (PEP 657 на фолбэке, 3.11+) — вложенный вызов
чужую аннотацию не получает. Без аннотации — void; `int`/`float` без ширины —
строгий отказ (они не задают чтение регистра C ABI). Форма структуры
(`chillffi.Structure([...])`) в `.result()` не проходит — это `.resultStruct([...])`.
Старой записи с типом в скобках больше нет, короткой записи `lib.name(...)` тоже.
Формы раскладки — те же имена без пути через зеркало: `chillffi.Type.I32` → `chillffi.I32`.

Механика — та же, что в RTS `bridge.rs`: `FfiArgValue` + typed `pushArg` +
`callWithResult`, только источник явности другой — класс значения в Python
вместо `TokenType` в RTS.
"""
# ======================================================================================================================

import ctypes
import os
import sys

TypedDir: str = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(TypedDir, "..", "..", "..", "chillffi-py-examples", "examples", "platform"))

import chillffi # noqa: E402
from platformData import platformExt # noqa: E402

# ======================================================================================================================

# Ширина аргумента: голый `int` уходит `i64`, а C ждёт `int32` — `chillffi.I32` объявляет ширину.
#
# `neg32`: `int32`-аргумент и `int32`-результат; `roll8`: `uint8`.
def typedWidths() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(TypedDir)
    libtyped: chillffi.Library = scope.load(platformExt("libtyped"))

    # Короткой записи нет: тип результата не угадывается — API требует
    # финализатор (отрицательный `int32` без явного типа читался бы как
    # `4294967289` — старшие биты `rax` вне ABI-контракта).
    shortError: str | None = None
    try:
      libtyped.neg32(7)
    except RuntimeError as error:
      shortError = str(error)

    # Явный тип аргумента; тип результата — из аннотации цели присваивания:
    # `arg::<i32>(7)`, `result::<i32>()`.
    typedResult: chillffi.I32 = libtyped.neg32.arg(chillffi.I32(7)).result()

    # `uint8`: `255 + 1 = 0` ровно потому, что аргумент ушёл как `u8`.
    rolled: chillffi.U8 = libtyped.roll8.arg(chillffi.U8(255)).result()

  assert typedResult == -7, f"neg32(I32(7)) != -7 ({typedResult})"
  assert shortError and "короткая запись" in shortError, f"neg32(7) not rejected: {shortError!a}"
  assert rolled == 0, f"roll8(U8(255)) != 0 ({rolled})"
  print("ok: neg32(7) rejected")
  print("ok: neg32.arg(I32(7)).result() via 'chillffi.I32' annotation ->", typedResult)
  print("ok: roll8(U8(255)) ->", rolled)

# ======================================================================================================================

# `float`-ширина и `bool`:
#
# - `halff`: `float (f32)`;
#
# - `twiced`: `double (f64)`;
#
# - `truthy``: `_Bool`.
#
def typedFloatBool() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(TypedDir)
    libtyped: chillffi.Library = scope.load(platformExt("libtyped"))

    half: chillffi.F32 = libtyped.halff.arg(chillffi.F32(3.0)).result()
    # f64-возврат объявлен аннотацией: float-аргумент сам тип не выбирает.
    twiced: chillffi.F64 = libtyped.twiced.arg(chillffi.F64(2.5)).result()
    truth: chillffi.I32 = libtyped.truthy.arg(chillffi.Bool(True)).result()

  assert abs(half - 1.5) < 1e-6, f"halff(F32(3.0)) != 1.5 ({half})"
  assert abs(twiced - 5.0) < 1e-12, f"twiced(F64(2.5)) != 5.0 ({twiced})"
  assert truth == 1, f"truthy(Bool(True)) != 1 ({truth})"
  print("ok: halff(F32(3.0)).result() via 'chillffi.F32' annotation ->", half)
  print("ok: twiced.arg(F64(2.5)).result() via 'chillffi.F64' ->", twiced)
  print("ok: truthy(Bool(True)) ->", truth)

# ======================================================================================================================

# Строковые:
#
# - `String` (ptr+len — два C-аргумента из одного питоновского),
#
# - `CString`,
#
# - `RawString`.
#
# `countBytes`/`firstByte`: `(const char*, size_t)` из одного `chillffi.String`.
def typedStrings() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(TypedDir)
    libtyped: chillffi.Library = scope.load(platformExt("libtyped"))

    # Как в RTS: `TokenType::String` -> `FfiArgValue::String` -> (ptr, len).
    # `libtyped.countBytes.arg(String("hello world"))` вместо ручных arg(mem).arg(len).
    length: chillffi.Usize = libtyped.countBytes.arg(chillffi.String("hello world")).result()
    first: chillffi.I8 = libtyped.firstByte.arg(chillffi.String("abc")).result()

    # Явные `CString`/`Usize` — то же, что голые `str`/`int`, но тип виден в вызове.
    cLength: chillffi.Usize = libtyped.countBytes.arg(chillffi.CString("hey")).arg(chillffi.Usize(2)).result()

  assert length == 11, f"countBytes(String('hello world')) != 11 ({length})"
  assert first == ord("a"), f"firstByte(String('abc')) != 97 ({first})"
  assert cLength == 2, f"countBytes(CString('hey'), Usize(2)) != 2 ({cLength})"
  print("ok: countBytes(String('hello world')) ->", length, "(one Python argument = ptr+len)")
  print("ok: firstByte(String('abc')) ->", first)
  print("ok: CString/Usize explicit ->", cLength)

# ======================================================================================================================

# `Pointer`: адреса действуют в пространстве клона; `NULL` — легальный указатель.
#
# `fill`: запись в память клона по адресу (`Memory` или адрес от C); `isNull`: `NULL`.
def typedPointers() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(TypedDir)
    libtyped: chillffi.Library = scope.load(platformExt("libtyped"))

    mem: chillffi.Memory = scope.alloc(8)

    # Pointer(mem) и Pointer(mem.address()) — одно и то же: адрес клона.
    libtyped.fill.arg(chillffi.Pointer(mem)).arg(chillffi.Usize(8)).arg(chillffi.I8(ord("A"))).result()
    filled: bytes = mem.read()
    libtyped.fill.arg(chillffi.Pointer(mem.address())).arg(chillffi.Usize(4)).arg(chillffi.I8(ord("B"))).result()
    refilled: bytes = mem.read()

    # NULL-указатель (Pointer(0)) — валиден: C честно видит NULL.
    null: chillffi.I32 = libtyped.isNull.arg(chillffi.Pointer(0)).result()
    nonNull: chillffi.I32 = libtyped.isNull.arg(chillffi.Pointer(mem)).result()

    # Адрес из регистра возврата, читанный аннотацией `chillffi.Pointer` — тот же
    # токен `pointer`: адрес вернулся из C и валиден в этом же with-блоке
    # (его можно подать в readDynamicStruct / scope.pointer). Round-trip:
    # C вернул ровно тот адрес, что мы передали.
    echoed: chillffi.Pointer = libtyped.selfPtr.arg(chillffi.Pointer(mem)).result()

  assert filled == b"AAAAAAAA", f"fill(Pointer(mem)) != b'AAAAAAAA' ({filled})"
  assert refilled == b"BBBBAAAA", f"fill(Pointer(mem.address())) != b'BBBBAAAA' ({refilled})"
  assert null == 1 and nonNull == 0, f"isNull: NULL={null}, nonNULL={nonNull}"
  assert echoed == mem.address(), f"selfPtr round-trip failed: {echoed} != {mem.address()}"
  print("ok: fill(Pointer(mem), 8, 'A') ->", filled)
  print("ok: fill(Pointer(mem.address()), 4, 'B') ->", refilled)
  print("ok: isNull(Pointer(0)) ->", null, "; isNull(Pointer(mem)) ->", nonNull)
  print("ok: selfPtr(Pointer(mem)).result() via 'chillffi.Pointer' annotation ->", echoed, " (round-trip)")

# ======================================================================================================================

# `ctypes`-интероп: инстансы как аргументы (тип из `_type_`), классы в аннотации.
#
# - `c_int32` -> `i32`;
#
# - `c_float` -> `f32`;
#
# - `c_bool` -> `Bool`;
#
# - `c_char_p` -> `CString`;
#
# - `NULL` -> `Pointer(0)`.
#
def ctypesInterop() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(TypedDir)
    libtyped: chillffi.Library = scope.load(platformExt("libtyped"))

    # ctypes-инстанс = явный тип: c_int32(7) уходит как i32, а не i64.
    fromCtypes: ctypes.c_int32 = libtyped.neg32.arg(ctypes.c_int32(7)).result()
    rolled: ctypes.c_uint8 = libtyped.roll8.arg(ctypes.c_uint8(255)).result()
    half: ctypes.c_float = libtyped.halff.arg(ctypes.c_float(3.0)).result()
    truth: ctypes.c_int32 = libtyped.truthy.arg(ctypes.c_bool(True)).result()

    # Строковая аннотация — вычисляется в строку и валидируется как токен
    # (мост к старой записи `"i32"` в `.result(...)`).
    viaStr: "i32" = libtyped.neg32.arg(chillffi.I32(7)).result()

    # `c_char_p` -> `CString`; NULL (`c_char_p(None)` / `c_void_p()`) -> `Pointer(0)`.
    cLength: chillffi.Usize = libtyped.countBytes.arg(ctypes.c_char_p(b"via ctypes")).arg(chillffi.Usize(10)).result()
    null: chillffi.I32 = libtyped.isNull.arg(ctypes.c_void_p()).result()

  assert fromCtypes == -7, f"neg32(c_int32(7)) != -7 ({fromCtypes})"
  assert rolled == 0, f"roll8(c_uint8(255)) != 0 ({rolled})"
  assert abs(half - 1.5) < 1e-6, f"halff(c_float(3.0)) != 1.5 ({half})"
  assert truth == 1, f"truthy(c_bool(True)) != 1 ({truth})"
  assert viaStr == -7, f"string annotation 'i32' != -7 ({viaStr})"
  assert cLength == 10, f"countBytes(c_char_p(b'via ctypes')) != 10 ({cLength})"
  assert null == 1, f"isNull(c_void_p()) != 1 ({null})"
  print("ok: neg32(c_int32(7)).result() via 'ctypes.c_int32' annotation ->", fromCtypes)
  print("ok: roll8(c_uint8(255)) ->", rolled, "; halff(c_float(3.0)) ->", half, "; truthy(c_bool(True)) ->", truth)
  print("ok: string annotation 'i32' ->", viaStr)
  print("ok: c_char_p -> CString ->", cLength, "; c_void_p() -> NULL ->", null)

# ======================================================================================================================

# Вывод типа результата из аннотации цели присваивания: голый `.result()`.
#
# Аннотация цели вычисляется в объект и читается тем же словарём токенов
# (`executing` находит узел присваивания в кадре вызывающего — в том числе
# в многострочной цепочке). Нет аннотации — void, как раньше; `int`/`float`
# без ширины — строгий отказ; нечитаемая аннотация — громкая ошибка.
def typedInference() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(TypedDir)
    libtyped: chillffi.Library = scope.load(platformExt("libtyped"))

    # Аннотация = класс нашего типа: тот же токен, что `arg::<i32>()`.
    inferred: chillffi.I32 = libtyped.neg32.arg(chillffi.I32(7)).result()

    # Аннотация = класс ctypes и строковый токен — один и тот же словарь.
    viaCtypes: ctypes.c_int32 = libtyped.neg32.arg(chillffi.I32(7)).result()
    viaStr: "i32" = libtyped.neg32.arg(chillffi.I32(7)).result()

    # Многострочная цепочка — узел присваивания находит `executing` по байткоду.
    chained: chillffi.I32 = (
      libtyped
      .neg32
      .arg(chillffi.I32(7))
      .result()
    )

    # Аннотация в функции — тоже работает (кадр вызывающего — этот кадр).
    def inFunction() -> int:
      value: chillffi.I32 = libtyped.neg32.arg(chillffi.I32(7)).result()
      return value

    inFunctionValue: int = inFunction()

    # Нет аннотации — void: и без присваивания, и в присваивании без типа.
    plainVoid = libtyped.neg32.arg(chillffi.I32(7)).result()
    _ = libtyped.neg32.arg(chillffi.I32(7)).result()

    # `int`/`float` без ширины — строгий отказ: не задают чтение регистра C ABI.
    widthError: str | None = None
    try:
      wrong: int = libtyped.neg32.arg(chillffi.I32(7)).result()
    except (ValueError, RuntimeError) as error:
      widthError = str(error)

    # Нечитаемая аннотация — громкая ошибка: тихий void спрятал бы опечатку.
    typoError: str | None = None
    try:
      typoed: chillffi.NotThere = libtyped.neg32.arg(chillffi.I32(7)).result()
    except RuntimeError as error:
      typoError = str(error)

    # Форма аннотации — белый список (имя, цепочка атрибутов, строковый
    # литерал): произвольное выражение отклоняется по форме узла AST ДО
    # всякого исполнения — вызов в аннотации не запускается вовсе.
    callError: str | None = None
    sideEffect: list = []

    def annotatedCall():
      sideEffect.append(1)
      return chillffi.I32

    try:
      called: annotatedCall() = libtyped.neg32.arg(chillffi.I32(7)).result()
    except (ValueError, RuntimeError) as error:
      callError = str(error)

    # Посторонний корень цепочки (`foreign.I32`) — отказ ДО всякого getattr:
    # property на чужом объекте не исполняется, флаг не поднимается.
    class Foreign:
      def __init__(self) -> None:
        self.touched: list = []

      @property
      def I32(self):
        self.touched.append(1)
        return chillffi.I32

    foreign = Foreign()
    foreignError: str | None = None
    try:
      sneaky: foreign.I32 = libtyped.neg32.arg(chillffi.I32(7)).result()
    except (ValueError, RuntimeError) as error:
      foreignError = str(error)

    # Самозванка: класс с тем же именем `I32` не проходит — набор типов
    # сверяется по идентичности, не по `__name__`.
    class I32: pass

    fakeError: str | None = None
    try:
      fake: I32 = libtyped.neg32.arg(chillffi.I32(7)).result()
    except (ValueError, RuntimeError) as error:
      fakeError = str(error)

    # Подкласс ctypes-типа не идентичен классу — набор типов точный.
    class MyInt(ctypes.c_int32): pass

    subclassError: str | None = None
    try:
      subclassed: MyInt = libtyped.neg32.arg(chillffi.I32(7)).result()
    except (ValueError, RuntimeError) as error:
      subclassError = str(error)

    # Литеральная строка с dotted-путём — тот же строгий резолв.
    viaDottedStr: "chillffi.I32" = libtyped.neg32.arg(chillffi.I32(7)).result()

    # Вызов внутри чужого выражения — не цель аннотации: аннотация описывает
    # `identity(...)`, внутренний `.result()` остаётся честным void.
    def identity(value): return value

    wrapped: chillffi.I32 = identity(
      libtyped.neg32.arg(chillffi.I32(7)).result()
    )

    # comprehension — то же: вызов внутри значения присваивания не цель.
    results: list = [
      libtyped.neg32.arg(chillffi.I32(7)).result()
      for _ in range(2)
    ]

    # Фолбэк без `executing` — та же привязка, по спану инструкции (PEP 657):
    # простое присваивание читается, вложенный вызов остаётся void.
    savedExecuting = sys.modules.get("executing")
    sys.modules["executing"] = None
    try:
      fallbacked: chillffi.I32 = libtyped.neg32.arg(chillffi.I32(7)).result()
      fallbackWrapped: chillffi.I32 = identity(
        libtyped.neg32.arg(chillffi.I32(7)).result()
      )
    finally:
      if savedExecuting is None:
        sys.modules.pop("executing", None)
      else:
        sys.modules["executing"] = savedExecuting

  assert inferred == -7, f"inferred chillffi.I32 != -7 ({inferred})"
  assert viaCtypes == -7 and viaStr == -7, \
    f"inference dictionaries diverged: {viaCtypes} / {viaStr}"
  assert chained == -7, f"multi-line chain inference != -7 ({chained})"
  assert inFunctionValue == -7, "in-function inference != -7"
  assert plainVoid is None, f"unannotated assign must stay void, got {plainVoid!r}"
  assert widthError and "no width" in widthError, f"int annotation not rejected: {widthError!a}"
  assert typoError and "failed to evaluate" in typoError, f"typoed annotation not loud: {typoError!a}"
  assert callError and "unsupported annotation form" in callError, f"call annotation not rejected: {callError!a}"
  assert sideEffect == [], f"annotation expression must not run: {sideEffect!r}"
  assert foreignError and "not the chillffi or ctypes module" in foreignError, \
    f"foreign root not rejected: {foreignError!a}"
  assert foreign.touched == [], f"foreign object must not be touched: {foreign.touched!r}"
  assert fakeError and "Exact classes only" in fakeError, \
    f"same-named class not rejected: {fakeError!a}"
  assert subclassError and "Exact classes only" in subclassError, \
    f"ctypes subclass not rejected: {subclassError!a}"
  assert viaDottedStr == -7, f"dotted string annotation != -7 ({viaDottedStr})"
  assert wrapped is None, f"nested call must stay void, got {wrapped!r}"
  assert results == [None, None], f"comprehension calls must stay void: {results!r}"
  assert fallbacked == -7, f"fallback inference != -7 ({fallbacked})"
  assert fallbackWrapped is None, f"fallback nested call must stay void, got {fallbackWrapped!r}"
  print("ok: neg32.arg(I32(7)).result() via 'chillffi.I32' annotation ->", inferred)
  print("ok: annotations ctypes.c_int32 / \"i32\" ->", viaCtypes, viaStr)
  print("ok: multi-line chain ->", chained, "; in-function ->", inFunctionValue)
  print("ok: unannotated assign stays void ->", plainVoid)
  print("ok: 'int' annotation rejected ->", widthError)
  print("ok: typoed annotation is loud ->", typoError)
  print("ok: call annotation rejected without running ->", callError)
  print("ok: foreign root rejected without touching ->", foreignError)
  print("ok: same-named class and ctypes subclass rejected by identity ->", subclassError)
  print("ok: dotted string 'chillffi.I32' ->", viaDottedStr)
  print("ok: nested call and comprehension stay void ->", wrapped, results)
  print("ok: fallback (no executing) by instruction span ->", fallbacked, "; nested stays void ->", fallbackWrapped)

# ======================================================================================================================

# Границы: свои типы проверяют диапазон; ctypes-адреса хоста отклоняются.
#
# `I8(300)` — ошибка диапазона; `c_void_p`(адрес хоста) — ошибка изоляции;
# у финализатора нет аргументов — старая запись `.result(...)` больше не проходит.
def boundaries() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(TypedDir)
    libtyped: chillffi.Library = scope.load(platformExt("libtyped"))

    rangeError: str | None = None
    try:
      libtyped.roll8.arg(chillffi.I8(300)).result()
    except (ValueError, RuntimeError) as error:
      rangeError = str(error)

    hostPointerError: str | None = None
    try:
      libtyped.isNull.arg(ctypes.c_void_p(ctypes.addressof(ctypes.c_int(1)))).result()
    except (ValueError, RuntimeError) as error:
      hostPointerError = str(error)

    byrefError: str | None = None
    try:
      libtyped.isNull.arg(ctypes.byref(ctypes.c_int(1))).result()
    except (ValueError, RuntimeError) as error:
      byrefError = str(error)

    # Строковые типы не читаются как результат: аннотация `chillffi.CString` — отказ.
    unknownRet: str | None = None
    try:
      asString: chillffi.CString = libtyped.neg32.arg(chillffi.I32(7)).result()
    except (ValueError, RuntimeError) as error:
      unknownRet = str(error)

    # Форма структуры в аннотации — не скаляр: её читает `.resultStruct([...])`.
    # Вызов-конструктор (`chillffi.Structure([...])`) в аннотации вне белого
    # списка форм и отклоняется по форме узла (см. typedInference); инстанс
    # доходит до проверок читателя через алиас-имя (Name-форма).
    structureLayout: chillffi.Structure = chillffi.Structure([chillffi.I32, chillffi.I32])
    structResultError: str | None = None
    try:
      asStruct: structureLayout = libtyped.neg32.arg(chillffi.I32(7)).result()
    except (ValueError, RuntimeError) as error:
      structResultError = str(error)

    # Старая запись с типом в скобках больше не существует: у финализатора
    # нет аргументов — это TypeError на уровне сигнатуры.
    argFormError: str | None = None
    try:
      oldForm: chillffi.I32 = libtyped.neg32.arg(chillffi.I32(7)).result(chillffi.I32)
    except TypeError as error:
      argFormError = str(error)

  assert rangeError and "out of range" in rangeError, f"I8(300) did not raise a range error: {rangeError}"
  assert hostPointerError and "invalid in the clone" in hostPointerError, f"c_void_p(host) not rejected: {hostPointerError!a}"
  assert byrefError and "byref" in byrefError, f"byref not rejected: {byrefError!a}"
  assert unknownRet and "not readable as a result" in unknownRet, f"CString annotation not rejected: {unknownRet!a}"
  assert structResultError and "resultStruct" in structResultError, f"Structure annotation not rejected: {structResultError!a}"
  assert argFormError, f".result(chillffi.I32) argument form must raise TypeError: {argFormError!a}"
  print("ok: I8(300) ->", rangeError)
  print("ok: c_void_p(host address) rejected")
  print("ok: byref(c_int) rejected")
  print("ok: 'chillffi.CString' annotation rejected ->", unknownRet)
  print("ok: 'chillffi.Structure([...])' annotation ->", structResultError)
  print("ok: .result(chillffi.I32) argument form ->", argFormError)

# ======================================================================================================================

# Формы раскладки — те же имена, что и типы аргументов, без пути через зеркало:
# скаляры — классы (`chillffi.I32`, `chillffi.Pointer`), вложенное —
# `chillffi.Structure([...])`. Работают во всех точках входа движка структур:
# `allocStruct` / `writeDynamicStruct` / `readDynamicStruct` / `.resultStruct`.
def structShapes() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(TypedDir)
    libtyped: chillffi.Library = scope.load(platformExt("libtyped"))

    # Форма раскладки: вложенная структура + скаляр.
    shape: list = [chillffi.Structure([chillffi.I32, chillffi.I32]), chillffi.F32]
    mem: chillffi.Memory = scope.allocStruct(shape)

    scope.writeDynamicStruct(
      mem.address(), shape,
      [chillffi.StructValue([chillffi.I32(1), chillffi.I32(2)]), chillffi.F32(2.5)]
    )
    fields: chillffi.StructValue = scope.readDynamicStruct(mem.address(), shape)
    inner: chillffi.StructValue = fields.getStruct(0)

    # Форма результата по значению — те же имена.
    out: chillffi.StructValue = libtyped.neg32.arg(chillffi.I32(7)).resultStruct([chillffi.I32])

  assert inner.get(0) == 1 and inner.get(1) == 2, f"nested struct fields: {inner!r}"
  assert fields.get(1) == 2.5, f"scalar field: {fields!r}"
  assert out.get(0) == -7, f"resultStruct single field != -7 ({out!r})"
  print("ok: allocStruct/write/read with [chillffi.Structure([I32, I32]), chillffi.F32]")
  print("ok: resultStruct([chillffi.I32]) ->", out.get(0))

# ======================================================================================================================

# Опечатки в типе и загрузка модуля.
#
# Типы есть, `repr`-ы осмысленные, зеркало `Type` больше не существует,
# строковая аннотация ловит незнакомый токен.
def moduleSurface() -> None:
  assert chillffi.I32(-7).value == -7 and int(chillffi.U8(255)) == 255
  assert chillffi.F32(2.5).value == 2.5 and chillffi.Bool(True).value is True
  assert repr(chillffi.I32(-7)) == "chillffi.I32(-7)", repr(chillffi.I32(-7))
  assert "chillffi.Pointer(0x" in repr(chillffi.Pointer(16)), repr(chillffi.Pointer(16))
  assert chillffi.CString("hi").value == b"hi" and chillffi.RawString(b"a\x00b").value == b"a\x00b"

  # Форма — тоже верхний уровень: repr и сравнение.
  assert repr(chillffi.Structure([chillffi.I32, chillffi.Pointer])) == \
    "chillffi.Structure([chillffi.I32, chillffi.Pointer])", repr(chillffi.Structure([chillffi.I32, chillffi.Pointer]))
  assert chillffi.Structure([chillffi.I32]) == chillffi.Structure([chillffi.I32])
  assert chillffi.Structure([chillffi.I32]) != chillffi.Structure([chillffi.I64])

  # Зеркала `Type` больше нет: один путь — `chillffi.I32` / `chillffi.Structure`.
  assert not hasattr(chillffi, "Type"), "chillffi.Type must not exist"

  unknownToken: str | None = None
  with chillffi.Scope() as scope:
    scope.addSearchPath(TypedDir)
    libtyped: chillffi.Library = scope.load(platformExt("libtyped"))
    try:
      typoed: "i3" = libtyped.neg32.arg(chillffi.I32(7)).result()
    except (ValueError, RuntimeError) as error:
      unknownToken = str(error)

  assert unknownToken and "unknown result type" in unknownToken, f"'i3' annotation not rejected: {unknownToken}"
  print("ok: .value/__int__/__repr__/__float__ of the types work")
  print("ok: repr(chillffi.Structure([...])) and __eq__ work; no chillffi.Type")
  print("ok: 'i3' string annotation ->", unknownToken)

# ======================================================================================================================

def main() -> None:
  typedWidths()
  typedFloatBool()
  typedStrings()
  typedPointers()
  ctypesInterop()
  typedInference()
  boundaries()
  structShapes()
  moduleSurface()

if __name__ == "__main__":
  main()

# ======================================================================================================================
