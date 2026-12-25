"""
Здесь примеры работы с памятью.

Четыре границы владения при переносе данных через изоляцию FFI.

1. **Данные питона** — живут на стороне хоста, копируются в `Zygote clone` на время одного
   вызова. C не должен хранить указатель после возврата вызова.
2. **Аллокация chillffi** (`scope.alloc()` ⟶ `Memory`) — память в куче `Zygote clone`,
   принадлежит нам, освобождается сама (Drop объекта / закрытие скоупа).
3. **Аллокация C, освобождаем мы** (`strdup` + `scope.readMemory()`/`scope.free()`) —
   C аллоцировал, мы отпускаем тем же аллокатором.
4. **C владеет всем жизненным циклом** — C и аллоцирует, и освобождает внутри
   своего кода. Указатель наружу не уходит.

Аллокатор C намеренно не обёрнут в RAII: только C знает истинную форму
аллокации. `chillffi` не притворяется владельцем того, что не создавал.
"""
# ======================================================================================================================

import os
import sys

TestDirectory: str = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(TestDirectory, "platform"))

import chillffi # noqa: E402
from platformData import ( # noqa: E402
  CloseSymbolName,
  IsWindows,
  LibcPath,
  PipeSymbolName,
  ReadSymbolName,
  StrdupSymbolName,
  WriteSymbolName,
  platformExt,
)

MemoryDirectory: str = os.path.join(TestDirectory, "memory")

# ======================================================================================================================

# 1. Данные хоста (в Python — тоже).
#
# Безопасный шаблон: отдавать C данные, которые она только читает во время
# вызова (`strlen`, `atoi`, ...). Опасный: отдать указатель, который C
# сохраняет на будущее (глобалы, таблицы колбэков).
#
def rustOwnedInput() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)
    # `NUL`-терминированный параметр `strlen` — явный `chillffi.CString`
    # (голый `str` был бы `String` = `ptr`+`len`, два C-аргумента).
    length: int = libc.strlen.arg(chillffi.CString("hello from rust")).result("usize")

  assert length == 15, f"`strlen` != 15 ({length})"
  print("ok: rust-owned input   - IPC copy lives only for the call, len =", length)

# ======================================================================================================================

# 2. Аллокация chillffi (`scope.alloc()`).
#
# `scope.alloc()` просит `Zygote clone` сделать `malloc` у себя на куче и отдаёт адрес.
# Нужен, когда нужен буфер, в который C пишет (out-параметры, структуры),
# или который мы передаём в несколько вызовов внутри одного скоупа.
#
# Владеем мы, C только берёт указатель на время вызова.
#
def chillffiAllocation() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)

    # `int pipefd[2];` — out-параметр, который заполняет `pipe()`.
    #
    # Имена символов платформозависимы (Windows: `_pipe`) — берём из `platformData`.
    #
    pipe = getattr(libc, PipeSymbolName)
    fdsMemory: chillffi.Memory = scope.alloc(8)
    # Windows: `_pipe(int *pfds, unsigned psize, int textmode)`:
    # размер буфера и режим (`_O_BINARY`) обязательны, иначе `CRT` падает (fast fail).
    if IsWindows:
      result: int = pipe.arg(fdsMemory).arg(chillffi.U32(4096)).arg(chillffi.I32(0x8000)).result("i32")
    else:
      result: int = pipe.arg(fdsMemory).result("i32")
    assert result == 0, f"`pipe()` failed ({result})."

    fdsBytes: bytes = fdsMemory.read()
    readFd: int = int.from_bytes(fdsBytes[0:4], sys.byteorder)
    writeFd: int = int.from_bytes(fdsBytes[4:8], sys.byteorder)

    # Второй буфер, который мы тоже владеем — C пишет в него через `read()`.
    bufMemory: chillffi.Memory = scope.alloc(2)

    # Unix: `usize`, Windows: `u32` (`_read`/`_write` берут `unsigned`).
    count = chillffi.U32(2) if IsWindows else 2
    getattr(libc, WriteSymbolName).arg(writeFd).arg(b"hi").arg(count).result()
    getattr(libc, ReadSymbolName).arg(readFd).arg(bufMemory).arg(count).result()

    readBytes: bytes = bufMemory.read()

    getattr(libc, CloseSymbolName).arg(readFd).result()
    getattr(libc, CloseSymbolName).arg(writeFd).result()

    # `fdsMemory` и `bufMemory` освобождаются сами при выходе из `with` (Drop объекта).
    #
    # Вручную можно было бы освободить через `scope.free()` — как чужие аллокации ниже.
    #
  assert readBytes == b"hi", f"unexpected read: {readBytes!r}."
  print("ok: `chillffi` allocation — `Memory` RAII free, pipe ->", readBytes)

