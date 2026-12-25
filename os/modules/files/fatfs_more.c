/*
 * FatFs целиком и рядом с ней — две функции, которым нужны её внутренности.
 */
#include "ff.c"
#include "fatfs_more.h"

FRESULT fat_valid_size(FIL* file, FSIZE_t* valid) {
  FATFS* fs;
  FRESULT result = validate(&file->obj, &fs);
  *valid = file->obj.objsize;
  if (result == FR_OK && fs->fs_type == FS_EXFAT && file->obj.objsize) {
    FF_DIR folder;
    DEF_NAMEBUFF
    INIT_NAMEBUFF(fs);
    result = load_obj_xdir(&folder, &file->obj);
    if (result == FR_OK) {
      const QWORD written = ld_64(fs->dirbuf + XDIR_ValidFileSize);
      if (written < *valid) *valid = written;
    }
    FREE_NAMEBUFF();
  }
  return result;
}

LBA_t fat_cluster_block(FATFS* fs, DWORD cluster) { return clst2sect(fs, cluster); }
