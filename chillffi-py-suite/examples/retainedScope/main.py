"""
Здесь примеры удерживаемого `scope`.

Жизненным циклом скоупа управляет блок `with chillffi.Scope() as scope:`:
внутри блока живёт один `Zygote clone` (Scope Retention), снаружи — следующий.
"""
# ======================================================================================================================

import os
import sys

TestDirectory: str = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(TestDirectory, "platform"))

import chillffi # noqa: E402
from platformData import ( # noqa: E402
  EtcHostnameCString,
  EtcHostnameString,
  GetPidSymbolName,
  LibcPath,
  StatSize,
  StatSymbolName,
  StSizeOffset,
)

# ======================================================================================================================

# Один `scope` — несколько операций.
#
# `stat("/etc/hostname")` через `libc`: out-параметр в буфере `Zygote clone`, размер
# файла читается из него по смещению `st_size`.
# 
# И `.load()`, и `.alloc()`, и вызов `stat` идут в одном `Zygote clone` —
# `pid` `Zygote clone` не меняется от вызова к вызову.
#
def retainedScopeAcrossMultipleOperations() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)

    clonePid: int = getattr(libc, GetPidSymbolName).result("i32")

    statMemory: chillffi.Memory = scope.alloc(StatSize)
    # Явный `chillffi.CString(str)` — один `NUL`-указатель (голый `str` — `String`, `ptr`+`len`).
    result: int = getattr(libc, StatSymbolName).arg(chillffi.CString(EtcHostnameCString)).arg(statMemory).result("i32")
    assert result == 0, f"`stat()` returned {result}"

    bytesOut: bytes = statMemory.read()

    # Тот же `Zygote clone`: `pid` не изменился.
    clonePidAgain: int = getattr(libc, GetPidSymbolName).result("i32")
    assert clonePidAgain == clonePid, f"scope retention broken: {clonePid} != {clonePidAgain}."

  size: int = int.from_bytes(bytesOut[StSizeOffset:StSizeOffset + 8], sys.byteorder)
  expected: int = os.stat(EtcHostnameString).st_size

  assert size == expected, f"file size {size} != {expected}"
  print("file size =", size, "bytes")
  print("ok: `stat` via `libc` through retained scope (`Zygote clone` pid =", clonePid, ")")

# ======================================================================================================================

def main() -> None:
  retainedScopeAcrossMultipleOperations()

if __name__ == "__main__":
  main()

# ======================================================================================================================
