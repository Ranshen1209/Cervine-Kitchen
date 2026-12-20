use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use ck_common::{CkError, CkResult, ProgressSink};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use walkdir::WalkDir;
use zip::ZipArchive;

// Android ResChunk_header types
const RES_STRING_POOL_TYPE: u16 = 0x0001;
const RES_TABLE_TYPE: u16 = 0x0002;
const RES_XML_TYPE: u16 = 0x0003;
const RES_XML_START_ELEMENT_TYPE: u16 = 0x0102;
const RES_XML_END_ELEMENT_TYPE: u16 = 0x0103;
const RES_XML_RESOURCE_MAP_TYPE: u16 = 0x0180;
const RES_TABLE_PACKAGE_TYPE: u16 = 0x0200;
const RES_TABLE_TYPE_TYPE: u16 = 0x0201;

// String pool flags
const UTF8_FLAG: u32 = 1 << 8;

// Res_value data types
const TYPE_REFERENCE: u8 = 0x01;
const TYPE_STRING: u8 = 0x03;
const TYPE_INT_DEC: u8 = 0x10;
const TYPE_INT_HEX: u8 = 0x11;

// ResTable_type flags (Android 12+)
const TYPE_FLAG_SPARSE: u8 = 0x01;
const TYPE_FLAG_OFFSET16: u8 = 0x02;

// ResTable_entry flags
const ENTRY_FLAG_COMPLEX: u16 = 0x0001;
const ENTRY_FLAG_COMPACT: u16 = 0x0008;

// Standard Android framework attribute resource IDs
const ATTR_LABEL: u32 = 0x0101_0001;
const ATTR_ICON: u32 = 0x0101_0002;
const ATTR_SRC: u32 = 0x0101_0119;
const ATTR_DRAWABLE: u32 = 0x0101_0199;
const ATTR_MIN_SDK_VERSION: u32 = 0x0101_020c;
const ATTR_VERSION_CODE: u32 = 0x0101_021b;
const ATTR_VERSION_NAME: u32 = 0x0101_021c;
const ATTR_TARGET_SDK_VERSION: u32 = 0x0101_0270;
const ATTR_ROUND_ICON: u32 = 0x0101_052c;
const ATTR_VERSION_CODE_MAJOR: u32 = 0x0101_0576;

/// Parsed metadata for an Android APK discovered inside an unpacked ROM workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApkEntry {
    pub id: String,
    pub package_name: String,
    pub label: String,
    pub version_name: String,
    pub version_code: u64,
    pub min_sdk: Option<u32>,
    pub target_sdk: Option<u32>,
    pub partition: String,
    pub category: String,
    pub rel_path: String,
    pub size_bytes: u64,
    pub icon_data_url: Option<String>,
}

fn read_u16_le(data: &[u8], off: usize) -> Option<u16> {
    let end = off.checked_add(2)?;
    let b: [u8; 2] = data.get(off..end)?.try_into().ok()?;
    Some(u16::from_le_bytes(b))
}

fn read_u32_le(data: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let b: [u8; 4] = data.get(off..end)?.try_into().ok()?;
    Some(u32::from_le_bytes(b))
}

fn read_i32_le(data: &[u8], off: usize) -> Option<i32> {
    read_u32_le(data, off).map(|v| v as i32)
}

fn read_utf8_len(data: &[u8], pos: &mut usize) -> Option<usize> {
    let b0 = *data.get(*pos)?;
    *pos += 1;
    if (b0 & 0x80) != 0 {
        let b1 = *data.get(*pos)?;
        *pos += 1;
        Some((((b0 & 0x7f) as usize) << 8) | (b1 as usize))
    } else {
        Some(b0 as usize)
    }
}

fn read_utf16_len(data: &[u8], pos: &mut usize) -> Option<usize> {
    let w0 = read_u16_le(data, *pos)?;
    *pos += 2;
    if (w0 & 0x8000) != 0 {
        let w1 = read_u16_le(data, *pos)?;
        *pos += 2;
        Some((((w0 & 0x7fff) as usize) << 16) | (w1 as usize))
    } else {
        Some(w0 as usize)
    }
}

fn parse_string_pool(chunk: &[u8]) -> CkResult<Vec<String>> {
    if chunk.len() < 28 {
        return Err(CkError::invalid_format(
            "axml",
            "truncated ResStringPool header",
        ));
    }
    let header_size = read_u16_le(chunk, 2).unwrap_or(0) as usize;
    let string_count = read_u32_le(chunk, 8).unwrap_or(0) as usize;
    let flags = read_u32_le(chunk, 16).unwrap_or(0);
    let strings_start = read_u32_le(chunk, 20).unwrap_or(0) as usize;
    let is_utf8 = (flags & UTF8_FLAG) != 0;

    if header_size < 28 || header_size > chunk.len() || strings_start > chunk.len() {
        return Err(CkError::invalid_format(
            "axml",
            "invalid ResStringPool offsets",
        ));
    }

    let offsets_bytes = string_count
        .checked_mul(4)
        .ok_or_else(|| CkError::invalid_format("axml", "string pool count overflow"))?;
    let offsets_end = header_size
        .checked_add(offsets_bytes)
        .ok_or_else(|| CkError::invalid_format("axml", "string pool offsets overflow"))?;
    if offsets_end > chunk.len() || (string_count > 0 && strings_start < offsets_end) {
        return Err(CkError::invalid_format(
            "axml",
            "truncated ResStringPool offset table",
        ));
    }

    let mut out = Vec::with_capacity(string_count.min(65536));
    for idx in 0..string_count {
        let rel_off = read_u32_le(chunk, header_size + idx * 4).unwrap_or(0) as usize;
        let invalid = || CkError::invalid_format("axml", "truncated string pool entry");
        let mut pos = strings_start
            .checked_add(rel_off)
            .filter(|&p| p < chunk.len())
            .ok_or_else(invalid)?;
        if is_utf8 {
            read_utf8_len(chunk, &mut pos).ok_or_else(invalid)?;
            let byte_len = read_utf8_len(chunk, &mut pos).ok_or_else(invalid)?;
            let end = pos
                .checked_add(byte_len)
                .filter(|&end| chunk.get(end) == Some(&0))
                .ok_or_else(invalid)?;
            out.push(String::from_utf8_lossy(&chunk[pos..end]).into_owned());
        } else {
            let byte_len = read_utf16_len(chunk, &mut pos)
                .and_then(|n| n.checked_mul(2))
                .ok_or_else(invalid)?;
            let end = pos
                .checked_add(byte_len)
                .filter(|&end| {
                    chunk
                        .get(end..)
                        .is_some_and(|tail| tail.starts_with(&[0, 0]))
                })
                .ok_or_else(invalid)?;
            let mut units = Vec::with_capacity((end - pos) / 2);
            let mut cur = pos;
            while cur + 2 <= end {
                units.push(u16::from_le_bytes([chunk[cur], chunk[cur + 1]]));
                cur += 2;
            }
            out.push(String::from_utf16_lossy(&units));
        }
    }

    Ok(out)
}

#[derive(Debug, Clone)]
enum AttrValue {
    Str(String),
    ResRef(u32),
    Int(u32),
}

impl AttrValue {
    fn as_string(&self) -> Option<String> {
        match self {
            Self::Str(s) => Some(s.clone()),
            Self::ResRef(id) => Some(format!("@0x{id:08x}")),
            Self::Int(v) => Some(v.to_string()),
        }
    }

    fn as_u32(&self) -> Option<u32> {
        match self {
            Self::Int(v) => Some(*v),
            Self::Str(s) => s.parse::<u32>().ok(),
            Self::ResRef(_) => None,
        }
    }
}

#[derive(Debug, Default)]
struct ParsedManifest {
    package_name: String,
    version_name: Option<AttrValue>,
    version_code: u32,
    version_code_major: u32,
    min_sdk: Option<u32>,
    target_sdk: Option<u32>,
    app_label: Option<AttrValue>,
    app_icon: Option<AttrValue>,
    app_round_icon: Option<AttrValue>,
}

