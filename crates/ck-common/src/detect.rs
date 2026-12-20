use crate::CkResult;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    Zip,
    Tar,
    Gzip,
    Bzip2,
    Xz,
    Lz4,
    Lz4Legacy,
    Zstd,
    Brotli,
    Sparse,
    Super,
    Payload,
    Ext4,
    Erofs,
    F2fs,
    Boot,
    VendorBoot,
    Dtbo,
    Dtb,
    Vbmeta,
    Gpt,
    Logo,
    GuokeLogo,
    MtkLogo,
    Splash,
    Kdz,
    Dz,
    Pac,
    UpdateApp,
    Romfs,
    Squashfs,
    Amlogic,
    Allwinner,
    RkRsce,
    Rkfw,
    Rkaf,
    Cpb,
    Ntpi,
    Mpk,
    Png,
    Elf,
    Unknown,
}

impl ImageFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Tar => "tar",
            Self::Gzip => "gzip",
            Self::Bzip2 => "bzip2",
            Self::Xz => "xz",
            Self::Lz4 => "lz4",
            Self::Lz4Legacy => "lz4_legacy",
            Self::Zstd => "zstd",
            Self::Brotli => "brotli",
            Self::Sparse => "sparse",
            Self::Super => "super",
            Self::Payload => "payload",
            Self::Ext4 => "ext4",
            Self::Erofs => "erofs",
            Self::F2fs => "f2fs",
            Self::Boot => "boot",
            Self::VendorBoot => "vendor_boot",
            Self::Dtbo => "dtbo",
            Self::Dtb => "dtb",
            Self::Vbmeta => "vbmeta",
            Self::Gpt => "gpt",
            Self::Logo => "logo",
            Self::GuokeLogo => "guoke_logo",
            Self::MtkLogo => "mtk_logo",
            Self::Splash => "splash",
            Self::Kdz => "kdz",
            Self::Dz => "dz",
            Self::Pac => "pac",
            Self::UpdateApp => "update_app",
            Self::Romfs => "romfs",
            Self::Squashfs => "squashfs",
            Self::Amlogic => "amlogic",
            Self::Allwinner => "allwinner",
            Self::RkRsce => "rk_rsce",
            Self::Rkfw => "rkfw",
            Self::Rkaf => "rkaf",
            Self::Cpb => "cpb",
            Self::Ntpi => "ntpi",
            Self::Mpk => "mpk",
            Self::Png => "png",
            Self::Elf => "elf",
            Self::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for ImageFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

pub const KDZ_MAGICS: [[u8; 8]; 3] = [
    *b"(\x05\x00\x0041%\x80",
    *b"\x18\x05\x00\x002yDP",
    *b"(\x05\x00\x00$8\"%",
];

fn match_at(buf: &[u8], offset: usize, magic: &[u8]) -> bool {
    buf.len() >= offset + magic.len() && &buf[offset..offset + magic.len()] == magic
}

