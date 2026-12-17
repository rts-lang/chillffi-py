"""
`threads` — scope привязан к потоку, как `ffi!` в `chillffi`.

Клон создаётся на потоке первой операции скоупа и живёт в стеке клонов этого потока.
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

ThreadsDir: str = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(ThreadsDir, "..", "..", "..", "chillffi-py-examples", "examples", "platform"))

import chillffi # noqa: E402
from platformData import GetPidSymbolName, LibcPath, LibmPath # noqa: E402

# ======================================================================================================================

# Скоуп привязан к потоку: с чужого потока вызов и `close()` — ошибка, а не вызов
# в чужой клон. Хозяин при этом продолжает работать, клон цел.
def foreignThreadIsRejected() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)
    mainPid: chillffi.I32 = getattr(libc, GetPidSymbolName).result()

    def call() -> None:
      getattr(libc, GetPidSymbolName).result()

    def close() -> None:
      scope.close()

    with ThreadPoolExecutor(max_workers=1) as pool:
      for action in (call, close):
        try:
          pool.submit(action).result()
        except RuntimeError as error:
          assert "belongs to another thread" in str(error), error
        else:
          raise AssertionError(f"{action.__name__} from another thread must fail")

    pid: chillffi.I32 = getattr(libc, GetPidSymbolName).result()
    assert pid == mainPid
  assert mainPid != os.getpid(), "clone pid must differ from host"
  print("ok: foreign thread is rejected, owner still works, pid =", mainPid)

# Много задач на пуле потоков: у каждой свой короткий `with Scope()` целиком на одном потоке.
def ownScopePerTask() -> None:
  def task(value: float) -> float:
    with chillffi.Scope() as scope:
      libm: chillffi.Library = scope.load(LibmPath)
      root: chillffi.F64 = libm.sqrt.arg(value).result()
      return root

  with ThreadPoolExecutor(max_workers=4) as pool:
    results = [f.result() for f in [pool.submit(task, 4.0) for _ in range(8)]]

  for result in results:
    assert abs(result - 2.0) < 1e-12, f"sqrt(4.0) != 2.0 ({result})"
  print("ok: 8 tasks / 4 threads, own scope per task")

# `asyncio.to_thread`: скоуп открывается и закрывается внутри функции, уведённой в пул.
def asyncioToThread() -> None:
  def call() -> int:
    with chillffi.Scope() as scope:
      libc: chillffi.Library = scope.load(LibcPath)
      negated: chillffi.I32 = libc.abs.arg(-5).result()
      return negated

  async def run() -> None:
    results = await asyncio.gather(*(asyncio.to_thread(call) for _ in range(4)))
    assert results == [5] * 4, results
    print("ok: asyncio.to_thread, own scope per call")

  asyncio.run(run())

# `await` между вызовами внутри одного `with`: event loop на одном потоке, скоуп тот же.
def awaitInsideScope() -> None:
  async def run() -> None:
    with chillffi.Scope() as scope:
      libc: chillffi.Library = scope.load(LibcPath)
      pid: chillffi.I32 = getattr(libc, GetPidSymbolName).result()
      for _ in range(3):
        await asyncio.sleep(0)
        again: chillffi.I32 = getattr(libc, GetPidSymbolName).result()
        assert again == pid
      print("ok: scope alive across await, same clone pid =", pid)

  asyncio.run(run())

# Вложенные скоупы: работает самый внутренний, внешний — после закрытия внутреннего.
# Вызов внешнего, пока открыт внутренний, — ошибка: ядро шлёт вызов в вершину стека.
def innermostOnly() -> None:
  with chillffi.Scope() as outer:
    libm: chillffi.Library = outer.load(LibmPath)
    root: chillffi.F64 = libm.sqrt.arg(4.0).result()
    assert abs(root - 2.0) < 1e-12
    with chillffi.Scope() as inner:
      libc: chillffi.Library = inner.load(LibcPath)
      pid: chillffi.I32 = getattr(libc, GetPidSymbolName).result()
      assert pid > 0
      try:
        libm.sqrt.arg(4.0).result()
      except RuntimeError as error:
        assert "innermost" in str(error), error
      else:
        raise AssertionError("outer scope must not be callable while inner is open")
    root: chillffi.F64 = libm.sqrt.arg(9.0).result()
    assert abs(root - 3.0) < 1e-12
  print("ok: only the innermost scope is callable")

# Два `Scope` — два клона на двух потоках: `Barrier` сводит их к одновременному старту.
def twoScopesParallel() -> None:
  barrier = Barrier(2)

  def run(value: float) -> tuple[float, int]:
    with chillffi.Scope() as scope:
      libm: chillffi.Library = scope.load(LibmPath)
      libc: chillffi.Library = scope.load(LibcPath)
      barrier.wait()
      root: chillffi.F64 = libm.sqrt.arg(value).result()
      pid: chillffi.I32 = getattr(libc, GetPidSymbolName).result()
      return root, pid

  with ThreadPoolExecutor(max_workers=2) as pool:
    a = pool.submit(run, 4.0)
    b = pool.submit(run, 9.0)
    rootA, pidA = a.result()
    rootB, pidB = b.result()

  assert abs(rootA - 2.0) < 1e-12
  assert abs(rootB - 3.0) < 1e-12
  assert pidA != pidB, f"expected distinct clones, got {pidA} == {pidB}"
  print("ok: two scopes in parallel, pids =", pidA, pidB)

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
