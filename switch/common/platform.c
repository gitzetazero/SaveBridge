// What the Rust code needs from the console. See savebridge.h.
#include <stddef.h>
#include <malloc.h>
#include <stdlib.h>
#include <string.h>
#include <switch.h>

#include "savebridge.h"

#define NO_PROCESS SBC_NO_PROCESS
#define PATH_NOT_FOUND MAKERESULT(2, 1)
#define TOO_LONG MAKERESULT(Module_Libnx, LibnxError_BadInput)

static Mutex g_lock;
static FsFileSystem g_save;

void sbc_lock(void) { mutexLock(&g_lock); }
void sbc_unlock(void) { mutexUnlock(&g_lock); }

void *sbc_alloc(size_t align, size_t size) { return memalign(align, size); }
void sbc_free(void *p) { free(p); }

// Leaves quietly: a crash report would cover the game that is open.
void sbc_stop(void) { svcExitProcess(); }

uint64_t sbc_now_ms(void) { return armTicksToNs(armGetSystemTick()) / 1000000; }

int64_t sbc_time(void) {
    u64 now = 0;
    return R_SUCCEEDED(timeGetCurrentTime(TimeType_Default, &now)) ? (int64_t)now : 0;
}

bool sbc_moment(int64_t time, SbcMoment *out) {
    TimeCalendarTime c;
    TimeCalendarAdditionalInfo info;
    if (time <= 0 || R_FAILED(timeToCalendarTimeWithMyRule((u64)time, &c, &info))) return false;
    *out = (SbcMoment){c.year, c.month, c.day, c.hour, c.minute};
    return true;
}

void sbc_random(void *out, size_t len) { randomGet(out, len); }

static uint32_t describe(const FsSaveDataInfo *info, SbcSave *out) {
    FsSaveDataExtraData extra = {0};
    Result rc = fsReadSaveDataFileSystemExtraDataBySaveDataSpaceId(
        &extra, sizeof(extra), (FsSaveDataSpaceId)info->save_data_space_id, info->save_data_id);
    *out = (SbcSave){
        .title = info->application_id,
        .commit = extra.commit_id,
        .capacity = extra.data_size,
        .journal = extra.journal_size,
    };
    memcpy(out->user, &info->uid, sizeof(out->user));
    return rc;
}

static bool wanted(uint64_t title, const uint64_t *titles, uint32_t count) {
    if (!titles) return title != 0;
    for (uint32_t i = 0; i < count; i++)
        if (titles[i] == title) return true;
    return false;
}

uint32_t sbc_saves(const uint64_t *titles, uint32_t count, SbcEachSave each, void *context) {
    FsSaveDataInfoReader reader;
    Result rc = fsOpenSaveDataInfoReader(&reader, FsSaveDataSpaceId_User);
    if (R_FAILED(rc)) return rc;
    while (true) {
        FsSaveDataInfo info;
        s64 read = 0;
        rc = fsSaveDataInfoReaderRead(&reader, &info, 1, &read);
        if (R_FAILED(rc) || read == 0) break;
        // Only the ones that `sbc_mount` opens.
        if (info.save_data_type != FsSaveDataType_Account || info.save_data_index != 0 ||
            info.save_data_rank != FsSaveDataRank_Primary ||
            !wanted(info.application_id, titles, count))
            continue;
        SbcSave save;
        // A damaged one has no size, so nothing fits in it. It is offered only
        // to whoever uses it already.
        if (R_SUCCEEDED(describe(&info, &save)) || titles) each(context, &save);
    }
    fsSaveDataInfoReaderClose(&reader);
    return rc;
}

// The sessions are closed each time, because the console allows very few.
uint32_t sbc_users(SbcEachUser each, void *context) {
    AccountUid users[ACC_USER_LIST_SIZE];
    s32 count = 0;
    Result rc = accountInitialize(AccountServiceType_System);
    if (R_FAILED(rc)) return rc;
    rc = accountListAllUsers(users, ACC_USER_LIST_SIZE, &count);
    for (s32 i = 0; R_SUCCEEDED(rc) && i < count; i++) {
        AccountProfile profile;
        AccountProfileBase base;
        // Without its name it still has saves, so it is not a failure.
        if (R_FAILED(accountGetProfile(&profile, users[i]))) continue;
        if (R_SUCCEEDED(accountProfileGet(&profile, NULL, &base))) {
            char name[sizeof(base.nickname) + 1] = {0};
            memcpy(name, base.nickname, sizeof(base.nickname));
            each(context, (const uint8_t *)&users[i], name);
        }
        accountProfileClose(&profile);
    }
    accountExit();
    return rc;
}

// How the names are stored, since firmware 21. This libnx has no field for it.
#define TITLES_FORMAT 0x3215
_Static_assert(offsetof(NacpStruct, neighbor_detection_client_configuration) == TITLES_FORMAT + 3,
               "the fields have moved");

uint32_t sbc_game(uint64_t title, SbcGotGame got, void *context) {
    NsApplicationControlData *data = malloc(sizeof(*data));
    if (!data) return MAKERESULT(Module_Libnx, LibnxError_OutOfMemory);
    Result rc = nsInitialize();
    if (R_FAILED(rc)) {
        free(data);
        return rc;
    }
    u64 size = 0;
    // It fails for a deleted game, which is not a problem.
    if (R_SUCCEEDED(nsGetApplicationControlData(NsApplicationControlSource_Storage, title, data,
                                                sizeof(*data), &size)) &&
        size >= sizeof(data->nacp) && size <= sizeof(*data)) {
        NacpLanguageEntry *entry = NULL;
        const char *name = NULL;
        // Any other format is compressed.
        if (((const u8 *)&data->nacp)[TITLES_FORMAT] == 0 &&
            R_SUCCEEDED(nsGetApplicationDesiredLanguage(&data->nacp, &entry)) && entry) {
            entry->name[sizeof(entry->name) - 1] = 0;
            name = entry->name;
        }
        size_t icon = size - sizeof(data->nacp);
        got(context, name, icon ? data->icon : NULL, icon);
    }
    nsExit();
    free(data);
    return 0;
}