/// Detect image/archive format from the leading header bytes (ideally >= 12288 bytes).
pub fn detect_bytes_format(buf: &[u8]) -> ImageFormat {
    // Magic at offset 0 (specific headers first)
    if match_at(buf, 0, b"CrAU") {
        return ImageFormat::Payload;
    }
    if match_at(buf, 0, &[0x3a, 0xff, 0x26, 0xed]) {
        return ImageFormat::Sparse;
    }
    let mtk = match_at(buf, 0, &[0x88, 0x16, 0x88, 0x58]);
    if match_at(buf, 0, b"ANDROID!") || (mtk && match_at(buf, 512, b"ANDROID!")) {
        return ImageFormat::Boot;
    }
    if match_at(buf, 0, b"VNDRBOOT") || (mtk && match_at(buf, 512, b"VNDRBOOT")) {
        return ImageFormat::VendorBoot;
    }
    if match_at(buf, 0, b"AVB0") {
        return ImageFormat::Vbmeta;
    }
    if match_at(buf, 0, &[0xd7, 0xb7, 0xab, 0x1e]) {
        return ImageFormat::Dtbo;
    }
    if match_at(buf, 0, &[0xd0, 0x0d, 0xfe, 0xed]) {
        return ImageFormat::Dtb;
    }
    if match_at(buf, 0, b"PK\x03\x04") || match_at(buf, 0, b"PK\x05\x06") {
        return ImageFormat::Zip;
    }
    if match_at(buf, 0, &[0x28, 0xb5, 0x2f, 0xfd]) {
        return ImageFormat::Zstd;
    }
    if match_at(buf, 0, &[0x1f, 0x8b]) || match_at(buf, 0, &[0x1f, 0x9e]) {
        return ImageFormat::Gzip;
    }
    if match_at(buf, 0, b"BZh") {
        return ImageFormat::Bzip2;
    }
    if match_at(buf, 0, &[0xfd, b'7', b'z', b'X', b'Z', 0x00]) {
        return ImageFormat::Xz;
    }
    if match_at(buf, 0, &[0x02, 0x21, 0x4c, 0x18]) {
        return ImageFormat::Lz4Legacy;
    }
    if match_at(buf, 0, &[0x04, 0x22, 0x4d, 0x18]) || match_at(buf, 0, &[0x03, 0x21, 0x4c, 0x18]) {
        return ImageFormat::Lz4;
    }
    if KDZ_MAGICS.iter().any(|magic| buf.starts_with(magic)) {
        return ImageFormat::Kdz;
    }
    if match_at(buf, 0, &[0x32, 0x96, 0x18, 0x74]) {
        return ImageFormat::Dz;
    }
    if match_at(buf, 0, b"IMAGEWTY") {
        return ImageFormat::Allwinner;
    }
    if match_at(buf, 0, b"-rom1fs-") {
        return ImageFormat::Romfs;
    }
    if match_at(buf, 0, b"hsqs") || match_at(buf, 0, b"sqsh") {
        return ImageFormat::Squashfs;
    }
    if match_at(buf, 0, b"RSCE") {
        return ImageFormat::RkRsce;
    }
    if match_at(buf, 0, b"RKFW") {
        return ImageFormat::Rkfw;
    }
    if match_at(buf, 0, b"RKAF") {
        return ImageFormat::Rkaf;
    }
    if match_at(buf, 0, b"NTPI") {
        return ImageFormat::Ntpi;
    }
    if buf.starts_with(b"!MPK") || match_at(buf, 0, b"MPK\x00") || match_at(buf, 0, b"MIO_MPK") {
        return ImageFormat::Mpk;
    }
    if match_at(buf, 0, &[0x89, b'P', b'N', b'G']) {
        return ImageFormat::Png;
    }
    if match_at(buf, 0, b"\x7fELF") {
        return ImageFormat::Elf;
    }
    if match_at(buf, 0, b"###\x00|\x00\x00\x00LOGO_TABLE") {
        return ImageFormat::GuokeLogo;
    }
    // MediaTek logo.img: MTK header magic 0x58881688 (LE) with name field (8..40) starting with "logo"
    if mtk
        && buf
            .get(8..12)
            .is_some_and(|n| n.eq_ignore_ascii_case(b"logo"))
    {
        return ImageFormat::MtkLogo;
    }
    if match_at(buf, 0, &[0x55, 0xaa, 0x5a, 0xa5]) {
        return ImageFormat::UpdateApp;
    }

    if buf.starts_with(b"SPLASH!!") || match_at(buf, 1024, b"SPLASH!!") {
        return ImageFormat::Splash;
    }

    // Offset-based signatures
    if match_at(buf, 8, &[0x56, 0x19, 0xb5, 0x27]) {
        return ImageFormat::Amlogic;
    }
    if match_at(buf, 257, b"ustar") {
        return ImageFormat::Tar;
    }
    // Super / liblp geometry magic 0x616c4467 ("gDla" LE) at 0x1000 or 0x2000
    if match_at(buf, 0x1000, &[0x67, 0x44, 0x6c, 0x61])
        || match_at(buf, 0x2000, &[0x67, 0x44, 0x6c, 0x61])
    {
        return ImageFormat::Super;
    }
    // EROFS superblock magic 0xE0F5E1E2 at offset 1024
    if match_at(buf, 1024, &[0xe2, 0xe1, 0xf5, 0xe0]) {
        return ImageFormat::Erofs;
    }
    // F2FS superblock magic 0xF2F52010 at offset 1024
    if match_at(buf, 1024, &[0x10, 0x20, 0xf5, 0xf2]) {
        return ImageFormat::F2fs;
    }
    // EXT2/3/4 superblock magic 0xEF53 at offset 1080
    if match_at(buf, 1080, &[0x53, 0xef]) {
        return ImageFormat::Ext4;
    }
    // GPT header at LBA 1 (512 or 4096)
    if match_at(buf, 0x200, b"EFI PART") || match_at(buf, 0x1000, b"EFI PART") {
        return ImageFormat::Gpt;
    }
    // Unisoc PAC magic at 2116
    if match_at(buf, 2116, &[0xfa, 0xff, 0xfa, 0xff]) {
        return ImageFormat::Pac;
    }
    // Xiaomi logo magic at 4000 or 0x4000
    if match_at(buf, 4000, b"LOGO!!!!") || match_at(buf, 0x4000, b"LOGO!!!!") {
        return ImageFormat::Logo;
    }
    // Huawei UPDATE.APP magic at 0x5c
    if match_at(buf, 0x5c, &[0x55, 0xaa, 0x5a, 0xa5]) {
        return ImageFormat::UpdateApp;
    }
    if match_at(buf, 0, b"CP") && buf.len() >= 16 {
        return ImageFormat::Cpb;
    }

    ImageFormat::Unknown
}

pub fn detect_file_format(path: &Path) -> CkResult<ImageFormat> {
    detect_format(path)
}

