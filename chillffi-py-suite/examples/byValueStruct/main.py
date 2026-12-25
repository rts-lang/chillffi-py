"""
Здесь примеры структур по значению.

Структуры по значению: передача и возврат C-структур без out-параметра.

Поля строятся из явных типов (`chillffi.I32(10)`: голый `int` ушёл бы как `i64`
и сломал ABI-классификацию), раскладку транзитного буфера делает `Zygote clone`
(`structLayout` + `libffi ABI`).

Возврат — `.resultStruct([...])`: форма возвращаемого буфера объявлена вызывающим,
чтение — `out.get(i)` / `out.getStruct(0)` для вложенного.
"""
# ======================================================================================================================

import os
import sys

TestDirectory: str = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(TestDirectory, "platform"))

import chillffi # noqa: E402
from platformData import platformExt # noqa: E402

ByValueDirectory: str = os.path.join(TestDirectory, "byValueStruct")

# ======================================================================================================================

# Маленькая структура, передаваемая по значению (обычно в регистрах).
#
# `pointSum(Point)`: `struct Point { int32_t x; int32_t y; }`.
#
def pointSum() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(ByValueDirectory)
    library: chillffi.Library = scope.load(platformExt("libbyvalue"))

    point: chillffi.StructValue = chillffi.StructValue([chillffi.I32(10), chillffi.I32(32)])
    assert len(point) == 2 and not point.isEmpty(), "`StructValue` built incorrectly."

    sumValue: int = library.pointSum.arg(point).result("i32")

  assert sumValue == 42, f"`pointSum` != 42 ({sumValue})"
  print("ok: `pointSum(by-value)` ->", sumValue)

# ======================================================================================================================

# Структура, возвращаемая по значению.
#
# `.resultStruct([...])` ⟶ `StructValue`.
#
# C: `pointTranslate(Point, dx, dy) ⟶ Point`.
#
def pointTranslate() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(ByValueDirectory)
    library: chillffi.Library = scope.load(platformExt("libbyvalue"))

    point: chillffi.StructValue = chillffi.StructValue([chillffi.I32(1), chillffi.I32(2)])

    out: chillffi.StructValue = (
      library.pointTranslate
      .arg(point)
      .arg(chillffi.I32(10))
      .arg(chillffi.I32(20))
      .resultStruct([chillffi.I32, chillffi.I32])
    )

    x: int = out.get(0)
    y: int = out.get(1)

  assert (x, y) == (11, 22), f"`pointTranslate` != (11, 22) ({(x, y)})"
  print("ok: `pointTranslate(by-value)` ->", (x, y))

# ======================================================================================================================

# Структура больше `16` байт.
#
# `struct Big { double a, b, c; int32_t tag; }` уходит через память/стек,
# классификацию `ABI` делает `libffi`.
#
def bigStruct() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(ByValueDirectory)
    library: chillffi.Library = scope.load(platformExt("libbyvalue"))

    # `struct Big { f64 a; f64 b; f64 c; i32 tag; }` — padding после `tag`
    # заполняет `structLayout/libffi`, не вызывающий.
    big: chillffi.StructValue = chillffi.StructValue([
      chillffi.F64(1.5), chillffi.F64(2.5), chillffi.F64(3.0), chillffi.I32(7),
    ])

    sumValue: float = library.bigSum.arg(big).result("f64")

    bigScaleInput: chillffi.StructValue = chillffi.StructValue([
      chillffi.F64(1.0), chillffi.F64(2.0), chillffi.F64(3.0), chillffi.I32(4),
    ])

    out: chillffi.StructValue = (
      library.bigScale
      .arg(bigScaleInput)
      .arg(chillffi.F64(2.0))
      .resultStruct([chillffi.F64, chillffi.F64, chillffi.F64, chillffi.I32])
    )

    a: float = out.get(0)
    tag: int = out.get(3)

  assert abs(sumValue - 14.0) < 1e-9, f"`bigSum` = {sumValue}"
  print("ok: `bigSum(by-value >16B)` ->", sumValue)

  assert abs(a - 2.0) < 1e-9, f"`bigScale.a` = {a}"
  assert tag == 4, f"`bigScale.tag` = {tag}"
  print("ok: `bigScale(by-value return)` -> a =", a, "tag =", tag)

# ======================================================================================================================

# Вложенная структура.
#
# Вложенная структура: в аргументе — вложенный `chillffi.StructValue`,
# в форме возврата — `chillffi.Structure([...])`, чтение — `out.getStruct(0)`.
#
def nestedStruct() -> None:
  with chillffi.Scope() as scope:
    scope.addSearchPath(ByValueDirectory)
    library: chillffi.Library = scope.load(platformExt("libbyvalue"))

    # `Nested { Point { i32, i32 }, f32 }` — вложенный `StructValue` = одно поле.
    nested: chillffi.StructValue = chillffi.StructValue([
      chillffi.StructValue([chillffi.I32(3), chillffi.I32(4)]),
      chillffi.F32(2.5),
    ])

    nestedScale: float = library.nestedScale.arg(nested).result("f32")

    nestedDoubleInput: chillffi.StructValue = chillffi.StructValue([
      chillffi.StructValue([chillffi.I32(5), chillffi.I32(6)]),
      chillffi.F32(1.5),
    ])

    # Форма возврата соответствует C-определению, включая вложенный `Point`.
    out: chillffi.StructValue = (
      library.nestedDouble
      .arg(nestedDoubleInput)
      .resultStruct([
        chillffi.Structure([chillffi.I32, chillffi.I32]),
        chillffi.F32,
      ])
    )

    # Поле `0` — сама структура: достаём `.getStruct()`, затем скаляры.
    origin: chillffi.StructValue = out.getStruct(0)
    originX: int = origin.get(0)
    originY: int = origin.get(1)
    scale: float = out.get(1)

  assert abs(nestedScale - 17.5) < 1e-5, f"`nestedScale` = {nestedScale}"
  print("ok: `nestedScale(by-value nested)` ->", nestedScale)

  assert (originX, originY) == (10, 12), f"origin = {(originX, originY)}"
  assert abs(scale - 3.0) < 1e-5, f"scale = {scale}"
  print("ok: `nestedDouble(by-value nested return)` -> origin =", (originX, originY), "scale =", scale)

# ======================================================================================================================

def main() -> None:
  pointSum()
  pointTranslate()
  bigStruct()
  nestedStruct()

if __name__ == "__main__":
  main()

# ======================================================================================================================
