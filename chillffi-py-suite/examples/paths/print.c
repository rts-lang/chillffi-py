#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
  #define ChillffiExport __declspec(dllexport)
#else
  #define ChillffiExport
#endif

// Accepts raw argument bytes (concatenated sequentially),
// prints them as a string and returns `NULL`.
ChillffiExport uint8_t* print(const uint8_t* data, size_t length)
{
  fwrite(data, 1, length, stdout);
  fflush(stdout);
  return NULL;
}