fn parse_axml_manifest(data: &[u8]) -> CkResult<ParsedManifest> {
    if data.len() < 8 {
        return Err(CkError::invalid_format(
            "axml",
            "AndroidManifest.xml too small",
        ));
    }
    let root_type = read_u16_le(data, 0).unwrap_or(0);
    let root_hdr_size = read_u16_le(data, 2).unwrap_or(0) as usize;
    let root_chunk_size = read_u32_le(data, 4).unwrap_or(0) as usize;

    if root_type != RES_XML_TYPE || root_hdr_size < 8 || root_hdr_size > data.len() {
        return Err(CkError::invalid_format(
            "axml",
            format!("invalid AXML root chunk type 0x{root_type:04x}"),
        ));
    }

    if root_chunk_size < root_hdr_size || root_chunk_size > data.len() {
        return Err(CkError::invalid_format(
            "axml",
            "invalid or truncated root chunk",
        ));
    }
    let limit = root_chunk_size;
    let mut pos = root_hdr_size;
    let mut strings: Vec<String> = Vec::new();
    let mut res_map: Vec<u32> = Vec::new();
    let mut manifest = ParsedManifest::default();
    let mut elements = Vec::new();
    let mut saw_manifest = false;
    while pos < limit {
        if limit - pos < 8 {
            return Err(CkError::invalid_format("axml", "truncated child header"));
        }
        let ctype = read_u16_le(data, pos).unwrap_or(0);
        let chdr = read_u16_le(data, pos + 2).unwrap_or(0) as usize;
        let csize = read_u32_le(data, pos + 4).unwrap_or(0) as usize;

        if chdr < 8 || csize < chdr || csize > limit - pos {
            return Err(CkError::invalid_format(
                "axml",
                format!("invalid child chunk at {pos}"),
            ));
        }
        let chunk_end = pos + csize;
        let chunk = &data[pos..chunk_end];
        match ctype {
            RES_STRING_POOL_TYPE => {
                strings = parse_string_pool(chunk)?;
            }
            RES_XML_RESOURCE_MAP_TYPE => {
                if (csize - chdr) & 3 != 0 {
                    return Err(CkError::invalid_format("axml", "truncated resource map"));
                }
                res_map.clear();
                let mut cur = chdr;
                while cur + 4 <= chunk.len() {
                    if let Some(id) = read_u32_le(chunk, cur) {
                        res_map.push(id);
                    }
                    cur += 4;
                }
            }
            RES_XML_START_ELEMENT_TYPE => {
                if chdr < 16 || csize - chdr < 20 {
                    return Err(CkError::invalid_format("axml", "truncated start element"));
                }
                let ext = &chunk[chdr..];
                let name_idx = read_i32_le(ext, 4).unwrap_or(-1);
                let attr_start = read_u16_le(ext, 8).unwrap_or(20) as usize;
                let attr_size = read_u16_le(ext, 10).unwrap_or(20) as usize;
                let attr_count = read_u16_le(ext, 12).unwrap_or(0) as usize;

                let tag_name = usize::try_from(name_idx)
                    .ok()
                    .and_then(|i| strings.get(i))
                    .map(|s| s.as_str())
                    .ok_or_else(|| CkError::invalid_format("axml", "invalid element name"))?;
                let depth = elements.len();
                if depth == 0 {
                    if saw_manifest || tag_name != "manifest" {
                        return Err(CkError::invalid_format(
                            "axml",
                            "expected one manifest root",
                        ));
                    }
                    saw_manifest = true;
                }
                elements.push(name_idx);
                if attr_start < 20
                    || attr_size < 20
                    || attr_start > ext.len()
                    || attr_count > (ext.len() - attr_start) / attr_size
                {
                    return Err(CkError::invalid_format("axml", "invalid attribute table"));
                }
                for a_idx in 0..attr_count {
                    let a_off = attr_start + a_idx * attr_size;
                    let attr = &ext[a_off..a_off + 20];
                    if read_u16_le(attr, 12) != Some(8) {
                        return Err(CkError::invalid_format(
                            "axml",
                            "invalid attribute value size",
                        ));
                    }
                    let a_name_idx = read_i32_le(attr, 4).unwrap_or(-1);
                    let a_raw_val = read_i32_le(attr, 8).unwrap_or(-1);
                    let data_type = attr[15];
                    let data_val = read_u32_le(attr, 16).unwrap_or(0);

                    let a_name = usize::try_from(a_name_idx)
                        .ok()
                        .and_then(|i| strings.get(i))
                        .map(|s| s.as_str())
                        .ok_or_else(|| CkError::invalid_format("axml", "invalid attribute name"))?;
                    let a_res_id = usize::try_from(a_name_idx)
                        .ok()
                        .and_then(|i| res_map.get(i))
                        .copied()
                        .unwrap_or(0);

                    let val = match data_type {
                        TYPE_STRING => {
                            let s = strings
                                .get(data_val as usize)
                                .or_else(|| {
                                    usize::try_from(a_raw_val).ok().and_then(|i| strings.get(i))
                                })
                                .cloned()
                                .unwrap_or_default();
                            Some(AttrValue::Str(s))
                        }
                        TYPE_REFERENCE => Some(AttrValue::ResRef(data_val)),
                        TYPE_INT_DEC | TYPE_INT_HEX => Some(AttrValue::Int(data_val)),
                        _ => usize::try_from(a_raw_val)
                            .ok()
                            .and_then(|i| strings.get(i))
                            .map(|s| AttrValue::Str(s.clone())),
                    };

                    let Some(val) = val else {
                        continue;
                    };

                    if depth == 0 && tag_name == "manifest" {
                        if a_name == "package" {
                            if let Some(s) = val.as_string() {
                                manifest.package_name = s;
                            }
                        } else if a_res_id == ATTR_VERSION_NAME || a_name == "versionName" {
                            manifest.version_name = Some(val);
                        } else if a_res_id == ATTR_VERSION_CODE || a_name == "versionCode" {
                            if let Some(v) = val.as_u32() {
                                manifest.version_code = v;
                            }
                        } else if a_res_id == ATTR_VERSION_CODE_MAJOR
                            || a_name == "versionCodeMajor"
                        {
                            if let Some(v) = val.as_u32() {
                                manifest.version_code_major = v;
                            }
                        }
                    } else if depth == 1 && tag_name == "uses-sdk" {
                        if a_res_id == ATTR_MIN_SDK_VERSION || a_name == "minSdkVersion" {
                            manifest.min_sdk = val.as_u32();
                        } else if a_res_id == ATTR_TARGET_SDK_VERSION
                            || a_name == "targetSdkVersion"
                        {
                            manifest.target_sdk = val.as_u32();
                        }
                    } else if depth == 1 && tag_name == "application" {
                        if a_res_id == ATTR_LABEL || a_name == "label" {
                            manifest.app_label = Some(val);
                        } else if a_res_id == ATTR_ICON || a_name == "icon" {
                            manifest.app_icon = Some(val);
                        } else if a_res_id == ATTR_ROUND_ICON || a_name == "roundIcon" {
                            manifest.app_round_icon = Some(val);
                        }
                    }
                }
            }
            RES_XML_END_ELEMENT_TYPE => {
                if chdr < 16 || csize - chdr < 8 || elements.pop() != read_i32_le(chunk, chdr + 4) {
                    return Err(CkError::invalid_format("axml", "invalid end element"));
                }
            }
            0x0100 | 0x0101 if chdr < 16 || csize - chdr < 8 => {
                return Err(CkError::invalid_format("axml", "truncated namespace"))
            }
            0x0104 if chdr < 16 || csize - chdr < 12 => {
                return Err(CkError::invalid_format("axml", "truncated character data"))
            }
            _ => {}
        }

        pos = chunk_end;
    }

    if !saw_manifest || !elements.is_empty() {
        return Err(CkError::invalid_format(
            "axml",
            "missing or incomplete manifest root",
        ));
    }
    Ok(manifest)
}

fn is_raster_image_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".webp")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
}

