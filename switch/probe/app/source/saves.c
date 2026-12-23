#include "saves.h"

Result saves_list(FsSaveDataInfo *out, size_t max, size_t *count) {
    *count = 0;
    FsSaveDataInfoReader reader;
    Result rc = fsOpenSaveDataInfoReader(&reader, FsSaveDataSpaceId_User);
    if (R_FAILED(rc)) return rc;
    while (*count < max) {
        FsSaveDataInfo info;
        s64 read = 0;
        rc = fsSaveDataInfoReaderRead(&reader, &info, 1, &read);
        if (R_FAILED(rc) || read == 0) break;
        if (info.save_data_type == FsSaveDataType_Account) out[(*count)++] = info;
    }
    fsSaveDataInfoReaderClose(&reader);
    return rc;
}

Result saves_extra(const FsSaveDataInfo *info, FsSaveDataExtraData *out) {
    return fsReadSaveDataFileSystemExtraDataBySaveDataSpaceId(
        out, sizeof(*out), (FsSaveDataSpaceId)info->save_data_space_id, info->save_data_id);
}

Result saves_try_open(const FsSaveDataInfo *info) {
    FsSaveDataAttribute attr = {
        .application_id = info->application_id,
        .uid = info->uid,
        .save_data_type = info->save_data_type,
        .save_data_rank = info->save_data_rank,
        .save_data_index = info->save_data_index,
    };
    FsFileSystem fs;
    Result rc = fsOpenReadOnlySaveDataFileSystem(
        &fs, (FsSaveDataSpaceId)info->save_data_space_id, &attr);
    if (R_SUCCEEDED(rc)) fsFsClose(&fs);
    return rc;
}
