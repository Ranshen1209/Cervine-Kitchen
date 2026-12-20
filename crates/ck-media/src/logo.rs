use ck_common::{align_up, write_file_atomic, CkError, CkResult, ProgressSink};
use image::{ImageFormat as ImgFmt, Rgb, RgbImage};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

const XIAOMI_LOGO_MAGIC: &[u8; 8] = b"LOGO!!!!";
const XIAOMI_BLOCK_SIZE: usize = 4096;
const XIAOMI_HEAD_OFFSET_STD: usize = 0x4000;
const XIAOMI_HEAD_OFFSET_ALT: usize = 4000;

const GUOKE_MAGIC: &[u8] = b"###\x00|\x00\x00\x00LOGO_TABLE";
const GUOKE_DATA_OFFSET: usize = 8192;

const SPLASH_MAGIC: &[u8; 8] = b"SPLASH!!";
const SPLASH_BLOCK_SIZE: usize = 512;
const SPLASH_DEFAULT_PREAMBLE: usize = 1024;
const MAX_SPLASH_DIM: u32 = 16384;

fn read_u32_le(data: &[u8], off: usize, ctx: &'static str, field: &'static str) -> CkResult<u32> {
    let end = off
        .checked_add(4)
        .ok_or_else(|| CkError::invalid_format(ctx, format!("offset overflow reading {field}")))?;
    let bytes: [u8; 4] = data
        .get(off..end)
        .ok_or_else(|| {
            CkError::invalid_format(ctx, format!("truncated data reading {field} at {off}"))
        })?
        .try_into()
        .map_err(|_| CkError::invalid_format(ctx, format!("failed reading {field}")))?;
    Ok(u32::from_le_bytes(bytes))
}

fn find_xiaomi_head_offset(data: &[u8]) -> CkResult<usize> {
    if data.get(XIAOMI_HEAD_OFFSET_STD..XIAOMI_HEAD_OFFSET_STD + 8)
        == Some(XIAOMI_LOGO_MAGIC.as_slice())
    {
        return Ok(XIAOMI_HEAD_OFFSET_STD);
    }
    if data.get(XIAOMI_HEAD_OFFSET_ALT..XIAOMI_HEAD_OFFSET_ALT + 8)
        == Some(XIAOMI_LOGO_MAGIC.as_slice())
    {
        return Ok(XIAOMI_HEAD_OFFSET_ALT);
    }
    Err(CkError::invalid_format(
        "xiaomi_logo",
        "LOGO!!!! magic not found at offset 0x4000 or 4000",
    ))
}

struct XiaomiLogoTable {
    head_offset: usize,
    entries: Vec<(u32, u32)>, // (block_offset, block_count)
}

fn parse_xiaomi_logo_table(data: &[u8]) -> CkResult<XiaomiLogoTable> {
    let head_offset = find_xiaomi_head_offset(data)?;
    let mut entries = Vec::new();
    let mut cursor = head_offset + 8;
    // Cap at 511 entries (one 4096-byte header page).
    let max_end = (head_offset + XIAOMI_BLOCK_SIZE).min(data.len());

    while cursor + 8 <= max_end {
        let blk_off = read_u32_le(data, cursor, "xiaomi_logo", "img_offset")?;
        let blk_cnt = read_u32_le(data, cursor + 4, "xiaomi_logo", "blk_count")?;
        if blk_off == 0 {
            break;
        }
        entries.push((blk_off, blk_cnt));
        cursor += 8;
    }

    Ok(XiaomiLogoTable {
        head_offset,
        entries,
    })
}

fn parse_bmp_header(buf: &[u8]) -> CkResult<(u32, u32, u32)> {
    if buf.len() < 26 {
        return Err(CkError::invalid_format(
            "bmp",
            format!("BMP buffer too small ({} bytes)", buf.len()),
        ));
    }
    if &buf[0..2] != b"BM" {
        return Err(CkError::invalid_format(
            "bmp",
            "missing 'BM' signature in BMP header",
        ));
    }
    let fsize = read_u32_le(buf, 2, "bmp", "fsize")?;
    let width = read_u32_le(buf, 18, "bmp", "width")?;
    let height = read_u32_le(buf, 22, "bmp", "height")?;
    Ok((fsize, width, height))
}

