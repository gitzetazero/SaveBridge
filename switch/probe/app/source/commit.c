#include "commit.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "saves.h"

#define PROBE_ID 0x0500536176654272UL
#define SAVE_SIZE (64L << 20)
#define JOURNAL_SIZE (32L << 20)
#define FILE_COUNT 7
#define FILE_SIZE 1187845L  // seven files: 8,314,915 bytes
#define CHUNK (256UL << 10)

#define NOT_OURS MAKERESULT(Module_Libnx, LibnxError_BadInput)
#define NOT_FOUND MAKERESULT(Module_Libnx, LibnxError_NotFound)
#define NO_MEMORY MAKERESULT(Module_Libnx, LibnxError_OutOfMemory)

static const char *const DIRS[] = {"/B00", "/G00", "/S00"};
static const char *const FILES[FILE_COUNT] = {
    "/B00/A.BIN", "/B00/B.BIN", "/B00/C.BIN", "/G00/A.BIN",
    "/G00/B.BIN", "/G00/C.BIN", "/S00/A.BIN",
};

// Finds the probe's save. Both the title and the owner must match.
static Result find(FsSaveDataInfo *out, FsSaveDataExtraData *extra) {
    static FsSaveDataInfo all[256];
    size_t count;
    Result rc = saves_list(all, 256, &count);
    if (R_FAILED(rc)) return rc;
    for (size_t i = 0; i < count; i++) {
        if (all[i].application_id != PROBE_ID) continue;
        rc = saves_extra(&all[i], extra);
        if (R_FAILED(rc)) return rc;
        if (extra->owner_id != PROBE_ID || extra->attr.application_id != PROBE_ID) return NOT_OURS;
        *out = all[i];
        return 0;
    }
    return NOT_FOUND;
}

static Result open_save(FsFileSystem *fs, bool write) {
    FsSaveDataInfo info;
    FsSaveDataExtraData extra;
    Result rc = find(&info, &extra);
    if (R_FAILED(rc)) return rc;
    FsSaveDataAttribute attr = {
        .application_id = PROBE_ID,
        .uid = info.uid,
        .save_data_type = FsSaveDataType_Account,
    };
    return write ? fsOpenSaveDataFileSystem(fs, FsSaveDataSpaceId_User, &attr)
                 : fsOpenReadOnlySaveDataFileSystem(fs, FsSaveDataSpaceId_User, &attr);
}

Result commit_prepare(AccountUid uid) {
    FsSaveDataInfo info;
    FsSaveDataExtraData extra;
    Result rc = find(&info, &extra);
    if (rc != NOT_FOUND) return rc;
    FsSaveDataAttribute attr = {
        .application_id = PROBE_ID,
        .uid = uid,
        .save_data_type = FsSaveDataType_Account,
    };
    FsSaveDataCreationInfo creation = {
        .save_data_size = SAVE_SIZE,
        .journal_size = JOURNAL_SIZE,
        .available_size = 0x4000,
        .owner_id = PROBE_ID,
        .save_data_space_id = FsSaveDataSpaceId_User,
    };
    FsSaveDataMetaInfo meta = {.size = 0x40060, .type = FsSaveDataMetaType_Thumbnail};
    return fsCreateSaveDataFileSystem(&attr, &creation, &meta);
}

static Result write_file(FsFileSystem *fs, const char *name, const u8 *buf) {
    char path[FS_MAX_PATH] = {0};
    snprintf(path, sizeof(path), "%s", name);
    Result rc = fsFsCreateFile(fs, path, FILE_SIZE, 0);
    if (R_FAILED(rc)) return rc;
    FsFile file;
    rc = fsFsOpenFile(fs, path, FsOpenMode_Write, &file);
    if (R_FAILED(rc)) return rc;
    for (s64 off = 0; R_SUCCEEDED(rc) && off < FILE_SIZE; off += CHUNK) {
        u64 n = FILE_SIZE - off < (s64)CHUNK ? (u64)(FILE_SIZE - off) : CHUNK;
        rc = fsFileWrite(&file, off, buf, n, FsWriteOption_None);
    }
    if (R_SUCCEEDED(rc)) rc = fsFileFlush(&file);
    fsFileClose(&file);
    return rc;
}

Result commit_replace(uint8_t fill, bool commit) {
    u8 *buf = malloc(CHUNK);
    if (!buf) return NO_MEMORY;
    memset(buf, fill, CHUNK);
    FsFileSystem fs;
    Result rc = open_save(&fs, true);
    if (R_SUCCEEDED(rc)) {
        char path[FS_MAX_PATH] = "/";
        rc = fsFsCleanDirectoryRecursively(&fs, path);
        for (size_t i = 0; R_SUCCEEDED(rc) && i < 3; i++) {
            snprintf(path, sizeof(path), "%s", DIRS[i]);
            rc = fsFsCreateDirectory(&fs, path);
        }
        for (size_t i = 0; R_SUCCEEDED(rc) && i < FILE_COUNT; i++) rc = write_file(&fs, FILES[i], buf);
        if (R_SUCCEEDED(rc) && commit) rc = fsFsCommit(&fs);
        fsFsClose(&fs);
    }
    free(buf);
    return rc;
}

static int check_file(FsFileSystem *fs, const char *name, int expected, u8 *buf) {
    char path[FS_MAX_PATH] = {0};
    snprintf(path, sizeof(path), "%s", name);
    FsFile file;
    if (R_FAILED(fsFsOpenFile(fs, path, FsOpenMode_Read, &file))) return -1;
    s64 size = 0;
    int result = expected;
    if (R_FAILED(fsFileGetSize(&file, &size)) || size != FILE_SIZE) result = -1;
    for (s64 off = 0; result != -1 && off < FILE_SIZE;) {
        u64 n = 0;
        if (R_FAILED(fsFileRead(&file, off, buf, CHUNK, FsReadOption_None, &n)) || n == 0) {
            result = -1;
            break;
        }
        if (result == -3) result = buf[0];
        for (u64 i = 0; i < n; i++)
            if (buf[i] != result) {
                result = -1;
                break;
            }
        off += n;
    }
    fsFileClose(&file);
    return result;
}

int commit_check(void) {
    u8 *buf = malloc(CHUNK);
    if (!buf) return -2;
    FsFileSystem fs;
    int result = -2;
    if (R_SUCCEEDED(open_save(&fs, false))) {
        result = -3;  // no fill byte seen yet
        for (size_t i = 0; i < FILE_COUNT && result != -1; i++)
            result = check_file(&fs, FILES[i], result, buf);
        fsFsClose(&fs);
    }
    free(buf);
    return result;
}

u64 commit_id(void) {
    FsSaveDataInfo info;
    FsSaveDataExtraData extra;
    return R_SUCCEEDED(find(&info, &extra)) ? extra.commit_id : 0;
}

Result commit_remove(void) {
    FsSaveDataInfo info;
    FsSaveDataExtraData extra;
    Result rc = find(&info, &extra);
    if (R_FAILED(rc)) return rc;
    rc = fsDeleteSaveDataFileSystemBySaveDataSpaceId(FsSaveDataSpaceId_User, info.save_data_id);
    if (R_FAILED(rc)) return rc;
    rc = find(&info, &extra);
    return rc == NOT_FOUND ? 0 : (R_SUCCEEDED(rc) ? NOT_OURS : rc);
}
