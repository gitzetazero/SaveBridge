// The console app. This thread draws and reads the buttons, and another one
// attends the PC. The background module stops while the app is open, so only
// one of them uses the network and the settings.
#include <arpa/inet.h>
#include <malloc.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>
#include <switch.h>
#include <unistd.h>

#include "name.h"
#include "net.h"
#include "savebridge.h"

#define MODULE_ID 0x4200000000005B10UL
#define WIDTH 1280
#define HEIGHT 720

static atomic_bool g_quit;
static atomic_bool g_network;
static atomic_uint g_address;

// Without a clear answer, it counts as running.
static bool module_runs(void) {
    u64 pid = 0;
    Result rc = pmdmntInitialize();
    if (R_FAILED(rc)) return true;
    rc = pmdmntGetProcessId(&pid, MODULE_ID);
    pmdmntExit();
    return rc != SBC_NO_PROCESS;
}

// Returns false if it is still there.
static bool stop_module(void) {
    if (module_runs()) {
        if (R_FAILED(pmshellInitialize())) return false;
        pmshellTerminateProgram(MODULE_ID);
        pmshellExit();
    }
    bool runs = true;
    for (int i = 0; i < 40 && (runs = module_runs()); i++) svcSleepThread(50000000);
    // It may have stopped with a notice on the screen, which is not a failure.
    unlink("sdmc:/config/SaveBridge/notice.tmp");
    return !runs;
}

// True if it starts with the console. Other tools turn it off with this file.
static bool module_wanted(void) {
    return access("sdmc:/atmosphere/contents/4200000000005B10/flags/boot2.flag", F_OK) == 0;
}

static void start_module(void) {
    const NcmProgramLocation location = {
        .program_id = MODULE_ID,
        .storageID = NcmStorageId_None,
    };
    u64 pid;
    if (R_FAILED(pmshellInitialize())) return;
    pmshellLaunchProgram(0, &location, &pid);
    pmshellExit();
}

static void network_thread(void *arg) {
    SbAgent *agent = arg;
    Net net = NET_CLOSED;
    while (!g_quit) {
        sb_agent_tick(agent);
        bool on = net_attend(&net, agent, 100);
        g_network = on;
        g_address = on ? (unsigned)gethostid() : 0;
    }
    net_exit(&net);
}

static SbApp *make_app(bool spanish) {
    ColorSetId color = ColorSetId_Light;
    if (R_SUCCEEDED(setsysInitialize())) {
        setsysGetColorSetId(&color);
        setsysExit();
    }
    // The console's own letters, which are never copied out of it.
    PlFontData fonts[PlSharedFontType_Total];
    SbFont list[PlSharedFontType_Total];
    s32 count = 0;
    u64 language = 0;
    if (R_FAILED(plInitialize(PlServiceType_User))) return NULL;
    if (R_SUCCEEDED(setInitialize())) {
        setGetSystemLanguage(&language);
        setExit();
    }
    if (R_FAILED(plGetSharedFont(language, fonts, PlSharedFontType_Total, &count))) count = 0;
    for (s32 i = 0; i < count; i++) list[i] = (SbFont){fonts[i].address, fonts[i].size};
    SbApp *app = sb_app_new(spanish, color == ColorSetId_Dark, list, (u32)count, APP_VERSION);
    plExit();
    return app;
}

static bool read_buttons(SbApp *app, PadState *pad) {
    static const struct {
        u64 button;
        int input;
    } MAP[] = {
        {HidNpadButton_AnyLeft, SB_LEFT}, {HidNpadButton_AnyRight, SB_RIGHT},
        {HidNpadButton_AnyUp, SB_UP},     {HidNpadButton_AnyDown, SB_DOWN},
        {HidNpadButton_A, SB_A},          {HidNpadButton_B, SB_B},
        {HidNpadButton_X, SB_X},          {HidNpadButton_Plus, SB_PLUS},
    };
    padUpdate(pad);
    u64 down = padGetButtonsDown(pad);
    for (size_t i = 0; i < sizeof(MAP) / sizeof(MAP[0]); i++)
        if ((down & MAP[i].button) && sb_app_input(app, MAP[i].input, 0, 0)) return true;
    return false;
}

