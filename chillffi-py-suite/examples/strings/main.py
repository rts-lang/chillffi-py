"""
Здесь примеры строковых аргументов.

Три вида строковых аргументов:
- `String` (`ptr`+`len`);
- `CString` (один указатель);
- `RawString` (указатель на байты).
"""
# ======================================================================================================================

import os
import sys

TestDir: str = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(TestDir, "platform"))

import chillffi # noqa: E402
from platformData import LibcPath # noqa: E402

# ======================================================================================================================

# `String`/`&str` ⟶ указатель + длина.
#
# Голый `str` маппится в `String` (`ptr`+`len`), что и есть сигнатура `strnlen(s, len)`:
# один питоновский аргумент, `Zygote clone` разворачивает его в два C-аргумента.
#
def string() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)
    result: int = libc.strnlen.arg("hello world").result("usize")

  assert result == 11, f"`strnlen` != 11 ({result})"
  print('ok: `strnlen("hello world")` =', result, " (ptr + len: one argument = 2 C arguments, like `&str` in Rust)")

# ======================================================================================================================

# `CString`/`&CStr` ⟶ один `\0`-терминированный указатель.
#
# Нужен явный `chillffi.CString(...)`: голый `str` — это `String` (`ptr`+`len`),
# у `strlen` из-за него были бы два лишних C-аргумента. todo Оправдание в этой строке? Но к чему оправдание?
#
def cString() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)
    result: int = libc.strlen.arg(chillffi.CString("chillffi")).result("usize")

  assert result == 8, f"`strlen` != 8 ({result})"
  print('ok: `strlen(chillffi.CString("chillffi"))` =', result, " (1 C argument: pointer, like `c\"...\"` in Rust)")

# ======================================================================================================================

# `Vec<u8>`/`&[u8]` ⟶ сырой указатель.
#
# `bytes` ⟶ `RawString`: один C-аргумент (указатель на байты), без авто-`NUL` и без длины.
#
def rawString() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)
    result: int = libc.atoi.arg(b"12345\0").result("i32")

  assert result == 12345, f"`atoi` != 12345 ({result})"
  print('ok: `atoi(b"12345\\0")` =', result, " (1 C argument: pointer, no auto-length/`NUL`)")

# ======================================================================================================================

def main() -> None:
  string()
  cString()
  rawString()

if __name__ == "__main__":
  main()

# ======================================================================================================================
