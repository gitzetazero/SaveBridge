// Disposable background probe. Every error is logged and skipped, so it must
// never stop the console from starting. Remove it by deleting its folder.
#include <stdatomic.h>
#include <stdio.h>
#include <string.h>
#include <switch.h>

#include "log.h"
#include "notice.h"
#include "sbp.h"

#define HEAP_SIZE (1UL << 20)
#define NETWORK_TIMEOUT_MS 60000
#define PSC_MODULE_ID ((PscPmModuleId)91)  // not used by the system

u32 __nx_applet_type = AppletType_None;
u32 __nx_fs_num_sessions = 1;

static bool g_ready;
static atomic_uint g_wakes;
static _Atomic u64 g_wake_tick;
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
    g_ready = R_SUCCEEDED(fsInitialize()) && R_SUCCEEDED(fsdevMountSdmc());
}

void __appExit(void) {
    fsdevUnmountAll();
    fsExit();
    smExit();
}

static u64 ms_since(u64 start) {
    return armTicksToNs(armGetSystemTick() - start) / 1000000;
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
            g_wake_tick = armGetSystemTick();
            g_sleeping = false;
            g_wakes++;
        }
        pscPmModuleAcknowledge(&g_power, state);
    }
}

static void start_power_thread(void) {
    static Thread thread;
    Result rc = pscmInitialize();
    if (R_SUCCEEDED(rc)) rc = pscmGetPmModule(&g_power, PSC_MODULE_ID, NULL, 0, true);
    if (R_FAILED(rc)) {
        log_line("module: sleep tracking unavailable 0x%x", rc);
        return;
    }
    rc = threadCreate(&thread, power_thread, NULL, NULL, 0x4000, 0x2B, -2);
    if (R_SUCCEEDED(rc)) rc = threadStart(&thread);
    if (R_FAILED(rc)) {
        // Without the thread nobody would acknowledge, and sleep would hang.
        pscPmModuleFinalize(&g_power);
        pscPmModuleClose(&g_power);
        log_line("module: sleep thread failed 0x%x", rc);
    }
}

static void log_memory(const char *when) {
    u64 total = 0, used = 0;
    Result rc = svcGetSystemInfo(&total, SystemInfoType_TotalPhysicalMemorySize, INVALID_HANDLE,
                                 PhysicalMemorySystemInfo_System);
    if (R_SUCCEEDED(rc))
        rc = svcGetSystemInfo(&used, SystemInfoType_UsedPhysicalMemorySize, INVALID_HANDLE,
                              PhysicalMemorySystemInfo_System);
    log_line("module: memory %s: rc=0x%x total=%lu KB used=%lu KB free=%lu KB", when, rc,
             total >> 10, used >> 10, (total - used) >> 10);
}

static bool step(SbpSession *from, SbpSession *to) {
    static u8 msg[1024], plain[1024];
    int32_t n = sbp_write(from, plain, 0, msg, sizeof(msg));
    return n >= 0 && sbp_read(to, msg, n, plain, sizeof(plain)) >= 0;
}

static void test_encryption(void) {
    char code[SBP_CODE_LEN + 1];
    sbp_new_code(code);
    u64 start = armGetSystemTick();
    SbpSession *a = sbp_initiator_new(code), *b = sbp_responder_new(code);
    bool ok = a && b && step(a, b) && step(b, a) && step(a, b) && sbp_is_ready(a) &&
              sbp_is_ready(b) && step(a, b);
    log_memory("during encryption");
    sbp_free(a);
    sbp_free(b);
    log_line("module: encryption %s in %lu ms", ok ? "PASS" : "FAIL", ms_since(start));
}

static void test_sockets(void) {
    const SocketInitConfig config = {
        .tcp_tx_buf_size = 0x4000,
        .tcp_rx_buf_size = 0x8000,
        .udp_tx_buf_size = 0x2400,
        .udp_rx_buf_size = 0xA500,
        .sb_efficiency = 2,
        .num_bsd_sessions = 2,
        .bsd_service_type = BsdServiceType_User,
    };
    Result rc = socketInitialize(&config);
    log_memory("with sockets");
    log_line("module: sockets 0x%x", rc);
    if (R_SUCCEEDED(rc)) socketExit();
}

static bool connected(void) {
    NifmInternetConnectionType type;
    NifmInternetConnectionStatus status;
    u32 strength;
    return R_SUCCEEDED(nifmGetInternetConnectionStatus(&type, &strength, &status)) &&
           status == NifmInternetConnectionStatus_Connected;
}

// Measures from start. The timeout counts from now, because the clock may
// already run while the bootloader waits. Stops if the console sleeps again.
static bool wait_for_network(const char *after, u64 start) {
    u64 begin = armGetSystemTick();
    while (ms_since(begin) < NETWORK_TIMEOUT_MS && !g_sleeping) {
        if (connected()) {
            log_line("module: network ready %lu ms after %s", ms_since(start), after);
            return true;
        }
        svcSleepThread(500000000);
    }
    log_line("module: network: %s after %s", g_sleeping ? "slept" : "none", after);
    return false;
}

// The session is closed each time, because pm:dmnt allows very few.
static bool game_open(void) {
    u64 pid = 0;
    if (R_FAILED(pmdmntInitialize())) return false;
    bool open = R_SUCCEEDED(pmdmntGetApplicationProcessId(&pid));
    pmdmntExit();
    return open;
}

int main(void) {
    if (!g_ready || !log_open()) return 0;
    log_memory("at start");
    start_power_thread();
    test_encryption();
    notice_init();

    Result nifm = nifmInitialize(NifmServiceType_User);
    if (R_FAILED(nifm)) log_line("module: network service 0x%x", nifm);
    else if (wait_for_network("module start", armGetSystemTick())) test_sockets();

    unsigned wakes = 0;
    bool was_open = false;
    while (true) {
        svcSleepThread(1000000000);
        if (g_sleeping) continue;
        unsigned now = g_wakes;
        if (now != wakes) {
            wakes = now;
            log_line("module: awake");
            if (R_SUCCEEDED(nifm) && wait_for_network("waking", g_wake_tick)) notice_show();
        }
        bool open = game_open();
        if (open != was_open) {
            was_open = open;
            log_line("module: game %s", open ? "opened" : "closed");
            if (open) {
                svcSleepThread(8000000000);
                log_memory("with a game open");
                if (!g_sleeping) notice_show();
            }
        }
    }
}
