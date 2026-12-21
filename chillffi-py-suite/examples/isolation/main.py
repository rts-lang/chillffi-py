"""
`isolation` — зеркало `chillffi/examples/isolation/main.rs`.

Изоляция крашей: краш внутри `Zygote clone` не должен ронять главный процесс.
"""
# ======================================================================================================================

import os
import sys

TestDir: str = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(TestDir, "platform"))

import chillffi # noqa: E402
from platformData import LibmPath, platformExt # noqa: E402

IsolationDir: str = os.path.join(TestDir, "isolation")

# ======================================================================================================================

# `SIGSEGV` внутри `Zygote clone` ⟶ ошибка, главный процесс жив.
def segfaultIsContained() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(IsolationDir)
    lib: chillffi.Library = scope.load(platformExt("libcrash"))
    try:
      lib.triggerSegfault.result()
      raise SystemExit("crashed `Zygote clone` did not report an error - bad.")
    except RuntimeError as e:
      assert "ZygoteCommunicationFailed" in str(e), f"unexpected error: {e}."
      print("ok: segfault contained —", str(e)[:100])

# ======================================================================================================================

# То же самое для `abort()` (`SIGABRT`).
def abortIsContained() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(IsolationDir)
    lib: chillffi.Library = scope.load(platformExt("libcrash"))
    try:
      lib.triggerAbort.result()
      raise SystemExit("crashed `Zygote clone` did not report an error - bad.")
    except RuntimeError as e:
      assert "ZygoteCommunicationFailed" in str(e), f"unexpected error: {e}."
      print("ok: `abort()` contained —", str(e)[:100])

# ======================================================================================================================

# После двух упавших `Zygote clone` обычный блок `with` всё ещё работает:
# новый `with`-блок = новый `Zygote clone`, упавший `Zygote clone` из прошлого блока не тянет
# за собой остальное (в Rust это отдельный `ffi!`-блок).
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
