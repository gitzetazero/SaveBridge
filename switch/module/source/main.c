// The background agent. It starts with the console, so no error may stop the
// console from starting: at worst, it ends. Deleting its folder removes it.
#include <stdatomic.h>
#include <switch.h>

#include "name.h"
#include "net.h"
#include "notice.h"
#include "savebridge.h"

#define HEAP_SIZE (0x1C0000UL)
#define PSC_MODULE_ID ((PscPmModuleId)91)  // not used by the system
// How long the PC has to appear after starting or waking.
#define SEARCH_MS 60000

u32 __nx_applet_type = AppletType_None;
u32 __nx_fs_num_sessions = 1;

static bool g_ready;
static atomic_uint g_wakes;
static atomic_bool g_sleeping;
static PscPmModule g_power;

void __libnx_initheap(void) {
    static u8 heap[HEAP_SIZE];
    extern void *fake_heap_start, *fake_heap_end;
    fake_heap_start = heap;
    fake_heap_end = heap + sizeof(heap);
}

void __appInit(void) {
    if (R_FAILED(smInitialize())) return;
    if (R_SUCCEEDED(setsysInitialize())) {
        SetSysFirmwareVersion fw;
        if (R_SUCCEEDED(setsysGetFirmwareVersion(&fw)))
            hosversionSet(MAKEHOSVERSION(fw.major, fw.minor, fw.micro));
        setsysExit();
    }
    timeInitialize();
    g_ready = R_SUCCEEDED(fsInitialize()) && R_SUCCEEDED(fsdevMountSdmc());
}

void __appExit(void) {
    fsdevUnmountAll();
    fsExit();
    timeExit();
    smExit();
}

// Only acknowledges power changes. The console waits for this before it
// sleeps, so nothing slow may run here.
static void power_thread(void *arg) {
    (void)arg;
    while (R_SUCCEEDED(eventWait(&g_power.event, UINT64_MAX))) {
        PscPmState state;
        u32 flags;
        if (R_FAILED(pscPmModuleGetRequest(&g_power, &state, &flags))) continue;
        if (state == PscPmState_ReadySleep) g_sleeping = true;
        if (state == PscPmState_Awake && g_sleeping) {
            g_sleeping = false;
            g_wakes++;
        }
        pscPmModuleAcknowledge(&g_power, state);
    }
}

static void start_power_thread(void) {
    static Thread thread;
    if (R_FAILED(pscmInitialize())) return;
    if (R_FAILED(pscmGetPmModule(&g_power, PSC_MODULE_ID, NULL, 0, true))) return;
    Result rc = threadCreate(&thread, power_thread, NULL, NULL, 0x4000, 0x2B, -2);
    if (R_SUCCEEDED(rc)) rc = threadStart(&thread);
    if (R_FAILED(rc)) {
        // Without the thread nobody would acknowledge, and sleep would hang.
        pscPmModuleFinalize(&g_power);
        pscPmModuleClose(&g_power);
    }
}

int main(void) {
    if (!g_ready) return 0;
    bool spanish = speaks_spanish();
    SetSysDeviceNickName name = console_name();
    // At start the card or the clock can need a moment.
    SbAgent *agent = NULL;
    for (int i = 0; !agent && i < 10; i++) {
        agent = sb_agent_new(name.nickname);
        if (!agent) svcSleepThread(1000000000);
    }
    if (!agent || R_FAILED(nifmInitialize(NifmServiceType_User))) return 0;
    start_power_thread();
    notice_init();

    Net net = NET_CLOSED;
    unsigned wakes = g_wakes;
    // The time without network does not count, as the PC cannot be seen then.
    u64 start = sbc_now_ms(), last = start, waited = 0;
    bool searching = true;
    while (true) {
        if (g_sleeping) {
            svcSleepThread(200000000);
            continue;
        }
        if (g_wakes != wakes) {
            wakes = g_wakes;
            net_close(&net);
            start = last = sbc_now_ms();
            waited = 0;
            searching = true;
        }
        sb_agent_tick(agent);
        bool online = net_attend(&net, agent, 500);
        u64 now = sbc_now_ms();
        if (online) waited += now - last;
        last = now;
        // Nobody is told about the PC when there is no PC to look for.
        bool notices = sb_agent_notices(agent) && !g_sleeping;
        if (sb_agent_received(agent) && notices) notice_show(SB_NOTICE_RECEIVED, spanish);
        if (searching && sb_agent_seen(agent, start)) searching = false;
        if (searching && waited > SEARCH_MS) {
            searching = false;
            if (notices && sb_agent_linked(agent)) notice_show(SB_NOTICE_NO_PC, spanish);
        }
    }
}
