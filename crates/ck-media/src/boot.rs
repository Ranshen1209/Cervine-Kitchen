use crate::cpio::{extract_cpio, pack_cpio};
use ck_common::{
    align_up, compress_bytes, decompress_bytes, detect_bytes_format, write_file_atomic, CkError,
    CkResult, CompressionAlgo, ImageFormat, ProgressSink,
};
use serde::{Deserialize, Serialize};
use sha1::{Digest as _, Sha1};
use sha2::Sha256;
use std::fs;
use std::path::Path;

const BOOT_MAGIC: &[u8; 8] = b"ANDROID!";
const VENDOR_BOOT_MAGIC: &[u8; 8] = b"VNDRBOOT";
const MTK_MAGIC: u32 = 0x5888_1688;
const MTK_HEADER_SIZE: usize = 512;

const BOOT_V0_HEADER_SIZE: usize = 1632;
const BOOT_V1_HEADER_SIZE: usize = 1648;
const BOOT_V2_HEADER_SIZE: usize = 1660;
const BOOT_V3_HEADER_SIZE: usize = 1580;
const BOOT_V4_HEADER_SIZE: usize = 1584;
const BOOT_V3_PAGE_SIZE: u32 = 4096;

const VENDOR_BOOT_V3_HEADER_SIZE: usize = 2112;
const VENDOR_BOOT_V4_HEADER_SIZE: usize = 2128;
const VENDOR_RAMDISK_TABLE_ENTRY_V4_SIZE: usize = 108;

/// Summary information about an Android Boot or Vendor Boot image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootImageInfo {
    pub magic: String,
    pub header_version: u32,
    pub page_size: u32,
    pub kernel_size: u32,
    pub ramdisk_size: u32,
    pub second_size: u32,
    pub dtb_size: u32,
    pub recovery_dtbo_size: u32,
    pub bootconfig_size: u32,
    pub os_version: String,
    pub os_patch_level: String,
    pub cmdline: String,
    pub name: String,
    pub ramdisk_compression: String,
    pub is_vendor_boot: bool,
    pub has_mtk_header: bool,
}

/// Metadata for an individual Vendor Boot v4 ramdisk table entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VendorRamdiskEntryMeta {
    pub index: usize,
    pub ramdisk_type: u32,
    pub ramdisk_name: String,
    pub board_id: [u32; 16],
    pub compression: String,
    pub raw_size: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BootMetaFile {
    info: BootImageInfo,
    kernel_addr: u32,
    ramdisk_addr: u32,
    second_addr: u32,
    tags_addr: u32,
    dtb_addr: u64,
    os_version_raw: u32,
    id_hash_algo: String,
    legacy_dt_size: u32,
    signature_size: u32,
    mtk_outer_header_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mtk_outer_header_hex: Option<String>,
    vendor_ramdisk_table: Vec<VendorRamdiskEntryMeta>,
}

struct ParsedBoot<'a> {
    meta: BootMetaFile,
    kernel: &'a [u8],
    ramdisk: &'a [u8],
    second: &'a [u8],
    legacy_dt: &'a [u8],
    recovery_dtbo: &'a [u8],
    dtb: &'a [u8],
    signature: &'a [u8],
    bootconfig: &'a [u8],
    vendor_ramdisk_slices: Vec<&'a [u8]>,
}

fn read_u32_le(data: &[u8], off: usize, field: &'static str) -> CkResult<u32> {
    let end = off.checked_add(4).ok_or_else(|| {
        CkError::invalid_format("boot", format!("offset overflow reading {field}"))
    })?;
    let bytes: [u8; 4] = data
        .get(off..end)
        .ok_or_else(|| {
            CkError::invalid_format(
                "boot",
                format!("truncated header reading {field} at offset {off}"),
            )
        })?
        .try_into()
        .map_err(|_| CkError::invalid_format("boot", format!("failed to read {field}")))?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_u64_le(data: &[u8], off: usize, field: &'static str) -> CkResult<u64> {
    let end = off.checked_add(8).ok_or_else(|| {
        CkError::invalid_format("boot", format!("offset overflow reading {field}"))
    })?;
    let bytes: [u8; 8] = data
        .get(off..end)
        .ok_or_else(|| {
            CkError::invalid_format(
                "boot",
                format!("truncated header reading {field} at offset {off}"),
            )
        })?
        .try_into()
        .map_err(|_| CkError::invalid_format("boot", format!("failed to read {field}")))?;
    Ok(u64::from_le_bytes(bytes))
}

fn slice_section<'a>(
    data: &'a [u8],
    off: usize,
    len: usize,
    name: &'static str,
) -> CkResult<&'a [u8]> {
    let end = off.checked_add(len).ok_or_else(|| {
        CkError::invalid_format("boot", format!("section {name} offset overflow"))
    })?;
    data.get(off..end).ok_or_else(|| {
        CkError::invalid_format(
            "boot",
            format!(
                "section {name} out of bounds: offset {off}, size {len}, image len {}",
                data.len()
            ),
        )
    })
}

fn read_cstr(data: &[u8], off: usize, max_len: usize, field: &'static str) -> CkResult<String> {
    let slice = slice_section(data, off, max_len, field)?;
    let nul_pos = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    Ok(String::from_utf8_lossy(&slice[..nul_pos]).into_owned())
}

fn align_usize(val: usize, page_size: u32) -> CkResult<usize> {
    if page_size == 0 || !page_size.is_power_of_two() && !page_size.is_multiple_of(512) {
        return Err(CkError::invalid_format(
            "boot",
            format!("invalid page_size {page_size}"),
        ));
    }
    let aligned = align_up(val as u64, u64::from(page_size));
    usize::try_from(aligned)
        .map_err(|_| CkError::invalid_format("boot", "section alignment overflow"))
}

fn decode_os_version(raw: u32) -> (String, String) {
    let ver_bits = raw >> 11;
    let patch_bits = raw & 0x7ff;
    let os_ver = if ver_bits != 0 {
        let a = (ver_bits >> 14) & 0x7f;
        let b = (ver_bits >> 7) & 0x7f;
        let c = ver_bits & 0x7f;
        format!("{a}.{b}.{c}")
    } else {
        String::new()
    };
    let patch = if patch_bits != 0 {
        let year = (patch_bits >> 4) + 2000;
        let month = patch_bits & 0x0f;
        format!("{year:04}-{month:02}")
    } else {
        String::new()
    };
    (os_ver, patch)
}

fn detect_ramdisk_compression(buf: &[u8]) -> &'static str {
    if buf.is_empty() {
        return "none";
    }
    match detect_bytes_format(buf) {
        ImageFormat::Gzip => "gzip",
        ImageFormat::Lz4Legacy => "lz4_legacy",
        ImageFormat::Lz4 => "lz4",
        ImageFormat::Xz => "xz",
        ImageFormat::Zstd => "zstd",
        ImageFormat::Bzip2 => "bzip2",
        _ => {
            if buf.starts_with(b"070701") || buf.starts_with(b"070702") {
                "cpio"
            } else {
                "raw"
            }
        }
    }
}

fn compression_name_to_algo(name: &str) -> Option<CompressionAlgo> {
    match name {
        "gzip" => Some(CompressionAlgo::Gzip),
        "lz4_legacy" => Some(CompressionAlgo::Lz4Legacy),
        "lz4" => Some(CompressionAlgo::Lz4Frame),
        "xz" => Some(CompressionAlgo::Xz),
        "zstd" => Some(CompressionAlgo::Zstd),
        "bzip2" => Some(CompressionAlgo::Bzip2),
        _ => None,
    }
}

fn decompress_ramdisk_if_needed(raw: &[u8], compression: &str) -> CkResult<Vec<u8>> {
    if let Some(algo) = compression_name_to_algo(compression) {
        decompress_bytes(algo, raw)
    } else {
        Ok(raw.to_vec())
    }
}

fn compress_ramdisk_if_needed(raw: &[u8], compression: &str) -> CkResult<Vec<u8>> {
    if let Some(algo) = compression_name_to_algo(compression) {
        let level = match algo {
            CompressionAlgo::Zstd => 3,
            CompressionAlgo::Lz4Legacy => 9,
            _ => 6,
        };
        compress_bytes(algo, raw, level)
    } else {
        Ok(raw.to_vec())
    }
}

