"""
Здесь примеры `callback`.

Python тело бит-копией переправить нельзя (`PyObject` живёт в куче хоста), поэтому оно
едет `маршаленным` кодом + `pickled`-окружением и исполняется тем же интерпретатором,
что поднял `Main zygote`: это `python -I -c "...ctypes.CDLL(этот .so).chillffiRunZygote(...)"`,
`ctypes` отпустил `GIL` на время `chillffiRunZygote`, и трэмполин возвращает его `PyGILState_Ensure`-ом.

Всё остальное — механика `chillffi`: `scope.callback(...)` строит `Sendable`
со статическим декодером этого `.so` (у хоста и `Zygote clone` один файл),
`Zygote clone` декодирует его при `RegisterCallback` и оборачивает в `libffi-closure`.
C-код (`qsort`) зовёт code `pointer`, тело исполняется в `Zygote clone` — там же,
где данные, поэтому указатели в аргументах валидны и разыменовываются честно (`ctypes`).

Семантика захватов:

- Default-args (`pickle`) и picklable глобальные имена уровня модуля
  (снимок `co_names` ∩ `__globals__` при регистрации);
  
- `Free`-переменные (замыкания с ячейками) — не поддержаны;

- Снимок фиксируется при регистрации: изменение глобала на хосте после
  регистрации тело не видит;
  
- Тело не должно звать `chillffi` — оно выполняется внутри C-вызова;

- Исключение Python ⟶ `traceback` в `stderr` `Zygote clone` ⟶ `RuntimeError` на хосте.
"""
# ======================================================================================================================

import os
import struct
import sys

TestDirectory: str = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(TestDirectory, "platform"))

import chillffi # noqa: E402
from platformData import LibcPath # noqa: E402

Data: bytes = struct.pack("5i", 3, 1, 4, 1, 5)

# ======================================================================================================================

# Компаратор без захватов.
def noCaptures() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)
    buffer: chillffi.Memory = scope.alloc(20) # `AllocatedMemory`: данные в `Zygote clone`.

    buffer.write(Data)

    def comparator(a: int, b: int) -> int:
      import ctypes
      aValue: int = ctypes.cast(a, ctypes.POINTER(ctypes.c_int)).contents.value
      bValue: int = ctypes.cast(b, ctypes.POINTER(ctypes.c_int)).contents.value
      return (aValue > bValue) - (aValue < bValue)

    comparatorCallback: chillffi.Callback = scope.callback("i32(pointer,pointer)", comparator)

    libc.qsort.arg(buffer).arg(5).arg(4).arg(comparatorCallback).result()

    sortedData: tuple[int, ...] = struct.unpack("5i", buffer.read())

  assert sortedData == (1, 1, 3, 4, 5)
  print("ok: no-capture comparator ->", sortedData)

# ======================================================================================================================

Bias: int = 3 # Сдвигает каждое значение перед сравнением.
Descending: bool = True # Переворачивает порядок.

def flip() -> None:
  global Descending
  Descending = False

# Захваты `picklable` глобальных имён.
def multipleCapturedVariables() -> None:
  global Descending
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)
    buffer: chillffi.Memory = scope.alloc(20)

    buffer.write(Data)

    def comparator(a: int, b: int) -> int:
      import ctypes
      aValue: int = ctypes.cast(a, ctypes.POINTER(ctypes.c_int)).contents.value
      bValue: int = ctypes.cast(b, ctypes.POINTER(ctypes.c_int)).contents.value
      aValue += Bias
      bValue += Bias
      if Descending:
        return (bValue > aValue) - (bValue < aValue)
      return (aValue > bValue) - (aValue < bValue)

    registeredAt: bool = Descending  # состояние окружения на момент регистрации.
    comparatorCallback: chillffi.Callback = scope.callback("i32(pointer,pointer)", comparator)

    libc.qsort.arg(buffer).arg(5).arg(4).arg(comparatorCallback).result()
    sortedData: tuple[int, ...] = struct.unpack("5i", buffer.read())

    # Copy-семантика: флип на хосте после регистрации тело не видит —
    # повторный прогон с тем же хэндлом сортирует по старому снимку.
    flip()
    buffer.write(Data)
    libc.qsort.arg(buffer).arg(5).arg(4).arg(comparatorCallback).result()
    frozen: tuple[int, ...] = struct.unpack("5i", buffer.read())

    # Перерегистрация снимает окружение заново.
    buffer.write(Data)
    reRegisteredCallback: chillffi.Callback = scope.callback("i32(pointer,pointer)", comparator)
    libc.qsort.arg(buffer).arg(5).arg(4).arg(reRegisteredCallback).result()
    refreshed: tuple[int, ...] = struct.unpack("5i", buffer.read())

  assert sortedData == (5, 4, 3, 1, 1), sortedData
  assert frozen == (5, 4, 3, 1, 1), frozen
  assert refreshed == (1, 1, 3, 4, 5), refreshed
  print(f"ok: multi-capture comparator (bias={Bias}, descending={registeredAt}) ->", sortedData)
  print("ok: same handle after host flip ->", frozen, "(Copy snapshot)")
  print("ok: re-registered after flip ->", refreshed)

# ======================================================================================================================

# Исключение в теле не роняет `Zygote clone`: traceback в stderr `Zygote clone`,
# `RuntimeError` на хосте, следующий вызов работает.
def errors() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)
    buffer: chillffi.Memory = scope.alloc(20)

    def boom(a: int, b: int) -> int:
      raise ValueError("boom from the `Zygote clone`")

    bad: chillffi.Callback = scope.callback("i32(pointer,pointer)", boom)
    buffer.write(Data)
    try:
      libc.qsort.arg(buffer).arg(5).arg(4).arg(bad).result()
      raise SystemExit("callback exception did not propagate - bad.")
    except RuntimeError as error:
      print("ok: exception containment ->", str(error)[:60], "...")

    def comparator(a: int, b: int) -> int:
      import ctypes
      aValue: int = ctypes.cast(a, ctypes.POINTER(ctypes.c_int)).contents.value
      bValue: int = ctypes.cast(b, ctypes.POINTER(ctypes.c_int)).contents.value
      return (aValue > bValue) - (aValue < bValue)

    good: chillffi.Callback = scope.callback("i32(pointer,pointer)", comparator)
    buffer.write(Data)
    libc.qsort.arg(buffer).arg(5).arg(4).arg(good).result()
    after: tuple[int, ...] = struct.unpack("5i", buffer.read())

  assert after == (1, 1, 3, 4, 5)
  print("ok: `Zygote clone` alive after callback panic ->", after)

# ======================================================================================================================

def main() -> None:
  noCaptures()
  multipleCapturedVariables()
  errors()

if __name__ == "__main__":
  main()

# ======================================================================================================================
