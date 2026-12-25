#include <stdint.h>

#ifdef _WIN32
  #define ChillffiExport __declspec(dllexport)
#else
  #define ChillffiExport
#endif

// Small struct: typically passed in registers on x86_64 SysV / aarch64.
struct Point {
  int32_t x;
  int32_t y;
};

// Larger than 16 bytes on x86_64 SysV: passed via memory / the stack.
struct Big {
  double a;
  double b;
  double c;
  int32_t tag;
};

// Nested: outer holds a Point by value.
struct Nested {
  struct Point origin;
  float scale;
};

ChillffiExport int32_t pointSum(struct Point point)
{
  return point.x + point.y;
}

ChillffiExport struct Point pointTranslate(struct Point point, int32_t dx, int32_t dy)
{
  struct Point out;
  out.x = point.x + dx;
  out.y = point.y + dy;
  return out;
}

ChillffiExport double bigSum(struct Big big)
{
  return big.a + big.b + big.c + (double)big.tag;
}

ChillffiExport struct Big bigScale(struct Big big, double factor)
{
  struct Big out;
  out.a = big.a * factor;
  out.b = big.b * factor;
  out.c = big.c * factor;
  out.tag = big.tag;
  return out;
}

ChillffiExport float nestedScale(struct Nested nested)
{
  return nested.scale * (float)(nested.origin.x + nested.origin.y);
}

ChillffiExport struct Nested nestedDouble(struct Nested nested)
{
  struct Nested out;
  out.origin.x = nested.origin.x * 2;
  out.origin.y = nested.origin.y * 2;
  out.scale = nested.scale * 2.0f;
  return out;
}
