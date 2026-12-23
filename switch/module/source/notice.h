#pragma once
#include <stdbool.h>

// Decides whether notices are safe to try. Call it once.
void notice_init(void);
// Shows one of SB_NOTICE_... for some seconds.
void notice_show(int which, bool spanish);