/// Parses a compiled Android binary XML drawable (such as `<adaptive-icon>`) and returns
/// candidate drawable attribute values ordered by priority:
/// `<foreground>`, `<monochrome>`, `<background>`, then any other drawable/src reference.
fn parse_adaptive_icon_xml(data: &[u8]) -> Vec<AttrValue> {
    if data.len() < 8 {
        return Vec::new();
    }
    let root_type = read_u16_le(data, 0).unwrap_or(0);
    let root_hdr_size = read_u16_le(data, 2).unwrap_or(0) as usize;
    let root_chunk_size = read_u32_le(data, 4).unwrap_or(0) as usize;
    if root_type != RES_XML_TYPE || root_hdr_size < 8 || root_hdr_size > data.len() {
        return Vec::new();
    }

    let limit = root_chunk_size.min(data.len());
    let mut pos = root_hdr_size;
    let mut strings: Vec<String> = Vec::new();
    let mut res_map: Vec<u32> = Vec::new();
    let mut tag_stack: Vec<String> = Vec::new();

    let mut fg_targets: Vec<AttrValue> = Vec::new();
    let mut mono_targets: Vec<AttrValue> = Vec::new();
    let mut bg_targets: Vec<AttrValue> = Vec::new();
    let mut other_targets: Vec<AttrValue> = Vec::new();

    while pos + 8 <= limit {
        let ctype = read_u16_le(data, pos).unwrap_or(0);
        let chdr = read_u16_le(data, pos + 2).unwrap_or(0) as usize;
        let csize = read_u32_le(data, pos + 4).unwrap_or(0) as usize;
        if csize < 8 || chdr < 8 || csize < chdr {
            break;
        }
        let Some(chunk_end) = pos.checked_add(csize) else {
            break;
        };
        if chunk_end > limit {
            break;
        }

        let chunk = &data[pos..chunk_end];
        match ctype {
            RES_STRING_POOL_TYPE => {
                if let Ok(pool) = parse_string_pool(chunk) {
                    strings = pool;
                }
            }
            RES_XML_RESOURCE_MAP_TYPE => {
                res_map.clear();
                let mut cur = chdr;
                while cur + 4 <= chunk.len() {
                    if let Some(id) = read_u32_le(chunk, cur) {
                        res_map.push(id);
                    }
                    cur += 4;
                }
            }
            RES_XML_START_ELEMENT_TYPE => {
                let mut pushed_tag = String::new();
                if chdr + 20 <= chunk.len() {
                    let ext = &chunk[chdr..];
                    let name_idx = read_i32_le(ext, 4).unwrap_or(-1);
                    let attr_start = read_u16_le(ext, 8).unwrap_or(20) as usize;
                    let attr_size = read_u16_le(ext, 10).unwrap_or(20) as usize;
                    let attr_count = read_u16_le(ext, 12).unwrap_or(0) as usize;

                    let tag_name = usize::try_from(name_idx)
                        .ok()
                        .and_then(|i| strings.get(i))
                        .map(|s| s.as_str())
                        .unwrap_or("");
                    pushed_tag = tag_name.to_string();

                    let in_fg =
                        tag_name == "foreground" || tag_stack.iter().any(|t| t == "foreground");
                    let in_mono =
                        tag_name == "monochrome" || tag_stack.iter().any(|t| t == "monochrome");
                    let in_bg =
                        tag_name == "background" || tag_stack.iter().any(|t| t == "background");

                    if attr_size >= 20 {
                        for a_idx in 0..attr_count {
                            let Some(a_off) =
                                attr_start.checked_add(a_idx.saturating_mul(attr_size))
                            else {
                                break;
                            };
                            if a_off + 20 > ext.len() {
                                break;
                            }
                            let attr = &ext[a_off..a_off + 20];
                            let a_name_idx = read_i32_le(attr, 4).unwrap_or(-1);
                            let a_raw_val = read_i32_le(attr, 8).unwrap_or(-1);
                            let data_type = attr[15];
                            let data_val = read_u32_le(attr, 16).unwrap_or(0);

                            let a_name = usize::try_from(a_name_idx)
                                .ok()
                                .and_then(|i| strings.get(i))
                                .map(|s| s.as_str())
                                .unwrap_or("");
                            let a_res_id = usize::try_from(a_name_idx)
                                .ok()
                                .and_then(|i| res_map.get(i))
                                .copied()
                                .unwrap_or(0);

                            let is_drawable_attr = a_res_id == ATTR_DRAWABLE
                                || a_name == "drawable"
                                || a_res_id == ATTR_SRC
                                || a_name == "src";
                            if !is_drawable_attr {
                                continue;
                            }

                            let val = match data_type {
                                TYPE_REFERENCE if data_val != 0 => {
                                    Some(AttrValue::ResRef(data_val))
                                }
                                TYPE_STRING => {
                                    let s = strings
                                        .get(data_val as usize)
                                        .or_else(|| {
                                            usize::try_from(a_raw_val)
                                                .ok()
                                                .and_then(|i| strings.get(i))
                                        })
                                        .cloned()
                                        .unwrap_or_default();
                                    (!s.is_empty()).then_some(AttrValue::Str(s))
                                }
                                _ => None,
                            };

                            if let Some(v) = val {
                                if in_fg {
                                    fg_targets.push(v);
                                } else if in_mono {
                                    mono_targets.push(v);
                                } else if in_bg {
                                    bg_targets.push(v);
                                } else {
                                    other_targets.push(v);
                                }
                            }
                        }
                    }
                }
                tag_stack.push(pushed_tag);
            }
            RES_XML_END_ELEMENT_TYPE => {
                tag_stack.pop();
            }
            _ => {}
        }

        pos = chunk_end;
    }

    fg_targets.extend(mono_targets);
    fg_targets.extend(bg_targets);
    fg_targets.extend(other_targets);
    fg_targets
}

#[derive(Debug, Clone)]
struct ArscCandidate {
    lang: [u8; 2],
    density: u16,
    value: ArscValue,
}

#[derive(Debug, Clone)]
enum ArscValue {
    Str(String),
    ResRef(u32),
}

struct ArscTable {
    entries: HashMap<u32, Vec<ArscCandidate>>,
    global_strings: Vec<String>,
    loaded_pkg_types: HashSet<(u8, u8)>,
    all_loaded: bool,
}

impl ArscTable {
    fn parse(data: &[u8], needed_ids: &HashSet<u32>) -> CkResult<Self> {
        let mut table = Self {
            entries: HashMap::new(),
            global_strings: Vec::new(),
            loaded_pkg_types: HashSet::new(),
            all_loaded: needed_ids.is_empty(),
        };
        if data.len() < 12 {
            return Ok(table);
        }
        let root_type = read_u16_le(data, 0).unwrap_or(0);
        let root_hdr = read_u16_le(data, 2).unwrap_or(0) as usize;
        let root_size = read_u32_le(data, 4).unwrap_or(0) as usize;
        if root_type != RES_TABLE_TYPE || root_hdr < 12 || root_hdr > data.len() {
            return Err(CkError::invalid_format(
                "arsc",
                "invalid resources.arsc header",
            ));
        }

        // Collect target (pkg_id, type_id) pairs so we can skip unrelated types quickly.
        let wanted_pkg_types: HashSet<(u8, u8)> = needed_ids
            .iter()
            .map(|&id| (((id >> 24) & 0xff) as u8, ((id >> 16) & 0xff) as u8))
            .collect();

        let limit = root_size.min(data.len());
        let mut pos = root_hdr;
        let mut global_strings: Vec<String> = Vec::new();

        while pos + 8 <= limit {
            let ctype = read_u16_le(data, pos).unwrap_or(0);
            let chdr = read_u16_le(data, pos + 2).unwrap_or(0) as usize;
            let csize = read_u32_le(data, pos + 4).unwrap_or(0) as usize;
            if csize < 8 || chdr < 8 || csize < chdr {
                break;
            }
            let Some(chunk_end) = pos.checked_add(csize) else {
                break;
            };
            if chunk_end > limit {
                break;
            }

            let chunk = &data[pos..chunk_end];
            match ctype {
                RES_STRING_POOL_TYPE => {
                    if global_strings.is_empty() {
                        global_strings = parse_string_pool(chunk)?;
                    }
                }
                RES_TABLE_PACKAGE_TYPE if chdr >= 12 => {
                    let pkg_id = (read_u32_le(chunk, 8).unwrap_or(0) & 0xff) as u8;
                    table.parse_package(chunk, chdr, pkg_id, &global_strings, &wanted_pkg_types);
                }
                _ => {}
            }

            pos = chunk_end;
        }

        table.global_strings = global_strings;
        table.loaded_pkg_types = wanted_pkg_types;
        Ok(table)
    }

    /// Lazily loads a `(pkg_id, type_id)` group on demand (e.g. when an adaptive icon in
    /// `mipmap` references a foreground drawable in `drawable`).
    fn ensure_type_loaded(&mut self, data: &[u8], res_id: u32) {
        if self.all_loaded || data.len() < 12 {
            return;
        }
        let key = (((res_id >> 24) & 0xff) as u8, ((res_id >> 16) & 0xff) as u8);
        if self.loaded_pkg_types.contains(&key) {
            return;
        }
        self.loaded_pkg_types.insert(key);

        let root_hdr = read_u16_le(data, 2).unwrap_or(0) as usize;
        let root_size = read_u32_le(data, 4).unwrap_or(0) as usize;
        if root_hdr < 12 || root_hdr > data.len() {
            return;
        }

        let mut wanted = HashSet::with_capacity(1);
        wanted.insert(key);
        let global_strings = std::mem::take(&mut self.global_strings);
        let limit = root_size.min(data.len());
        let mut pos = root_hdr;

        while pos + 8 <= limit {
            let ctype = read_u16_le(data, pos).unwrap_or(0);
            let chdr = read_u16_le(data, pos + 2).unwrap_or(0) as usize;
            let csize = read_u32_le(data, pos + 4).unwrap_or(0) as usize;
            if csize < 8 || chdr < 8 || csize < chdr {
                break;
            }
            let Some(chunk_end) = pos.checked_add(csize) else {
                break;
            };
            if chunk_end > limit {
                break;
            }

            if ctype == RES_TABLE_PACKAGE_TYPE && chdr >= 12 {
                let chunk = &data[pos..chunk_end];
                let pkg_id = (read_u32_le(chunk, 8).unwrap_or(0) & 0xff) as u8;
                if pkg_id == key.0 {
                    self.parse_package(chunk, chdr, pkg_id, &global_strings, &wanted);
                }
            }
            pos = chunk_end;
        }

        self.global_strings = global_strings;
    }