pub fn detect_format(path: &Path) -> CkResult<ImageFormat> {
    detect_format_with_name(path, None)
}

pub fn detect_format_with_name(path: &Path, file_name_hint: Option<&str>) -> CkResult<ImageFormat> {
    let mut file = File::open(path)?;
    let mut buf = vec![0u8; 20480];
    let n = file.read(&mut buf)?;
    buf.truncate(n);

    let detected = detect_bytes_format(&buf);
    if detected != ImageFormat::Unknown {
        return Ok(detected);
    }

    // Extension fallbacks for headerless formats like raw brotli (.br)
    if let Some(ext) = file_name_hint
        .map(Path::new)
        .and_then(Path::extension)
        .or_else(|| path.extension())
        .and_then(|s| s.to_str())
    {
        if ext.eq_ignore_ascii_case("br") {
            return Ok(ImageFormat::Brotli);
        }
    }
    Ok(ImageFormat::Unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_parser_magics_and_hint_after_magic() {
        for magic in [
            b"(\x05\x00\x0041%\x80",
            b"\x18\x05\x00\x002yDP",
            b"(\x05\x00\x00$8\"%",
        ] {
            assert_eq!(detect_bytes_format(magic), ImageFormat::Kdz);
        }
        for offset in [0, 1024] {
            let mut data = vec![0; offset];
            data.extend_from_slice(b"SPLASH!!");
            assert_eq!(detect_bytes_format(&data), ImageFormat::Splash);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("42");
        std::fs::write(&path, b"raw").unwrap();
        assert_eq!(detect_format(&path).unwrap(), ImageFormat::Unknown);
        assert_eq!(
            detect_format_with_name(&path, Some("x.BR")).unwrap(),
            ImageFormat::Brotli
        );
        std::fs::write(&path, b"!MPK").unwrap();
        assert_eq!(
            detect_format_with_name(&path, Some("x.br")).unwrap(),
            ImageFormat::Mpk
        );
    }

    #[test]
    fn detects_key_android_formats() {
        assert_eq!(
            detect_bytes_format(b"CrAU\x00\x00\x00\x02"),
            ImageFormat::Payload
        );
        assert_eq!(
            detect_bytes_format(&[0x3a, 0xff, 0x26, 0xed]),
            ImageFormat::Sparse
        );
        assert_eq!(detect_bytes_format(b"ANDROID!1234"), ImageFormat::Boot);
        assert_eq!(
            detect_bytes_format(b"VNDRBOOT1234"),
            ImageFormat::VendorBoot
        );

        let mut erofs = vec![0u8; 2048];
        erofs[1024..1028].copy_from_slice(&[0xe2, 0xe1, 0xf5, 0xe0]);
        assert_eq!(detect_bytes_format(&erofs), ImageFormat::Erofs);

        let mut ext4 = vec![0u8; 2048];
        ext4[1080..1082].copy_from_slice(&[0x53, 0xef]);
        assert_eq!(detect_bytes_format(&ext4), ImageFormat::Ext4);

        let mut super_img = vec![0u8; 8192];
        super_img[0x1000..0x1004].copy_from_slice(&[0x67, 0x44, 0x6c, 0x61]);
        assert_eq!(detect_bytes_format(&super_img), ImageFormat::Super);
    }

    #[test]
    fn detects_mtk_logo_without_misclassifying_mtk_boot() {
        for name in [
            b"logo\0\0\0\0",
            b"logo1\0\0\0",
            b"LOGO\0\0\0\0",
            b"Logo_hd\0",
        ] {
            let mut mtk_logo = vec![0u8; 512];
            mtk_logo[0..4].copy_from_slice(&[0x88, 0x16, 0x88, 0x58]);
            mtk_logo[4..8].copy_from_slice(&0x0001_b96du32.to_le_bytes());
            mtk_logo[8..16].copy_from_slice(name);
            assert_eq!(detect_bytes_format(&mtk_logo), ImageFormat::MtkLogo);
            assert_eq!(ImageFormat::MtkLogo.as_str(), "mtk_logo");
        }

        // MTK-wrapped ANDROID! boot image must not be misdetected as MtkLogo.
        let mut mtk_boot = vec![0u8; 1024];
        mtk_boot[0..4].copy_from_slice(&[0x88, 0x16, 0x88, 0x58]);
        mtk_boot[8..15].copy_from_slice(b"BOOTIMG");
        mtk_boot[512..520].copy_from_slice(b"ANDROID!");
        assert_eq!(detect_bytes_format(&mtk_boot), ImageFormat::Boot);

        // Even if an MTK outer header had a "logo"-prefixed name, an ANDROID! payload at 512 is not MtkLogo.
        mtk_boot[8..12].copy_from_slice(b"logo");
        assert_eq!(detect_bytes_format(&mtk_boot), ImageFormat::Boot);
        mtk_boot[512..520].copy_from_slice(b"VNDRBOOT");
        assert_eq!(detect_bytes_format(&mtk_boot), ImageFormat::VendorBoot);
    }
}
