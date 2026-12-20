//! Offline Linux filesystem images and Android metadata sidecars.
pub mod erofs;
pub mod ext4;
pub mod f2fs;
pub mod fs_patch;
mod image;

pub use erofs::{
    extract_erofs, inspect_erofs, pack_erofs_builtin, ErofsCompression, ErofsCompressionOptions,
    ErofsPackOptions, ErofsSuperblockInfo,
};
pub use ext4::{
    extract_ext4, inspect_ext4, pack_ext4_builtin, resize_ext4, Ext4PackOptions, Ext4SuperblockInfo,
};
pub use f2fs::{extract_f2fs, inspect_f2fs, F2fsSuperblockInfo};
pub use fs_patch::{
    ensure_dir_case_sensitive, patch_file_contexts, patch_fs_config, repair_windows_symlinks,
    PatchReport,
};
pub use image::ExtractSummary;
