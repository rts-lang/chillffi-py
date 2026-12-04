"""
gilRelease — пока клон занят долгим вызовом, GIL отпущен: другие потоки Python не встают.

Скоуп привязан к потоку, поэтому долгий вызов делает сам хозяин скоупа, а фоновый
поток `тикает` каждую миллисекунду и записывает самую долгую паузу между тиками.
Если вызов держит GIL (нет `py.detach`), пауза равна времени вызова.

C-помощник собирает `tests/suite.rs` -> `tests/gilRelease/libgilRelease.so`

Запуск: cargo test gilRelease
"""
# ======================================================================================================================

import os
import sys
import threading
import time

GilReleaseDir: str = os.path.dirname(os.path.abspath(__file__))
# `platformData` общий с примерами и лежит в крейте примеров — копии здесь нет.
sys.path.insert(0, os.path.join(GilReleaseDir, "..", "..", "..", "chillffi-py-examples", "examples", "platform"))

import chillffi # noqa: E402
from platformData import platformExt # noqa: E402

# ======================================================================================================================

# Сколько клон занят долгим вызовом.
BusyMillis: int = 400

# Допустимая пауза других потоков. Заметно меньше `BusyMillis`:
# с удержанным GIL пауза равна времени вызова (около 400 мс).
MaxPauseSeconds: float = 0.15

# ======================================================================================================================

# Долгий вызов в клоне на потоке скоупа; возвращает самую долгую паузу `тикающего` потока.
def measurePause() -> float:
  state: dict = {"stop": False, "maxGap": 0.0}

  def ticker() -> None:
    last: float = time.perf_counter()
    while not state["stop"]:
      time.sleep(0.001)
      now: float = time.perf_counter()
      state["maxGap"] = max(state["maxGap"], now - last)
      last = now

  with chillffi.Scope() as scope:
    scope.addSearchPath(GilReleaseDir)
    lib: chillffi.Library = scope.load(platformExt("libgilRelease"))
    lib.sleepMillis.arg(chillffi.U32(1)).result() # Клон создан до замера.

    tickThread: threading.Thread = threading.Thread(target=ticker)
    tickThread.start()
    time.sleep(0.05)
    lib.sleepMillis.arg(chillffi.U32(BusyMillis)).result()
    state["stop"] = True
    tickThread.join()

  return state["maxGap"]

# ======================================================================================================================

# todo desc
def longCallReleasesGil() -> None:
  pause: float = measurePause()
  assert pause < MaxPauseSeconds, (
    f"other Python threads were stalled for {pause * 1000:.0f} ms "
    f"(limit {MaxPauseSeconds * 1000:.0f} ms) — GIL is held during the call in the clone"
  )
  print(f"ok: long call -> max pause of other threads {pause * 1000:.0f} ms")

# ======================================================================================================================

def main() -> None:
  longCallReleasesGil()

if __name__ == "__main__":
  main()

# ======================================================================================================================
