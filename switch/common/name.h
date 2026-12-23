#pragma once
#include <switch.h>

// The name that the user gave to the console.
static inline SetSysDeviceNickName console_name(void) {
    SetSysDeviceNickName name = {.nickname = "Nintendo Switch"};
    if (R_SUCCEEDED(setsysInitialize())) {
        SetSysDeviceNickName own = {0};
        if (R_SUCCEEDED(setsysGetDeviceNickname(&own)) && own.nickname[0]) name = own;
        setsysExit();
    }
    name.nickname[sizeof(name.nickname) - 1] = 0;
    return name;
}

static inline bool speaks_spanish(void) {
    u64 code = 0;
    SetLanguage language = SetLanguage_ENUS;
    if (R_FAILED(setInitialize())) return false;
    if (R_SUCCEEDED(setGetSystemLanguage(&code))) setMakeLanguage(code, &language);
    setExit();
    return language == SetLanguage_ES || language == SetLanguage_ES419;
}
