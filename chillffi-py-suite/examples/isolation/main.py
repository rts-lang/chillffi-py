"""
Здесь примеры изоляции крашей.

Изоляция крашей: краш внутри `Zygote clone` не должен ронять главный процесс.
"""
# ======================================================================================================================

import os
import sys

TestDirectory: str = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(TestDirectory, "platform"))

import chillffi # noqa: E402
from platformData import LibmPath, platformExt # noqa: E402

IsolationDirectory: str = os.path.join(TestDirectory, "isolation")

# ======================================================================================================================

# `SIGSEGV` внутри `Zygote clone` ⟶ ошибка, главный процесс жив.
def segfaultIsContained() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(IsolationDirectory)
    library: chillffi.Library = scope.load(platformExt("libcrash"))
    try:
      library.triggerSegfault.result()
      raise SystemExit("crashed `Zygote clone` did not report an error - bad.")
    except RuntimeError as e:
      assert "ZygoteCommunicationFailed" in str(e), f"unexpected error: {e}."
      print("ok: segfault contained —", str(e)[:100])

# ======================================================================================================================

# То же самое для `abort()` (`SIGABRT`).
def abortIsContained() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(IsolationDirectory)
    library: chillffi.Library = scope.load(platformExt("libcrash"))
    try:
      library.triggerAbort.result()
      raise SystemExit("crashed `Zygote clone` did not report an error - bad.")
    except RuntimeError as e:
      assert "ZygoteCommunicationFailed" in str(e), f"unexpected error: {e}."
      print("ok: `abort()` contained —", str(e)[:100])

# ======================================================================================================================

# После двух упавших `Zygote clone` обычный блок `with` всё ещё работает:
# новый `with`-блок = новый `Zygote clone`, упавший `Zygote clone` из прошлого
# блока не тянет за собой остальное.
def runtimeSurvivesAfterCrash() -> None:
  with chillffi.Scope() as scope:
    libm: chillffi.Library = scope.load(LibmPath)
    result: float = libm.sqrt.arg(16.0).result("f64")

  assert abs(result - 4.0) < 1e-12, f"`sqrt(16.0)` != 4.0 ({result})"
  print("ok: runtime alive after crashes, `sqrt(16)` =", result)

# ======================================================================================================================

def main() -> None:
  segfaultIsContained()
  abortIsContained()
  runtimeSurvivesAfterCrash()

if __name__ == "__main__":
  main()

# ======================================================================================================================
