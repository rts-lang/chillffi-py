"""
Здесь примеры типизированного доступа к буферу.

Методы `.readStruct()` / `.writeStruct()` на `Memory`.

Тип задаёт подкласс `ctypes.Structure` (`_fields_` — декларация C-раскладки;
раскладку считает `ctypes` по правилам C ABI, `from_buffer_copy` переинтерпретирует байты).
"""
# ======================================================================================================================

import ctypes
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
)

# Разбор `timespec: { time_t tv_sec; long tv_nsec; }`: раскладку декларирует
# `ctypes` (`c_long` = `64` бита на `unix LP64`).
#
# `_fields_` фиксируется при определении класса — формы задаются условно,
# по платформам.
#
if FileTimeUnixEpoch is None:
  class Clock(ctypes.Structure):
    _fields_ = [("secs", ctypes.c_int64), ("nanos", ctypes.c_long)]

    def split(self) -> tuple[int, int]:
      return (self.secs, self.nanos)
else:
  # Windows: `FILETIME` — один `u64` тиков по 100нс от `1601-01-01`.
  class Clock(ctypes.Structure):
    _fields_ = [("ticks", ctypes.c_uint64)]

    def split(self) -> tuple[int, int]:
      sinceEpoch: int = max(0, self.ticks - FileTimeUnixEpoch)
      return (sinceEpoch // 10_000_000, (sinceEpoch % 10_000_000) * 100)

# Обычный 16-байтный `POD`, не привязанный к раскладке ОС.
class Sample(ctypes.Structure):
  _fields_ = [("a", ctypes.c_int64), ("b", ctypes.c_int64)]

# ======================================================================================================================

# Ручной разбор: слайсы и `from_ne_bytes`.
def manualByteParsing() -> None:
  with chillffi.Scope() as scope:
    clockLibrary: chillffi.Library = scope.load(TimeLibPath)
    memory: chillffi.Memory = scope.alloc(ctypes.sizeof(Clock))

    if FileTimeUnixEpoch is None:
      # Unix: `clock_gettime(CLOCK_REALTIME, struct timespec *)`.
      getattr(clockLibrary, TimeSymbolName).arg(ClockRealtime).arg(memory).result()
    else:
      # Windows: `GetSystemTimeAsFileTime(FILETIME*)` — один указатель.
      getattr(clockLibrary, TimeSymbolName).arg(memory).result()

    bytesOut: bytes = memory.read()
    clock: Clock = Clock.from_buffer_copy(bytesOut)
    secs, nanos = clock.split()

  print(f"manual:  realtime = {secs}.{nanos:09}")

# ======================================================================================================================

# То же самое через `.readStruct()` — без ручного разбора байт.
#
# `memory.readStruct(Clock)`: читаются только байты, которые нужны типу
# (`ctypes.sizeof(Clock)`), размер блока проверяется.
#
def readStructRemovesManualParsing() -> None:
  with chillffi.Scope() as scope:
    clockLibrary: chillffi.Library = scope.load(TimeLibPath)
    memory: chillffi.Memory = scope.alloc(ctypes.sizeof(Clock))

    if FileTimeUnixEpoch is None:
      getattr(clockLibrary, TimeSymbolName).arg(ClockRealtime).arg(memory).result()
    else:
      getattr(clockLibrary, TimeSymbolName).arg(memory).result()

    clock: Clock = memory.readStruct(Clock)
    secs, nanos = clock.split()

  print(f"typed:   realtime = {secs}.{nanos:09}")

# ======================================================================================================================

# `.writeStruct()` ⟶ `.readStruct()` roundtrip.
def writeThenReadStructRoundtrip() -> None:
  with chillffi.Scope() as scope:
    memory: chillffi.Memory = scope.alloc(ctypes.sizeof(Sample))

    original: Sample = Sample(a=1_700_000_000, b=123_456_789)
    memory.writeStruct(original)

    readBack: Sample = memory.readStruct(Sample)

  assert (original.a, original.b) == (readBack.a, readBack.b), \
    f"roundtrip mismatch: {(original.a, original.b)} != {(readBack.a, readBack.b)}"
  print("ok: `.writeStruct()`/`.readStruct()` roundtrip ->", (readBack.a, readBack.b))

# ======================================================================================================================

# Недостаточно большой буфер — ошибка с текстом ядра.
#
# `readStructBufferTooSmall`: буфер меньше размера типа
# отказывается читать — проверка на стороне обвязки.
#
def readStructBufferTooSmall() -> None:
  refused: str | None = None
  with chillffi.Scope() as scope:
    memory: chillffi.Memory = scope.alloc(8) # Sample требует `16`.
    try:
      memory.readStruct(Sample)
    except RuntimeError as error:
      refused = str(error)

  assert refused and "`.readStruct()`: buffer is" in refused, f"small buffer not rejected: {refused}."
  print("ok: `.readStruct()` into a small buffer ->", refused[:80])

# ======================================================================================================================

def main() -> None:
  manualByteParsing()
  readStructRemovesManualParsing()
  writeThenReadStructRoundtrip()
  readStructBufferTooSmall()

if __name__ == "__main__":
  main()

# ======================================================================================================================
