"""
`simple` — зеркало `chillffi/examples/simple/main.rs`.

Минимальный блок: одна библиотека, один вызов; второй блок — отдельный клон.
"""
# ======================================================================================================================

import os
import sys

TestDir: str = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(TestDir, "platform"))

import chillffi # noqa: E402
from platformData import LibcPath, LibmPath # noqa: E402

# ======================================================================================================================

# Минимальный `ffi!` блок: одна библиотека, один вызов.
#
# `sqrt` из `libm`: тип результата объявляет аннотация цели присваивания — как
# `let result: f64 = ...result()?` в Rust-примере: из значений аргументов тип
# возврата не выводится, короткой записи нет.
def sqrt() -> None:
  with chillffi.Scope() as scope:
    libm: chillffi.Library = scope.load(LibmPath)
    result: chillffi.F64 = libm.sqrt.arg(4.0).result()

  assert abs(result - 2.0) < 1e-12, f"sqrt(4.0) != 2.0 ({result})"
  print("ok: sqrt(4.0) =", result)

# ======================================================================================================================

# `abs(-5)` — отдельный `with`-блок, то есть отдельный клон.
#
# Отличие от Rust-примера: там `abs` грузится из `libm` (там `libm` экспортирует
# его — macOS `libSystem`). На `glibc` `abs` лежит в `libc.so.6`, а `libm.so.6` его
# не экспортирует, поэтому здесь грузим `libc`. Тип результата объявляет
# аннотация (`chillffi.I32`), как в Rust-примере `let x: i32 = ...result()?`:
# без явной ширины отрицательный `-5` читался бы как `4294967291` — старшие биты
# rax вне ABI-контракта.
def multipleCallsSameScope() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)
    result: chillffi.I32 = libc.abs.arg(-5).result()

  assert result == 5, f"abs(-5) != 5 ({result})"
  print("ok: abs(-5) =", result)

# ======================================================================================================================

def main() -> None:
  sqrt()
  multipleCallsSameScope()

if __name__ == "__main__":
  main()

# ======================================================================================================================
