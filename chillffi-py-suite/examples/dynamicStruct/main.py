"""
Здесь примеры динамических структур.

Динамические структуры: раскладка задаётся в рантайме списком классов
(`chillffi.I32`, `chillffi.Pointer`, ...) и `chillffi.Structure([...])`,
отдельного класса раскладки не требуется.

Размер, смещения и выравнивание считает `Zygote clone` той же `ABI`-математикой `libffi`,
что и вызовы:
- `scope.allocStruct([...])`;
- `scope.readDynamicStruct(address, [...])`;
- `scope.writeDynamicStruct(...)`.

Поля-указатели — `chillffi.Pointer(...)` с адресом `Zygote clone`;
чтение массива по указателю — `scope.readMemory()`.
"""
# ======================================================================================================================

import os
import sys

TestDirectory: str = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(TestDirectory, "platform"))

import chillffi # noqa: E402
from platformData import ( # noqa: E402
  ClockRealtime,
  FileTimeUnixEpoch,
  TimeLibPath,
  TimeSymbolName,
  platformExt,
)

DynamicDirectory: str = os.path.join(TestDirectory, "dynamicStruct")

# ======================================================================================================================

# Чтение out-параметра ОС (структура timespec) по форме, известной в рантайме.
#
# Форма — список классов (`chillffi.I32`, ...); поля возвращаются тем типом, под которым
# их прочитал `Zygote clone` (`fields.get(0)` ⟶ int).
# 
# Без `struct.Struct`: раскладку и смещения считает движок ядра.
def readDynamicStruct() -> None:
  with chillffi.Scope() as scope:
    clockLibrary: chillffi.Library = scope.load(TimeLibPath)
    memory: chillffi.Memory = scope.alloc(16)

    secs: int
    nanos: int

    if FileTimeUnixEpoch is None:
      # Unix: `clock_gettime(CLOCK_REALTIME, struct timespec { i64, i64 })`.
      getattr(clockLibrary, TimeSymbolName).arg(ClockRealtime).arg(memory).result()
      fields: chillffi.StructValue = scope.readDynamicStruct(
        memory.address(), [chillffi.I64, chillffi.I64]
      )
      secs, nanos = fields.get(0), fields.get(1)
    else:
      # Windows: `GetSystemTimeAsFileTime(FILETIME { u64 ticks })`.
      getattr(clockLibrary, TimeSymbolName).arg(memory).result()
      fields: chillffi.StructValue = scope.readDynamicStruct(memory.address(), [chillffi.U64])
      ticks: int = fields.get(0)
      sinceEpoch: int = max(0, ticks - FileTimeUnixEpoch)
      secs = sinceEpoch // 10_000_000
      nanos = (sinceEpoch % 10_000_000) * 100

  print("ok: `.readDynamicStruct()` -> realtime =", f"{secs}.{nanos:09}")

# ======================================================================================================================

# Структура как аргумент вызова.
#
# C: `struct Data { int size; int *values; }; void process(struct Data *data);`
#
# Размер структуры не считается на вызывающем: его отдаёт `Zygote clone`
# (`ABI`-математика, `4` байта `int` + `4` байта выравнивания + `8` байт указателя = `16` на x86_64).
#
# Поле-указатель — `chillffi.Pointer(valuesMemory)` с адресом `Zygote clone`.
def structAsCallParameter() -> None:
  dataShape: list = [chillffi.I32, chillffi.Pointer]
  values: tuple[int, ...] = (10, 20, 30)

  with chillffi.Scope() as scope:
    scope.addSearchPath(DynamicDirectory)
    library: chillffi.Library = scope.load(platformExt("libparameter"))

    valuesMemory: chillffi.Memory = scope.alloc(len(values) * 4)
    valuesMemory.write(b"".join(value.to_bytes(4, sys.byteorder, signed=True) for value in values))

    dataMemory: chillffi.Memory = scope.allocStruct(dataShape)
    scope.writeDynamicStruct(dataMemory.address(), dataShape,
                             [chillffi.I32(len(values)), chillffi.Pointer(valuesMemory)])
    assert dataMemory.length() == 16, f"`allocStruct` returned {dataMemory.length()} bytes (expected 16)"

    library.process.arg(dataMemory).result()

    # `process()` только читал из `data` — владение аллокацией осталось у нас,
    # блоки освобождаются сами при выходе из `with`.
    sumValue: int = library.getSum.result("i32")

  assert sumValue == 60, f"`sum` != 60 ({sumValue})"
  print("ok: dynamic struct as a call parameter -> sum =", sumValue)