/// Unpack a Xiaomi `LOGO!!!!` BMP logo image into `out_dir/0.bmp`, `1.bmp`, ...
pub fn unpack_xiaomi_logo(src: &Path, out_dir: &Path, sink: &dyn ProgressSink) -> CkResult<usize> {
    sink.check_canceled()?;
    let data = fs::read(src)?;
    let table = parse_xiaomi_logo_table(&data)?;

    fs::create_dir_all(out_dir)?;

    let total = table.entries.len();
    for (idx, &(blk_off, blk_cnt)) in table.entries.iter().enumerate() {
        sink.check_canceled()?;
        let byte_off = (blk_off as usize)
            .checked_mul(XIAOMI_BLOCK_SIZE)
            .ok_or_else(|| CkError::invalid_format("xiaomi_logo", "BMP byte offset overflow"))?;
        let alloc_bytes = (blk_cnt as usize)
            .checked_mul(XIAOMI_BLOCK_SIZE)
            .ok_or_else(|| CkError::invalid_format("xiaomi_logo", "BMP alloc size overflow"))?;

        let hdr_end = byte_off
            .checked_add(26)
            .ok_or_else(|| CkError::invalid_format("xiaomi_logo", "BMP header end overflow"))?;
        if hdr_end > data.len() {
            return Err(CkError::invalid_format(
                "xiaomi_logo",
                format!("BMP {idx} offset 0x{byte_off:x} out of bounds"),
            ));
        }

        let (fsize, width, height) = parse_bmp_header(&data[byte_off..hdr_end])?;
        let extract_len = if fsize >= 26 && byte_off.saturating_add(fsize as usize) <= data.len() {
            fsize as usize
        } else if alloc_bytes > 0 && byte_off.saturating_add(alloc_bytes) <= data.len() {
            alloc_bytes
        } else {
            return Err(CkError::invalid_format(
                "xiaomi_logo",
                format!("BMP {idx} size ({fsize}) exceeds image size {}", data.len()),
            ));
        };

        let end = byte_off + extract_len;
        write_file_atomic(&out_dir.join(format!("{idx}.bmp")), &data[byte_off..end])?;
        sink.info(&format!(
            "Unpacked {idx}.bmp ({width}x{height}, {extract_len} bytes)"
        ));
        if total > 0 {
            sink.progress(
                Some(((idx + 1) as f32 / total as f32) * 100.0),
                &format!("Extracted {idx}.bmp"),
            );
        }
    }

    Ok(total)
}

