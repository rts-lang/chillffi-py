#include <stdint.h>

#ifdef _WIN32
  #include <windows.h>
  #define ChillffiExport __declspec(dllexport)
#else
  #include <time.h>
  #define ChillffiExport
#endif

// Долгий C-вызов: блокирует `Zygote clone` на `millis` миллисекунд (`Zygote clone` занят, пока он не вернётся).
ChillffiExport void sleepMillis(uint32_t millis)
{
#ifdef _WIN32
  Sleep(millis);
#else
  struct timespec span = { (time_t)(millis / 1000), (long)(millis % 1000) * 1000000L };
  nanosleep(&span, NULL);
#endif
}
