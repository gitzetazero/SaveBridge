#pragma once
#include <switch.h>

// Read-only access to account saves.
Result saves_list(FsSaveDataInfo *out, size_t max, size_t *count);
Result saves_extra(const FsSaveDataInfo *info, FsSaveDataExtraData *out);
Result saves_try_open(const FsSaveDataInfo *info);