/// Repack BMP files (`0.bmp`, `1.bmp`, ...) from `bmp_dir` into a Xiaomi `LOGO!!!!` image
/// using `origin_logo` for header layout and image count.
pub fn repack_xiaomi_logo(
    origin_logo: &Path,
    bmp_dir: &Path,
    out_img: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<usize> {
    sink.check_canceled()?;
    let orig_data = fs::read(origin_logo)?;
    let table = parse_xiaomi_logo_table(&orig_data)?;
    let img_count = table.entries.len();
    if img_count == 0 {
        return Err(CkError::invalid_format(
            "xiaomi_logo",
            "origin logo contains zero BMP entries",
        ));
    }

    let head_offset = table.head_offset;
    let mut cur_blk = ((align_up(
        (head_offset + XIAOMI_BLOCK_SIZE) as u64,
        XIAOMI_BLOCK_SIZE as u64,
    )) / XIAOMI_BLOCK_SIZE as u64) as u32;

    let mut new_entries: Vec<(u32, u32)> = Vec::with_capacity(img_count);
    let mut bmps: Vec<Vec<u8>> = Vec::with_capacity(img_count);

    for idx in 0..img_count {
        sink.check_canceled()?;
        let bmp_path = bmp_dir.join(format!("{idx}.bmp"));
        if !bmp_path.is_file() {
            return Err(CkError::NotFound(format!(
                "missing BMP for Xiaomi logo repack: {}",
                bmp_path.display()
            )));
        }
        let bmp_bytes = fs::read(&bmp_path)?;
        let _ = parse_bmp_header(&bmp_bytes)?;
        let blk_cnt = ((align_up(bmp_bytes.len() as u64, XIAOMI_BLOCK_SIZE as u64))
            / XIAOMI_BLOCK_SIZE as u64)
            .max(1) as u32;
        new_entries.push((cur_blk, blk_cnt));
        cur_blk = cur_blk.checked_add(blk_cnt).ok_or_else(|| {
            CkError::InvalidArgument("Xiaomi logo block count overflow".to_string())
        })?;
        bmps.push(bmp_bytes);
    }

    let total_size = (cur_blk as usize)
        .checked_mul(XIAOMI_BLOCK_SIZE)
        .ok_or_else(|| CkError::InvalidArgument("Xiaomi logo total size overflow".to_string()))?;
    let mut out = vec![0u8; total_size];

    // Preserve prefix bytes before the LOGO!!!! header table.
    let prefix_len = head_offset.min(orig_data.len());
    out[..prefix_len].copy_from_slice(&orig_data[..prefix_len]);

    // Write LOGO!!!! header + block table.
    out[head_offset..head_offset + 8].copy_from_slice(XIAOMI_LOGO_MAGIC);
    for (idx, &(blk_off, blk_cnt)) in new_entries.iter().enumerate() {
        let off = head_offset + 8 + idx * 8;
        if off + 8 > head_offset + XIAOMI_BLOCK_SIZE {
            return Err(CkError::InvalidArgument(
                "too many BMP entries for Xiaomi logo header block".to_string(),
            ));
        }
        out[off..off + 4].copy_from_slice(&blk_off.to_le_bytes());
        out[off + 4..off + 8].copy_from_slice(&blk_cnt.to_le_bytes());
    }

    // Write BMP payloads at their 4096-byte aligned offsets.
    for (idx, (&(blk_off, _), bmp_bytes)) in new_entries.iter().zip(bmps.iter()).enumerate() {
        let byte_off = (blk_off as usize) * XIAOMI_BLOCK_SIZE;
        out[byte_off..byte_off + bmp_bytes.len()].copy_from_slice(bmp_bytes);
        sink.progress(
            Some(((idx + 1) as f32 / img_count as f32) * 95.0),
            &format!("Packed {idx}.bmp"),
        );
    }

    write_file_atomic(out_img, &out)?;
    sink.progress(Some(100.0), "Xiaomi logo repacked");
    Ok(img_count)
}

/// Unpack a `GuoKeLogo` image into `out_dir/header` and `out_dir/image.jpg`.
pub fn unpack_guoke_logo(src: &Path, out_dir: &Path) -> CkResult<()> {
    let data = fs::read(src)?;
    if data.len() < GUOKE_DATA_OFFSET {
        return Err(CkError::invalid_format(
            "guoke_logo",
            format!(
                "GuoKeLogo image too small ({} bytes, need >= {GUOKE_DATA_OFFSET})",
                data.len()
            ),
        ));
    }
    if !data.starts_with(GUOKE_MAGIC) {
        return Err(CkError::invalid_format(
            "guoke_logo",
            "missing GuoKeLogo magic header",
        ));
    }
    fs::create_dir_all(out_dir)?;
    write_file_atomic(&out_dir.join("header"), &data[..GUOKE_DATA_OFFSET])?;
    write_file_atomic(&out_dir.join("image.jpg"), &data[GUOKE_DATA_OFFSET..])?;
    Ok(())
}

/// Repack `src_dir/header` and `src_dir/image.jpg` into a `GuoKeLogo` image.
pub fn repack_guoke_logo(src_dir: &Path, out_img: &Path) -> CkResult<()> {
    let header_path = src_dir.join("header");
    let image_path = src_dir.join("image.jpg");
    if !header_path.is_file() {
        return Err(CkError::NotFound(format!(
            "missing GuoKeLogo header: {}",
            header_path.display()
        )));
    }
    if !image_path.is_file() {
        return Err(CkError::NotFound(format!(
            "missing GuoKeLogo image.jpg: {}",
            image_path.display()
        )));
    }
    let header = fs::read(&header_path)?;
    if header.len() > GUOKE_DATA_OFFSET {
        return Err(CkError::InvalidArgument(format!(
            "GuoKeLogo header exceeds {GUOKE_DATA_OFFSET} bytes"
        )));
    }
    let image = fs::read(&image_path)?;
    let mut out = Vec::with_capacity(GUOKE_DATA_OFFSET + image.len());
    out.extend_from_slice(&header);
    out.resize(GUOKE_DATA_OFFSET, 0);
    out.extend_from_slice(&image);
    write_file_atomic(out_img, &out)?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SplashMeta {
    preamble_len: usize,
    entries: Vec<SplashEntryMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SplashEntryMeta {
    filename: String,
    width: u32,
    height: u32,
    compressed: bool,
    min_blocks: u32,
}

fn decode_rle24(payload: &[u8], width: u32, height: u32) -> CkResult<RgbImage> {
    let total_pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| CkError::invalid_format("splash", "image dimensions overflow"))?;
    let mut img = RgbImage::new(width, height);
    let mut pos = 0usize;
    let mut px_idx = 0usize;

    while px_idx < total_pixels {
        let ctrl = *payload.get(pos).ok_or_else(|| {
            CkError::invalid_format(
                "splash",
                format!("unexpected EOF in RLE24 stream at pixel {px_idx}/{total_pixels}"),
            )
        })?;
        pos += 1;
        let pixel_count = (ctrl as usize) + 1;
        if pixel_count > 128 {
            let repeat = pixel_count - 128;
            let bgr = payload.get(pos..pos + 3).ok_or_else(|| {
                CkError::invalid_format("splash", "truncated RLE24 repeat color triple")
            })?;
            pos += 3;
            let color = Rgb([bgr[2], bgr[1], bgr[0]]);
            for _ in 0..repeat {
                if px_idx >= total_pixels {
                    break;
                }
                let x = (px_idx % width as usize) as u32;
                let y = (px_idx / width as usize) as u32;
                img.put_pixel(x, y, color);
                px_idx += 1;
            }
        } else {
            for _ in 0..pixel_count {
                let bgr = payload.get(pos..pos + 3).ok_or_else(|| {
                    CkError::invalid_format("splash", "truncated RLE24 literal color triple")
                })?;
                pos += 3;
                if px_idx >= total_pixels {
                    break;
                }
                let x = (px_idx % width as usize) as u32;
                let y = (px_idx / width as usize) as u32;
                img.put_pixel(x, y, Rgb([bgr[2], bgr[1], bgr[0]]));
                px_idx += 1;
            }
        }
    }

    Ok(img)
}

fn encode_rle24(img: &RgbImage) -> Vec<u8> {
    let width = img.width() as usize;
    let height = img.height() as usize;
    let mut out = Vec::with_capacity(width * height);

    for y in 0..height {
        let mut x = 0usize;
        while x < width {
            let cur = *img.get_pixel(x as u32, y as u32);
            // Count identical consecutive pixels on this scanline (up to 128).
            let mut run_len = 1usize;
            while x + run_len < width
                && run_len < 128
                && *img.get_pixel((x + run_len) as u32, y as u32) == cur
            {
                run_len += 1;
            }

            if run_len >= 2 {
                // Repeat run: ctrl = (run_len + 128) - 1 = run_len + 127
                out.push((run_len + 127) as u8);
                out.push(cur[2]); // B
                out.push(cur[1]); // G
                out.push(cur[0]); // R
                x += run_len;
            } else {
                // Literal run: accumulate until next repeat run (>= 2 identical) or 128 pixels.
                let start = x;
                x += 1;
                while x < width && (x - start) < 128 {
                    let p = *img.get_pixel(x as u32, y as u32);
                    if x + 1 < width && *img.get_pixel((x + 1) as u32, y as u32) == p {
                        break;
                    }
                    x += 1;
                }
                let lit_len = x - start;
                out.push((lit_len - 1) as u8);
                for lx in start..x {
                    let p = *img.get_pixel(lx as u32, y as u32);
                    out.push(p[2]); // B
                    out.push(p[1]); // G
                    out.push(p[0]); // R
                }
            }
        }
    }

    out
}

fn decode_raw_bgr24(payload: &[u8], width: u32, height: u32) -> CkResult<RgbImage> {
    let total_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| CkError::invalid_format("splash", "raw image size overflow"))?;
    if payload.len() < total_bytes {
        return Err(CkError::invalid_format(
            "splash",
            format!(
                "truncated raw BGR24 splash payload: need {total_bytes} bytes, have {}",
                payload.len()
            ),
        ));
    }
    let mut img = RgbImage::new(width, height);
    let mut pos = 0usize;
    for y in 0..height {
        for x in 0..width {
            let b = payload[pos];
            let g = payload[pos + 1];
            let r = payload[pos + 2];
            pos += 3;
            img.put_pixel(x, y, Rgb([r, g, b]));
        }
    }
    Ok(img)
}

fn encode_raw_bgr24(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::with_capacity((img.width() as usize) * (img.height() as usize) * 3);
    for y in 0..img.height() {
        for x in 0..img.width() {
            let p = *img.get_pixel(x, y);
            out.push(p[2]);
            out.push(p[1]);
            out.push(p[0]);
        }
    }
    out
}

struct SplashHeader {
    width: u32,
    height: u32,
    is_encoded: u32,
    blocks: u32,
    payload_end: usize,
}

fn splash_header(data: &[u8], pos: usize) -> CkResult<SplashHeader> {
    if !data
        .get(pos..)
        .is_some_and(|d| d.len() >= SPLASH_BLOCK_SIZE && d.starts_with(SPLASH_MAGIC))
    {
        return Err(CkError::invalid_format("splash", "missing SPLASH!! header"));
    }
    let width = read_u32_le(data, pos + 8, "splash", "width")?;
    let height = read_u32_le(data, pos + 12, "splash", "height")?;
    let is_encoded = read_u32_le(data, pos + 16, "splash", "type")?;
    let blocks = read_u32_le(data, pos + 20, "splash", "blocks")?;

    if width == 0 || height == 0 || width > MAX_SPLASH_DIM || height > MAX_SPLASH_DIM {
        return Err(CkError::invalid_format(
            "splash",
            format!("invalid splash image dimensions {width}x{height}"),
        ));
    }

    let payload_start = pos + SPLASH_BLOCK_SIZE;
    let payload_size = if blocks > 0 {
        (blocks as usize)
            .checked_mul(SPLASH_BLOCK_SIZE)
            .ok_or_else(|| CkError::invalid_format("splash", "payload size overflow"))?
    } else if is_encoded == 0 {
        let raw_bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(3))
            .ok_or_else(|| CkError::invalid_format("splash", "raw size overflow"))?;
        align_up(raw_bytes as u64, SPLASH_BLOCK_SIZE as u64) as usize
    } else {
        return Err(CkError::invalid_format(
            "splash",
            "encoded splash entry has zero block count",
        ));
    };

    let payload_end = payload_start
        .checked_add(payload_size)
        .ok_or_else(|| CkError::invalid_format("splash", "payload end overflow"))?;
    if payload_end > data.len() {
        return Err(CkError::invalid_format(
            "splash",
            format!(
                "truncated splash entry at {pos}: need {payload_end} bytes, file has {}",
                data.len()
            ),
        ));
    }

    if is_encoded > 1 || (is_encoded == 0 && payload_size < width as usize * height as usize * 3) {
        return Err(CkError::invalid_format(
            "splash",
            "invalid encoding or raw payload length",
        ));
    }
    Ok(SplashHeader {
        width,
        height,
        is_encoded,
        blocks,
        payload_end,
    })
}

