// Disposable probe. See docs/superpowers/plans/2026-12-23-prueba-en-consola.md.
#include <stdio.h>
#include <switch.h>

#include "log.h"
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

typedef struct {
    const char *name;
    void (*run)(void);
} Item;

static const Item ITEMS[] = {
    {"Saves (read only)", screen_saves},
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