// The sessions are closed each time, because the console allows very few.
uint32_t sbc_open_title(uint64_t *out) {
    *out = 0;
    u64 pid = 0;
    Result rc = pmdmntInitialize();
    if (R_FAILED(rc)) return rc;
    rc = pmdmntGetApplicationProcessId(&pid);
    pmdmntExit();
    if (rc == NO_PROCESS) return 0;
    if (R_FAILED(rc)) return rc;
    rc = pminfoInitialize();
    if (R_FAILED(rc)) return rc;
    rc = pminfoGetProgramId(out, pid);
    pminfoExit();
    // It can close between both questions.
    if (rc == NO_PROCESS) {
        *out = 0;
        return 0;
    }
    // Some games have several programs, numbered from the title.
    *out &= ~0xFFFUL;
    return rc;
}

uint32_t sbc_mount(uint64_t title, const uint8_t *user, bool write) {
    FsSaveDataAttribute attr = {
        .application_id = title,
        .save_data_type = FsSaveDataType_Account,
    };
    memcpy(&attr.uid, user, sizeof(attr.uid));
    return write ? fsOpenSaveDataFileSystem(&g_save, FsSaveDataSpaceId_User, &attr)
                 : fsOpenReadOnlySaveDataFileSystem(&g_save, FsSaveDataSpaceId_User, &attr);
}

void sbc_unmount(void) { fsFsClose(&g_save); }
uint32_t sbc_commit(void) { return fsFsCommit(&g_save); }

static FsFileSystem *root_of(int root) {
    return root == SBC_SAVE ? &g_save : fsdevGetDeviceFileSystem("sdmc");
}

// The console reads the whole buffer, not only the text.
static bool copy_path(char out[FS_MAX_PATH], const char *path) {
    size_t len = strlen(path);
    if (len >= FS_MAX_PATH) return false;
    memset(out, 0, FS_MAX_PATH);
    memcpy(out, path, len);
    return true;
}

#define PATH(name, from)     \
    char name[FS_MAX_PATH];  \
    if (!copy_path(name, from)) return TOO_LONG

uint32_t sbc_list(int root, const char *from, SbcEach each, void *context) {
    PATH(path, from);
    FsDir dir;
    Result rc = fsFsOpenDirectory(root_of(root), path, FsDirOpenMode_ReadDirs | FsDirOpenMode_ReadFiles,
                                  &dir);
    if (R_FAILED(rc)) return rc;
    while (true) {
        FsDirectoryEntry entry;
        s64 read = 0;
        rc = fsDirRead(&dir, &read, 1, &entry);
        if (R_FAILED(rc) || read == 0) break;
        each(context, entry.name, entry.type == FsDirEntryType_Dir, (uint64_t)entry.file_size);
    }
    fsDirClose(&dir);
    return rc;
}

uint32_t sbc_exists(int root, const char *from, bool *out) {
    PATH(path, from);
    FsDirEntryType type;
    Result rc = fsFsGetEntryType(root_of(root), path, &type);
    *out = R_SUCCEEDED(rc);
    return rc == PATH_NOT_FOUND ? 0 : rc;
}

uint32_t sbc_read(int root, const char *from, uint64_t offset, void *out, uint32_t len,
                  uint32_t *got) {
    *got = 0;
    PATH(path, from);
    FsFile file;
    Result rc = fsFsOpenFile(root_of(root), path, FsOpenMode_Read, &file);
    if (R_FAILED(rc)) return rc;
    // Asking for something after the end is an error on the console.
    s64 size = 0;
    rc = fsFileGetSize(&file, &size);
    if (R_SUCCEEDED(rc) && offset < (uint64_t)size) {
        u64 n = 0;
        rc = fsFileRead(&file, (s64)offset, out, len, FsReadOption_None, &n);
        *got = (uint32_t)n;
    }
    fsFileClose(&file);
    return rc;
}

uint32_t sbc_create(int root, const char *from, uint64_t size) {
    PATH(path, from);
    return fsFsCreateFile(root_of(root), path, (s64)size, 0);
}

uint32_t sbc_write(int root, const char *from, uint64_t offset, const void *data, uint32_t len) {
    PATH(path, from);
    FsFile file;
    // In a save the files already have their size, so growing is a mistake.
    u32 mode = root == SBC_CARD ? FsOpenMode_Write | FsOpenMode_Append : FsOpenMode_Write;
    Result rc = fsFsOpenFile(root_of(root), path, mode, &file);
    if (R_FAILED(rc)) return rc;
    rc = fsFileWrite(&file, (s64)offset, data, len, FsWriteOption_Flush);
    fsFileClose(&file);
    return rc;
}

uint32_t sbc_create_dir(int root, const char *from) {
    PATH(path, from);
    return fsFsCreateDirectory(root_of(root), path);
}

uint32_t sbc_remove_file(int root, const char *from) {
    PATH(path, from);
    return fsFsDeleteFile(root_of(root), path);
}

uint32_t sbc_remove_dir_all(int root, const char *from) {
    PATH(path, from);
    return fsFsDeleteDirectoryRecursively(root_of(root), path);
}

uint32_t sbc_rename(int root, const char *from, const char *to) {
    PATH(a, from);
    PATH(b, to);
    return fsFsRenameFile(root_of(root), a, b);
}
