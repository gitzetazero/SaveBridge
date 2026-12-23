// Disposable probe. See docs/superpowers/plans/2026-12-23-prueba-en-consola.md.
#include <arpa/inet.h>
#include <stdio.h>
#include <unistd.h>
#include <switch.h>

#include "commit.h"
#include "log.h"
#include "net.h"
#include "saves.h"
#include "sbp.h"

#define MAX_SAVES 256
#define ROWS 30

static PadState g_pad;

static u64 buttons(void) {
    consoleUpdate(NULL);
    padUpdate(&g_pad);
    return padGetButtonsDown(&g_pad);
}

static void wait_for_b(void) {
    printf("\nB back\n");
    while (appletMainLoop() && !(buttons() & HidNpadButton_B)) {
    }
}

// Moves the cursor and reports whether the screen must be redrawn.
static bool move(u64 down, size_t count, size_t *cursor) {
    if (count && (down & HidNpadButton_AnyDown)) *cursor = (*cursor + 1) % count;
    else if (count && (down & HidNpadButton_AnyUp)) *cursor = (*cursor + count - 1) % count;
    else return false;
    return true;
}

static void inspect_save(const FsSaveDataInfo *info) {
    FsSaveDataExtraData extra = {0};
    Result read = saves_extra(info, &extra);
    Result open = saves_try_open(info);
    u64 pid = 0;
    bool running = R_SUCCEEDED(pmdmntGetApplicationProcessId(&pid));

    consoleClear();
    printf("Game     %016lx\n", info->application_id);
    if (R_SUCCEEDED(read)) {
        printf("Size     %ld MB, journal %ld MB\nCommit   %016lx\nTime     %lu\n",
               extra.data_size >> 20, extra.journal_size >> 20, extra.commit_id, extra.timestamp);
    } else {
        printf("Details  error 0x%x\n", read);
    }
    printf("Open     0x%x\nGame open: %s\n", open, running ? "yes" : "no");
    bool logged = log_line(
        "save %016lx read=0x%x size=%ld journal=%ld commit=%016lx time=%lu open=0x%x game_open=%d",
        info->application_id, read, extra.data_size, extra.journal_size, extra.commit_id,
        extra.timestamp, open, running);
    printf("Log      %s\n", logged ? "saved" : "CANNOT WRITE");
    wait_for_b();
}

static void screen_saves(void) {
    static FsSaveDataInfo saves[MAX_SAVES];
    size_t count = 0, cursor = 0;
    Result rc = saves_list(saves, MAX_SAVES, &count);
    bool redraw = true;
    while (appletMainLoop()) {
        if (redraw) {
            consoleClear();
            printf("Saves: %zu (list 0x%x)   A inspect and log   B back\n\n", count, rc);
            for (size_t i = cursor / ROWS * ROWS; i < count && i < (cursor / ROWS + 1) * ROWS; i++)
                printf("%c %016lx\n", i == cursor ? '>' : ' ', saves[i].application_id);
        }
        u64 down = buttons();
        if (down & HidNpadButton_B) return;
        redraw = move(down, count, &cursor);
        if ((down & HidNpadButton_A) && count) {
            inspect_save(&saves[cursor]);
            redraw = true;
        }
    }
}

// The write tests need a working log, because one of them cuts the power.
static bool start_write_test(const char *name) {
    consoleClear();
    printf("%s\n\n", name);
    if (!log_line("%s: begin", name)) {
        printf("Cannot write the log, so this test is disabled.\n");
        wait_for_b();
        return false;
    }
    printf("Working...\n");
    consoleUpdate(NULL);
    return true;
}

static void finish_check(const char *name, Result rc, int expected) {
    int found = commit_check();
    bool pass = R_SUCCEEDED(rc) && found == expected;
    printf("Result 0x%x\nFound  %d, expected %d\n%s\n", rc, found, expected, pass ? "PASS" : "FAIL");
    if (!log_line("%s: rc=0x%x found=%d expected=%d %s", name, rc, found, expected,
                  pass ? "PASS" : "FAIL"))
        printf("CANNOT WRITE LOG\n");
}

