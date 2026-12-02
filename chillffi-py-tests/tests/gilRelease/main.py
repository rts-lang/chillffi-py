"""
`gilRelease` — закрытие `Scope` и освобождение `Memory` не держат GIL, пока клон занят.

Клон выполняет один вызов за раз. Если один поток занял клон долгим C-вызовом, а другой
закрывает `Scope` (`with`, `close()`) или освобождает `Memory` (`del`), второй ждёт ответа клона.
Ждать нужно с отпущенным GIL (`py.detach`): иначе все потоки Python стоят, пока клон не освободится.

Проверка: фоновый поток «тикает» каждую миллисекунду и записывает самую долгую паузу между
тиками; пока клон занят 400 мс, пауза при закрытии не должна приближаться к этим 400 мс.

C-помощник собирает `tests/suite.rs` -> `tests/gilRelease/libgilRelease.so`
"""
# ======================================================================================================================

import os
import sys
import threading
import time
from typing import Callable

GilReleaseDir: str = os.path.dirname(os.path.abspath(__file__))
# `platformData` общий с примерами и лежит в крейте примеров — копии здесь нет.
sys.path.insert(0, os.path.join(GilReleaseDir, "..", "..", "..", "chillffi-py-examples", "examples", "platform"))

import chillffi # noqa: E402
from platformData import platformExt # noqa: E402

# ======================================================================================================================

# Сколько клон занят долгим вызовом.
BusyMillis: int = 400

# Допустимая пауза других потоков при закрытии. Заметно меньше `BusyMillis`:
# с удержанным GIL пауза равна оставшемуся времени вызова (около 350 мс).
MaxPauseSeconds: float = 0.15

# ======================================================================================================================

# Занимает клон долгим вызовом в фоновом потоке, вызывает `release(scope, holder)`
# и возвращает самую долгую паузу «тикающего» потока за это время.
def measurePause(release: Callable[[chillffi.Scope, list], None]) -> float:
  scope: chillffi.Scope = chillffi.Scope()
  scope.addSearchPath(GilReleaseDir)
  lib: chillffi.Library = scope.load(platformExt("libgilRelease"))

  holder: list = [scope.alloc(64)]
  state: dict = {"stop": False, "maxGap": 0.0}
  failures: list[str] = []

  def ticker() -> None:
    last: float = time.perf_counter()
    while not state["stop"]:
      time.sleep(0.001)
      now: float = time.perf_counter()
      state["maxGap"] = max(state["maxGap"], now - last)
      last = now

  def busy() -> None:
    try:
      lib.sleepMillis.arg(chillffi.U32(BusyMillis)).result()
    except Exception as error:
      failures.append(repr(error))

  tickThread: threading.Thread = threading.Thread(target=ticker)
  busyThread: threading.Thread = threading.Thread(target=busy)
  tickThread.start()
  busyThread.start()
  time.sleep(0.05) # Дать вызову дойти до клона: дальше клон занят.

  release(scope, holder)

  state["stop"] = True
  tickThread.join()
  busyThread.join()
  scope.close()

  assert not failures, f"the call in the clone failed: {failures}"
  return state["maxGap"]

def assertShortPause(name: str, pause: float) -> None:
  assert pause < MaxPauseSeconds, (
    f"{name}: other Python threads were stalled for {pause * 1000:.0f} ms "
    f"(limit {MaxPauseSeconds * 1000:.0f} ms) — GIL is held while waiting for the busy clone"
  )
  print(f"ok: {name} -> max pause of other threads {pause * 1000:.0f} ms")

# ======================================================================================================================

# `del Memory`: `Drop` просит клон освободить память и ждёт ответа.
def dropMemory() -> None:
  pause: float = measurePause(lambda scope, holder: holder.clear())
  assertShortPause("del Memory", pause)

# `Scope.close()`: дроп клона ждёт поток-владельца, а он занят вызовом.
def closeScope() -> None:
  pause: float = measurePause(lambda scope, holder: scope.close())
  assertShortPause("Scope.close()", pause)

# Выход из `with`: тот же путь, что у `close()`, но через `__exit__`.
def exitScope() -> None:
  pause: float = measurePause(lambda scope, holder: scope.__exit__(None, None, None))
  assertShortPause("Scope.__exit__", pause)

# ======================================================================================================================

def main() -> None:
  dropMemory()
  closeScope()
  exitScope()

if __name__ == "__main__":
  main()

# ======================================================================================================================