// A tap is a finger that leaves near the place that it touched.
static bool read_touch(SbApp *app) {
    static bool touching, moved;
    static int x, y;
    HidTouchScreenState state = {0};
    if (!hidGetTouchScreenStates(&state, 1)) return false;
    if (state.count > 0) {
        int nx = state.touches[0].x, ny = state.touches[0].y;
        if (!touching) {
            x = nx;
            y = ny;
            moved = false;
        }
        moved |= abs(nx - x) > 24 || abs(ny - y) > 24 || state.count > 1;
        touching = true;
        return false;
    }
    bool tap = touching && !moved;
    touching = false;
    return tap && sb_app_input(app, SB_TAP, x, y);
}

static void run(SbApp *app, bool working, bool alone, bool spanish) {
    u8 *picture = memalign(0x40, WIDTH * HEIGHT * 4);
    Framebuffer fb;
    PadState pad;
    if (!picture) return;
    if (R_FAILED(framebufferCreate(&fb, nwindowGetDefault(), WIDTH, HEIGHT, PIXEL_FORMAT_RGBA_8888, 2)))
        goto end;
    padConfigureInput(1, HidNpadStyleSet_NpadStandard);
    padInitializeDefault(&pad);
    hidInitializeTouchScreen();
    if (R_FAILED(framebufferMakeLinear(&fb))) goto close;
    while (appletMainLoop()) {
        if (read_buttons(app, &pad) || read_touch(app)) break;
        const char *problem = NULL;
        if (!alone)
            problem = spanish ? "El agente en segundo plano no responde. Reinicia la consola."
                              : "The background agent does not answer. Restart the console.";
        else if (!working)
            problem = spanish ? "No se puede usar la tarjeta SD. Reinicia la consola."
                              : "The SD card cannot be used. Restart the console.";
        else if (!g_network)
            problem = spanish ? "Sin conexión. Conecta la consola a tu red."
                              : "No connection. Connect the console to your network.";
        struct in_addr address = {.s_addr = g_address};
        if (!sb_app_draw(app, address.s_addr ? inet_ntoa(address) : NULL, problem, picture)) {
            svcSleepThread(16000000);
            continue;
        }
        u32 stride;
        u8 *out = framebufferBegin(&fb, &stride);
        if (!out) break;
        for (int row = 0; row < HEIGHT; row++)
            memcpy(out + row * stride, picture + row * WIDTH * 4, WIDTH * 4);
        framebufferEnd(&fb);
    }
close:
    framebufferClose(&fb);
end:
    free(picture);
}

int main(void) {
    // Closing the app then waits for the end of `main`, for up to 15 seconds.
    // Without that, the background module would stay stopped.
    appletLockExit();
    bool was_running = module_runs();
    bool alone = stop_module();
    bool spanish = speaks_spanish();
    SetSysDeviceNickName name = console_name();
    nifmInitialize(NifmServiceType_User);

    SbAgent *agent = alone ? sb_agent_new(name.nickname) : NULL;
    SbApp *app = make_app(spanish);
    Thread thread;
    bool working = false;
    if (agent && app) {
        g_network = true;  // until it is known
        working = R_SUCCEEDED(threadCreate(&thread, network_thread, agent, NULL, 0x40000, 0x2C, -2));
        if (working) threadStart(&thread);
    }
    if (app) run(app, working, alone, spanish);
    g_quit = true;
    net_interrupt();
    if (working) {
        threadWaitForExit(&thread);
        threadClose(&thread);
    }
    if (app) sb_app_free(app);
    if (agent) sb_agent_free(agent);
    nifmExit();
    if (alone && (was_running || module_wanted())) start_module();
    appletUnlockExit();
    return 0;
}