fn has_mtk_prefix(buf: &[u8]) -> bool {
    buf.len() >= 4 && u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) == MTK_MAGIC
}

fn parse_boot_bytes(raw_data: &[u8]) -> CkResult<ParsedBoot<'_>> {
    if raw_data.len() < 16 {
        return Err(CkError::invalid_format(
            "boot",
            "image too small to contain a valid boot header",
        ));
    }

    let mut mtk_outer_header_name: Option<String> = None;
    let data = if has_mtk_prefix(raw_data)
        && raw_data.len() >= MTK_HEADER_SIZE + 8
        && (&raw_data[MTK_HEADER_SIZE..MTK_HEADER_SIZE + 8] == BOOT_MAGIC
            || &raw_data[MTK_HEADER_SIZE..MTK_HEADER_SIZE + 8] == VENDOR_BOOT_MAGIC)
    {
        mtk_outer_header_name = Some(read_cstr(raw_data, 8, 32, "mtk_header_name")?);
        &raw_data[MTK_HEADER_SIZE..]
    } else {
        raw_data
    };

    let magic_bytes = slice_section(data, 0, 8, "magic")?;
    if magic_bytes == BOOT_MAGIC {
        parse_android_boot(data, mtk_outer_header_name)
    } else if magic_bytes == VENDOR_BOOT_MAGIC {
        parse_vendor_boot(data, mtk_outer_header_name)
    } else {
        Err(CkError::invalid_format(
            "boot",
            format!(
                "unrecognized boot magic: {:?}",
                String::from_utf8_lossy(magic_bytes)
            ),
        ))
    }
}

fn parse_android_boot<'a>(
    data: &'a [u8],
    mtk_outer_header_name: Option<String>,
) -> CkResult<ParsedBoot<'a>> {
    let field40 = read_u32_le(data, 40, "header_version")?;
    let (header_version, legacy_dt_size) = if field40 <= 4 {
        (field40, 0u32)
    } else {
        // Legacy boot v0 header where offset 40 held QCOM dt_size.
        (0u32, field40)
    };

    if header_version >= 3 {
        let min_hdr = if header_version == 4 {
            BOOT_V4_HEADER_SIZE
        } else {
            BOOT_V3_HEADER_SIZE
        };
        if data.len() < min_hdr {
            return Err(CkError::invalid_format(
                "boot",
                format!("truncated boot v{header_version} header"),
            ));
        }

        let kernel_size = read_u32_le(data, 8, "kernel_size")?;
        let ramdisk_size = read_u32_le(data, 12, "ramdisk_size")?;
        let os_version_raw = read_u32_le(data, 16, "os_version")?;
        let header_size = read_u32_le(data, 20, "header_size")?;
        let cmdline = read_cstr(data, 44, 1536, "cmdline")?;
        let signature_size = if header_version >= 4 {
            read_u32_le(data, 1580, "signature_size")?
        } else {
            0
        };

        let page_size = BOOT_V3_PAGE_SIZE;
        let hdr_pages = align_usize((header_size as usize).max(min_hdr), page_size)?;
        let kernel = slice_section(data, hdr_pages, kernel_size as usize, "kernel")?;
        let ramdisk_off = align_usize(hdr_pages.saturating_add(kernel_size as usize), page_size)?;
        let ramdisk = slice_section(data, ramdisk_off, ramdisk_size as usize, "ramdisk")?;

        let sig_off = align_usize(ramdisk_off.saturating_add(ramdisk_size as usize), page_size)?;
        let signature = if signature_size > 0 {
            slice_section(data, sig_off, signature_size as usize, "signature")?
        } else {
            &[]
        };

        let (os_version, os_patch_level) = decode_os_version(os_version_raw);
        let ramdisk_compression = detect_ramdisk_compression(ramdisk).to_string();
        let has_mtk_header =
            mtk_outer_header_name.is_some() || has_mtk_prefix(kernel) || has_mtk_prefix(ramdisk);

        let info = BootImageInfo {
            magic: "ANDROID!".to_string(),
            header_version,
            page_size,
            kernel_size,
            ramdisk_size,
            second_size: 0,
            dtb_size: 0,
            recovery_dtbo_size: 0,
            bootconfig_size: 0,
            os_version,
            os_patch_level,
            cmdline,
            name: String::new(),
            ramdisk_compression,
            is_vendor_boot: false,
            has_mtk_header,
        };

        let meta = BootMetaFile {
            info,
            kernel_addr: 0,
            ramdisk_addr: 0,
            second_addr: 0,
            tags_addr: 0,
            dtb_addr: 0,
            os_version_raw,
            id_hash_algo: "sha256".to_string(),
            legacy_dt_size: 0,
            signature_size: signature.len() as u32,
            mtk_outer_header_hex: None,
            mtk_outer_header_name,
            vendor_ramdisk_table: Vec::new(),
        };

        return Ok(ParsedBoot {
            meta,
            kernel,
            ramdisk,
            second: &[],
            legacy_dt: &[],
            recovery_dtbo: &[],
            dtb: &[],
            signature,
            bootconfig: &[],
            vendor_ramdisk_slices: Vec::new(),
        });
    }

    // Boot v0, v1, v2
    let min_hdr = match header_version {
        0 => 608, // Some minimal v0 headers omit extra_cmdline if page_size < 1632
        1 => BOOT_V1_HEADER_SIZE,
        2 => BOOT_V2_HEADER_SIZE,
        _ => {
            return Err(CkError::Unsupported(format!(
                "unsupported Android boot header version {header_version}"
            )))
        }
    };
    if data.len() < min_hdr {
        return Err(CkError::invalid_format(
            "boot",
            format!("truncated boot v{header_version} header"),
        ));
    }

    let kernel_size = read_u32_le(data, 8, "kernel_size")?;
    let kernel_addr = read_u32_le(data, 12, "kernel_addr")?;
    let ramdisk_size = read_u32_le(data, 16, "ramdisk_size")?;
    let ramdisk_addr = read_u32_le(data, 20, "ramdisk_addr")?;
    let second_size = read_u32_le(data, 24, "second_size")?;
    let second_addr = read_u32_le(data, 28, "second_addr")?;
    let tags_addr = read_u32_le(data, 32, "tags_addr")?;
    let page_size = read_u32_le(data, 36, "page_size")?;
    if page_size < 512 {
        return Err(CkError::invalid_format(
            "boot",
            format!("invalid boot v{header_version} page_size {page_size}"),
        ));
    }

    let os_version_raw = read_u32_le(data, 44, "os_version")?;
    let name = read_cstr(data, 48, 16, "name")?;
    let mut cmdline = read_cstr(data, 64, 512, "cmdline")?;
    let id_slice = slice_section(data, 576, 32, "id")?;
    let id_hash_algo = if id_slice[20..32].iter().all(|&b| b == 0) {
        "sha1".to_string()
    } else {
        "sha256".to_string()
    };

    if data.len() >= BOOT_V0_HEADER_SIZE && page_size as usize >= BOOT_V0_HEADER_SIZE {
        let extra_cmdline = read_cstr(data, 608, 1024, "extra_cmdline")?;
        if !extra_cmdline.is_empty() {
            cmdline.push_str(&extra_cmdline);
        }
    }

    let (recovery_dtbo_size, recovery_dtbo_offset, dtb_size, dtb_addr, header_size) =
        if header_version == 1 {
            (
                read_u32_le(data, 1632, "recovery_dtbo_size")?,
                read_u64_le(data, 1636, "recovery_dtbo_offset")?,
                0u32,
                0u64,
                read_u32_le(data, 1644, "header_size")?,
            )
        } else if header_version == 2 {
            (
                read_u32_le(data, 1632, "recovery_dtbo_size")?,
                read_u64_le(data, 1636, "recovery_dtbo_offset")?,
                read_u32_le(data, 1648, "dtb_size")?,
                read_u64_le(data, 1652, "dtb_addr")?,
                read_u32_le(data, 1644, "header_size")?,
            )
        } else {
            (0u32, 0u64, 0u32, 0u64, page_size)
        };

    let mut cursor = align_usize((header_size as usize).max(page_size as usize), page_size)?;
    let kernel = slice_section(data, cursor, kernel_size as usize, "kernel")?;
    cursor = align_usize(cursor.saturating_add(kernel_size as usize), page_size)?;

    let ramdisk = slice_section(data, cursor, ramdisk_size as usize, "ramdisk")?;
    cursor = align_usize(cursor.saturating_add(ramdisk_size as usize), page_size)?;

    let second = if second_size > 0 {
        let s = slice_section(data, cursor, second_size as usize, "second")?;
        cursor = align_usize(cursor.saturating_add(second_size as usize), page_size)?;
        s
    } else {
        &[]
    };

    let legacy_dt = if legacy_dt_size > 0 {
        let s = slice_section(data, cursor, legacy_dt_size as usize, "legacy_dt")?;
        cursor = align_usize(cursor.saturating_add(legacy_dt_size as usize), page_size)?;
        s
    } else {
        &[]
    };

    let recovery_dtbo = if recovery_dtbo_size > 0 {
        let off = if recovery_dtbo_offset > 0 {
            usize::try_from(recovery_dtbo_offset)
                .map_err(|_| CkError::invalid_format("boot", "recovery_dtbo_offset overflow"))?
        } else {
            cursor
        };
        let s = slice_section(data, off, recovery_dtbo_size as usize, "recovery_dtbo")?;
        cursor = align_usize(off.saturating_add(recovery_dtbo_size as usize), page_size)?;
        s
    } else {
        &[]
    };

    let dtb = if dtb_size > 0 {
        slice_section(data, cursor, dtb_size as usize, "dtb")?
    } else {
        &[]
    };

    let (os_version, os_patch_level) = decode_os_version(os_version_raw);
    let ramdisk_compression = detect_ramdisk_compression(ramdisk).to_string();
    let has_mtk_header =
        mtk_outer_header_name.is_some() || has_mtk_prefix(kernel) || has_mtk_prefix(ramdisk);

    let info = BootImageInfo {
        magic: "ANDROID!".to_string(),
        header_version,
        page_size,
        kernel_size,
        ramdisk_size,
        second_size,
        dtb_size,
        recovery_dtbo_size,
        bootconfig_size: 0,
        os_version,
        os_patch_level,
        cmdline,
        name,
        ramdisk_compression,
        is_vendor_boot: false,
        has_mtk_header,
    };

    let meta = BootMetaFile {
        info,
        kernel_addr,
        ramdisk_addr,
        second_addr,
        tags_addr,
        dtb_addr,
        os_version_raw,
        id_hash_algo,
        legacy_dt_size,
        signature_size: 0,
        mtk_outer_header_hex: None,
        mtk_outer_header_name,
        vendor_ramdisk_table: Vec::new(),
    };

    Ok(ParsedBoot {
        meta,
        kernel,
        ramdisk,
        second,
        legacy_dt,
        recovery_dtbo,
        dtb,
        signature: &[],
        bootconfig: &[],
        vendor_ramdisk_slices: Vec::new(),
    })
}