# ======================================================================================================================

# Структура как результат вызова.
#
# C: `struct Data { int size; int *values; }; struct Data *process(void);`
#
# Тот же движок читает структуру по указателю, вернувшемуся из C;
# массив значений дочитывается `scope.readMemory()`.
def structAsCallResult() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(DynamicDirectory)
    library: chillffi.Library = scope.load(platformExt("libresult"))

    dataPointer: int = library.process.result("pointer")
    assert dataPointer != 0, "`process()` returned `NULL`."

    dataShape: list = [chillffi.I32, chillffi.Pointer]
    fields: chillffi.StructValue = scope.readDynamicStruct(dataPointer, dataShape)
    size: int = fields.get(0)
    valuesPointer: int = fields.get(1)

    bytesOut: bytes = scope.readMemory(valuesPointer, size * 4)
    values: tuple[int, ...] = tuple(
      int.from_bytes(bytesOut[i:i + 4], sys.byteorder, signed=True) for i in range(0, len(bytesOut), 4)
    )

    # `process()` аллоцировал и структуру, и массив — освобождаем через
    # собственный destroy-API стороны C (`freeData`), потому что только C
    # знает истинную форму аллокации.
    library.freeData.arg(dataPointer).result()

  assert values == (10, 20, 30), f"unexpected values: {values}."
  print("ok: dynamic struct as a call result ->", values)

# ======================================================================================================================

# Вложенная форма.
#
# Движок раскладки сам считает размер с учётом выравнивания (`ffi_get_struct_offsets`).
#
# Вложенность задаётся `chillffi.Structure([...])`.
# 
# Вложенное поле читается `.getStruct()`, скаляры внутри него — обычным `.get()`.
#
def nestedStructShapeIsSized() -> None:
  shape: list = [
    chillffi.Structure([chillffi.U64, chillffi.U8, chillffi.F64]),
    chillffi.I8,
    chillffi.I64,
  ]
  inner: chillffi.StructValue = chillffi.StructValue([
    chillffi.U64(7),
    chillffi.U8(3),
    chillffi.F64(1.5),
  ])

  with chillffi.Scope() as scope:
    memory: chillffi.Memory = scope.allocStruct(shape)
    size: int = memory.length()
    scope.writeDynamicStruct(memory.address(), shape, [inner, chillffi.I8(-2), chillffi.I64(99)])
    fields: chillffi.StructValue = scope.readDynamicStruct(memory.address(), shape)
    nested: chillffi.StructValue = fields.getStruct(0)
    first: int = nested.get(0)
    second: int = nested.get(1)
    third: float = nested.get(2)
    tail: int = fields.get(1)
    last: int = fields.get(2)

  assert size > 0, f"`allocStruct` returned size {size}"
  assert (first, second, tail, last) == (7, 3, -2, 99), f"nested fields = {(first, second, tail, last)}"
  assert abs(third - 1.5) < 1e-12, f"nested `f64` = {third}"
  print(f"ok: nested `chillffi.Structure` -> {size} bytes, `getStruct` ->", (first, second, third), tail, last)

# ======================================================================================================================

def main() -> None:
  readDynamicStruct()
  structAsCallParameter()
  structAsCallResult()
  nestedStructShapeIsSized()

if __name__ == "__main__":
  main()

# ======================================================================================================================