/// Unpack a Qualcomm `SPLASH!!` partition image into PNG files (`splash1.png`, `splash2.png`, ...)
/// plus `splash_meta.json`.
pub fn unpack_splash(src: &Path, out_dir: &Path) -> CkResult<usize> {
    let data = fs::read(src)?;
    let preamble_len = [0, SPLASH_DEFAULT_PREAMBLE]
        .into_iter()
        .find(|&offset| splash_header(&data, offset).is_ok())
        .ok_or_else(|| {
            CkError::invalid_format("splash", "no valid SPLASH!! header at offset 0 or 1024")
        })?;

    fs::create_dir_all(out_dir)?;

    let mut pos = preamble_len;
    let mut entries = Vec::new();
    let mut idx = 1usize;

    while pos + SPLASH_BLOCK_SIZE <= data.len() {
        if data.get(pos..pos + 8) != Some(SPLASH_MAGIC.as_slice()) {
            break;
        }
        let SplashHeader {
            width,
            height,
            is_encoded,
            blocks,
            payload_end,
        } = splash_header(&data, pos)?;
        let payload_start = pos + SPLASH_BLOCK_SIZE;
        let payload = &data[payload_start..payload_end];
        let img = match is_encoded {
            0 => decode_raw_bgr24(payload, width, height)?,
            1 => decode_rle24(payload, width, height)?,
            other => {
                return Err(CkError::Unsupported(format!(
                    "unsupported SPLASH!! encoding type {other}"
                )))
            }
        };

        let filename = format!("splash{idx}.png");
        let out_png = out_dir.join(&filename);
        img.save_with_format(&out_png, ImgFmt::Png)
            .map_err(|e| CkError::Other(format!("failed to save {filename}: {e}")))?;

        entries.push(SplashEntryMeta {
            filename,
            width,
            height,
            compressed: is_encoded == 1,
            min_blocks: blocks,
        });

        idx += 1;
        pos = payload_end;

        // Advance past any zero-padding bytes between entries.
        while pos < data.len() && data[pos] == 0 {
            pos += 1;
        }
    }

    if entries.is_empty() {
        return Err(CkError::invalid_format(
            "splash",
            "no SPLASH!! entries decoded",
        ));
    }

    let meta = SplashMeta {
        preamble_len,
        entries,
    };
    write_file_atomic(
        &out_dir.join("splash_meta.json"),
        &serde_json::to_vec_pretty(&meta)?,
    )?;

    Ok(meta.entries.len())
}