    fn parse_package(
        &mut self,
        pkg_chunk: &[u8],
        pkg_hdr_size: usize,
        pkg_id: u8,
        global_strings: &[String],
        wanted_pkg_types: &HashSet<(u8, u8)>,
    ) {
        let mut pos = pkg_hdr_size;
        let limit = pkg_chunk.len();

        while pos + 8 <= limit {
            let ctype = read_u16_le(pkg_chunk, pos).unwrap_or(0);
            let chdr = read_u16_le(pkg_chunk, pos + 2).unwrap_or(0) as usize;
            let csize = read_u32_le(pkg_chunk, pos + 4).unwrap_or(0) as usize;
            if csize < 8 || chdr < 8 || csize < chdr {
                break;
            }
            let Some(chunk_end) = pos.checked_add(csize) else {
                break;
            };
            if chunk_end > limit {
                break;
            }

            if ctype == RES_TABLE_TYPE_TYPE && chdr >= 24 {
                let tchunk = &pkg_chunk[pos..chunk_end];
                let type_id = tchunk[8];
                if wanted_pkg_types.is_empty() || wanted_pkg_types.contains(&(pkg_id, type_id)) {
                    self.parse_type_chunk(tchunk, chdr, pkg_id, type_id, global_strings);
                }
            }

            pos = chunk_end;
        }
    }

    fn parse_type_chunk(
        &mut self,
        tchunk: &[u8],
        hdr_size: usize,
        pkg_id: u8,
        type_id: u8,
        global_strings: &[String],
    ) {
        let flags = tchunk[9];
        let entry_count = read_u32_le(tchunk, 12).unwrap_or(0) as usize;
        let entries_start = read_u32_le(tchunk, 16).unwrap_or(0) as usize;

        if entries_start > tchunk.len() {
            return;
        }

        // Read language and density from ResTable_config (starts at offset 20).
        let config_size = read_u32_le(tchunk, 20).unwrap_or(0) as usize;
        let lang = if config_size >= 12 && 20 + 10 <= tchunk.len() {
            [tchunk[28], tchunk[29]]
        } else {
            [0, 0]
        };
        let density = if config_size >= 16 && 20 + 16 <= tchunk.len() {
            read_u16_le(tchunk, 34).unwrap_or(0)
        } else {
            0
        };

        let is_sparse = (flags & TYPE_FLAG_SPARSE) != 0;
        let is_offset16 = (flags & TYPE_FLAG_OFFSET16) != 0;

        let mut decode_entry = |entry_idx: usize, rel_off: usize| {
            let Some(e_pos) = entries_start.checked_add(rel_off) else {
                return;
            };
            if e_pos + 8 > tchunk.len() {
                return;
            }

            let e_size_or_key = read_u16_le(tchunk, e_pos).unwrap_or(0);
            let e_flags = read_u16_le(tchunk, e_pos + 2).unwrap_or(0);

            let (data_type, data_val) = if (e_flags & ENTRY_FLAG_COMPACT) != 0 {
                let dtype = (e_flags >> 8) as u8;
                let dval = read_u32_le(tchunk, e_pos + 4).unwrap_or(0);
                (dtype, dval)
            } else {
                if (e_flags & ENTRY_FLAG_COMPLEX) != 0 {
                    return;
                }
                let e_size = e_size_or_key as usize;
                let Some(val_pos) = e_pos.checked_add(e_size) else {
                    return;
                };
                if val_pos + 8 > tchunk.len() {
                    return;
                }
                let dtype = tchunk[val_pos + 3];
                let dval = read_u32_le(tchunk, val_pos + 4).unwrap_or(0);
                (dtype, dval)
            };

            let value = match data_type {
                TYPE_STRING => {
                    let Some(s) = global_strings.get(data_val as usize) else {
                        return;
                    };
                    ArscValue::Str(s.clone())
                }
                TYPE_REFERENCE => ArscValue::ResRef(data_val),
                _ => return,
            };

            let res_id = (u32::from(pkg_id) << 24)
                | (u32::from(type_id) << 16)
                | (entry_idx as u32 & 0xffff);
            self.entries.entry(res_id).or_default().push(ArscCandidate {
                lang,
                density,
                value,
            });
        };

        if is_sparse {
            for i in 0..entry_count {
                let off = hdr_size + i * 4;
                if off + 4 > entries_start {
                    break;
                }
                let idx = read_u16_le(tchunk, off).unwrap_or(0) as usize;
                let off_div4 = read_u16_le(tchunk, off + 2).unwrap_or(0) as usize;
                decode_entry(idx, off_div4 * 4);
            }
        } else if is_offset16 {
            for i in 0..entry_count {
                let off = hdr_size + i * 2;
                if off + 2 > entries_start {
                    break;
                }
                let raw = read_u16_le(tchunk, off).unwrap_or(0xffff);
                if raw != 0xffff {
                    decode_entry(i, (raw as usize) * 4);
                }
            }
        } else {
            for i in 0..entry_count {
                let off = hdr_size + i * 4;
                if off + 4 > entries_start {
                    break;
                }
                let raw = read_u32_le(tchunk, off).unwrap_or(u32::MAX);
                if raw != u32::MAX {
                    decode_entry(i, raw as usize);
                }
            }
        }
    }

    fn resolve_string(&self, res_id: u32, depth: usize) -> Option<String> {
        if depth > 4 {
            return None;
        }
        let candidates = self.entries.get(&res_id)?;
        let mut best: Option<(u8, String)> = None;

        for c in candidates {
            let resolved = match &c.value {
                ArscValue::Str(s) if !s.is_empty() => s.clone(),
                ArscValue::ResRef(target) => match self.resolve_string(*target, depth + 1) {
                    Some(s) if !s.is_empty() => s,
                    _ => continue,
                },
                _ => continue,
            };
            let priority = if c.lang == [0, 0] {
                0
            } else if &c.lang == b"en" {
                1
            } else if &c.lang == b"zh" {
                2
            } else {
                3
            };
            if best.as_ref().map(|(p, _)| priority < *p).unwrap_or(true) {
                best = Some((priority, resolved));
                if priority == 0 {
                    break;
                }
            }
        }
        best.map(|(_, s)| s)
    }

    fn pick_best_density(raster_candidates: Vec<(u16, String)>) -> Option<String> {
        if raster_candidates.is_empty() {
            return None;
        }
        // Prefer highest density <= 480 (xxhdpi), otherwise highest available density.
        let suitable = raster_candidates
            .iter()
            .filter(|(d, _)| *d > 0 && *d <= 480)
            .max_by_key(|(d, _)| *d);
        if let Some((_, p)) = suitable {
            return Some(p.clone());
        }
        raster_candidates
            .into_iter()
            .max_by_key(|(d, _)| *d)
            .map(|(_, p)| p)
    }

