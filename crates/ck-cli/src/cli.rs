use ck_common::CompressionAlgo;
use ck_fs::ErofsCompression;
use ck_oem::FstabEditMode;
use ck_storage::SuperSlotMode;
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

fn parse_u32_radix(s: &str) -> Result<u32, String> {
    let trimmed = s.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).map_err(|e| format!("invalid hex u32 '{s}': {e}"))
    } else {
        trimmed
            .parse::<u32>()
            .map_err(|e| format!("invalid u32 '{s}': {e}"))
    }
}

/// Headless CLI for Cervine Kitchen Android ROM unpacking, packing, inspection, and MCP tooling.
#[derive(Debug, Parser)]
#[command(
    name = "cervine-kitchen-cli",
    version,
    about = "Cervine Kitchen headless Android ROM toolkit & MCP server",
    propagate_version = true
)]
pub struct Cli {
    /// Output machine-readable JSON to stdout where applicable.
    #[arg(long, global = true)]
    pub json: bool,

    /// Suppress progress and info logs on stderr.
    #[arg(short, long, global = true)]
    pub quiet: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// End-to-end project workspace automation via KitchenEngine.
    Project {
        /// Workspace root directory containing projects.
        #[arg(long = "work-root", global = true)]
        work_root: Option<PathBuf>,

        #[command(subcommand)]
        action: ProjectCmd,
    },

    /// Inspect an image or firmware file and report format and metadata.
    Inspect {
        /// Path to the file to inspect.
        file: PathBuf,
        /// Also compute SHA-256 digest of the file.
        #[arg(long)]
        sha256: bool,
    },

    /// Android sparse image conversion and merging.
    Sparse {
        #[command(subcommand)]
        action: SparseCmd,
    },

    /// Android dynamic super.img (liblp) inspection, unpacking, and packing.
    Super {
        #[command(subcommand)]
        action: SuperCmd,
    },

    /// UEFI GPT disk image inspection and partition extraction.
    Gpt {
        #[command(subcommand)]
        action: GptCmd,
    },

    /// Android CrAU v2 payload.bin inspection and extraction.
    Payload {
        #[command(subcommand)]
        action: PayloadCmd,
    },

    /// Android block OTA (.transfer.list + .new.dat / .new.dat.br) conversion.
    Sdat {
        #[command(subcommand)]
        action: SdatCmd,
    },

    /// Filesystem extraction (EXT4/EROFS/F2FS), pure-Rust EROFS/EXT4 packing, resizing, symlink repair, and metadata patching.
    Fs {
        #[command(subcommand)]
        action: FsCmd,
    },

    /// Android boot / vendor_boot image unpacking and repacking.
    Boot {
        #[command(subcommand)]
        action: BootCmd,
    },

    /// SVR4 CPIO ramdisk archive extraction and deterministic repacking.
    Cpio {
        #[command(subcommand)]
        action: CpioCmd,
    },

    /// Boot splash and logo image unpacking and repacking (Xiaomi LOGO!!!!, GuoKeLogo, Qualcomm SPLASH!!).
    Logo {
        #[command(subcommand)]
        action: LogoCmd,
    },

    /// Android DTBO image dumping and creation.
    Dtbo {
        #[command(subcommand)]
        action: DtboCmd,
    },

    /// Standalone file compression and decompression (brotli, zstd, gzip, bzip2, xz, lz4, lz4_legacy).
    Compress {
        #[command(subcommand)]
        action: CompressCmd,
    },

    /// APK inspection and directory scanning.
    Apk {
        #[command(subcommand)]
        action: ApkCmd,
    },

    /// OEM firmware container unpacking/packing, Qualcomm rawprogram merging, and raw image trimming.
    Oem {
        #[command(subcommand)]
        action: OemCmd,
    },

    /// Storage and Android ROM helper utilities (byte-calc, fstab, SELinux, VBMeta).
    Util {
        #[command(subcommand)]
        action: UtilCmd,
    },

    /// List built-in pure-Rust engines and optional external native tools.
    Toolchains {
        /// Optional external tools directory to search first.
        #[arg(long = "ext-dir")]
        ext_dir: Option<PathBuf>,
    },

    /// Run JSON-RPC 2.0 MCP server line-by-line over stdin/stdout.
    Mcp {
        /// Workspace root directory for projects.
        #[arg(long = "work-root")]
        work_root: Option<PathBuf>,
    },
}

// ============================================================================
// Project Workspace Subcommands
// ============================================================================

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SourceKindArg {
    #[value(name = "auto")]
    Auto,
    #[value(name = "payload")]
    Payload,
    #[value(name = "super")]
    Super,
    #[value(name = "update_app", alias = "update-app")]
    UpdateApp,
}