/// Repack PNG/BMP images from `src_dir` (guided by `splash_meta.json` if present,
/// otherwise `splash1.png`, `splash2.png`, ...) into a Qualcomm `SPLASH!!` image.
pub fn repack_splash(src_dir: &Path, out_img: &Path) -> CkResult<usize> {
    if !src_dir.is_dir() {
        return Err(CkError::NotFound(format!(
            "splash source directory not found: {}",
            src_dir.display()
        )));
    }

    let meta_path = src_dir.join("splash_meta.json");
    let (preamble_len, entries) = if meta_path.is_file() {
        let raw = fs::read(&meta_path)?;
        let parsed: SplashMeta = serde_json::from_slice(&raw)?;
        (parsed.preamble_len, parsed.entries)
    } else {
        let mut discovered = Vec::new();
        let mut idx = 1usize;
        while src_dir.join(format!("splash{idx}.png")).is_file() {
            discovered.push(SplashEntryMeta {
                filename: format!("splash{idx}.png"),
                width: 0,
                height: 0,
                compressed: true,
                min_blocks: 0,
            });
            idx += 1;
        }
        (SPLASH_DEFAULT_PREAMBLE, discovered)
    };

    if entries.is_empty() {
        return Err(CkError::InvalidArgument(format!(
            "no splash images found in {}",
            src_dir.display()
        )));
    }

    let mut out = vec![0u8; preamble_len];

    for entry in &entries {
        let img_path = src_dir.join(&entry.filename);
        if !img_path.is_file() {
            return Err(CkError::NotFound(format!(
                "missing splash image: {}",
                img_path.display()
            )));
        }
        let dyn_img = image::open(&img_path)
            .map_err(|e| CkError::Other(format!("failed to open {}: {e}", img_path.display())))?;
        let rgb = dyn_img.to_rgb8();
        let width = rgb.width();
        let height = rgb.height();

        let body = if entry.compressed {
            encode_rle24(&rgb)
        } else {
            encode_raw_bgr24(&rgb)
        };

        let needed_blocks = ((align_up(body.len() as u64, SPLASH_BLOCK_SIZE as u64))
            / SPLASH_BLOCK_SIZE as u64)
            .max(1) as u32;
        let blocks = needed_blocks.max(entry.min_blocks);
        let padded_len = (blocks as usize) * SPLASH_BLOCK_SIZE;

        let mut hdr = [0u8; SPLASH_BLOCK_SIZE];
        hdr[0..8].copy_from_slice(SPLASH_MAGIC);
        hdr[8..12].copy_from_slice(&width.to_le_bytes());
        hdr[12..16].copy_from_slice(&height.to_le_bytes());
        hdr[16..20].copy_from_slice(&(if entry.compressed { 1u32 } else { 0u32 }).to_le_bytes());
        hdr[20..24].copy_from_slice(&blocks.to_le_bytes());

        out.extend_from_slice(&hdr);
        let start = out.len();
        out.extend_from_slice(&body);
        out.resize(start + padded_len, 0);
    }

    write_file_atomic(out_img, &out)?;
    Ok(entries.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ck_common::NoopSink;
    use std::io::Cursor;
    use tempfile::TempDir;

    fn make_bmp_bytes(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
        let mut img = RgbImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                img.put_pixel(x, y, Rgb(color));
            }
        }
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImgFmt::Bmp).expect("encode bmp");
        buf.into_inner()
    }

    #[test]
    fn roundtrip_xiaomi_logo() {
        let tmp = TempDir::new().expect("tempdir");
        let sink = NoopSink::new();

        let bmp0 = make_bmp_bytes(16, 16, [255, 0, 0]);
        let bmp1 = make_bmp_bytes(32, 16, [0, 255, 128]);
        let blk0 = ((align_up(bmp0.len() as u64, 4096)) / 4096) as u32;
        let blk1 = ((align_up(bmp1.len() as u64, 4096)) / 4096) as u32;
        let off0 = 5u32;
        let off1 = off0 + blk0;
        let total = ((off1 + blk1) as usize) * 4096;

        let mut logo_img = vec![0u8; total];
        logo_img[0x4000..0x4008].copy_from_slice(XIAOMI_LOGO_MAGIC);
        logo_img[0x4008..0x400c].copy_from_slice(&off0.to_le_bytes());
        logo_img[0x400c..0x4010].copy_from_slice(&blk0.to_le_bytes());
        logo_img[0x4010..0x4014].copy_from_slice(&off1.to_le_bytes());
        logo_img[0x4014..0x4018].copy_from_slice(&blk1.to_le_bytes());
        logo_img[(off0 as usize) * 4096..(off0 as usize) * 4096 + bmp0.len()]
            .copy_from_slice(&bmp0);
        logo_img[(off1 as usize) * 4096..(off1 as usize) * 4096 + bmp1.len()]
            .copy_from_slice(&bmp1);

        let orig_path = tmp.path().join("logo.img");
        fs::write(&orig_path, &logo_img).expect("write logo");

        let out_dir = tmp.path().join("bmps");
        let count = unpack_xiaomi_logo(&orig_path, &out_dir, &sink).expect("unpack");
        assert_eq!(count, 2);
        assert_eq!(fs::read(out_dir.join("0.bmp")).expect("bmp0"), bmp0);
        assert_eq!(fs::read(out_dir.join("1.bmp")).expect("bmp1"), bmp1);

        let repacked_path = tmp.path().join("logo_repacked.img");
        let repacked_count =
            repack_xiaomi_logo(&orig_path, &out_dir, &repacked_path, &sink).expect("repack");
        assert_eq!(repacked_count, 2);
        assert_eq!(
            fs::read(&repacked_path).expect("repacked"),
            logo_img,
            "Xiaomi logo roundtrip should be byte-exact"
        );
    }

    #[test]
    fn roundtrip_guoke_logo() {
        let tmp = TempDir::new().expect("tempdir");
        let mut header = vec![0xa5u8; GUOKE_DATA_OFFSET];
        header[..GUOKE_MAGIC.len()].copy_from_slice(GUOKE_MAGIC);
        let jpg_data = b"\xff\xd8\xff\xe0FAKE_GUOKE_JPEG_DATA\xff\xd9";

        let mut raw = Vec::new();
        raw.extend_from_slice(&header);
        raw.resize(GUOKE_DATA_OFFSET, 0);
        raw.extend_from_slice(jpg_data);

        let orig_path = tmp.path().join("guoke.img");
        fs::write(&orig_path, &raw).expect("write");

        let out_dir = tmp.path().join("guoke_unpacked");
        unpack_guoke_logo(&orig_path, &out_dir).expect("unpack guoke");
        assert_eq!(fs::read(out_dir.join("header")).expect("hdr"), header);
        assert_eq!(fs::read(out_dir.join("image.jpg")).expect("jpg"), jpg_data);

        let repacked = tmp.path().join("guoke_repacked.img");
        repack_guoke_logo(&out_dir, &repacked).expect("repack guoke");
        assert_eq!(fs::read(&repacked).expect("repacked"), raw);
    }

    #[test]
    fn splash_prefers_valid_first_frame_at_zero() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("splash.img");
        let mut raw = vec![0; 2048];
        for pos in [0, 1024] {
            raw[pos..pos + 8].copy_from_slice(SPLASH_MAGIC);
            raw[pos + 8] = 1;
            raw[pos + 12] = 1;
            raw[pos + 20] = 1;
        }
        fs::write(&path, &raw).unwrap();
        assert_eq!(unpack_splash(&path, &dir.path().join("both")).unwrap(), 2);
        raw[8] = 0;
        fs::write(&path, raw).unwrap();
        assert_eq!(unpack_splash(&path, &dir.path().join("one")).unwrap(), 1);
    }

    #[test]
    fn roundtrip_splash_rle24_and_raw() {
        let tmp = TempDir::new().expect("tempdir");
        let src_dir = tmp.path().join("splash_src");
        fs::create_dir_all(&src_dir).expect("mkdir");

        // Create a test image with both repeated runs and gradient literal runs.
        let mut img1 = RgbImage::new(20, 10);
        for y in 0..10 {
            for x in 0..20 {
                let c = if x < 10 {
                    Rgb([200, 100, 50])
                } else {
                    Rgb([(x * 10) as u8, (y * 20) as u8, 255])
                };
                img1.put_pixel(x, y, c);
            }
        }
        img1.save_with_format(src_dir.join("splash1.png"), ImgFmt::Png)
            .expect("save png1");

        let mut img2 = RgbImage::new(8, 8);
        for y in 0..8 {
            for x in 0..8 {
                img2.put_pixel(x, y, Rgb([10, 20, 30]));
            }
        }
        img2.save_with_format(src_dir.join("splash2.png"), ImgFmt::Png)
            .expect("save png2");

        let splash_img = tmp.path().join("splash.img");
        let n_pack = repack_splash(&src_dir, &splash_img).expect("repack splash");
        assert_eq!(n_pack, 2);

        let unpacked_dir = tmp.path().join("splash_unpacked");
        let n_unpack = unpack_splash(&splash_img, &unpacked_dir).expect("unpack splash");
        assert_eq!(n_unpack, 2);

        let dec1 = image::open(unpacked_dir.join("splash1.png"))
            .expect("open dec1")
            .to_rgb8();
        let dec2 = image::open(unpacked_dir.join("splash2.png"))
            .expect("open dec2")
            .to_rgb8();
        assert_eq!(dec1, img1);
        assert_eq!(dec2, img2);

        let splash_img2 = tmp.path().join("splash2.img");
        repack_splash(&unpacked_dir, &splash_img2).expect("repack2");
        assert_eq!(
            fs::read(&splash_img).expect("s1"),
            fs::read(&splash_img2).expect("s2")
        );
    }
}
