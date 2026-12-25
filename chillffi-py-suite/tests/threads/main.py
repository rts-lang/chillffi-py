"""
Здесь тесты привязки `scope` к потоку.

`Zygote clone` создаётся на потоке первой операции `скоупа` и живёт в стеке `Zygote clone` этого потока.
Звать скоуп можно только с этого потока (и только пока он самый внутренний из открытых
на нём), иначе `RuntimeError`. Параллельно работают разные скоупы на разных потоках:
каждый поток открывает свой `Scope`. `await` внутри `with` на одном потоке (asyncio) — ок.
"""
# ======================================================================================================================

import asyncio
import os
import sys
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier

ThreadsDirectory: str = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(ThreadsDirectory, "..", "..", "..", "chillffi-py-suite", "examples", "platform"))

import chillffi # noqa: E402
from platformData import GetPidSymbolName, LibcPath, LibmPath # noqa: E402

# ======================================================================================================================

# Скоуп привязан к потоку: с чужого потока вызов и `.close()` — ошибка,
# а не вызов в чужой `Zygote clone`.
# 
# Хозяин при этом продолжает работать, `Zygote clone` цел.
#
def foreignThreadIsRejected() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)
    mainPid: int = getattr(libc, GetPidSymbolName).result("i32")

    def call() -> None:
      getattr(libc, GetPidSymbolName).result("i32")

    def close() -> None:
      scope.close()

    with ThreadPoolExecutor(1) as pool:
      for action in (call, close):
        try:
          pool.submit(action).result()
        except RuntimeError as error:
          assert "belongs to another thread" in str(error), error
        else:
          raise AssertionError(f"{action.__name__} from another thread must fail.")

    assert getattr(libc, GetPidSymbolName).result("i32") == mainPid
  assert mainPid != os.getpid(), "`Zygote clone` pid must differ from host."
  print("ok: foreign thread is rejected, owner still works, pid =", mainPid)

# Много задач на пуле потоков: у каждой свой короткий `with Scope()` целиком на одном потоке.
def ownScopePerTask() -> None:
  def task(value: float) -> float:
    with chillffi.Scope() as scope:
      return scope.load(LibmPath).sqrt.arg(value).result("f64")

  with ThreadPoolExecutor(4) as pool:
    results = [future.result() for future in [pool.submit(task, 4.0) for _ in range(8)]]

  for result in results:
    assert abs(result - 2.0) < 1e-12, f"`sqrt(4.0)` != 2.0 ({result})"
  print("ok: 8 tasks / 4 threads, own scope per task")

# `asyncio.to_thread`: скоуп открывается и закрывается внутри функции, уведённой в пул.
def asyncioToThread() -> None:
  def call() -> int:
    with chillffi.Scope() as scope:
      return scope.load(LibcPath).abs.arg(-5).result("i32")

  async def run() -> None:
    results = await asyncio.gather(*(asyncio.to_thread(call) for _ in range(4)))
    assert results == [5] * 4, results
    print("ok: `asyncio.to_thread`, own scope per call")

  asyncio.run(run())

# `await` между вызовами внутри одного `with`: event loop на одном потоке, скоуп тот же.
def awaitInsideScope() -> None:
  async def run() -> None:
    with chillffi.Scope() as scope:
      libc: chillffi.Library = scope.load(LibcPath)
      pid: int = getattr(libc, GetPidSymbolName).result("i32")
      for _ in range(3):
        await asyncio.sleep(0)
        assert getattr(libc, GetPidSymbolName).result("i32") == pid
      print("ok: scope alive across `await`, same `Zygote clone` pid =", pid)

  asyncio.run(run())

# Вложенные скоупы: работает самый внутренний, внешний — после закрытия внутреннего.
# Вызов внешнего, пока открыт внутренний, — ошибка: ядро шлёт вызов в вершину стека.
def innermostOnly() -> None:
  with chillffi.Scope() as outer:
    libm: chillffi.Library = outer.load(LibmPath)
    assert abs(libm.sqrt.arg(4.0).result("f64") - 2.0) < 1e-12
    with chillffi.Scope() as inner:
      libc: chillffi.Library = inner.load(LibcPath)
      assert getattr(libc, GetPidSymbolName).result("i32") > 0
      try:
        libm.sqrt.arg(4.0).result("f64")
      except RuntimeError as error:
        assert "innermost" in str(error), error
      else:
        raise AssertionError("outer scope must not be callable while inner is open.")
    assert abs(libm.sqrt.arg(9.0).result("f64") - 3.0) < 1e-12
  print("ok: only the innermost scope is callable")

# Два `Scope` — два `Zygote clone` на двух потоках: `Barrier` сводит их к одновременному старту.
def twoScopesParallel() -> None:
  barrier = Barrier(2)

  def run(value: float) -> tuple[float, int]:
    with chillffi.Scope() as scope:
      libm: chillffi.Library = scope.load(LibmPath)
      libc: chillffi.Library = scope.load(LibcPath)
      barrier.wait()
      root: float = libm.sqrt.arg(value).result("f64")
      pid: int = getattr(libc, GetPidSymbolName).result("i32")
      return root, pid

  with ThreadPoolExecutor(2) as pool:
    first = pool.submit(run, 4.0)
    second = pool.submit(run, 9.0)
    rootFirst, pidFirst = first.result()
    rootSecond, pidSecond = second.result()

  assert abs(rootFirst - 2.0) < 1e-12
  assert abs(rootSecond - 3.0) < 1e-12
  assert pidFirst != pidSecond, f"expected distinct `Zygote clone`s, got {pidFirst} == {pidSecond}."
  print("ok: two scopes in parallel, pids =", pidFirst, pidSecond)

# ======================================================================================================================

def main() -> None:
  foreignThreadIsRejected()
  ownScopePerTask()
  asyncioToThread()
  awaitInsideScope()
  innermostOnly()
  twoScopesParallel()

if __name__ == "__main__":
  main()

# ======================================================================================================================
