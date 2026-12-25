"""
Здесь примеры вариативных вызовов.

Вариативные FFI-вызовы через `.variadic()` в цепочке.
"""
# ======================================================================================================================

import os
import sys

TestDirectory: str = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(TestDirectory, "platform"))

import chillffi # noqa: E402
from platformData import SprintfLibPath # noqa: E402

# ======================================================================================================================

# `sprintf(char *str, const char *format, ...)` — два фиксированных аргумента, дальше вариативные.
#
# Все аргументы цепочкой, граница фиксированных заморожена `.variadic()`.
#
def sprintfVariadic() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(SprintfLibPath)
    memory: chillffi.Memory = scope.alloc(64)

    written: int = (
      libc.sprintf
      .arg(memory)                              # char *str          — фиксированный 1
      .arg(chillffi.CString("Hello %s %d!")) # const char *fmt    — фиксированный 2 (`NUL`-терминированный)
      .variadic()                            # ⟵ всё после этого — вариативное
      .arg(chillffi.CString("world"))        # %s — тоже `NUL`-указатель, один C-аргумент
      .arg(42)                               # %d
      .result("i32")
    )

    # memory.read() отдаёт весь блок (мусор после `NUL`), длину даёт `sprintf`.
    data: bytes = memory.read()

  text: str = data[:written].decode("utf-8")
  assert text == "Hello world 42!", f"unexpected `sprintf` output: {text!r}."
  print("ok: `sprintf(...)` =", repr(text))

# ======================================================================================================================

# `.variadic()` без фиксированных аргументов отвергается.
#
# `nfixedargs` >= 1: проверка на стороне обвязки (`PyCall::variadic` и `prepared()`
# на финализаторе), поэтому это `RuntimeError`, а не `FFIError` из `Zygote clone`.
#
def variadicWithoutFixedArgsFails() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(SprintfLibPath)
    try:
      libc.sprintf.variadic().arg(chillffi.CString("hello")).result("i32")
      raise SystemExit("variadic call without fixed arguments did not fail - bad.")
    except RuntimeError as error:
      assert "variadic" in str(error).lower(), f"unexpected error: {error}."
      print("ok: variadic without fixed args ->", str(error)[:90])

# ======================================================================================================================

def main() -> None:
  sprintfVariadic()
  variadicWithoutFixedArgsFails()

if __name__ == "__main__":
  main()

# ======================================================================================================================
