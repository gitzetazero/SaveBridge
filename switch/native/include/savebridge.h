// What the Rust code offers to the C programs, and what it needs from them.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct SbAgent SbAgent;
typedef struct SbApp SbApp;

// ---- Offered: the agent. All its functions are for ONE thread.

// `name` is how the PC will call this console. NULL if the SD card cannot be
// used.
SbAgent *sb_agent_new(const char *name);
void sb_agent_free(SbAgent *a);
// Does what the screen asked for. Call it several times a second between
// connections.
void sb_agent_tick(SbAgent *a);
// Answer to a search message, or 0 if it is something else. `out` holds 64.
uint32_t sb_agent_answer(SbAgent *a, const uint8_t *query, uint32_t len, uint8_t *out);
// Attends one connection until it ends. The caller closes the socket.
void sb_agent_serve(SbAgent *a, int socket);
bool sb_agent_linked(const SbAgent *a);
bool sb_agent_notices(const SbAgent *a);
// Saves received since the last call.
uint32_t sb_agent_received(SbAgent *a);
// True if the PC connected after `since_ms`.
bool sb_agent_seen(const SbAgent *a, uint64_t since_ms);

// ---- Offered: the notices of the module.

#define SB_NOTICE_WIDTH 640
#define SB_NOTICE_HEIGHT 72
enum { SB_NOTICE_RECEIVED, SB_NOTICE_NO_PC };
// Draws one, RGBA4444. `stride` is the bytes from one row to the next.
void sb_notice_draw(int which, bool spanish, uint8_t *pixels, uint32_t stride);

// ---- Offered: the screens. For one thread, which can be another one.

typedef struct {
    const uint8_t *data;
    size_t len;
} SbFont;

enum { SB_LEFT, SB_RIGHT, SB_UP, SB_DOWN, SB_A, SB_B, SB_X, SB_PLUS, SB_TAP };

// NULL if no font can be used. The fonts are copied.
SbApp *sb_app_new(bool spanish, bool dark, const SbFont *fonts, uint32_t count, const char *version);
void sb_app_free(SbApp *a);
// Returns true if the user wants to leave.
bool sb_app_input(SbApp *a, int input, int x, int y);
// Draws 1280x720 RGBA. Returns false, and leaves `rgba` alone, if nothing is
// new. `address` can be NULL.
bool sb_app_draw(SbApp *a, const char *address, const char *problem, uint8_t *rgba);

// The console's answer about a program that does not run.
#define SBC_NO_PROCESS 0x20F

// ---- Needed. Functions that return u32 give 0 or the console's error.

enum { SBC_SAVE, SBC_CARD };

typedef struct {
    uint64_t title;
    uint8_t user[16];
    uint64_t commit;
    uint64_t capacity;
    uint64_t journal;
} SbcSave;

typedef struct {
    uint16_t year;
    uint8_t month, day, hour, minute;
} SbcMoment;

uint64_t sbc_now_ms(void);
int64_t sbc_time(void);
bool sbc_moment(int64_t time, SbcMoment *out);
void sbc_random(void *out, size_t len);
// The memory is full or there is a bug. It must not return.
void sbc_stop(void) __attribute__((noreturn));
void *sbc_alloc(size_t align, size_t size);
void sbc_free(void *p);

// Protect what the agent and the screens share.
void sbc_lock(void);
void sbc_unlock(void);

// Saves of the console's users. Of these titles, or all if `titles` is NULL.
typedef void (*SbcEachSave)(void *context, const SbcSave *save);
uint32_t sbc_saves(const uint64_t *titles, uint32_t count, SbcEachSave each, void *context);
typedef void (*SbcEachUser)(void *context, const uint8_t *user, const char *name);
uint32_t sbc_users(SbcEachUser each, void *context);
// Calls `got` with the name and the picture (JPEG), or not at all if the
// console does not have the game. Both can be NULL.
typedef void (*SbcGotGame)(void *context, const char *name, const uint8_t *jpeg, size_t len);
uint32_t sbc_game(uint64_t title, SbcGotGame got, void *context);
// The open or suspended game, or 0.
uint32_t sbc_open_title(uint64_t *out);
uint32_t sbc_mount(uint64_t title, const uint8_t *user, bool write);
void sbc_unmount(void);
uint32_t sbc_commit(void);

typedef void (*SbcEach)(void *context, const char *name, bool dir, uint64_t size);
uint32_t sbc_list(int root, const char *path, SbcEach each, void *context);
uint32_t sbc_exists(int root, const char *path, bool *out);
uint32_t sbc_read(int root, const char *path, uint64_t offset, void *out, uint32_t len, uint32_t *got);
uint32_t sbc_create(int root, const char *path, uint64_t size);
uint32_t sbc_write(int root, const char *path, uint64_t offset, const void *data, uint32_t len);
uint32_t sbc_create_dir(int root, const char *path);
uint32_t sbc_remove_file(int root, const char *path);
uint32_t sbc_remove_dir_all(int root, const char *path);
uint32_t sbc_rename(int root, const char *from, const char *to);

// All the bytes or false. Each call ends in a bounded time.
bool sbc_recv(int socket, void *out, size_t len);
bool sbc_send(int socket, const void *data, size_t len);
