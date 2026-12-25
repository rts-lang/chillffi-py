"""
Здесь тесты отпускания `GIL` во время долгого вызова.

Пока `Zygote clone` занят долгим вызовом, `GIL` отпущен: другие потоки Python не встают.

`scope` привязан к потоку, поэтому долгий вызов делает сам хозяин скоупа, а фоновый
поток `тикает` каждую миллисекунду и записывает самую долгую паузу между тиками.
Если вызов держит `GIL` (нет `py.detach`), пауза равна времени вызова.
"""
# ======================================================================================================================

import os
import sys
import threading
import time

GilReleaseDirectory: str = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(GilReleaseDirectory, "..", "..", "..", "chillffi-py-suite", "examples", "platform"))

import chillffi # noqa: E402
from platformData import platformExt # noqa: E402

# ======================================================================================================================

# Сколько `Zygote clone` занят долгим вызовом.
BusyMilliseconds: int = 400

# Допустимая пауза других потоков. Заметно меньше `BusyMilliseconds`:
# с удержанным `GIL` пауза равна времени вызова (около 400 мс).
MaxPauseSeconds: float = 0.15

# ======================================================================================================================

# Долгий вызов в `Zygote clone` на потоке скоупа.
# 
# Возвращает самую долгую паузу `тикающего` потока.
#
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
    scope.addSearchPath(GilReleaseDirectory)
    library: chillffi.Library = scope.load(platformExt("libgilRelease"))
    library.sleepMillis.arg(chillffi.U32(1)).result() # `Zygote clone` создан до замера.

    tickThread: threading.Thread = threading.Thread(target=ticker)
    tickThread.start()
    time.sleep(0.05)
    library.sleepMillis.arg(chillffi.U32(BusyMilliseconds)).result()
    state["stop"] = True
    tickThread.join()

  return state["maxGap"]

# ======================================================================================================================

# Сравнивает самую долгую паузу `тикающего` потока `measurePause()` с лимитом `MaxPauseSeconds`.
def longCallReleasesGil() -> None:
  pause: float = measurePause()
  assert pause < MaxPauseSeconds, (
    f"other Python threads were stalled for {pause * 1000:.0f} ms "
    f"(limit {MaxPauseSeconds * 1000:.0f} ms) — `GIL` is held during the call in the `Zygote clone`."
  )
  print(f"ok: long call -> max pause of other threads {pause * 1000:.0f} ms")

# ======================================================================================================================

def main() -> None:
  longCallReleasesGil()

if __name__ == "__main__":
  main()

# ======================================================================================================================