static Result prepare(void) {
    AccountUid uid;
    s32 total = 0;
    Result rc = accountInitialize(AccountServiceType_System);
    if (R_FAILED(rc)) return rc;
    rc = accountListAllUsers(&uid, 1, &total);
    accountExit();
    if (R_SUCCEEDED(rc) && total == 0) rc = MAKERESULT(Module_Libnx, LibnxError_NotFound);
    return R_SUCCEEDED(rc) ? commit_prepare(uid) : rc;
}

static void test_normal(void) {
    const char *name = "1 normal";
    if (!start_write_test(name)) return;
    Result rc = prepare();
    u64 before = commit_id(), start = armGetSystemTick();
    if (R_SUCCEEDED(rc)) rc = commit_replace(0xA1, true);
    u64 ms = armTicksToNs(armGetSystemTick() - start) / 1000000, after = commit_id();
    printf("Time   %lu ms\nCommit %016lx -> %016lx\n", ms, before, after);
    log_line("%s: ms=%lu commit %016lx -> %016lx", name, ms, before, after);
    finish_check(name, rc, 0xA1);
    wait_for_b();
}

static void test_uncommitted(void) {
    const char *name = "2 uncommitted";
    if (!start_write_test(name)) return;
    u64 before = commit_id();
    Result rc = commit_replace(0xB2, false);
    log_line("%s: commit %016lx -> %016lx", name, before, commit_id());
    finish_check(name, rc, 0xA1);
    wait_for_b();
}

// Left behind by a power cut. Holds the number of the test that was running.
#define CUT_MARKER "sdmc:/switch/savebridge-probe/cut.tmp"

static bool mark_cut(char test) {
    FILE *f = fopen(CUT_MARKER, "w");
    if (!f) return false;
    bool ok = fputc(test, f) != EOF && fflush(f) == 0 && fsync(fileno(f)) == 0;
    return fclose(f) == 0 && ok;
}

static bool is_whole(int fill) {
    return fill == 0xA1 || fill == 0xD4;
}

// Keeps writing until the power goes. Test 3 never commits. Test 5 commits
// two complete saves in turn, so the cut can land inside a commit.
static void cut_power(const char *name, char test, bool commit) {
    if (!start_write_test(name)) return;
    if (!is_whole(commit_check()) || (!commit && commit_check() != 0xA1)) {
        printf("Run test 1 first.\n");
        wait_for_b();
        return;
    }
    if (!mark_cut(test)) {
        printf("Cannot write to the SD card.\n");
        wait_for_b();
        return;
    }
    printf("The console is now writing without pause.\n\n"
           "HOLD THE POWER BUTTON until the screen goes black (about 15 seconds).\n"
           "A menu will appear: ignore it, do NOT choose 'Turn off', keep holding.\n\n"
           "Then start the console and run '4 After a power cut'.\n");
    consoleUpdate(NULL);
    Result rc = 0;
    for (unsigned i = 0; appletMainLoop() && R_SUCCEEDED(rc); i++)
        rc = commit_replace(!commit ? 0xC3 : i % 2 ? 0xA1 : 0xD4, commit);
    unlink(CUT_MARKER);
    printf("\nStopped without a power cut: 0x%x\n", rc);
    log_line("%s: stopped without a cut rc=0x%x", name, rc);
    wait_for_b();
}

static void test_power_cut(void) {
    cut_power("3 power cut", '3', false);
}

static void test_power_cut_commit(void) {
    cut_power("5 power cut while committing", '5', true);
}

static void test_after_power_cut(void) {
    const char *name = "4 after power cut";
    if (!start_write_test(name)) return;
    FILE *f = fopen(CUT_MARKER, "r");
    int test = f ? fgetc(f) : EOF;
    if (f) fclose(f);
    if (test != '3' && test != '5') {
        printf("NOT VALID: no power cut happened during test 3 or 5.\n");
        log_line("%s: not valid, no cut", name);
        wait_for_b();
        return;
    }
    int found = commit_check();
    bool pass = test == '3' ? found == 0xA1 : is_whole(found);
    printf("After test %c: found %d\n%s\n\nOnly valid if you held the button until it went black.\n",
           test, found, pass ? "PASS" : "FAIL");
    if (log_line("%s: test=%c found=%d %s", name, test, found, pass ? "PASS" : "FAIL"))
        unlink(CUT_MARKER);
    else
        printf("CANNOT WRITE LOG\n");
    wait_for_b();
}