    fn resolve_icon_from_xml(
        &mut self,
        xml_path: &str,
        arsc_bytes: &[u8],
        archive: &mut ZipArchive<File>,
        archive_names: &HashSet<String>,
        depth: usize,
    ) -> Option<String> {
        if depth > 4 {
            return None;
        }
        let xml_bytes = read_zip_entry_bytes(archive, xml_path).ok()?;
        let targets = parse_adaptive_icon_xml(&xml_bytes);
        for target in targets {
            match target {
                AttrValue::ResRef(target_id) if target_id != 0 => {
                    if let Some(p) = self.resolve_icon_path(
                        target_id,
                        arsc_bytes,
                        archive,
                        archive_names,
                        depth + 1,
                    ) {
                        return Some(p);
                    }
                }
                AttrValue::Str(path) if archive_names.contains(&path) => {
                    if is_raster_image_path(&path) {
                        return Some(path);
                    }
                    if path.to_ascii_lowercase().ends_with(".xml") {
                        if let Some(p) = self.resolve_icon_from_xml(
                            &path,
                            arsc_bytes,
                            archive,
                            archive_names,
                            depth + 1,
                        ) {
                            return Some(p);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn resolve_icon_path(
        &mut self,
        res_id: u32,
        arsc_bytes: &[u8],
        archive: &mut ZipArchive<File>,
        archive_names: &HashSet<String>,
        depth: usize,
    ) -> Option<String> {
        if depth > 4 {
            return None;
        }
        self.ensure_type_loaded(arsc_bytes, res_id);
        let candidates = self.entries.get(&res_id)?.clone();

        // Fast path: prefer direct raster candidates (.png / .webp / .jpg / .jpeg) first.
        let mut raster_candidates: Vec<(u16, String)> = Vec::new();
        let mut ref_candidates: Vec<(u16, u32)> = Vec::new();
        let mut xml_candidates: Vec<(u16, String)> = Vec::new();

        for c in candidates {
            match c.value {
                ArscValue::Str(path) => {
                    if !archive_names.contains(&path) {
                        continue;
                    }
                    if is_raster_image_path(&path) {
                        raster_candidates.push((c.density, path));
                    } else if path.to_ascii_lowercase().ends_with(".xml") {
                        xml_candidates.push((c.density, path));
                    }
                }
                ArscValue::ResRef(target) if target != 0 => {
                    ref_candidates.push((c.density, target));
                }
                ArscValue::ResRef(_) => {}
            }
        }

        if let Some(best) = Self::pick_best_density(raster_candidates) {
            return Some(best);
        }

        let mut ref_rasters: Vec<(u16, String)> = Vec::new();
        for (density, target) in ref_candidates {
            if let Some(p) =
                self.resolve_icon_path(target, arsc_bytes, archive, archive_names, depth + 1)
            {
                ref_rasters.push((density, p));
            }
        }
        if let Some(best) = Self::pick_best_density(ref_rasters) {
            return Some(best);
        }

        // Fallback: Adaptive Icon / XML drawable (<adaptive-icon><foreground android:drawable="..."/>)
        for (_, xml_path) in xml_candidates {
            if let Some(p) =
                self.resolve_icon_from_xml(&xml_path, arsc_bytes, archive, archive_names, depth + 1)
            {
                return Some(p);
            }
        }

        None
    }
}

fn read_zip_entry_bytes(archive: &mut ZipArchive<File>, name: &str) -> CkResult<Vec<u8>> {
    let mut file = archive
        .by_name(name)
        .map_err(|e| CkError::NotFound(format!("ZIP entry '{name}' not found: {e}")))?;
    let mut buf = Vec::with_capacity(file.size().min(16 * 1024 * 1024) as usize);
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

fn image_mime_for_path(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else {
        "image/png"
    }
}

fn classify_rel_path(rel_path: &str) -> (String, String) {
    let raw_parts: Vec<&str> = rel_path.split('/').filter(|p| !p.is_empty()).collect();
    let parts: &[&str] = if raw_parts.first() == Some(&"unpacked") && raw_parts.len() > 2 {
        &raw_parts[1..]
    } else {
        &raw_parts
    };
    let partition = if parts.len() > 1 {
        parts[0].to_string()
    } else {
        "root".to_string()
    };

    let mut category = "apk".to_string();
    for seg in parts {
        let lower = seg.to_ascii_lowercase();
        if lower == "priv-app" {
            category = "priv-app".to_string();
            break;
        } else if lower == "app" {
            category = "app".to_string();
            break;
        } else if lower == "overlay" {
            category = "overlay".to_string();
            break;
        } else if lower == "framework" {
            category = "framework".to_string();
            break;
        } else if lower == "data-app" {
            category = "data-app".to_string();
            break;
        }
    }
    (partition, category)
}

/// Inspect an Android APK file by parsing its binary `AndroidManifest.xml` and resolving
/// label/icon resources via `resources.arsc` when referenced by resource ID.
pub fn inspect_apk(apk_path: &Path, project_root: &Path) -> CkResult<ApkEntry> {
    let size_bytes = fs::metadata(apk_path)?.len();
    let file = File::open(apk_path)?;
    let mut archive = ZipArchive::new(file).map_err(|e| {
        CkError::invalid_format(
            "apk",
            format!("failed to open APK ZIP '{}': {e}", apk_path.display()),
        )
    })?;

    let archive_names: HashSet<String> = (0..archive.len())
        .filter_map(|i| archive.by_index(i).ok().map(|f| f.name().to_string()))
        .collect();

    let manifest_bytes = read_zip_entry_bytes(&mut archive, "AndroidManifest.xml")?;
    let parsed = parse_axml_manifest(&manifest_bytes)?;

    // Gather any resource IDs that need resolution from resources.arsc.
    let mut needed_ids = HashSet::new();
    for attr in [
        &parsed.app_label,
        &parsed.app_icon,
        &parsed.app_round_icon,
        &parsed.version_name,
    ]
    .into_iter()
    .flatten()
    {
        if let AttrValue::ResRef(id) = attr {
            if *id != 0 {
                needed_ids.insert(*id);
            }
        }
    }

    let arsc_bytes = if !needed_ids.is_empty() && archive_names.contains("resources.arsc") {
        read_zip_entry_bytes(&mut archive, "resources.arsc").ok()
    } else {
        None
    };
    let mut arsc = arsc_bytes
        .as_deref()
        .and_then(|bytes| ArscTable::parse(bytes, &needed_ids).ok());

    let resolve_text = |attr: &Option<AttrValue>| -> Option<String> {
        match attr {
            Some(AttrValue::Str(s)) if !s.is_empty() => Some(s.clone()),
            Some(AttrValue::ResRef(id)) => arsc
                .as_ref()
                .and_then(|t| t.resolve_string(*id, 0))
                .or_else(|| Some(format!("@0x{id:08x}"))),
            Some(AttrValue::Int(v)) => Some(v.to_string()),
            _ => None,
        }
    };

    let fallback_stem = apk_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string();

    let label = resolve_text(&parsed.app_label)
        .filter(|s| !s.is_empty() && !s.starts_with("@0x"))
        .unwrap_or_else(|| {
            if fallback_stem != "unknown" {
                fallback_stem
            } else if !parsed.package_name.is_empty() {
                parsed.package_name.clone()
            } else {
                fallback_stem
            }
        });

    let version_name = resolve_text(&parsed.version_name).unwrap_or_default();
    let version_code =
        (u64::from(parsed.version_code_major) << 32) | u64::from(parsed.version_code);

    // Resolve icon path (including Adaptive Icon XML fallback) and embed as data URL.
    let arsc_slice = arsc_bytes.as_deref().unwrap_or(&[]);
    let mut resolve_icon = |attr: &Option<AttrValue>| -> Option<String> {
        match attr {
            Some(AttrValue::Str(path)) if archive_names.contains(path) => {
                if is_raster_image_path(path) {
                    Some(path.clone())
                } else if path.to_ascii_lowercase().ends_with(".xml") {
                    arsc.as_mut().and_then(|t| {
                        t.resolve_icon_from_xml(path, arsc_slice, &mut archive, &archive_names, 0)
                    })
                } else {
                    None
                }
            }
            Some(AttrValue::ResRef(id)) => arsc.as_mut().and_then(|t| {
                t.resolve_icon_path(*id, arsc_slice, &mut archive, &archive_names, 0)
            }),
            _ => None,
        }
    };

    let icon_zip_path =
        resolve_icon(&parsed.app_icon).or_else(|| resolve_icon(&parsed.app_round_icon));
    let icon_data_url = icon_zip_path.and_then(|path| {
        let bytes = read_zip_entry_bytes(&mut archive, &path).ok()?;
        if bytes.is_empty() {
            return None;
        }
        let mime = image_mime_for_path(&path);
        Some(format!("data:{mime};base64,{}", BASE64.encode(&bytes)))
    });

    let rel_path = apk_path
        .strip_prefix(project_root)
        .unwrap_or(apk_path)
        .to_string_lossy()
        .replace('\\', "/");
    let (partition, category) = classify_rel_path(&rel_path);

    Ok(ApkEntry {
        id: rel_path.clone(),
        package_name: parsed.package_name,
        label,
        version_name,
        version_code,
        min_sdk: parsed.min_sdk,
        target_sdk: parsed.target_sdk,
        partition,
        category,
        rel_path,
        size_bytes,
        icon_data_url,
    })
}

/// Scan an unpacked ROM project directory (`system`, `product`, `system_ext`, `vendor`,
/// `odm`, `mi_ext`, etc.) for `.apk` files and inspect each one.
pub fn scan_project_apks(project_root: &Path, sink: &dyn ProgressSink) -> CkResult<Vec<ApkEntry>> {
    sink.check_canceled()?;
    if !project_root.is_dir() {
        return Err(CkError::NotFound(format!(
            "project root directory not found: {}",
            project_root.display()
        )));
    }

    let mut apk_paths = Vec::new();
    let walker = WalkDir::new(project_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            let name = e.file_name().to_string_lossy();
            if name.starts_with('.') {
                return false;
            }
            if e.depth() == 1
                && e.file_type().is_dir()
                && matches!(
                    name.as_ref(),
                    "source"
                        | "images"
                        | "output"
                        | "dist"
                        | "config"
                        | "META-INF"
                        | "fastboot_scripts"
                )
            {
                return false;
            }
            true
        });

    for entry in walker.filter_map(Result::ok) {
        sink.check_canceled()?;
        if entry.file_type().is_file() {
            let path = entry.path();
            if path
                .extension()
                .and_then(|s| s.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("apk"))
                .unwrap_or(false)
            {
                apk_paths.push(path.to_path_buf());
            }
        }
    }

    apk_paths.sort();
    let total = apk_paths.len();
    let mut results = Vec::with_capacity(total);

    for (idx, apk_path) in apk_paths.iter().enumerate() {
        sink.check_canceled()?;
        match inspect_apk(apk_path, project_root) {
            Ok(entry) => results.push(entry),
            Err(err) => {
                sink.warn(&format!(
                    "Skipping unreadable APK {}: {err}",
                    apk_path.display()
                ));
            }
        }
        if total > 0 {
            let pct = ((idx + 1) as f32 / total as f32) * 100.0;
            sink.progress(Some(pct), &format!("Scanned {}/{total} APKs", idx + 1));
        }
    }

    results.sort_by(|a, b| {
        a.partition
            .cmp(&b.partition)
            .then(a.rel_path.cmp(&b.rel_path))
    });
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ck_common::NoopSink;
    use image::{ImageFormat as ImgFmt, Rgb, RgbImage};
    use std::io::{Cursor, Write};
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn build_utf8_string_pool(strings: &[&str]) -> Vec<u8> {
        let mut offsets = Vec::new();
        let mut pool_data = Vec::new();
        for s in strings {
            offsets.push(pool_data.len() as u32);
            let utf16_len = s.encode_utf16().count();
            let bytes = s.as_bytes();
            assert!(utf16_len < 128 && bytes.len() < 128);
            pool_data.push(utf16_len as u8);
            pool_data.push(bytes.len() as u8);
            pool_data.extend_from_slice(bytes);
            pool_data.push(0);
        }
        while pool_data.len() % 4 != 0 {
            pool_data.push(0);
        }

        let header_size: u16 = 28;
        let strings_start: u32 = (header_size as u32) + (strings.len() as u32) * 4;
        let chunk_size: u32 = strings_start + (pool_data.len() as u32);

        let mut buf = Vec::with_capacity(chunk_size as usize);
        buf.extend_from_slice(&RES_STRING_POOL_TYPE.to_le_bytes());
        buf.extend_from_slice(&header_size.to_le_bytes());
        buf.extend_from_slice(&chunk_size.to_le_bytes());
        buf.extend_from_slice(&(strings.len() as u32).to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // style_count
        buf.extend_from_slice(&UTF8_FLAG.to_le_bytes());
        buf.extend_from_slice(&strings_start.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // styles_start
        for off in offsets {
            buf.extend_from_slice(&off.to_le_bytes());
        }
        buf.extend_from_slice(&pool_data);
        buf
    }

    fn build_res_map_chunk(ids: &[u32]) -> Vec<u8> {
        let header_size: u16 = 8;
        let chunk_size: u32 = 8 + (ids.len() as u32) * 4;
        let mut buf = Vec::with_capacity(chunk_size as usize);
        buf.extend_from_slice(&RES_XML_RESOURCE_MAP_TYPE.to_le_bytes());
        buf.extend_from_slice(&header_size.to_le_bytes());
        buf.extend_from_slice(&chunk_size.to_le_bytes());
        for id in ids {
            buf.extend_from_slice(&id.to_le_bytes());
        }
        buf
    }

    fn build_start_element(name_idx: i32, attrs: &[(i32, i32, u8, u32)]) -> Vec<u8> {
        let header_size: u16 = 16;
        let attr_start: u16 = 20;
        let attr_size: u16 = 20;
        let chunk_size: u32 = 16 + 20 + (attrs.len() as u32) * 20;

        let mut buf = Vec::with_capacity(chunk_size as usize);
        buf.extend_from_slice(&RES_XML_START_ELEMENT_TYPE.to_le_bytes());
        buf.extend_from_slice(&header_size.to_le_bytes());
        buf.extend_from_slice(&chunk_size.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes()); // line
        buf.extend_from_slice(&(-1i32).to_le_bytes()); // comment

        buf.extend_from_slice(&(-1i32).to_le_bytes()); // ns
        buf.extend_from_slice(&name_idx.to_le_bytes());
        buf.extend_from_slice(&attr_start.to_le_bytes());
        buf.extend_from_slice(&attr_size.to_le_bytes());
        buf.extend_from_slice(&(attrs.len() as u16).to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes()); // id_index
        buf.extend_from_slice(&0u16.to_le_bytes()); // class_index
        buf.extend_from_slice(&0u16.to_le_bytes()); // style_index

        for &(a_name, a_raw, dtype, dval) in attrs {
            buf.extend_from_slice(&(-1i32).to_le_bytes()); // ns
            buf.extend_from_slice(&a_name.to_le_bytes());
            buf.extend_from_slice(&a_raw.to_le_bytes());
            buf.extend_from_slice(&8u16.to_le_bytes()); // Res_value.size
            buf.push(0); // res0
            buf.push(dtype);
            buf.extend_from_slice(&dval.to_le_bytes());
        }
        buf
    }

    fn build_end_element(name_idx: i32) -> Vec<u8> {
        let mut buf = Vec::with_capacity(24);
        buf.extend_from_slice(&RES_XML_END_ELEMENT_TYPE.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(&24u32.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&(-1i32).to_le_bytes());
        buf.extend_from_slice(&(-1i32).to_le_bytes());
        buf.extend_from_slice(&name_idx.to_le_bytes());
        buf
    }

    fn build_synthetic_arsc(label: &str, icon_path: &str) -> Vec<u8> {
        // Global string pool: [0]=label, [1]=icon_path
        let str_pool = build_utf8_string_pool(&[label, icon_path]);

        // Helper to build a simple RES_TABLE_TYPE_TYPE chunk with 1 string entry at entry index 0
        let make_type_chunk = |type_id: u8, str_idx: u32, density: u16| -> Vec<u8> {
            let config_size: u32 = 28;
            let header_size: u16 = 20 + config_size as u16; // 48
            let entries_start: u32 = (header_size as u32) + 4; // 1 entry offset (u32)
            let entry_len: u32 = 16; // 8-byte ResTable_entry + 8-byte Res_value
            let chunk_size: u32 = entries_start + entry_len;

            let mut c = vec![0u8; chunk_size as usize];
            c[0..2].copy_from_slice(&RES_TABLE_TYPE_TYPE.to_le_bytes());
            c[2..4].copy_from_slice(&header_size.to_le_bytes());
            c[4..8].copy_from_slice(&chunk_size.to_le_bytes());
            c[8] = type_id;
            c[9] = 0; // standard 32-bit offsets
            c[12..16].copy_from_slice(&1u32.to_le_bytes()); // entry_count
            c[16..20].copy_from_slice(&entries_start.to_le_bytes());
            c[20..24].copy_from_slice(&config_size.to_le_bytes());
            c[34..36].copy_from_slice(&density.to_le_bytes());

            // Offset table: entry 0 at relative offset 0
            let off_pos = header_size as usize;
            c[off_pos..off_pos + 4].copy_from_slice(&0u32.to_le_bytes());

            // Entry 0: ResTable_entry (size=8, flags=0, key=0) + Res_value (TYPE_STRING, str_idx)
            let ep = entries_start as usize;
            c[ep..ep + 2].copy_from_slice(&8u16.to_le_bytes());
            c[ep + 2..ep + 4].copy_from_slice(&0u16.to_le_bytes());
            c[ep + 4..ep + 8].copy_from_slice(&0u32.to_le_bytes());
            c[ep + 8..ep + 10].copy_from_slice(&8u16.to_le_bytes());
            c[ep + 10] = 0;
            c[ep + 11] = TYPE_STRING;
            c[ep + 12..ep + 16].copy_from_slice(&str_idx.to_le_bytes());
            c
        };

        // type 1 (0x7f010000) -> label string; type 2 (0x7f020000) -> icon path (density 480)
        let type1 = make_type_chunk(1, 0, 0);
        let type2 = make_type_chunk(2, 1, 480);

        let pkg_hdr_size: u16 = 288;
        let pkg_size: u32 = (pkg_hdr_size as u32) + (type1.len() as u32) + (type2.len() as u32);
        let mut pkg = vec![0u8; pkg_hdr_size as usize];
        pkg[0..2].copy_from_slice(&RES_TABLE_PACKAGE_TYPE.to_le_bytes());
        pkg[2..4].copy_from_slice(&pkg_hdr_size.to_le_bytes());
        pkg[4..8].copy_from_slice(&pkg_size.to_le_bytes());
        pkg[8..12].copy_from_slice(&0x7fu32.to_le_bytes());
        pkg.extend_from_slice(&type1);
        pkg.extend_from_slice(&type2);

        let table_size: u32 = 12 + (str_pool.len() as u32) + (pkg.len() as u32);
        let mut out = Vec::with_capacity(table_size as usize);
        out.extend_from_slice(&RES_TABLE_TYPE.to_le_bytes());
        out.extend_from_slice(&12u16.to_le_bytes());
        out.extend_from_slice(&table_size.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes()); // package_count
        out.extend_from_slice(&str_pool);
        out.extend_from_slice(&pkg);
        out
    }

    fn build_synthetic_axml(
        pkg: &str,
        ver_name: &str,
        ver_code: u32,
        min_sdk: u32,
        target_sdk: u32,
    ) -> Vec<u8> {
        let strings = [
            "label",            // 0 -> ATTR_LABEL
            "icon",             // 1 -> ATTR_ICON
            "minSdkVersion",    // 2 -> ATTR_MIN_SDK_VERSION
            "versionCode",      // 3 -> ATTR_VERSION_CODE
            "versionName",      // 4 -> ATTR_VERSION_NAME
            "targetSdkVersion", // 5 -> ATTR_TARGET_SDK_VERSION
            "package",          // 6
            "manifest",         // 7
            "uses-sdk",         // 8
            "application",      // 9
            pkg,                // 10
            ver_name,           // 11
        ];
        let res_ids = [
            ATTR_LABEL,
            ATTR_ICON,
            ATTR_MIN_SDK_VERSION,
            ATTR_VERSION_CODE,
            ATTR_VERSION_NAME,
            ATTR_TARGET_SDK_VERSION,
        ];

        let mut body = Vec::new();
        body.extend_from_slice(&build_utf8_string_pool(&strings));
        body.extend_from_slice(&build_res_map_chunk(&res_ids));
        body.extend_from_slice(&build_start_element(
            7,
            &[
                (6, 10, TYPE_STRING, 10),
                (4, 11, TYPE_STRING, 11),
                (3, -1, TYPE_INT_DEC, ver_code),
            ],
        ));
        body.extend_from_slice(&build_start_element(
            8,
            &[
                (2, -1, TYPE_INT_DEC, min_sdk),
                (5, -1, TYPE_INT_DEC, target_sdk),
            ],
        ));
        body.extend_from_slice(&build_end_element(8));
        body.extend_from_slice(&build_start_element(
            9,
            &[
                (0, -1, TYPE_REFERENCE, 0x7f01_0000),
                (1, -1, TYPE_REFERENCE, 0x7f02_0000),
            ],
        ));
        body.extend_from_slice(&build_end_element(9));
        body.extend_from_slice(&build_end_element(7));

        let total_size = (8 + body.len()) as u32;
        let mut out = Vec::with_capacity(total_size as usize);
        out.extend_from_slice(&RES_XML_TYPE.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&total_size.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn write_synthetic_apk(path: &Path, pkg: &str, label: &str, ver_name: &str, ver_code: u32) {
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        let file = File::create(path).expect("create apk");
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();

        let icon_path = "res/mipmap-xxhdpi-v4/ic_launcher.png";
        let axml = build_synthetic_axml(pkg, ver_name, ver_code, 31, 35);
        let arsc = build_synthetic_arsc(label, icon_path);

        let mut icon_img = RgbImage::new(4, 4);
        for p in icon_img.pixels_mut() {
            *p = Rgb([0x22, 0x88, 0xff]);
        }
        let mut png_buf = Cursor::new(Vec::new());
        icon_img
            .write_to(&mut png_buf, ImgFmt::Png)
            .expect("encode png");

        zip.start_file("AndroidManifest.xml", opts)
            .expect("start manifest");
        zip.write_all(&axml).expect("write manifest");

        zip.start_file("resources.arsc", opts).expect("start arsc");
        zip.write_all(&arsc).expect("write arsc");

        zip.start_file(icon_path, opts).expect("start icon");
        zip.write_all(&png_buf.into_inner()).expect("write icon");

        zip.finish().expect("finish zip");
    }

    #[test]
    fn inspects_synthetic_apk_with_axml_arsc_and_png_icon() {
        let tmp = TempDir::new().expect("tempdir");
        let apk_path = tmp
            .path()
            .join("system/priv-app/CervineSettings/CervineSettings.apk");
        write_synthetic_apk(
            &apk_path,
            "cc.cervine.settings",
            "Cervine Settings",
            "4.2.0",
            40200,
        );

        let entry = inspect_apk(&apk_path, tmp.path()).expect("inspect apk");
        assert_eq!(entry.package_name, "cc.cervine.settings");
        assert_eq!(entry.label, "Cervine Settings");
        assert_eq!(entry.version_name, "4.2.0");
        assert_eq!(entry.version_code, 40200);
        assert_eq!(entry.min_sdk, Some(31));
        assert_eq!(entry.target_sdk, Some(35));
        assert_eq!(entry.partition, "system");
        assert_eq!(entry.category, "priv-app");
        assert_eq!(
            entry.rel_path,
            "system/priv-app/CervineSettings/CervineSettings.apk"
        );
        assert!(entry.size_bytes > 0);

        let icon_url = entry.icon_data_url.expect("icon data url should resolve");
        assert!(icon_url.starts_with("data:image/png;base64,"));
        let decoded = BASE64
            .decode(icon_url.trim_start_matches("data:image/png;base64,"))
            .expect("valid base64");
        assert!(decoded.starts_with(b"\x89PNG"));
    }

    #[test]
    fn scans_project_apks_across_partitions() {
        let tmp = TempDir::new().expect("tempdir");
        let sink = NoopSink::new();

        write_synthetic_apk(
            &tmp.path().join("system/priv-app/SysUI/SysUI.apk"),
            "com.android.systemui",
            "System UI",
            "15",
            35,
        );
        write_synthetic_apk(
            &tmp.path().join("product/app/Calendar/Calendar.apk"),
            "cc.cervine.calendar",
            "Calendar",
            "2.1.0",
            210,
        );
        write_synthetic_apk(
            &tmp.path().join(".hidden/Ignored.apk"),
            "com.ignored.app",
            "Ignored",
            "1.0",
            1,
        );

        let scanned = scan_project_apks(tmp.path(), &sink).expect("scan");
        assert_eq!(scanned.len(), 2);
        assert_eq!(scanned[0].partition, "product");
        assert_eq!(scanned[0].category, "app");
        assert_eq!(scanned[0].package_name, "cc.cervine.calendar");
        assert_eq!(scanned[1].partition, "system");
        assert_eq!(scanned[1].category, "priv-app");
        assert_eq!(scanned[1].package_name, "com.android.systemui");
    }

    #[test]
    fn major_code_uses_framework_id_and_ignores_compile_sdk() {
        let mut xml = vec![3, 0, 8, 0, 0, 0, 0, 0];
        xml.extend(build_utf8_string_pool(&[
            "manifest",
            "major",
            "compileSdkVersion",
        ]));
        xml.extend(build_res_map_chunk(&[0, 0x0101_0576, 0x0101_0572]));
        xml.extend(build_start_element(
            0,
            &[(1, -1, TYPE_INT_DEC, 7), (2, -1, TYPE_INT_DEC, 35)],
        ));
        xml.extend(build_end_element(0));
        let size = xml.len() as u32;
        xml[4..8].copy_from_slice(&size.to_le_bytes());
        assert_eq!(parse_axml_manifest(&xml).unwrap().version_code_major, 7);
    }

    #[test]
    fn rejects_truncated_axml_and_missing_manifest() {
        let xml = build_synthetic_axml("pkg", "1", 1, 1, 1);
        assert!(parse_axml_manifest(&xml[..xml.len() - 1]).is_err());
        for len in [8, 9, xml.len() - 1, xml.len() - 24] {
            let mut cut = xml[..len].to_vec();
            cut[4..8].copy_from_slice(&(len as u32).to_le_bytes());
            assert!(parse_axml_manifest(&cut).is_err());
        }
        let pool_end = 8 + read_u32_le(&xml, 12).unwrap() as usize;
        let start = pool_end + read_u32_le(&xml, pool_end + 4).unwrap() as usize;
        for (pos, value) in [
            (10, 1),
            (start + 20, 8),
            (start + 26, 0),
            (start + 28, 255),
            (xml.len() - 24 + 4, 0),
        ] {
            let mut bad = xml.clone();
            bad[pos] = value;
            assert!(parse_axml_manifest(&bad).is_err(), "pos={pos}");
        }
    }

    #[test]
    fn parses_utf16le_string_pool_and_rejects_malformed_axml() {
        // Build a UTF-16LE ResStringPool with two strings ("hello", "世界")
        let items = ["hello", "世界"];
        let mut offsets = Vec::new();
        let mut pool_data = Vec::new();
        for s in items {
            offsets.push(pool_data.len() as u32);
            let units: Vec<u16> = s.encode_utf16().collect();
            pool_data.extend_from_slice(&(units.len() as u16).to_le_bytes());
            for u in units {
                pool_data.extend_from_slice(&u.to_le_bytes());
            }
            pool_data.extend_from_slice(&0u16.to_le_bytes());
        }
        while pool_data.len() % 4 != 0 {
            pool_data.push(0);
        }
        let header_size: u16 = 28;
        let strings_start: u32 = (header_size as u32) + (items.len() as u32) * 4;
        let chunk_size: u32 = strings_start + (pool_data.len() as u32);
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&RES_STRING_POOL_TYPE.to_le_bytes());
        chunk.extend_from_slice(&header_size.to_le_bytes());
        chunk.extend_from_slice(&chunk_size.to_le_bytes());
        chunk.extend_from_slice(&(items.len() as u32).to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes()); // UTF-16LE (flags = 0)
        chunk.extend_from_slice(&strings_start.to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes());
        for off in offsets {
            chunk.extend_from_slice(&off.to_le_bytes());
        }
        chunk.extend_from_slice(&pool_data);

        let decoded = parse_string_pool(&chunk).expect("utf16 pool");
        assert_eq!(decoded, vec!["hello".to_string(), "世界".to_string()]);

        assert!(parse_axml_manifest(b"not_axml").is_err());
        assert!(parse_axml_manifest(&[]).is_err());
    }

    fn build_adaptive_icon_xml(foreground_res_id: u32) -> Vec<u8> {
        let strings = [
            "drawable",      // 0 -> ATTR_DRAWABLE
            "adaptive-icon", // 1
            "foreground",    // 2
        ];
        let res_ids = [ATTR_DRAWABLE];

        let mut body = Vec::new();
        body.extend_from_slice(&build_utf8_string_pool(&strings));
        body.extend_from_slice(&build_res_map_chunk(&res_ids));
        body.extend_from_slice(&build_start_element(1, &[]));
        body.extend_from_slice(&build_start_element(
            2,
            &[(0, -1, TYPE_REFERENCE, foreground_res_id)],
        ));
        body.extend_from_slice(&build_end_element(2));
        body.extend_from_slice(&build_end_element(1));

        let total_size = (8 + body.len()) as u32;
        let mut out = Vec::with_capacity(total_size as usize);
        out.extend_from_slice(&RES_XML_TYPE.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&total_size.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn build_adaptive_arsc(label: &str, xml_icon_path: &str, fg_png_path: &str) -> Vec<u8> {
        // Global string pool: [0]=label, [1]=xml_icon_path, [2]=fg_png_path
        let str_pool = build_utf8_string_pool(&[label, xml_icon_path, fg_png_path]);

        let make_type_chunk = |type_id: u8, str_idx: u32, density: u16| -> Vec<u8> {
            let config_size: u32 = 28;
            let header_size: u16 = 20 + config_size as u16;
            let entries_start: u32 = (header_size as u32) + 4;
            let entry_len: u32 = 16;
            let chunk_size: u32 = entries_start + entry_len;

            let mut c = vec![0u8; chunk_size as usize];
            c[0..2].copy_from_slice(&RES_TABLE_TYPE_TYPE.to_le_bytes());
            c[2..4].copy_from_slice(&header_size.to_le_bytes());
            c[4..8].copy_from_slice(&chunk_size.to_le_bytes());
            c[8] = type_id;
            c[9] = 0;
            c[12..16].copy_from_slice(&1u32.to_le_bytes());
            c[16..20].copy_from_slice(&entries_start.to_le_bytes());
            c[20..24].copy_from_slice(&config_size.to_le_bytes());
            c[34..36].copy_from_slice(&density.to_le_bytes());

            let off_pos = header_size as usize;
            c[off_pos..off_pos + 4].copy_from_slice(&0u32.to_le_bytes());

            let ep = entries_start as usize;
            c[ep..ep + 2].copy_from_slice(&8u16.to_le_bytes());
            c[ep + 2..ep + 4].copy_from_slice(&0u16.to_le_bytes());
            c[ep + 4..ep + 8].copy_from_slice(&0u32.to_le_bytes());
            c[ep + 8..ep + 10].copy_from_slice(&8u16.to_le_bytes());
            c[ep + 10] = 0;
            c[ep + 11] = TYPE_STRING;
            c[ep + 12..ep + 16].copy_from_slice(&str_idx.to_le_bytes());
            c
        };

        // type 1 (0x7f010000) -> label
        // type 2 (0x7f020000) -> adaptive icon XML (mipmap-anydpi-v26)
        // type 3 (0x7f030000) -> foreground PNG drawable (separate type_id!)
        let type1 = make_type_chunk(1, 0, 0);
        let type2 = make_type_chunk(2, 1, 0xfffe);
        let type3 = make_type_chunk(3, 2, 480);

        let pkg_hdr_size: u16 = 288;
        let pkg_size: u32 = (pkg_hdr_size as u32)
            + (type1.len() as u32)
            + (type2.len() as u32)
            + (type3.len() as u32);
        let mut pkg = vec![0u8; pkg_hdr_size as usize];
        pkg[0..2].copy_from_slice(&RES_TABLE_PACKAGE_TYPE.to_le_bytes());
        pkg[2..4].copy_from_slice(&pkg_hdr_size.to_le_bytes());
        pkg[4..8].copy_from_slice(&pkg_size.to_le_bytes());
        pkg[8..12].copy_from_slice(&0x7fu32.to_le_bytes());
        pkg.extend_from_slice(&type1);
        pkg.extend_from_slice(&type2);
        pkg.extend_from_slice(&type3);

        let table_size: u32 = 12 + (str_pool.len() as u32) + (pkg.len() as u32);
        let mut out = Vec::with_capacity(table_size as usize);
        out.extend_from_slice(&RES_TABLE_TYPE.to_le_bytes());
        out.extend_from_slice(&12u16.to_le_bytes());
        out.extend_from_slice(&table_size.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&str_pool);
        out.extend_from_slice(&pkg);
        out
    }

    #[test]
    fn inspects_adaptive_icon_xml_foreground_png() {
        let tmp = TempDir::new().expect("tempdir");
        let apk_path = tmp
            .path()
            .join("product/app/WebViewGoogle/WebViewGoogle.apk");
        fs::create_dir_all(apk_path.parent().expect("parent")).expect("mkdir");

        let xml_icon_path = "res/mipmap-anydpi-v26/ic_launcher.xml";
        let fg_png_path = "res/drawable-xxhdpi-v4/ic_launcher_foreground.png";

        let axml = build_synthetic_axml("com.google.android.webview", "134.0", 13400, 31, 35);
        let arsc = build_adaptive_arsc("Android System WebView", xml_icon_path, fg_png_path);
        let adaptive_xml = build_adaptive_icon_xml(0x7f03_0000);

        let mut icon_img = RgbImage::new(4, 4);
        for p in icon_img.pixels_mut() {
            *p = Rgb([0x10, 0xCC, 0x55]);
        }
        let mut png_buf = Cursor::new(Vec::new());
        icon_img
            .write_to(&mut png_buf, ImgFmt::Png)
            .expect("encode png");

        let file = File::create(&apk_path).expect("create apk");
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();

        zip.start_file("AndroidManifest.xml", opts)
            .expect("start manifest");
        zip.write_all(&axml).expect("write manifest");

        zip.start_file("resources.arsc", opts).expect("start arsc");
        zip.write_all(&arsc).expect("write arsc");

        zip.start_file(xml_icon_path, opts)
            .expect("start adaptive xml");
        zip.write_all(&adaptive_xml).expect("write adaptive xml");

        zip.start_file(fg_png_path, opts)
            .expect("start foreground png");
        zip.write_all(&png_buf.into_inner())
            .expect("write foreground png");

        zip.finish().expect("finish zip");

        let entry = inspect_apk(&apk_path, tmp.path()).expect("inspect adaptive apk");
        assert_eq!(entry.package_name, "com.google.android.webview");
        assert_eq!(entry.label, "Android System WebView");

        let icon_url = entry
            .icon_data_url
            .expect("adaptive icon foreground PNG should resolve");
        assert!(icon_url.starts_with("data:image/png;base64,"));
        let decoded = BASE64
            .decode(icon_url.trim_start_matches("data:image/png;base64,"))
            .expect("valid base64");
        assert!(decoded.starts_with(b"\x89PNG"));
    }

    #[test]
    fn scans_layered_unpacked_apks_and_skips_reserved_stages() {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        let layered_apk = root.join("unpacked/product/priv-app/Demo/Demo.apk");
        let source_apk = root.join("source/Ignored.apk");
        let dist_apk = root.join("dist/Ignored.apk");
        for p in [&layered_apk, &source_apk, &dist_apk] {
            fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
            let axml = build_synthetic_axml("com.cervine.demo", "1.0", 1, 31, 35);
            let mut zw = ZipWriter::new(File::create(p).expect("create"));
            zw.start_file("AndroidManifest.xml", SimpleFileOptions::default())
                .expect("start");
            zw.write_all(&axml).expect("write");
            zw.finish().expect("finish");
        }
        let items = scan_project_apks(root, &ck_common::NoopSink::new()).expect("scan");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].partition, "product");
        assert_eq!(items[0].category, "priv-app");
        assert_eq!(items[0].rel_path, "unpacked/product/priv-app/Demo/Demo.apk");
    }
}
