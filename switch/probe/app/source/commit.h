#pragma once
#include <stdint.h>
#include <switch.h>

// Writes only to a save owned by this probe, never to a game's save.
Result commit_prepare(AccountUid uid);
Result commit_replace(uint8_t fill, bool commit);
int commit_check(void);  // fill byte, -1 mixed or incomplete, -2 unreadable
u64 commit_id(void);     // 0 if unknown
Result commit_remove(void);
