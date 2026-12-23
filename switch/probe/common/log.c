#include "log.h"

#include <stdarg.h>
#include <stdio.h>
#include <sys/stat.h>
#include <unistd.h>
#include <switch.h>

#define LOG_DIR "sdmc:/switch/savebridge-probe"

bool log_open(void) {
    mkdir("sdmc:/switch", 0777);
    mkdir(LOG_DIR, 0777);
    return log_line("---- start");
}

bool log_line(const char *fmt, ...) {
    FILE *f = fopen(LOG_DIR "/log.txt", "a");
    if (!f) return false;
    bool ok = fprintf(f, "[%8llu ms] ",
                      (unsigned long long)(armTicksToNs(armGetSystemTick()) / 1000000)) > 0;
    va_list args;
    va_start(args, fmt);
    ok = vfprintf(f, fmt, args) >= 0 && ok;
    va_end(args);
    ok = fputc('\n', f) != EOF && ok;
    ok = fflush(f) == 0 && fsync(fileno(f)) == 0 && ok;  // closing does not flush
    return fclose(f) == 0 && ok;
}