fn parse_vendor_boot<'a>(
    data: &'a [u8],
    mtk_outer_header_name: Option<String>,
) -> CkResult<ParsedBoot<'a>> {
    if data.len() < VENDOR_BOOT_V3_HEADER_SIZE {
        return Err(CkError::invalid_format(
            "vendor_boot",
            "truncated vendor_boot header",
        ));
    }

    let header_version = read_u32_le(data, 8, "header_version")?;
    if header_version != 3 && header_version != 4 {
        return Err(CkError::Unsupported(format!(
            "unsupported vendor_boot header version {header_version}"
        )));
    }
    if header_version == 4 && data.len() < VENDOR_BOOT_V4_HEADER_SIZE {
        return Err(CkError::invalid_format(
            "vendor_boot",
            "truncated vendor_boot v4 header",
        ));
    }

    let page_size = read_u32_le(data, 12, "page_size")?;
    if page_size < 512 {
        return Err(CkError::invalid_format(
            "vendor_boot",
            format!("invalid page_size {page_size}"),
        ));
    }
    let kernel_addr = read_u32_le(data, 16, "kernel_addr")?;
    let ramdisk_addr = read_u32_le(data, 20, "ramdisk_addr")?;
    let vendor_ramdisk_size = read_u32_le(data, 24, "vendor_ramdisk_size")?;
    let cmdline = read_cstr(data, 28, 2048, "cmdline")?;
    let tags_addr = read_u32_le(data, 2076, "tags_addr")?;
    let name = read_cstr(data, 2080, 16, "name")?;
    let header_size = read_u32_le(data, 2096, "header_size")?;
    let dtb_size = read_u32_le(data, 2100, "dtb_size")?;
    let dtb_addr = read_u64_le(data, 2104, "dtb_addr")?;

    let (table_size, table_entry_num, table_entry_size, bootconfig_size) = if header_version == 4 {
        (
            read_u32_le(data, 2112, "vendor_ramdisk_table_size")?,
            read_u32_le(data, 2116, "vendor_ramdisk_table_entry_num")?,
            read_u32_le(data, 2120, "vendor_ramdisk_table_entry_size")?,
            read_u32_le(data, 2124, "bootconfig_size")?,
        )
    } else {
        (0, 0, 0, 0)
    };

    let min_hdr = if header_version == 4 {
        VENDOR_BOOT_V4_HEADER_SIZE
    } else {
        VENDOR_BOOT_V3_HEADER_SIZE
    };
    let mut cursor = align_usize((header_size as usize).max(min_hdr), page_size)?;

    let ramdisk = slice_section(data, cursor, vendor_ramdisk_size as usize, "vendor_ramdisk")?;
    cursor = align_usize(
        cursor.saturating_add(vendor_ramdisk_size as usize),
        page_size,
    )?;

    let dtb = if dtb_size > 0 {
        let s = slice_section(data, cursor, dtb_size as usize, "dtb")?;
        cursor = align_usize(cursor.saturating_add(dtb_size as usize), page_size)?;
        s
    } else {
        &[]
    };

    let mut vendor_ramdisk_table = Vec::new();
    let mut vendor_ramdisk_slices = Vec::new();

    if header_version == 4 && table_size > 0 {
        let table_bytes = slice_section(data, cursor, table_size as usize, "vendor_ramdisk_table")?;
        cursor = align_usize(cursor.saturating_add(table_size as usize), page_size)?;

        let entry_sz = table_entry_size as usize;
        if table_entry_num > 0 && entry_sz < VENDOR_RAMDISK_TABLE_ENTRY_V4_SIZE {
            return Err(CkError::invalid_format(
                "vendor_boot",
                format!("vendor_ramdisk_table_entry_size too small: {entry_sz}"),
            ));
        }

        for idx in 0..(table_entry_num as usize) {
            let e_off = idx.checked_mul(entry_sz).ok_or_else(|| {
                CkError::invalid_format("vendor_boot", "table entry offset overflow")
            })?;
            let entry_bytes =
                slice_section(table_bytes, e_off, entry_sz, "vendor_ramdisk_table_entry")?;

            let r_size = read_u32_le(entry_bytes, 0, "entry.ramdisk_size")?;
            let r_offset = read_u32_le(entry_bytes, 4, "entry.ramdisk_offset")?;
            let r_type = read_u32_le(entry_bytes, 8, "entry.ramdisk_type")?;
            let r_name = read_cstr(entry_bytes, 12, 32, "entry.ramdisk_name")?;
            let mut board_id = [0u32; 16];
            for (b_i, slot) in board_id.iter_mut().enumerate() {
                *slot = read_u32_le(entry_bytes, 44 + b_i * 4, "entry.board_id")?;
            }

            let slice = slice_section(
                ramdisk,
                r_offset as usize,
                r_size as usize,
                "vendor_ramdisk_entry",
            )?;
            let comp = detect_ramdisk_compression(slice).to_string();

            vendor_ramdisk_table.push(VendorRamdiskEntryMeta {
                index: idx,
                ramdisk_type: r_type,
                ramdisk_name: r_name,
                board_id,
                compression: comp,
                raw_size: r_size,
            });
            vendor_ramdisk_slices.push(slice);
        }
    }

    let bootconfig = if header_version == 4 && bootconfig_size > 0 {
        slice_section(data, cursor, bootconfig_size as usize, "bootconfig")?
    } else {
        &[]
    };

    let ramdisk_compression = if let Some(first) = vendor_ramdisk_table.first() {
        first.compression.clone()
    } else {
        detect_ramdisk_compression(ramdisk).to_string()
    };
    let has_mtk_header = mtk_outer_header_name.is_some() || has_mtk_prefix(ramdisk);

    let info = BootImageInfo {
        magic: "VNDRBOOT".to_string(),
        header_version,
        page_size,
        kernel_size: 0,
        ramdisk_size: vendor_ramdisk_size,
        second_size: 0,
        dtb_size,
        recovery_dtbo_size: 0,
        bootconfig_size,
        os_version: String::new(),
        os_patch_level: String::new(),
        cmdline,
        name,
        ramdisk_compression,
        is_vendor_boot: true,
        has_mtk_header,
    };

    let meta = BootMetaFile {
        info,
        kernel_addr,
        ramdisk_addr,
        second_addr: 0,
        tags_addr,
        dtb_addr,
        os_version_raw: 0,
        id_hash_algo: "sha256".to_string(),
        legacy_dt_size: 0,
        signature_size: 0,
        mtk_outer_header_hex: None,
        mtk_outer_header_name,
        vendor_ramdisk_table,
    };

    Ok(ParsedBoot {
        meta,
        kernel: &[],
        ramdisk,
        second: &[],
        legacy_dt: &[],
        recovery_dtbo: &[],
        dtb,
        signature: &[],
        bootconfig,
        vendor_ramdisk_slices,
    })
}

