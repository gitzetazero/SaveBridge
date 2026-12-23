#pragma once
#include <stdbool.h>

// Appends to sdmc:/switch/savebridge-probe/log.txt. Each line is closed
// before returning, so it survives a power cut. Never log user IDs, network
// names, addresses or save contents.
bool log_open(void);
bool log_line(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