static void test_clean(void) {
    const char *name = "6 delete test save";
    if (!start_write_test(name)) return;
    Result rc = commit_remove();
    printf("Result 0x%x\n%s\n", rc, R_SUCCEEDED(rc) ? "PASS" : "FAIL");
    log_line("%s: rc=0x%x", name, rc);
    wait_for_b();
}

// The code is only shown on screen, never logged.
static void draw_network(const char *code, const char *last) {
    struct in_addr address = {.s_addr = gethostid()};
    consoleClear();
    printf("Encrypted transfer\n\nOn the PC run:\n\n  .\\peer.exe %.4s-%.4s-%.4s-%.4s\n\n", code, code + 4,
           code + 8, code + 12);
    printf("If it cannot find the console, add this address: %s\n\n%s\n\nB back\n",
           inet_ntoa(address), last);
}

static void screen_network(void) {
    consoleClear();
    Result rc = socketInitializeDefault();
    NetServer server = {-1, -1};
    if (R_FAILED(rc) || !net_open(&server)) {
        printf("Cannot open the network: 0x%x\n", rc);
        log_line("network: open failed rc=0x%x", rc);
        if (R_SUCCEEDED(rc)) socketExit();
        wait_for_b();
        return;
    }
    char code[SBP_CODE_LEN + 1], last[128] = "Waiting for the PC";
    sbp_new_code(code);
    draw_network(code, last);
    while (appletMainLoop() && !(buttons() & HidNpadButton_B)) {
        int s = net_wait(&server, 50);
        if (s < 0) continue;
        NetResult r = net_echo(s, code);
        snprintf(last, sizeof(last), "%s (%s): handshake %lu ms, receive %lu ms, send %lu ms",
                 r.ok ? "PASS" : "FAIL", r.step, r.handshake_ms, r.receive_ms, r.send_ms);
        log_line("network: %s", last);
        sbp_new_code(code);  // each code works for one attempt
        draw_network(code, last);
    }
    net_close(&server);
    socketExit();
}

typedef struct {
    const char *name;
    void (*run)(void);
} Item;

static const Item ITEMS[] = {
    {"Saves (read only)", screen_saves},
    {"1 Replace the test save", test_normal},
    {"2 Replace without committing", test_uncommitted},
    {"3 Power cut", test_power_cut},
    {"4 After a power cut", test_after_power_cut},
    {"5 Power cut while committing", test_power_cut_commit},
    {"6 Delete the test save", test_clean},
    {"Encrypted transfer", screen_network},
};
#define ITEM_COUNT (sizeof(ITEMS) / sizeof(ITEMS[0]))

int main(void) {
    consoleInit(NULL);
    padConfigureInput(1, HidNpadStyleSet_NpadStandard);
    padInitializeDefault(&g_pad);
    Result pm = pmdmntInitialize();
    bool can_log = log_open();

    size_t cursor = 0;
    bool redraw = true;
    while (appletMainLoop()) {
        if (redraw) {
            consoleClear();
            printf("SaveBridge probe   Rust library %u   Log %s\n", sbp_version(),
                   can_log ? "ok" : "CANNOT WRITE");
            if (R_FAILED(pm)) printf("Cannot detect open games: 0x%x\n", pm);
            printf("\n");
            for (size_t i = 0; i < ITEM_COUNT; i++)
                printf("%c %s\n", i == cursor ? '>' : ' ', ITEMS[i].name);
            printf("\nA select   + exit\n");
        }
        u64 down = buttons();
        if (down & HidNpadButton_Plus) break;
        redraw = move(down, ITEM_COUNT, &cursor);
        if (down & HidNpadButton_A) {
            ITEMS[cursor].run();
            redraw = true;
        }
    }
    if (R_SUCCEEDED(pm)) pmdmntExit();
    consoleExit(NULL);
    return 0;
}