/// Inspect an Android Boot (v0–v4) or Vendor Boot (v3–v4) image without extracting files.
pub fn inspect_boot(path: &Path) -> CkResult<BootImageInfo> {
    let data = fs::read(path)?;
    let parsed = parse_boot_bytes(&data)?;
    Ok(parsed.meta.info)
}

/// Unpack an Android Boot (v0–v4) or Vendor Boot (v3–v4) image into `out_dir`.
pub fn unpack_boot(
    src: &Path,
    out_dir: &Path,
    unpack_ramdisk: bool,
    sink: &dyn ProgressSink,
) -> CkResult<BootImageInfo> {
    sink.check_canceled()?;
    sink.progress(Some(5.0), "Reading boot image");
    let data = fs::read(src)?;
    let mut parsed = parse_boot_bytes(&data)?;
    if parsed.meta.mtk_outer_header_name.is_some() {
        parsed.meta.mtk_outer_header_hex = Some(hex::encode(&data[..MTK_HEADER_SIZE]));
    }

    fs::create_dir_all(out_dir)?;

    if !parsed.kernel.is_empty() {
        write_file_atomic(&out_dir.join("kernel"), parsed.kernel)?;
    }
    if !parsed.second.is_empty() {
        write_file_atomic(&out_dir.join("second"), parsed.second)?;
    }
    if !parsed.legacy_dt.is_empty() {
        write_file_atomic(&out_dir.join("dt"), parsed.legacy_dt)?;
    }
    if !parsed.recovery_dtbo.is_empty() {
        write_file_atomic(&out_dir.join("recovery_dtbo"), parsed.recovery_dtbo)?;
    }
    if !parsed.dtb.is_empty() {
        write_file_atomic(&out_dir.join("dtb"), parsed.dtb)?;
    }
    if !parsed.bootconfig.is_empty() {
        write_file_atomic(&out_dir.join("bootconfig"), parsed.bootconfig)?;
    }
    if !parsed.signature.is_empty() {
        write_file_atomic(&out_dir.join("boot_signature"), parsed.signature)?;
    }

    sink.progress(Some(45.0), "Extracting ramdisk");

    if parsed.meta.info.is_vendor_boot && !parsed.meta.vendor_ramdisk_table.is_empty() {
        for (entry_meta, raw_slice) in parsed
            .meta
            .vendor_ramdisk_table
            .iter()
            .zip(parsed.vendor_ramdisk_slices.iter())
        {
            sink.check_canceled()?;
            let decompressed = decompress_ramdisk_if_needed(raw_slice, &entry_meta.compression)?;
            let cpio_name = format!("vendor_ramdisk_{:02}.cpio", entry_meta.index);
            write_file_atomic(&out_dir.join(&cpio_name), &decompressed)?;

            if unpack_ramdisk
                && (decompressed.starts_with(b"070701") || decompressed.starts_with(b"070702"))
            {
                let rdir = out_dir.join(format!("vendor_ramdisk_{:02}", entry_meta.index));
                let manifest = out_dir.join(format!(
                    "vendor_ramdisk_{:02}_cpio_manifest.json",
                    entry_meta.index
                ));
                extract_cpio(&decompressed, &rdir, &manifest)?;
            }
        }
        // Also write single-entry convenience ramdisk.cpio if there is exactly 1 table entry.
        if parsed.meta.vendor_ramdisk_table.len() == 1 {
            let entry0 = &parsed.meta.vendor_ramdisk_table[0];
            let decompressed =
                decompress_ramdisk_if_needed(parsed.vendor_ramdisk_slices[0], &entry0.compression)?;
            write_file_atomic(&out_dir.join("ramdisk.cpio"), &decompressed)?;
        }
    } else if !parsed.ramdisk.is_empty() {
        let decompressed =
            decompress_ramdisk_if_needed(parsed.ramdisk, &parsed.meta.info.ramdisk_compression)?;
        write_file_atomic(&out_dir.join("ramdisk.cpio"), &decompressed)?;

        if unpack_ramdisk
            && (decompressed.starts_with(b"070701") || decompressed.starts_with(b"070702"))
        {
            let ramdisk_dir = out_dir.join("ramdisk");
            let manifest_path = out_dir.join("ramdisk_cpio_manifest.json");
            extract_cpio(&decompressed, &ramdisk_dir, &manifest_path)?;
        }
    }

    let meta_json = serde_json::to_vec_pretty(&parsed.meta)?;
    write_file_atomic(&out_dir.join("boot_meta.json"), &meta_json)?;

    sink.progress(Some(100.0), "Boot image unpacked");
    Ok(parsed.meta.info)
}

fn read_optional_file(path: &Path) -> CkResult<Vec<u8>> {
    if path.is_file() {
        Ok(fs::read(path)?)
    } else {
        Ok(Vec::new())
    }
}

fn push_padded(out: &mut Vec<u8>, bytes: &[u8], page_size: u32) -> CkResult<()> {
    out.extend_from_slice(bytes);
    let target = align_usize(out.len(), page_size)?;
    out.resize(target, 0);
    Ok(())
}

fn write_fixed_str(buf: &mut [u8], s: &str) {
    let bytes = s.as_bytes();
    let copy_len = bytes.len().min(buf.len().saturating_sub(1));
    buf[..copy_len].copy_from_slice(&bytes[..copy_len]);
}

#[allow(clippy::too_many_arguments)]
fn compute_boot_id(
    algo: &str,
    kernel: &[u8],
    ramdisk: &[u8],
    second: &[u8],
    legacy_dt: &[u8],
    recovery_dtbo: &[u8],
    dtb: &[u8],
    header_version: u32,
) -> [u8; 32] {
    let mut id = [0u8; 32];
    if algo == "sha256" {
        let mut h = Sha256::new();
        h.update(kernel);
        h.update((kernel.len() as u32).to_le_bytes());
        h.update(ramdisk);
        h.update((ramdisk.len() as u32).to_le_bytes());
        h.update(second);
        h.update((second.len() as u32).to_le_bytes());
        if !legacy_dt.is_empty() {
            h.update(legacy_dt);
            h.update((legacy_dt.len() as u32).to_le_bytes());
        }
        if header_version >= 1 {
            h.update(recovery_dtbo);
            h.update((recovery_dtbo.len() as u32).to_le_bytes());
        }
        if header_version >= 2 {
            h.update(dtb);
            h.update((dtb.len() as u32).to_le_bytes());
        }
        let digest = h.finalize();
        id.copy_from_slice(&digest[..32]);
    } else {
        let mut h = Sha1::new();
        h.update(kernel);
        h.update((kernel.len() as u32).to_le_bytes());
        h.update(ramdisk);
        h.update((ramdisk.len() as u32).to_le_bytes());
        h.update(second);
        h.update((second.len() as u32).to_le_bytes());
        if !legacy_dt.is_empty() {
            h.update(legacy_dt);
            h.update((legacy_dt.len() as u32).to_le_bytes());
        }
        if header_version >= 1 {
            h.update(recovery_dtbo);
            h.update((recovery_dtbo.len() as u32).to_le_bytes());
        }
        if header_version >= 2 {
            h.update(dtb);
            h.update((dtb.len() as u32).to_le_bytes());
        }
        let digest = h.finalize();
        id[..20].copy_from_slice(&digest[..20]);
    }
    id
}