impl SourceKindArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Payload => "payload",
            Self::Super => "super",
            Self::UpdateApp => "update_app",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum PackOutputFormatArg {
    #[value(name = "raw")]
    Raw,
    #[value(name = "sparse")]
    Sparse,
    #[value(name = "dat")]
    Dat,
    #[value(name = "br")]
    Br,
}

impl PackOutputFormatArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Sparse => "sparse",
            Self::Dat => "dat",
            Self::Br => "br",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum TargetFsArg {
    #[value(name = "erofs")]
    Erofs,
    #[value(name = "ext4")]
    Ext4,
    #[value(name = "f2fs")]
    F2fs,
}

impl TargetFsArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Erofs => "erofs",
            Self::Ext4 => "ext4",
            Self::F2fs => "f2fs",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ErofsCompressionArg {
    #[value(name = "none")]
    None,
    #[value(name = "lz4")]
    Lz4,
    #[value(name = "lz4hc")]
    Lz4hc,
    #[value(name = "deflate")]
    Deflate,
    #[value(name = "zstd")]
    Zstd,
}

impl ErofsCompressionArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Lz4 => "lz4",
            Self::Lz4hc => "lz4hc",
            Self::Deflate => "deflate",
            Self::Zstd => "zstd",
        }
    }
}