# ======================================================================================================================

# `scope.allocAligned(length, alignment)` — то же, что `scope.alloc()`, но адрес
# блока кратен `alignment` (степень двойки).
# 
# Для C-кода с `SIMD`-типами (`__m128` — 16 байт, `__m256` — 32, `__m512` — 64).
#
def chillffiAlignedAllocation() -> None:
  with chillffi.Scope() as scope:
    for alignment in (16, 32, 64):
      mem: chillffi.Memory = scope.allocAligned(100, alignment)
      address: int = mem.address()
      assert address % alignment == 0, f"address {address:#x} is not {alignment}-aligned."
      mem.write(b"simd")
      assert mem.read()[:4] == b"simd", "aligned block is not writable."

    rejected: str | None = None
    try:
      scope.allocAligned(64, 24)
    except RuntimeError as error:
      rejected = str(error)
    assert rejected is not None, "non power-of-two alignment must be rejected."
  print("ok: `chillffi` aligned allocation — 16/32/64, non power-of-two rejected")

# ======================================================================================================================

# 3. Аллокация C, освобождаем мы (`strdup` + `scope.free`).
#
# `Memory` тут нет и автоматического освобождения не будет — владение
# остаётся за аллокатором C, пока блок не отпущен явно.
#
# `scope.readMemory(addr, n)` / `scope.writeMemory(addr, bytes)` / `scope.free(addr)` —
# тот же набор по произвольному адресу `Zygote clone` (`Memory.read()`/`write()` работает только по своему блоку).
# 
# Адрес — из пространства `Zygote clone` (то, что вернул `strdup`), передаётся как `int`.
#
def cAllocationWeFree() -> None:
  with chillffi.Scope() as scope:
    libc: chillffi.Library = scope.load(LibcPath)

    # `char *strdup(const char *s)` — C аллоцирует, мы получаем только адрес.
    strdup = getattr(libc, StrdupSymbolName)
    pointer: int = strdup.arg(chillffi.CString("owned by C")).result("usize")
    assert pointer != 0, "`strdup` returned null."

    # Читаем байты, не забирая владение аллокацией.
    bytesOut: bytes = scope.readMemory(pointer, 10)
    assert bytesOut == b"owned by C", f"unexpected bytes: {bytesOut!r}."

    # Опциональная мутация через тот же канал.
    scope.writeMemory(pointer, b"OWNED BY C")
    after: bytes = scope.readMemory(pointer, 10)
    assert after == b"OWNED BY C", f"unexpected bytes: {after!r}."

    # Ручное освобождение — мы не аллокатор, `Drop` нам не поможет.
    scope.free(pointer)

  print("ok: C alloc, we free   — `strdup` + `.readMemory()`/`.writeMemory()`/`.free()`, bytes =", bytesOut)

# ======================================================================================================================

# 4. C владеет всем жизненным циклом (`owned.c`).
# `int processOwned(void)` — `malloc` ⟶ работа ⟶ `free` ⟶ вернуть сумму;
# `int measureOwnedCopy(char*)` — `malloc` копии ⟶ `strlen` ⟶ `free` ⟶ вернуть длину.
#
# В отличие от `examples/dynamicStruct`, вызов `freeData` здесь не нужен:
# уничтожение целиком внутри вызова C.
#
def cOwnsFullLifecycle() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(MemoryDirectory)
    library: chillffi.Library = scope.load(platformExt("libowned"))

    # `processOwned`: буфер живёт только внутри C на время вызова.
    sumValue: int = library.processOwned.result("i32")

    # `measureOwnedCopy`: внутренняя копия, освобождена до возврата.
    length: int = library.measureOwnedCopy.arg(chillffi.CString("hello")).result("i32")

  assert sumValue == 60, f"`processOwned` != 60 ({sumValue})"
  assert length == 5, f"`measureOwnedCopy` != 5 ({length})"
  print(f"ok: C owns lifecycle   - `processOwned`={sumValue}, `measureOwnedCopy`={length} (`free` is not from Python)")

# ======================================================================================================================

def main() -> None:
  rustOwnedInput()
  chillffiAllocation()
  chillffiAlignedAllocation()
  cAllocationWeFree()
  cOwnsFullLifecycle()

if __name__ == "__main__":
  main()

# ======================================================================================================================