fn build_ramdisk_blob(
    dir: &Path,
    dir_name: &str,
    cpio_name: &str,
    manifest_name: &str,
    compression: &str,
) -> CkResult<Vec<u8>> {
    let sub_dir = dir.join(dir_name);
    let manifest = dir.join(manifest_name);
    let cpio_path = dir.join(cpio_name);

    let uncompressed = if sub_dir.is_dir() {
        let m = if manifest.is_file() {
            Some(manifest.as_path())
        } else {
            None
        };
        pack_cpio(&sub_dir, m)?
    } else if cpio_path.is_file() {
        fs::read(&cpio_path)?
    } else {
        return Ok(Vec::new());
    };

    if uncompressed.is_empty() {
        return Ok(Vec::new());
    }

    compress_ramdisk_if_needed(&uncompressed, compression)
}

/// Repack an unpacked Android Boot or Vendor Boot directory back into a bootable image.
pub fn repack_boot(
    unpacked_dir: &Path,
    out_img: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<BootImageInfo> {
    sink.check_canceled()?;
    let meta_path = unpacked_dir.join("boot_meta.json");
    if !meta_path.is_file() {
        return Err(CkError::NotFound(format!(
            "boot_meta.json not found in {}",
            unpacked_dir.display()
        )));
    }
    let meta_raw = fs::read(&meta_path)?;
    let meta: BootMetaFile = serde_json::from_slice(&meta_raw)?;

    sink.progress(Some(20.0), "Packing ramdisk and sections");

    let mut image = if meta.info.is_vendor_boot {
        repack_vendor_boot(unpacked_dir, &meta)?
    } else {
        repack_android_boot(unpacked_dir, &meta)?
    };

    if let Some(ref mtk_name) = meta.mtk_outer_header_name {
        let mut wrapped = Vec::with_capacity(MTK_HEADER_SIZE + image.len());
        let mut mtk_hdr = [0xffu8; MTK_HEADER_SIZE];
        if let Some(raw) = &meta.mtk_outer_header_hex {
            hex::decode_to_slice(raw, &mut mtk_hdr)
                .map_err(|_| CkError::invalid_format("boot", "invalid MTK header bytes"))?;
            if !has_mtk_prefix(&mtk_hdr) {
                return Err(CkError::invalid_format("boot", "invalid MTK header magic"));
            }
        } else {
            // Older metadata only stored the name.
            mtk_hdr[0..4].copy_from_slice(&MTK_MAGIC.to_le_bytes());
            mtk_hdr[8..40].fill(0);
            write_fixed_str(&mut mtk_hdr[8..40], mtk_name);
        }
        let payload_len = u32::try_from(image.len()).map_err(|_| {
            CkError::InvalidArgument("boot image exceeds 4 GiB for MTK header".to_string())
        })?;
        mtk_hdr[4..8].copy_from_slice(&payload_len.to_le_bytes());
        wrapped.extend_from_slice(&mtk_hdr);
        wrapped.extend_from_slice(&image);
        image = wrapped;
    }

    sink.progress(Some(90.0), "Writing boot image");
    write_file_atomic(out_img, &image)?;

    let rebuilt = parse_boot_bytes(&image)?;
    sink.progress(Some(100.0), "Boot image repacked");
    Ok(rebuilt.meta.info)
}

fn repack_android_boot(unpacked_dir: &Path, meta: &BootMetaFile) -> CkResult<Vec<u8>> {
    let kernel = read_optional_file(&unpacked_dir.join("kernel"))?;
    let ramdisk = build_ramdisk_blob(
        unpacked_dir,
        "ramdisk",
        "ramdisk.cpio",
        "ramdisk_cpio_manifest.json",
        &meta.info.ramdisk_compression,
    )?;
    let second = read_optional_file(&unpacked_dir.join("second"))?;
    let legacy_dt = read_optional_file(&unpacked_dir.join("dt"))?;
    let recovery_dtbo = read_optional_file(&unpacked_dir.join("recovery_dtbo"))?;
    let dtb = read_optional_file(&unpacked_dir.join("dtb"))?;
    let signature = read_optional_file(&unpacked_dir.join("boot_signature"))?;

    let ver = meta.info.header_version;
    let mut out = Vec::new();

    if ver >= 3 {
        let page_size = BOOT_V3_PAGE_SIZE;
        let hdr_size = if ver == 4 {
            BOOT_V4_HEADER_SIZE
        } else {
            BOOT_V3_HEADER_SIZE
        };
        let mut hdr = vec![0u8; hdr_size];
        hdr[0..8].copy_from_slice(BOOT_MAGIC);
        hdr[8..12].copy_from_slice(&(kernel.len() as u32).to_le_bytes());
        hdr[12..16].copy_from_slice(&(ramdisk.len() as u32).to_le_bytes());
        hdr[16..20].copy_from_slice(&meta.os_version_raw.to_le_bytes());
        hdr[20..24].copy_from_slice(&(hdr_size as u32).to_le_bytes());
        hdr[40..44].copy_from_slice(&ver.to_le_bytes());
        write_fixed_str(&mut hdr[44..1580], &meta.info.cmdline);
        if ver == 4 {
            hdr[1580..1584].copy_from_slice(&(signature.len() as u32).to_le_bytes());
        }

        push_padded(&mut out, &hdr, page_size)?;
        if !kernel.is_empty() {
            push_padded(&mut out, &kernel, page_size)?;
        }
        if !ramdisk.is_empty() {
            push_padded(&mut out, &ramdisk, page_size)?;
        }
        if ver == 4 && !signature.is_empty() {
            push_padded(&mut out, &signature, page_size)?;
        }
        return Ok(out);
    }

    // Boot v0, v1, v2
    let page_size = meta.info.page_size.max(2048);
    let hdr_size = match ver {
        0 => BOOT_V0_HEADER_SIZE,
        1 => BOOT_V1_HEADER_SIZE,
        2 => BOOT_V2_HEADER_SIZE,
        _ => {
            return Err(CkError::Unsupported(format!(
                "unsupported Android boot version {ver}"
            )))
        }
    };

    let hdr_pages = align_usize(hdr_size, page_size)?;
    let kernel_pages = align_usize(kernel.len(), page_size)?;
    let ramdisk_pages = align_usize(ramdisk.len(), page_size)?;
    let second_pages = align_usize(second.len(), page_size)?;
    let legacy_dt_pages = align_usize(legacy_dt.len(), page_size)?;

    let recovery_dtbo_offset = if ver >= 1 && !recovery_dtbo.is_empty() {
        (hdr_pages + kernel_pages + ramdisk_pages + second_pages + legacy_dt_pages) as u64
    } else {
        0u64
    };

    let boot_id = compute_boot_id(
        &meta.id_hash_algo,
        &kernel,
        &ramdisk,
        &second,
        &legacy_dt,
        &recovery_dtbo,
        &dtb,
        ver,
    );

    let mut hdr = vec![0u8; hdr_size];
    hdr[0..8].copy_from_slice(BOOT_MAGIC);
    hdr[8..12].copy_from_slice(&(kernel.len() as u32).to_le_bytes());
    hdr[12..16].copy_from_slice(&meta.kernel_addr.to_le_bytes());
    hdr[16..20].copy_from_slice(&(ramdisk.len() as u32).to_le_bytes());
    hdr[20..24].copy_from_slice(&meta.ramdisk_addr.to_le_bytes());
    hdr[24..28].copy_from_slice(&(second.len() as u32).to_le_bytes());
    hdr[28..32].copy_from_slice(&meta.second_addr.to_le_bytes());
    hdr[32..36].copy_from_slice(&meta.tags_addr.to_le_bytes());
    hdr[36..40].copy_from_slice(&page_size.to_le_bytes());
    let field40 = if ver == 0 && !legacy_dt.is_empty() {
        legacy_dt.len() as u32
    } else {
        ver
    };
    hdr[40..44].copy_from_slice(&field40.to_le_bytes());
    hdr[44..48].copy_from_slice(&meta.os_version_raw.to_le_bytes());
    write_fixed_str(&mut hdr[48..64], &meta.info.name);

    let cmd_bytes = meta.info.cmdline.as_bytes();
    let main_len = cmd_bytes.len().min(511);
    hdr[64..64 + main_len].copy_from_slice(&cmd_bytes[..main_len]);
    hdr[576..608].copy_from_slice(&boot_id);
    if cmd_bytes.len() > 511 {
        let extra = &cmd_bytes[511..];
        let extra_len = extra.len().min(1023);
        hdr[608..608 + extra_len].copy_from_slice(&extra[..extra_len]);
    }

    if ver >= 1 {
        hdr[1632..1636].copy_from_slice(&(recovery_dtbo.len() as u32).to_le_bytes());
        hdr[1636..1644].copy_from_slice(&recovery_dtbo_offset.to_le_bytes());
        hdr[1644..1648].copy_from_slice(&(hdr_size as u32).to_le_bytes());
    }
    if ver >= 2 {
        hdr[1648..1652].copy_from_slice(&(dtb.len() as u32).to_le_bytes());
        hdr[1652..1660].copy_from_slice(&meta.dtb_addr.to_le_bytes());
    }

    push_padded(&mut out, &hdr, page_size)?;
    if !kernel.is_empty() {
        push_padded(&mut out, &kernel, page_size)?;
    }
    if !ramdisk.is_empty() {
        push_padded(&mut out, &ramdisk, page_size)?;
    }
    if !second.is_empty() {
        push_padded(&mut out, &second, page_size)?;
    }
    if !legacy_dt.is_empty() {
        push_padded(&mut out, &legacy_dt, page_size)?;
    }
    if ver >= 1 && !recovery_dtbo.is_empty() {
        push_padded(&mut out, &recovery_dtbo, page_size)?;
    }
    if ver >= 2 && !dtb.is_empty() {
        push_padded(&mut out, &dtb, page_size)?;
    }

    Ok(out)
}

fn repack_vendor_boot(unpacked_dir: &Path, meta: &BootMetaFile) -> CkResult<Vec<u8>> {
    let ver = meta.info.header_version;
    if ver != 3 && ver != 4 {
        return Err(CkError::Unsupported(format!(
            "unsupported vendor_boot version {ver}"
        )));
    }
    let page_size = meta.info.page_size.max(2048);
    let dtb = read_optional_file(&unpacked_dir.join("dtb"))?;
    let bootconfig = read_optional_file(&unpacked_dir.join("bootconfig"))?;

    let mut vendor_ramdisk = Vec::new();
    let mut table_bytes = Vec::new();
    let mut table_entry_num: u32 = 0;

    if ver == 4 && !meta.vendor_ramdisk_table.is_empty() {
        for entry in &meta.vendor_ramdisk_table {
            let dir_name = format!("vendor_ramdisk_{:02}", entry.index);
            let cpio_name = format!("vendor_ramdisk_{:02}.cpio", entry.index);
            let manifest_name = format!("vendor_ramdisk_{:02}_cpio_manifest.json", entry.index);
            let blob = build_ramdisk_blob(
                unpacked_dir,
                &dir_name,
                &cpio_name,
                &manifest_name,
                &entry.compression,
            )?;

            if entry.raw_size > 0 && blob.is_empty() {
                return Err(CkError::NotFound(format!(
                    "missing or empty {dir_name} / {cpio_name}"
                )));
            }
            let offset = vendor_ramdisk.len() as u32;
            let size = blob.len() as u32;
            vendor_ramdisk.extend_from_slice(&blob);

            let mut row = [0u8; VENDOR_RAMDISK_TABLE_ENTRY_V4_SIZE];
            row[0..4].copy_from_slice(&size.to_le_bytes());
            row[4..8].copy_from_slice(&offset.to_le_bytes());
            row[8..12].copy_from_slice(&entry.ramdisk_type.to_le_bytes());
            write_fixed_str(&mut row[12..44], &entry.ramdisk_name);
            for (i, &bid) in entry.board_id.iter().enumerate() {
                row[44 + i * 4..48 + i * 4].copy_from_slice(&bid.to_le_bytes());
            }
            table_bytes.extend_from_slice(&row);
            table_entry_num += 1;
        }
    } else {
        vendor_ramdisk = build_ramdisk_blob(
            unpacked_dir,
            "ramdisk",
            "ramdisk.cpio",
            "ramdisk_cpio_manifest.json",
            &meta.info.ramdisk_compression,
        )?;
    }

    let hdr_size = if ver == 4 {
        VENDOR_BOOT_V4_HEADER_SIZE
    } else {
        VENDOR_BOOT_V3_HEADER_SIZE
    };
    let mut hdr = vec![0u8; hdr_size];
    hdr[0..8].copy_from_slice(VENDOR_BOOT_MAGIC);
    hdr[8..12].copy_from_slice(&ver.to_le_bytes());
    hdr[12..16].copy_from_slice(&page_size.to_le_bytes());
    hdr[16..20].copy_from_slice(&meta.kernel_addr.to_le_bytes());
    hdr[20..24].copy_from_slice(&meta.ramdisk_addr.to_le_bytes());
    hdr[24..28].copy_from_slice(&(vendor_ramdisk.len() as u32).to_le_bytes());
    write_fixed_str(&mut hdr[28..2076], &meta.info.cmdline);
    hdr[2076..2080].copy_from_slice(&meta.tags_addr.to_le_bytes());
    write_fixed_str(&mut hdr[2080..2096], &meta.info.name);
    hdr[2096..2100].copy_from_slice(&(hdr_size as u32).to_le_bytes());
    hdr[2100..2104].copy_from_slice(&(dtb.len() as u32).to_le_bytes());
    hdr[2104..2112].copy_from_slice(&meta.dtb_addr.to_le_bytes());

    if ver == 4 {
        hdr[2112..2116].copy_from_slice(&(table_bytes.len() as u32).to_le_bytes());
        hdr[2116..2120].copy_from_slice(&table_entry_num.to_le_bytes());
        hdr[2120..2124].copy_from_slice(&(VENDOR_RAMDISK_TABLE_ENTRY_V4_SIZE as u32).to_le_bytes());
        hdr[2124..2128].copy_from_slice(&(bootconfig.len() as u32).to_le_bytes());
    }

    let mut out = Vec::new();
    push_padded(&mut out, &hdr, page_size)?;
    if !vendor_ramdisk.is_empty() {
        push_padded(&mut out, &vendor_ramdisk, page_size)?;
    }
    if !dtb.is_empty() {
        push_padded(&mut out, &dtb, page_size)?;
    }
    if ver == 4 && !table_bytes.is_empty() {
        push_padded(&mut out, &table_bytes, page_size)?;
    }
    if ver == 4 && !bootconfig.is_empty() {
        push_padded(&mut out, &bootconfig, page_size)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ck_common::NoopSink;
    use tempfile::TempDir;

    fn make_sample_cpio(tmp: &Path, label: &str) -> Vec<u8> {
        let dir = tmp.join(format!("cpio_seed_{label}"));
        fs::create_dir_all(dir.join("etc")).expect("mkdir");
        fs::write(dir.join("init"), format!("#!/bin/sh\necho {label}\n")).expect("write");
        fs::write(dir.join("etc/prop.conf"), b"ro.test=1\n").expect("write");
        pack_cpio(&dir, None).expect("pack cpio")
    }

    fn encode_os_version(a: u32, b: u32, c: u32, year: u32, month: u32) -> u32 {
        let ver = (a << 14) | (b << 7) | c;
        let patch = ((year - 2000) << 4) | month;
        (ver << 11) | patch
    }

    #[test]
    fn roundtrip_boot_v2_with_gzip_ramdisk() {
        let tmp = TempDir::new().expect("tempdir");
        let sink = NoopSink::new();
        let cpio = make_sample_cpio(tmp.path(), "v2");
        let gz_ramdisk = compress_bytes(CompressionAlgo::Gzip, &cpio, 6).expect("gzip");
        let kernel = b"FAKE_ARM64_KERNEL_IMAGE_V2".repeat(64);
        let dtb = b"\xd0\x0d\xfe\xedFAKE_DTB_BLOB".repeat(16);
        let recovery_dtbo = b"\xd7\xb7\xab\x1eFAKE_RECOVERY_DTBO".repeat(8);

        let page_size = 4096u32;
        let os_raw = encode_os_version(14, 0, 0, 2025, 3);
        let meta = BootMetaFile {
            info: BootImageInfo {
                magic: "ANDROID!".to_string(),
                header_version: 2,
                page_size,
                kernel_size: kernel.len() as u32,
                ramdisk_size: gz_ramdisk.len() as u32,
                second_size: 0,
                dtb_size: dtb.len() as u32,
                recovery_dtbo_size: recovery_dtbo.len() as u32,
                bootconfig_size: 0,
                os_version: "14.0.0".to_string(),
                os_patch_level: "2025-03".to_string(),
                cmdline: "console=ttyMSM0,115200n8 androidboot.hardware=qcom".to_string(),
                name: "cervine".to_string(),
                ramdisk_compression: "gzip".to_string(),
                is_vendor_boot: false,
                has_mtk_header: false,
            },
            kernel_addr: 0x0000_8000,
            ramdisk_addr: 0x0100_0000,
            second_addr: 0x00f0_0000,
            tags_addr: 0x0000_0100,
            dtb_addr: 0x01f0_0000,
            os_version_raw: os_raw,
            id_hash_algo: "sha1".to_string(),
            legacy_dt_size: 0,
            signature_size: 0,
            mtk_outer_header_hex: None,
            mtk_outer_header_name: None,
            vendor_ramdisk_table: Vec::new(),
        };

        let seed_dir = tmp.path().join("seed_v2");
        fs::create_dir_all(&seed_dir).expect("mkdir");
        fs::write(seed_dir.join("kernel"), &kernel).expect("kernel");
        fs::write(seed_dir.join("ramdisk.cpio"), &cpio).expect("cpio");
        fs::write(seed_dir.join("dtb"), &dtb).expect("dtb");
        fs::write(seed_dir.join("recovery_dtbo"), &recovery_dtbo).expect("rec_dtbo");
        fs::write(
            seed_dir.join("boot_meta.json"),
            serde_json::to_vec_pretty(&meta).expect("json"),
        )
        .expect("meta");

        let boot_img = tmp.path().join("boot_v2.img");
        let built = repack_boot(&seed_dir, &boot_img, &sink).expect("build v2");
        assert_eq!(built.header_version, 2);
        assert_eq!(built.os_version, "14.0.0");
        assert_eq!(built.os_patch_level, "2025-03");
        assert_eq!(built.ramdisk_compression, "gzip");
        assert_eq!(built.name, "cervine");

        let inspected = inspect_boot(&boot_img).expect("inspect v2");
        assert_eq!(inspected, built);

        let unpacked = tmp.path().join("unpacked_v2");
        let info = unpack_boot(&boot_img, &unpacked, true, &sink).expect("unpack v2");
        assert_eq!(info, built);
        assert_eq!(
            fs::read_to_string(unpacked.join("ramdisk/init")).expect("ramdisk init"),
            "#!/bin/sh\necho v2\n"
        );
        assert_eq!(fs::read(unpacked.join("dtb")).expect("dtb"), dtb);

        let repacked = tmp.path().join("boot_v2_repacked.img");
        let info2 = repack_boot(&unpacked, &repacked, &sink).expect("repack v2");
        assert_eq!(info2, built);
        assert_eq!(
            fs::read(&boot_img).expect("orig"),
            fs::read(&repacked).expect("repacked"),
            "Boot v2 unpack->repack should be byte-exact"
        );
    }

    #[test]
    fn roundtrip_boot_v4_with_lz4_legacy_ramdisk() {
        let tmp = TempDir::new().expect("tempdir");
        let sink = NoopSink::new();
        let cpio = make_sample_cpio(tmp.path(), "v4");
        let kernel = b"FAKE_GKI_KERNEL_V4".repeat(128);
        let sig = b"AVB0_BOOT_SIGNATURE_TEST".repeat(4);

        let os_raw = encode_os_version(15, 0, 0, 2026, 2);
        let meta = BootMetaFile {
            info: BootImageInfo {
                magic: "ANDROID!".to_string(),
                header_version: 4,
                page_size: 4096,
                kernel_size: kernel.len() as u32,
                ramdisk_size: 0,
                second_size: 0,
                dtb_size: 0,
                recovery_dtbo_size: 0,
                bootconfig_size: 0,
                os_version: "15.0.0".to_string(),
                os_patch_level: "2026-02".to_string(),
                cmdline: "buildvariant=user".to_string(),
                name: String::new(),
                ramdisk_compression: "lz4_legacy".to_string(),
                is_vendor_boot: false,
                has_mtk_header: false,
            },
            kernel_addr: 0,
            ramdisk_addr: 0,
            second_addr: 0,
            tags_addr: 0,
            dtb_addr: 0,
            os_version_raw: os_raw,
            id_hash_algo: "sha256".to_string(),
            legacy_dt_size: 0,
            signature_size: sig.len() as u32,
            mtk_outer_header_hex: None,
            mtk_outer_header_name: None,
            vendor_ramdisk_table: Vec::new(),
        };

        let seed_dir = tmp.path().join("seed_v4");
        fs::create_dir_all(&seed_dir).expect("mkdir");
        fs::write(seed_dir.join("kernel"), &kernel).expect("kernel");
        fs::write(seed_dir.join("ramdisk.cpio"), &cpio).expect("cpio");
        fs::write(seed_dir.join("boot_signature"), &sig).expect("sig");
        fs::write(
            seed_dir.join("boot_meta.json"),
            serde_json::to_vec_pretty(&meta).expect("json"),
        )
        .expect("meta");

        let boot_img = tmp.path().join("boot_v4.img");
        let built = repack_boot(&seed_dir, &boot_img, &sink).expect("build v4");
        assert_eq!(built.header_version, 4);
        assert_eq!(built.ramdisk_compression, "lz4_legacy");
        assert_eq!(built.os_version, "15.0.0");
        assert_eq!(built.os_patch_level, "2026-02");

        let mut truncated = fs::read(&boot_img).unwrap();
        let sig_start = truncated
            .windows(sig.len())
            .rposition(|part| part == sig)
            .unwrap();
        truncated.truncate(sig_start + sig.len() - 1);
        assert!(matches!(
            parse_boot_bytes(&truncated),
            Err(CkError::InvalidFormat { .. })
        ));

        let unpacked = tmp.path().join("unpacked_v4");
        unpack_boot(&boot_img, &unpacked, true, &sink).expect("unpack v4");
        assert_eq!(
            fs::read_to_string(unpacked.join("ramdisk/init")).expect("init"),
            "#!/bin/sh\necho v4\n"
        );
        assert_eq!(fs::read(unpacked.join("boot_signature")).expect("sig"), sig);

        let repacked = tmp.path().join("boot_v4_repacked.img");
        let info2 = repack_boot(&unpacked, &repacked, &sink).expect("repack v4");
        assert_eq!(info2, built);
        assert_eq!(
            fs::read(&boot_img).expect("orig"),
            fs::read(&repacked).expect("repacked")
        );
    }

    #[test]
    fn roundtrip_vendor_boot_v4_with_table_and_bootconfig() {
        let tmp = TempDir::new().expect("tempdir");
        let sink = NoopSink::new();
        let cpio0 = make_sample_cpio(tmp.path(), "vb_platform");
        let cpio1 = make_sample_cpio(tmp.path(), "vb_dlkm");
        let dtb = b"\xd0\x0d\xfe\xedVENDOR_DTB_PAYLOAD".repeat(32);
        let bootconfig = b"androidboot.hardware=qcom\nandroidboot.dynamic_partitions=true\n";

        let meta = BootMetaFile {
            info: BootImageInfo {
                magic: "VNDRBOOT".to_string(),
                header_version: 4,
                page_size: 4096,
                kernel_size: 0,
                ramdisk_size: 0,
                second_size: 0,
                dtb_size: dtb.len() as u32,
                recovery_dtbo_size: 0,
                bootconfig_size: bootconfig.len() as u32,
                os_version: String::new(),
                os_patch_level: String::new(),
                cmdline: "vendor.cmdline=1".to_string(),
                name: "songyuan".to_string(),
                ramdisk_compression: "lz4_legacy".to_string(),
                is_vendor_boot: true,
                has_mtk_header: false,
            },
            kernel_addr: 0x0000_8000,
            ramdisk_addr: 0x0100_0000,
            second_addr: 0,
            tags_addr: 0x0000_0100,
            dtb_addr: 0x01f0_0000,
            os_version_raw: 0,
            id_hash_algo: "sha256".to_string(),
            legacy_dt_size: 0,
            signature_size: 0,
            mtk_outer_header_hex: None,
            mtk_outer_header_name: None,
            vendor_ramdisk_table: vec![
                VendorRamdiskEntryMeta {
                    index: 0,
                    ramdisk_type: 1,
                    ramdisk_name: "platform".to_string(),
                    board_id: [1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                    compression: "lz4_legacy".to_string(),
                    raw_size: 0,
                },
                VendorRamdiskEntryMeta {
                    index: 1,
                    ramdisk_type: 3,
                    ramdisk_name: "dlkm".to_string(),
                    board_id: [0; 16],
                    compression: "gzip".to_string(),
                    raw_size: 0,
                },
            ],
        };

        let seed_dir = tmp.path().join("seed_vb4");
        fs::create_dir_all(&seed_dir).expect("mkdir");
        fs::write(seed_dir.join("vendor_ramdisk_00.cpio"), &cpio0).expect("cpio0");
        fs::write(seed_dir.join("vendor_ramdisk_01.cpio"), &cpio1).expect("cpio1");
        fs::write(seed_dir.join("dtb"), &dtb).expect("dtb");
        fs::write(seed_dir.join("bootconfig"), bootconfig).expect("bootconfig");
        fs::write(
            seed_dir.join("boot_meta.json"),
            serde_json::to_vec_pretty(&meta).expect("json"),
        )
        .expect("meta");

        let vb_img = tmp.path().join("vendor_boot.img");
        let built = repack_boot(&seed_dir, &vb_img, &sink).expect("build vb4");
        assert!(built.is_vendor_boot);
        assert_eq!(built.header_version, 4);
        assert_eq!(built.bootconfig_size, bootconfig.len() as u32);
        assert_eq!(built.dtb_size, dtb.len() as u32);
        assert_eq!(built.name, "songyuan");

        let unpacked = tmp.path().join("unpacked_vb4");
        let info = unpack_boot(&vb_img, &unpacked, true, &sink).expect("unpack vb4");
        assert_eq!(info, built);
        assert_eq!(
            fs::read_to_string(unpacked.join("vendor_ramdisk_00/init")).expect("vr0"),
            "#!/bin/sh\necho vb_platform\n"
        );
        assert_eq!(
            fs::read_to_string(unpacked.join("vendor_ramdisk_01/init")).expect("vr1"),
            "#!/bin/sh\necho vb_dlkm\n"
        );
        assert_eq!(
            fs::read(unpacked.join("bootconfig")).expect("bc"),
            bootconfig
        );

        let repacked = tmp.path().join("vendor_boot_repacked.img");
        let info2 = repack_boot(&unpacked, &repacked, &sink).expect("repack vb4");
        assert_eq!(info2, built);
        assert_eq!(
            fs::read(&vb_img).expect("orig"),
            fs::read(&repacked).expect("repacked")
        );
        fs::remove_dir_all(unpacked.join("vendor_ramdisk_01")).unwrap();
        fs::remove_file(unpacked.join("vendor_ramdisk_01.cpio")).unwrap();
        assert!(
            matches!(repack_boot(&unpacked,&repacked,&sink),Err(CkError::NotFound(msg)) if msg.contains("vendor_ramdisk_01"))
        );
    }

    #[test]
    fn roundtrip_mtk_wrapped_boot_v0_and_rejects_corrupt() {
        let tmp = TempDir::new().expect("tempdir");
        let sink = NoopSink::new();
        let cpio = make_sample_cpio(tmp.path(), "mtk_v0");
        let kernel = b"MTK_KERNEL_BYTES".repeat(32);

        let meta = BootMetaFile {
            info: BootImageInfo {
                magic: "ANDROID!".to_string(),
                header_version: 0,
                page_size: 2048,
                kernel_size: kernel.len() as u32,
                ramdisk_size: 0,
                second_size: 0,
                dtb_size: 0,
                recovery_dtbo_size: 0,
                bootconfig_size: 0,
                os_version: String::new(),
                os_patch_level: String::new(),
                cmdline: "bootopt=64S3,32N2,64N2".to_string(),
                name: "mtkdev".to_string(),
                ramdisk_compression: "cpio".to_string(),
                is_vendor_boot: false,
                has_mtk_header: true,
            },
            kernel_addr: 0x4008_0000,
            ramdisk_addr: 0x4400_0000,
            second_addr: 0x40f0_0000,
            tags_addr: 0x4e00_0000,
            dtb_addr: 0,
            os_version_raw: 0,
            id_hash_algo: "sha1".to_string(),
            legacy_dt_size: 0,
            signature_size: 0,
            mtk_outer_header_hex: None,
            mtk_outer_header_name: Some("BOOTIMG".to_string()),
            vendor_ramdisk_table: Vec::new(),
        };

        let seed = tmp.path().join("seed_mtk");
        fs::create_dir_all(&seed).expect("mkdir");
        fs::write(seed.join("kernel"), &kernel).expect("kernel");
        fs::write(seed.join("ramdisk.cpio"), &cpio).expect("cpio");
        fs::write(
            seed.join("boot_meta.json"),
            serde_json::to_vec_pretty(&meta).expect("json"),
        )
        .expect("meta");

        let img = tmp.path().join("mtk_boot.img");
        let built = repack_boot(&seed, &img, &sink).expect("build mtk");
        assert!(built.has_mtk_header);
        assert_eq!(built.header_version, 0);
        assert_eq!(built.ramdisk_compression, "cpio");

        let mut image = fs::read(&img).unwrap();
        for (i, byte) in image[20..MTK_HEADER_SIZE].iter_mut().enumerate() {
            *byte = i as u8;
        }
        fs::write(&img, &image).unwrap();
        let unpacked = tmp.path().join("unpacked_mtk");
        unpack_boot(&img, &unpacked, true, &sink).expect("unpack mtk");
        let img2 = tmp.path().join("mtk_boot_2.img");
        repack_boot(&unpacked, &img2, &sink).expect("repack mtk");
        assert_eq!(
            fs::read(&img).expect("orig"),
            fs::read(&img2).expect("repacked")
        );

        fs::write(unpacked.join("kernel"), vec![1; 32768]).unwrap();
        repack_boot(&unpacked, &img2, &sink).unwrap();
        let resized = fs::read(&img2).unwrap();
        assert_ne!(resized.len(), image.len());
        assert_eq!(
            &resized[4..8],
            &((resized.len() - MTK_HEADER_SIZE) as u32).to_le_bytes()
        );
        assert_eq!(&resized[8..MTK_HEADER_SIZE], &image[8..MTK_HEADER_SIZE]);
        assert!(parse_boot_bytes(b"SHORT").is_err());
        assert!(parse_boot_bytes(&[0u8; 4096]).is_err());
    }
}
