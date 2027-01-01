/*
 * FatFs целиком и рядом с ней — функции, которым нужны её внутренности.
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

FRESULT fat_save_count(FATFS* fs) {
  if (!fs->fsi_pending || fs->fs_type != FS_FAT32 || fs->fsi_flag != 1 ||
      fs->free_clst > fs->n_fatent - 2 || fs->wflag) return FR_INT_ERR;
  return sync_fs(fs);
}