impl From<ErofsCompressionArg> for ErofsCompression {
    fn from(value: ErofsCompressionArg) -> Self {
        match value {
            ErofsCompressionArg::None => ErofsCompression::None,
            ErofsCompressionArg::Lz4 => ErofsCompression::Lz4,
            ErofsCompressionArg::Lz4hc => ErofsCompression::Lz4hc,
            ErofsCompressionArg::Deflate => ErofsCompression::Deflate,
            ErofsCompressionArg::Zstd => ErofsCompression::Zstd,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Ext4PackerArg {
    #[value(name = "builtin")]
    Builtin,
    #[value(name = "mke2fs")]
    Mke2fs,
    #[value(name = "make_ext4fs", alias = "make-ext4fs")]
    MakeExt4fs,
    #[value(name = "builtin_resize", alias = "builtin-resize")]
    BuiltinResize,
}

impl Ext4PackerArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::Mke2fs => "mke2fs",
            Self::MakeExt4fs => "make_ext4fs",
            Self::BuiltinResize => "builtin_resize",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ConvertFormatArg {
    #[value(name = "raw")]
    Raw,
    #[value(name = "sparse")]
    Sparse,
    #[value(name = "dat")]
    Dat,
    #[value(name = "br")]
    Br,
    #[value(name = "zstd")]
    Zstd,
}

impl ConvertFormatArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Sparse => "sparse",
            Self::Dat => "dat",
            Self::Br => "br",
            Self::Zstd => "zstd",
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum ProjectCmd {
    /// List all projects under the workspace root.
    List,

    /// Create a new project workspace.
    Create {
        /// Name of the project to create.
        name: String,
    },

    /// Rename an existing project workspace.
    Rename {
        /// Current project name.
        name: String,
        /// New project name.
        new_name: String,
    },

    /// Delete a project workspace and all its files.
    Delete {
        /// Name of the project to delete.
        name: String,
    },

    /// Show detailed project summary including device build info and partitions.
    Summary {
        /// Project name.
        name: String,
    },

    /// List partitions and image artifacts inside a project.
    Partitions {
        /// Project name.
        name: String,
    },

    /// Import a ROM package, archive, or partition image into a project.
    Import {
        /// Target project name.
        name: String,
        /// Path to source archive or image file.
        source_path: PathBuf,
        /// Automatically unpack imported artifacts after copying/extracting.
        #[arg(long = "auto-unpack")]
        auto_unpack: bool,
        /// Keep a copy of the original imported firmware archive in `source/`.
        #[arg(long = "keep-source-archive")]
        keep_source_archive: bool,
    },

    /// Unpack partition images or containers inside a project.
    Unpack {
        /// Project name.
        name: String,
        /// Comma-separated list of partition/file names to unpack (empty = all detected).
        #[arg(long, value_delimiter = ',')]
        partitions: Option<Vec<String>>,
        /// Source container kind hint.
        #[arg(long = "source-kind", value_enum)]
        source_kind: Option<SourceKindArg>,
        /// Delete source image/container files after successful extraction.
        #[arg(long = "delete-source")]
        delete_source: bool,
    },

    /// Pack unpacked partition directories inside a project into images.
    Pack {
        /// Project name.
        name: String,
        /// Comma-separated list of partition names to pack.
        #[arg(long, value_delimiter = ',', required = true)]
        partitions: Vec<String>,
        /// Output image container format.
        #[arg(long = "output-format", value_enum, default_value_t = PackOutputFormatArg::Raw)]
        output_format: PackOutputFormatArg,
        /// Enable filesystem conversion (e.g. EXT4 -> EROFS).
        #[arg(long = "fs-convert")]
        fs_convert: bool,
        /// Original filesystem type hint.
        #[arg(long = "origin-fs")]
        origin_fs: Option<String>,
        /// Target filesystem type.
        #[arg(long = "target-fs", value_enum)]
        target_fs: Option<TargetFsArg>,
        /// EROFS compression codec.
        #[arg(long = "erofs-compression", value_enum, default_value_t = ErofsCompressionArg::Lz4hc)]
        erofs_compression: ErofsCompressionArg,
        /// EROFS compression level (1..=12 for lz4hc).
        #[arg(long = "erofs-level", default_value_t = 9)]
        erofs_level: u32,
        /// Use legacy EROFS compression layout when invoking external mkfs.erofs.
        #[arg(long = "erofs-legacy")]
        erofs_legacy: bool,
        /// EXT4 image packer backend.
        #[arg(long = "ext4-packer", value_enum, default_value_t = Ext4PackerArg::Builtin)]
        ext4_packer: Ext4PackerArg,
        /// Keep original partition size when packing EXT4.
        #[arg(long = "ext4-keep-origin-size")]
        ext4_keep_origin_size: bool,
        /// Create read-only F2FS image.
        #[arg(long = "f2fs-readonly")]
        f2fs_readonly: bool,
        /// Enable F2FS compression.
        #[arg(long = "f2fs-compress")]
        f2fs_compress: bool,
        /// Brotli compression quality (0..=11) when output format is `br`.
        #[arg(long = "brotli-quality", default_value_t = 4)]
        brotli_quality: u32,
        /// Block OTA transfer list version (1..=4) when output format is `dat` or `br`.
        #[arg(long = "dat-version", default_value_t = 4)]
        dat_version: u32,
        /// Fixed UTC UNIX timestamp in seconds for deterministic builds.
        #[arg(long = "utc")]
        utc: Option<u64>,
        /// Skip auto-patching `<part>_fs_config` before packing.
        #[arg(long = "no-patch-fs-config")]
        no_patch_fs_config: bool,
        /// Skip auto-patching `<part>_file_contexts` before packing.
        #[arg(long = "no-patch-file-contexts")]
        no_patch_file_contexts: bool,
        /// Remove unpacked source directory after packing succeeds.
        #[arg(long = "remove-source-dir")]
        remove_source_dir: bool,
    },

    /// Convert image formats inside a project (raw, sparse, dat, br, zstd).
    Convert {
        /// Project name.
        name: String,
        /// Comma-separated list of file or partition names inside the project.
        #[arg(long, value_delimiter = ',', required = true)]
        files: Vec<String>,
        /// Target image format.
        #[arg(long, value_enum)]
        dst: ConvertFormatArg,
        /// Source format hint (default: `auto`).
        #[arg(long, default_value = "auto")]
        src: String,
        /// Brotli compression quality (0..=11).
        #[arg(long = "brotli-quality", default_value_t = 4)]
        brotli_quality: u32,
        /// Zstandard compression level (1..=22).
        #[arg(long = "zstd-level", default_value_t = 5)]
        zstd_level: u32,
        /// Block OTA transfer list version (1..=4).
        #[arg(long = "dat-version", default_value_t = 4)]
        dat_version: u32,
        /// Delete source files after successful conversion.
        #[arg(long = "delete-source")]
        delete_source: bool,
    },

    /// Pack project partition images into `super.img`.
    #[command(name = "pack-super")]
    PackSuper {
        /// Project name.
        name: String,
        /// Comma-separated list of partition names/images to include in super.img.
        #[arg(long, value_delimiter = ',', required = true)]
        partitions: Vec<String>,
        /// Dynamic partition group name (e.g. `qti_dynamic_partitions`).
        #[arg(long)]
        group: String,
        /// Physical block device name in liblp metadata.
        #[arg(long = "block-device", default_value = "super")]
        block_device: String,
        /// Super partition capacity in bytes (0 = auto-size MiB-aligned).
        #[arg(long)]
        size: u64,
        /// Device slot layout mode.
        #[arg(long = "slot-mode", value_enum)]
        slot_mode: SlotModeArg,
        /// Emit Android sparse output.
        #[arg(long)]
        sparse: bool,
        /// Mark logical partitions as read-only.
        #[arg(long)]
        readonly: bool,
        /// Delete source partition images after packing super.img.
        #[arg(long = "delete-source")]
        delete_source: bool,
    },

    /// Package project output artifacts into a flashable ROM ZIP archive.
    #[command(name = "pack-zip")]
    PackZip {
        /// Project name.
        name: String,
        /// Optional custom output ZIP path.
        #[arg(long)]
        output: Option<PathBuf>,
        /// Enable hybrid flashable ROM mode with update-binary and Zstd staging for large images.
        #[arg(long)]
        hybrid: bool,
        /// Optional device codename assertion for hybrid flasher script.
        #[arg(long = "device-code")]
        device_code: Option<String>,
        /// Size threshold in MiB above which hybrid mode Zstd-compresses `.img` files.
        #[arg(long = "zstd-threshold-mb", default_value_t = 200)]
        zstd_threshold_mb: u64,
        /// Optional comma-separated list of exact image entries to include (e.g. `out/super.img,images/boot.img`).
        #[arg(long, value_delimiter = ',')]
        images: Vec<String>,
    },

    /// Synchronize `<part>_fs_config` and `<part>_file_contexts` for project partitions.
    #[command(name = "patch-meta")]
    PatchMeta {
        /// Project name.
        name: String,
        /// Comma-separated list of unpacked partition names.
        #[arg(long, value_delimiter = ',', required = true)]
        partitions: Vec<String>,
        /// Skip patching `<part>_fs_config`.
        #[arg(long = "no-fs-config")]
        no_fs_config: bool,
        /// Skip patching `<part>_file_contexts`.
        #[arg(long = "no-file-contexts")]
        no_file_contexts: bool,
    },

    /// Scan and list all APKs inside an unpacked project workspace.
    #[command(name = "apk-list")]
    ApkList {
        /// Project name.
        name: String,
    },

    /// Remove (debloat) APKs from a project by relative path, optionally backing them up.
    #[command(name = "apk-remove")]
    ApkRemove {
        /// Project name.
        name: String,
        /// Comma-separated list of project-relative APK paths to remove.
        #[arg(long = "rel-paths", value_delimiter = ',', required = true)]
        rel_paths: Vec<String>,
        /// Permanently delete instead of moving to the project APK backup directory.
        #[arg(long = "no-backup")]
        no_backup: bool,
    },

    /// Restore previously backed-up APKs into a project workspace.
    #[command(name = "apk-restore")]
    ApkRestore {
        /// Project name.
        name: String,
        /// Optional comma-separated list of relative APK paths to restore (omitted = restore all).
        #[arg(long = "rel-paths", value_delimiter = ',')]
        rel_paths: Option<Vec<String>>,
    },
}

// ============================================================================
// Standalone Storage, OTA, FS, Media, OEM, and Util Subcommands
// ============================================================================

#[derive(Debug, Subcommand)]
pub enum SparseCmd {
    /// Convert an Android sparse image into a raw image.
    Simg2img {
        /// Source Android sparse image.
        src: PathBuf,
        /// Destination raw image path.
        dst: PathBuf,
    },

    /// Convert a raw image into an Android sparse image.
    Img2simg {
        /// Source raw image.
        src: PathBuf,
        /// Destination Android sparse image.
        dst: PathBuf,
        /// Sparse block size in bytes.
        #[arg(long = "block-size", default_value_t = 4096)]
        block_size: u32,
        /// Maximum expanded chunk size in bytes.
        #[arg(long = "max-chunk-bytes", default_value_t = 64 * 1024 * 1024)]
        max_chunk_bytes: usize,
    },

    /// Merge multiple sparse chunks into a single raw image.
    Merge {
        /// Output raw image path.
        output: PathBuf,
        /// Input sparse image files.
        #[arg(required = true, num_args = 1..)]
        inputs: Vec<PathBuf>,
        /// Keep input arguments in exact CLI order instead of natural suffix sorting.
        #[arg(long = "no-sort")]
        no_sort: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SlotModeArg {
    #[value(name = "a_only", alias = "a-only")]
    AOnly,
    #[value(name = "virtual_ab", alias = "virtual-ab")]
    VirtualAb,
    #[value(name = "ab")]
    Ab,
}

impl SlotModeArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AOnly => "a_only",
            Self::VirtualAb => "virtual_ab",
            Self::Ab => "ab",
        }
    }
}

impl From<SlotModeArg> for SuperSlotMode {
    fn from(value: SlotModeArg) -> Self {
        match value {
            SlotModeArg::AOnly => SuperSlotMode::AOnly,
            SlotModeArg::VirtualAb => SuperSlotMode::VirtualAb,
            SlotModeArg::Ab => SuperSlotMode::Ab,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum SuperCmd {
    /// Inspect super.img liblp metadata, groups, and partitions.
    Inspect {
        /// Path to super.img (raw or sparse).
        file: PathBuf,
    },

    /// Extract logical partitions from super.img.
    Unpack {
        /// Source super.img (raw or sparse).
        src: PathBuf,
        /// Output directory for extracted <partition>.img files.
        out_dir: PathBuf,
        /// Comma-separated list of partition names to extract.
        #[arg(long, value_delimiter = ',')]
        partitions: Option<Vec<String>>,
    },

    /// Pack logical partition images into a single super.img.
    Pack {
        /// Output super.img path.
        out_img: PathBuf,
        /// Dynamic partition group name.
        #[arg(long)]
        group: String,
        /// Super partition capacity in bytes (0 = auto-size MiB-aligned).
        #[arg(long)]
        size: u64,
        /// Device slot layout mode.
        #[arg(long = "slot-mode", value_enum)]
        slot_mode: SlotModeArg,
        /// Emit Android sparse output directly.
        #[arg(long)]
        sparse: bool,
        /// Mark logical partitions as read-only.
        #[arg(long)]
        readonly: bool,
        /// Physical block device name in liblp metadata.
        #[arg(long = "block-device", default_value = "super")]
        block_device: String,
        /// Logical partition spec in `<name>=<path>` format (repeatable).
        #[arg(long = "part", value_name = "NAME=PATH", required = true)]
        parts: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum GptCmd {
    /// Inspect a UEFI GPT disk image or table dump.
    Inspect {
        /// Path to raw or sparse GPT disk image.
        file: PathBuf,
    },

    /// Extract partitions from a UEFI GPT disk image.
    Extract {
        /// Source raw or sparse GPT disk image.
        src: PathBuf,
        /// Output directory for extracted `<partition>.img` files.
        out_dir: PathBuf,
        /// Comma-separated list of partition names to extract.
        #[arg(long, value_delimiter = ',')]
        partitions: Option<Vec<String>>,
    },
}

#[derive(Debug, Subcommand)]
pub enum PayloadCmd {
    /// Inspect a CrAU v2 payload.bin manifest and partition list.
    Inspect {
        /// Path to payload.bin.
        file: PathBuf,
    },

    /// Extract partitions from payload.bin.
    Unpack {
        /// Path to payload.bin.
        src: PathBuf,
        /// Output directory for extracted <partition>.img files.
        out_dir: PathBuf,
        /// Comma-separated list of partition names to extract.
        #[arg(long, value_delimiter = ',')]
        partitions: Option<Vec<String>>,
        /// Skip SHA-256 verification of operations and output partitions.
        #[arg(long = "no-verify")]
        no_verify: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum SdatCmd {
    /// Convert `<part>.transfer.list` + `<part>.new.dat[.br]` to a raw image.
    #[command(name = "to-img")]
    ToImg {
        /// Path to `.transfer.list` file.
        transfer_list: PathBuf,
        /// Path to `.new.dat` or `.new.dat.br` file.
        new_dat: PathBuf,
        /// Output raw image path.
        out_img: PathBuf,
    },

    /// Convert a raw image into `<part>.transfer.list` + `<part>.new.dat[.br]`.
    #[command(name = "from-img")]
    FromImg {
        /// Source raw image path.
        src_img: PathBuf,
        /// Output directory.
        out_dir: PathBuf,
        /// Partition name prefix (e.g. `system`).
        #[arg(long)]
        name: String,
        /// Transfer list version (1-4).
        #[arg(long, default_value_t = 4)]
        dat_version: u32,
        /// Brotli compression quality (0-11). Ignored when `--no-brotli` is set.
        #[arg(long = "brotli-quality", default_value_t = 4)]
        brotli_quality: u32,
        /// Emit uncompressed `.new.dat` instead of Brotli-compressed `.new.dat.br`.
        #[arg(long = "no-brotli")]
        no_brotli: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum FsCmd {
    /// Extract an EXT4, EROFS, or F2FS image (auto-detected) along with Android metadata sidecars.
    Extract {
        /// Source raw EXT4, EROFS, or F2FS image.
        img: PathBuf,
        /// Destination root directory.
        out_dir: PathBuf,
        /// Directory for `<part>_fs_config` and `<part>_file_contexts` sidecars.
        #[arg(long = "config-dir")]
        config_dir: PathBuf,
        /// Partition name (e.g. `system`, `vendor`).
        #[arg(long)]
        name: String,
    },

    /// Pack a directory tree into an EROFS image using the built-in Rust packer.
    #[command(name = "pack-erofs")]
    PackErofs {
        /// Source root directory to pack.
        src_dir: PathBuf,
        /// Output EROFS image path.
        out_img: PathBuf,
        /// Directory containing `<part>_fs_config` and `<part>_file_contexts`.
        #[arg(long = "config-dir")]
        config_dir: PathBuf,
        /// Partition name.
        #[arg(long)]
        name: String,
        /// EROFS compression codec (`none`, `lz4`, `lz4hc`, `deflate`, `zstd`).
        #[arg(long, value_enum)]
        compression: Option<ErofsCompressionArg>,
        /// Compression level (1..=12 for `lz4hc`).
        #[arg(long, default_value_t = 9, value_parser = clap::value_parser!(u8).range(1..=12))]
        level: u8,
        /// Legacy shorthand for `--compression lz4` (kept for backwards compatibility).
        #[arg(long)]
        lz4: bool,
        /// EROFS block size in bytes (power of two, 1024..=65536).
        #[arg(long = "block-size", default_value_t = 4096)]
        block_size: u32,
        /// Optional EROFS volume label (max 16 bytes; defaults to partition name).
        #[arg(long = "volume-name")]
        volume_name: Option<String>,
    },

    /// Pack a directory tree into a raw 4 KiB EXT4 image using the built-in pure-Rust packer.
    #[command(name = "pack-ext4")]
    PackExt4 {
        /// Source root directory to pack.
        src_dir: PathBuf,
        /// Output EXT4 image path.
        out_img: PathBuf,
        /// Directory containing `<part>_fs_config` and `<part>_file_contexts`.
        #[arg(long = "config-dir")]
        config_dir: PathBuf,
        /// Partition name (e.g. `system`, `vendor`).
        #[arg(long)]
        name: String,
        /// Optional exact image size in bytes (must be 4096-byte aligned; auto-sized if omitted).
        #[arg(long)]
        size: Option<u64>,
        /// Mount point recorded in EXT4 superblock (defaults to `/<name>`).
        #[arg(long = "mount-point")]
        mount_point: Option<String>,
        /// Optional EXT4 volume label (max 16 bytes; defaults to partition name).
        #[arg(long = "volume-name")]
        volume_name: Option<String>,
        /// Fixed UTC UNIX timestamp in seconds.
        #[arg(long = "utc")]
        utc: Option<u64>,
    },

    /// Resize a raw EXT4 filesystem image in-place.
    #[command(name = "resize-ext4")]
    ResizeExt4 {
        /// Path to the EXT4 image file.
        img_path: PathBuf,
        /// New target size in bytes.
        new_size_bytes: u64,
    },

    /// Synchronize `<part>_fs_config` and `<part>_file_contexts` against an extracted directory.
    #[command(name = "patch-meta")]
    PatchMeta {
        /// Unpacked partition root directory.
        root_dir: PathBuf,
        /// Config directory containing sidecar metadata files.
        #[arg(long = "config-dir")]
        config_dir: PathBuf,
        /// Partition name.
        #[arg(long)]
        name: String,
    },

    /// Restore the Windows SYSTEM attribute on Cygwin/Android symlink marker files.
    #[command(name = "repair-symlinks")]
    RepairSymlinks {
        /// Root directory containing extracted partition files.
        root_dir: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum BootCmd {
    /// Unpack an Android boot or vendor_boot image.
    Unpack {
        /// Source boot/vendor_boot image.
        img: PathBuf,
        /// Output directory.
        out_dir: PathBuf,
        /// Do not extract ramdisk CPIO archive contents into a directory.
        #[arg(long = "no-ramdisk")]
        no_ramdisk: bool,
    },

    /// Repack an unpacked boot/vendor_boot directory into an image.
    Repack {
        /// Directory previously created by `boot unpack`.
        unpacked_dir: PathBuf,
        /// Output boot image path.
        out_img: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum CpioCmd {
    /// Extract an SVR4 CPIO (`070701`/`070702`) archive and save its metadata manifest.
    Extract {
        /// Source CPIO archive file.
        cpio_file: PathBuf,
        /// Destination output directory.
        out_dir: PathBuf,
        /// Path to write the JSON entry metadata manifest for lossless repacking.
        #[arg(long)]
        manifest: PathBuf,
    },

    /// Pack a directory tree into a deterministic SVR4 `070701` CPIO archive.
    Pack {
        /// Source directory to pack.
        src_dir: PathBuf,
        /// Destination CPIO archive path.
        out_cpio: PathBuf,
        /// Optional JSON metadata manifest previously created by `cpio extract`.
        #[arg(long)]
        manifest: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum LogoFormatArg {
    #[value(name = "auto")]
    Auto,
    #[value(name = "xiaomi")]
    Xiaomi,
    #[value(name = "guoke")]
    Guoke,
    #[value(name = "splash")]
    Splash,
}

#[derive(Debug, Subcommand)]
pub enum LogoCmd {
    /// Auto-detect and unpack Xiaomi `LOGO!!!!`, `GuoKeLogo`, or Qualcomm `SPLASH!!` images.
    Unpack {
        /// Source logo/splash image path.
        img_path: PathBuf,
        /// Destination output directory.
        out_dir: PathBuf,
    },

    /// Repack a directory of unpacked logo/splash assets into an image.
    Repack {
        /// Source directory containing unpacked logo/splash files.
        src_dir: PathBuf,
        /// Destination logo/splash image path.
        out_img: PathBuf,
        /// Logo container format (defaults to auto-detection from source directory).
        #[arg(long, value_enum, default_value_t = LogoFormatArg::Auto)]
        format: LogoFormatArg,
        /// Original Xiaomi `LOGO!!!!` image (required when repacking Xiaomi logo images).
        #[arg(long = "origin-logo")]
        origin_logo: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum DtboCmd {
    /// Dump DTBO entries and `dtbo_meta.json` into a directory.
    Dump {
        /// Source DTBO image.
        img: PathBuf,
        /// Output directory.
        out_dir: PathBuf,
    },

    /// Create a DTBO image from a dumped directory.
    Create {
        /// Source directory containing `dtbo_meta.json` and `dtbo.*` blobs.
        unpacked_dir: PathBuf,
        /// Output DTBO image path.
        out_img: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CompressAlgoArg {
    #[value(name = "brotli")]
    Brotli,
    #[value(name = "zstd")]
    Zstd,
    #[value(name = "gzip")]
    Gzip,
    #[value(name = "bzip2")]
    Bzip2,
    #[value(name = "xz")]
    Xz,
    #[value(name = "lz4")]
    Lz4,
    #[value(name = "lz4_legacy", alias = "lz4-legacy")]
    Lz4Legacy,
}

impl From<CompressAlgoArg> for CompressionAlgo {
    fn from(value: CompressAlgoArg) -> Self {
        match value {
            CompressAlgoArg::Brotli => CompressionAlgo::Brotli,
            CompressAlgoArg::Zstd => CompressionAlgo::Zstd,
            CompressAlgoArg::Gzip => CompressionAlgo::Gzip,
            CompressAlgoArg::Bzip2 => CompressionAlgo::Bzip2,
            CompressAlgoArg::Xz => CompressionAlgo::Xz,
            CompressAlgoArg::Lz4 => CompressionAlgo::Lz4Frame,
            CompressAlgoArg::Lz4Legacy => CompressionAlgo::Lz4Legacy,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum DecompressAlgoArg {
    #[value(name = "auto")]
    Auto,
    #[value(name = "brotli")]
    Brotli,
    #[value(name = "zstd")]
    Zstd,
    #[value(name = "gzip")]
    Gzip,
    #[value(name = "bzip2")]
    Bzip2,
    #[value(name = "xz")]
    Xz,
    #[value(name = "lz4")]
    Lz4,
    #[value(name = "lz4_legacy", alias = "lz4-legacy")]
    Lz4Legacy,
}

#[derive(Debug, Subcommand)]
pub enum CompressCmd {
    /// Compress a file using the specified algorithm.
    Pack {
        /// Source input file.
        src: PathBuf,
        /// Destination compressed file.
        dst: PathBuf,
        /// Compression algorithm.
        #[arg(long, value_enum)]
        algo: CompressAlgoArg,
        /// Compression level (codec-dependent; default: 5).
        #[arg(long, default_value_t = 5)]
        level: u32,
    },

    /// Decompress a file (auto-detecting format by default).
    Unpack {
        /// Source compressed file.
        src: PathBuf,
        /// Destination decompressed file.
        dst: PathBuf,
        /// Decompression algorithm (defaults to `auto`).
        #[arg(long, value_enum, default_value_t = DecompressAlgoArg::Auto)]
        algo: DecompressAlgoArg,
    },
}

#[derive(Debug, Subcommand)]
pub enum ApkCmd {
    /// Scan a directory recursively for Android APK files and parse their metadata.
    Scan {
        /// Directory to scan.
        dir: PathBuf,
    },

    /// Inspect a single Android APK file (binary AndroidManifest.xml, resources.arsc, icon).
    Inspect {
        /// Path to the `.apk` file.
        apk_file: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum OemCmd {
    /// Auto-detect and unpack OEM firmware containers (UPDATE.APP, PAC, KDZ, DZ, NB0, Allwinner, Amlogic, Rockchip RKFW/RKAF, RomFS, RSCE, MPK, TAR).
    Unpack {
        /// Source OEM firmware/container file.
        file: PathBuf,
        /// Destination output directory.
        out_dir: PathBuf,
    },

    /// Pack partition files into a Rockchip `RKAF` update image.
    #[command(name = "pack-rkaf")]
    PackRkaf {
        /// Destination RKAF image path.
        out_img: PathBuf,
        /// Entry spec in `<name>:<relpath>=<src>` format (repeatable).
        #[arg(long = "entry", value_name = "NAME:RELPATH=SRC", required = true)]
        entries: Vec<String>,
    },

    /// Inspect entries inside a MIO `.mpk` archive.
    #[command(name = "inspect-mpk")]
    InspectMpk {
        /// Path to the `.mpk` archive.
        file: PathBuf,
    },

    /// Pack a directory into a native `!MPK` archive.
    #[command(name = "pack-mpk")]
    PackMpk {
        /// Source directory to pack.
        src_dir: PathBuf,
        /// Destination `.mpk` file path.
        out_mpk: PathBuf,
    },

    /// Merge Qualcomm EDL/firehose rawprogram XML partition chunks into full raw images.
    #[command(name = "merge-qcom")]
    MergeQcom {
        /// Path to `rawprogram*.xml`.
        rawprogram_xml: PathBuf,
        /// Directory containing referenced partition chunk files.
        image_dir: PathBuf,
        /// Destination output directory for merged images.
        out_dir: PathBuf,
    },

    /// Trim trailing zero blocks from a raw image aligned up to `--align`.
    Trim {
        /// Source raw image path.
        src: PathBuf,
        /// Optional output path (trims in-place when omitted).
        #[arg(long)]
        output: Option<PathBuf>,
        /// Alignment in bytes.
        #[arg(long, default_value_t = 4096)]
        align: u64,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum FstabModeArg {
    #[value(name = "inspect")]
    Inspect,
    #[value(name = "strip_avb", alias = "strip-avb")]
    StripAvb,
    #[value(name = "strip_encryption", alias = "strip-encryption")]
    StripEncryption,
}

impl From<FstabModeArg> for FstabEditMode {
    fn from(value: FstabModeArg) -> Self {
        match value {
            FstabModeArg::Inspect => FstabEditMode::Inspect,
            FstabModeArg::StripAvb => FstabEditMode::StripAvb,
            FstabModeArg::StripEncryption => FstabEditMode::StripEncryption,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum UtilCmd {
    /// Convert storage sizes across bytes, hex, SI/IEC units, 512B sectors, and 4K blocks.
    #[command(name = "byte-calc")]
    ByteCalc {
        /// Numeric value (decimal, float, or `0x` hex).
        value: String,
        /// Unit (`B`, `KB`, `MB`, `GB`, `KiB`, `MiB`, `GiB`, `sectors512`, `blocks4k`).
        unit: String,
    },

    /// Inspect or patch AVB/encryption flags in an Android fstab file.
    Fstab {
        /// Path to fstab file.
        file: PathBuf,
        /// Operation mode.
        #[arg(long, value_enum)]
        mode: FstabModeArg,
        /// Write changes back to the file (defaults to dry-run preview).
        #[arg(long)]
        write: bool,
    },

    /// Parse kernel/logcat AVC denials into SELinux `.te` and `.cil` allow rules.
    #[command(name = "selinux-audit")]
    SelinuxAudit {
        /// Path to AVC log file.
        log_file: PathBuf,
    },

    /// Convert SELinux `.te` rules to `.cil` format.
    Te2cil {
        /// Path to `.te` policy rules file.
        te_file: PathBuf,
    },

    /// Inspect an Android AVB `vbmeta.img` header and verification flags.
    #[command(name = "vbmeta-inspect")]
    VbmetaInspect {
        /// Path to `vbmeta.img`.
        file: PathBuf,
    },

    /// Patch the 32-bit AVB flags field at offset 120 of an Android `vbmeta.img`.
    #[command(name = "vbmeta-patch")]
    VbmetaPatch {
        /// Path to `vbmeta.img`.
        file: PathBuf,
        /// New AVB flags value (decimal or `0x` hex, e.g. `3` for hashtree + verification disabled).
        #[arg(long, value_parser = parse_u32_radix)]
        flags: u32,
    },
}

#[cfg(test)]
#[test]
fn cli_argument_definitions_are_consistent() {
    use clap::CommandFactory;
    Cli::command().debug_assert();
}
