use crate::{CkError, CkResult, ProgressSink};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

static COMPRESSION_THREADS: AtomicUsize = AtomicUsize::new(0);

/// Set the process-wide Zstd worker limit. Zero restores the platform default.
pub fn set_compression_thread_limit(max_threads: usize) {
    COMPRESSION_THREADS.store(max_threads, Ordering::Relaxed);
}

pub fn compression_thread_limit() -> u32 {
    COMPRESSION_THREADS
        .load(Ordering::Relaxed)
        .min(u32::MAX as usize) as u32
}

fn zstd_threads() -> u32 {
    let limit = compression_thread_limit();
    if limit > 0 {
        return limit;
    }
    let available = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    #[cfg(target_os = "android")]
    let threads = available.clamp(2, 4);
    #[cfg(not(target_os = "android"))]
    let threads = available.min(16);
    threads as u32
}

const IO_BUF_SIZE: usize = 256 * 1024;
const LZ4_LEGACY_MAGIC: u32 = 0x184c_2102;
const LZ4_LEGACY_BLOCK_SIZE: usize = 8 * 1024 * 1024;

fn compress_lz4_legacy_block(chunk: &[u8], level: u32) -> Vec<u8> {
    if level >= 3 {
        crate::lz4hc::encode(chunk, level.clamp(3, 12) as u8)
    } else {
        lz4_flex::block::compress(chunk)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompressionAlgo {
    Brotli,
    Zstd,
    Gzip,
    Bzip2,
    Xz,
    Lz4Frame,
    Lz4Legacy,
}

pub fn compress_bytes(algo: CompressionAlgo, input: &[u8], level: u32) -> CkResult<Vec<u8>> {
    match algo {
        CompressionAlgo::Brotli => {
            let mut out = Vec::new();
            let q = level.min(11);
            let mut writer = brotli::CompressorWriter::new(&mut out, 64 * 1024, q, 22);
            writer.write_all(input)?;
            writer.flush()?;
            drop(writer);
            Ok(out)
        }
        CompressionAlgo::Zstd => {
            let lvl = (level as i32).clamp(1, 22);
            Ok(zstd::bulk::compress(input, lvl)?)
        }
        CompressionAlgo::Gzip => {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(level.min(9)));
            encoder.write_all(input)?;
            Ok(encoder.finish()?)
        }
        CompressionAlgo::Bzip2 => {
            let mut encoder = bzip2::write::BzEncoder::new(
                Vec::new(),
                bzip2::Compression::new(level.clamp(1, 9)),
            );
            encoder.write_all(input)?;
            Ok(encoder.finish()?)
        }
        CompressionAlgo::Xz => {
            let options = lzma_rust2::XzOptions::with_preset(level.min(9));
            let mut encoder = lzma_rust2::XzWriter::new(Vec::new(), options)?;
            encoder.write_all(input)?;
            Ok(encoder.finish()?)
        }
        CompressionAlgo::Lz4Frame => {
            let mut encoder = lz4_flex::frame::FrameEncoder::new(Vec::new());
            encoder.write_all(input)?;
            encoder.finish().map_err(|e| CkError::InvalidFormat {
                context: "lz4_frame",
                detail: e.to_string(),
            })
        }
        CompressionAlgo::Lz4Legacy => {
            let chunks: Vec<&[u8]> = input.chunks(LZ4_LEGACY_BLOCK_SIZE).collect();
            let compressed_chunks: Vec<Vec<u8>> = if level >= 3 && chunks.len() > 1 {
                let workers = (zstd_threads() as usize).clamp(1, chunks.len());
                if workers <= 1 {
                    chunks
                        .iter()
                        .map(|chunk| compress_lz4_legacy_block(chunk, level))
                        .collect()
                } else {
                    let next_idx = AtomicUsize::new(0);
                    let mut results: Vec<Vec<u8>> = vec![Vec::new(); chunks.len()];
                    std::thread::scope(|s| {
                        let handles: Vec<_> = (0..workers)
                            .map(|_| {
                                s.spawn(|| {
                                    let mut local = Vec::new();
                                    loop {
                                        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                                        if idx >= chunks.len() {
                                            break;
                                        }
                                        local.push((
                                            idx,
                                            compress_lz4_legacy_block(chunks[idx], level),
                                        ));
                                    }
                                    local
                                })
                            })
                            .collect();
                        for h in handles {
                            for (idx, comp) in h.join().expect("lz4hc worker panicked") {
                                results[idx] = comp;
                            }
                        }
                    });
                    results
                }
            } else {
                chunks
                    .iter()
                    .map(|chunk| compress_lz4_legacy_block(chunk, level))
                    .collect()
            };

            let total_size = 4 + compressed_chunks.iter().map(|c| 4 + c.len()).sum::<usize>();
            let mut out = Vec::with_capacity(total_size);
            out.extend_from_slice(&LZ4_LEGACY_MAGIC.to_le_bytes());
            for compressed in compressed_chunks {
                out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
                out.extend_from_slice(&compressed);
            }
            Ok(out)
        }
    }
}

pub fn decompress_bytes(algo: CompressionAlgo, input: &[u8]) -> CkResult<Vec<u8>> {
    match algo {
        CompressionAlgo::Brotli => {
            let mut out = Vec::new();
            let mut reader = brotli::Decompressor::new(input, 64 * 1024);
            reader.read_to_end(&mut out)?;
            Ok(out)
        }
        CompressionAlgo::Zstd => {
            let mut out = Vec::new();
            let mut decoder = zstd::stream::read::Decoder::new(input)?;
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
        CompressionAlgo::Gzip => {
            let mut out = Vec::new();
            let mut decoder = flate2::read::MultiGzDecoder::new(input);
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
        CompressionAlgo::Bzip2 => {
            let mut out = Vec::new();
            let mut decoder = bzip2::read::MultiBzDecoder::new(input);
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
        CompressionAlgo::Xz => {
            let mut out = Vec::new();
            let mut decoder = lzma_rust2::XzReader::new(input, true);
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
        CompressionAlgo::Lz4Frame => {
            let mut out = Vec::new();
            let mut decoder = lz4_flex::frame::FrameDecoder::new(input);
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
        CompressionAlgo::Lz4Legacy => {
            if input.len() < 4
                || u32::from_le_bytes(input[0..4].try_into().unwrap()) != LZ4_LEGACY_MAGIC
            {
                return Err(CkError::invalid_format(
                    "lz4_legacy",
                    "missing legacy magic 0x184c2102",
                ));
            }
            let mut pos = 4usize;
            let mut out = Vec::new();
            while pos + 4 <= input.len() {
                let block_len =
                    u32::from_le_bytes(input[pos..pos + 4].try_into().unwrap()) as usize;
                pos += 4;
                if block_len == 0 || block_len == LZ4_LEGACY_MAGIC as usize {
                    break;
                }
                if pos + block_len > input.len() {
                    return Err(CkError::invalid_format(
                        "lz4_legacy",
                        format!("truncated block at offset {pos}: need {block_len} bytes"),
                    ));
                }
                let decompressed = lz4_flex::block::decompress(
                    &input[pos..pos + block_len],
                    LZ4_LEGACY_BLOCK_SIZE,
                )
                .map_err(|e| CkError::invalid_format("lz4_legacy", e.to_string()))?;
                out.extend_from_slice(&decompressed);
                pos += block_len;
            }
            Ok(out)
        }
    }
}

fn copy_with_progress<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    total_hint: Option<u64>,
    sink: &dyn ProgressSink,
    label: &str,
) -> CkResult<u64> {
    let mut buf = vec![0u8; IO_BUF_SIZE];
    let mut processed = 0u64;
    let mut last_pct = -1i32;
    loop {
        sink.check_canceled()?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        processed += n as u64;
        if let Some(total) = total_hint.filter(|&t| t > 0) {
            let pct = ((processed as f64 / total as f64) * 100.0).min(100.0) as i32;
            if pct != last_pct {
                last_pct = pct;
                sink.progress(Some(pct as f32), label);
            }
        }
    }
    writer.flush()?;
    Ok(processed)
}

pub fn compress_file(
    algo: CompressionAlgo,
    src: &Path,
    dst: &Path,
    level: u32,
    sink: &dyn ProgressSink,
) -> CkResult<u64> {
    sink.check_canceled()?;
    let mut temp = crate::io_util::temp_file_for(dst)?;
    let total = std::fs::metadata(src)?.len();
    let mut reader = BufReader::with_capacity(IO_BUF_SIZE, File::open(src)?);
    let out_file = temp.as_file_mut();
    let label = format!(
        "Compressing {}",
        src.file_name().unwrap_or_default().to_string_lossy()
    );

    let processed = match algo {
        CompressionAlgo::Brotli => {
            let mut writer = brotli::CompressorWriter::new(
                BufWriter::with_capacity(IO_BUF_SIZE, out_file),
                IO_BUF_SIZE,
                level.min(11),
                if cfg!(target_os = "android") { 22 } else { 24 },
            );
            let n = copy_with_progress(&mut reader, &mut writer, Some(total), sink, &label)?;
            writer.into_inner().flush()?;
            n
        }
        CompressionAlgo::Zstd => {
            let mut encoder = zstd::stream::write::Encoder::new(
                BufWriter::with_capacity(IO_BUF_SIZE, out_file),
                (level as i32).clamp(1, 22),
            )?;
            encoder.multithread(zstd_threads())?;
            let n = copy_with_progress(&mut reader, &mut encoder, Some(total), sink, &label)?;
            encoder.finish()?.flush()?;
            n
        }
        CompressionAlgo::Gzip => {
            let mut encoder = flate2::write::GzEncoder::new(
                BufWriter::with_capacity(IO_BUF_SIZE, out_file),
                flate2::Compression::new(level.min(9)),
            );
            let n = copy_with_progress(&mut reader, &mut encoder, Some(total), sink, &label)?;
            encoder.finish()?.flush()?;
            n
        }
        CompressionAlgo::Bzip2 => {
            let mut encoder = bzip2::write::BzEncoder::new(
                BufWriter::with_capacity(IO_BUF_SIZE, out_file),
                bzip2::Compression::new(level.clamp(1, 9)),
            );
            let n = copy_with_progress(&mut reader, &mut encoder, Some(total), sink, &label)?;
            encoder.finish()?.flush()?;
            n
        }
        CompressionAlgo::Xz => {
            let options = lzma_rust2::XzOptions::with_preset(level.min(9));
            let mut encoder = lzma_rust2::XzWriter::new(
                BufWriter::with_capacity(IO_BUF_SIZE, out_file),
                options,
            )?;
            let n = copy_with_progress(&mut reader, &mut encoder, Some(total), sink, &label)?;
            encoder.finish()?.flush()?;
            n
        }
        CompressionAlgo::Lz4Frame => {
            let mut encoder =
                lz4_flex::frame::FrameEncoder::new(BufWriter::with_capacity(IO_BUF_SIZE, out_file));
            let n = copy_with_progress(&mut reader, &mut encoder, Some(total), sink, &label)?;
            encoder
                .finish()
                .map_err(|e| CkError::InvalidFormat {
                    context: "lz4_frame",
                    detail: e.to_string(),
                })?
                .flush()?;
            n
        }
        CompressionAlgo::Lz4Legacy => {
            let mut writer = BufWriter::with_capacity(IO_BUF_SIZE, out_file);
            writer.write_all(&LZ4_LEGACY_MAGIC.to_le_bytes())?;
            let mut block = vec![0u8; LZ4_LEGACY_BLOCK_SIZE];
            let mut processed = 0u64;
            loop {
                sink.check_canceled()?;
                let mut filled = 0usize;
                while filled < LZ4_LEGACY_BLOCK_SIZE {
                    let n = reader.read(&mut block[filled..])?;
                    if n == 0 {
                        break;
                    }
                    filled += n;
                }
                if filled == 0 {
                    break;
                }
                let comp = compress_lz4_legacy_block(&block[..filled], level);
                writer.write_all(&(comp.len() as u32).to_le_bytes())?;
                writer.write_all(&comp)?;
                processed += filled as u64;
                if total > 0 {
                    sink.progress(
                        Some(((processed as f64 / total as f64) * 100.0) as f32),
                        &label,
                    );
                }
            }
            writer.flush()?;
            processed
        }
    };
    drop(reader);
    sink.check_canceled()?;
    crate::io_util::persist_temp_file(temp, dst)?;
    Ok(processed)
}

pub fn decompress_file(
    algo: CompressionAlgo,
    src: &Path,
    dst: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<u64> {
    sink.check_canceled()?;
    let mut temp = crate::io_util::temp_file_for(dst)?;
    let in_file = File::open(src)?;
    let mut writer = BufWriter::with_capacity(IO_BUF_SIZE, temp.as_file_mut());
    let label = format!(
        "Decompressing {}",
        src.file_name().unwrap_or_default().to_string_lossy()
    );

    let processed = match algo {
        CompressionAlgo::Brotli => {
            let mut reader = brotli::Decompressor::new(
                BufReader::with_capacity(IO_BUF_SIZE, in_file),
                IO_BUF_SIZE,
            );
            copy_with_progress(&mut reader, &mut writer, None, sink, &label)
        }
        CompressionAlgo::Zstd => {
            let mut reader =
                zstd::stream::read::Decoder::new(BufReader::with_capacity(IO_BUF_SIZE, in_file))?;
            copy_with_progress(&mut reader, &mut writer, None, sink, &label)
        }
        CompressionAlgo::Gzip => {
            let mut reader =
                flate2::read::MultiGzDecoder::new(BufReader::with_capacity(IO_BUF_SIZE, in_file));
            copy_with_progress(&mut reader, &mut writer, None, sink, &label)
        }
        CompressionAlgo::Bzip2 => {
            let mut reader =
                bzip2::read::MultiBzDecoder::new(BufReader::with_capacity(IO_BUF_SIZE, in_file));
            copy_with_progress(&mut reader, &mut writer, None, sink, &label)
        }
        CompressionAlgo::Xz => {
            let mut reader =
                lzma_rust2::XzReader::new(BufReader::with_capacity(IO_BUF_SIZE, in_file), true);
            copy_with_progress(&mut reader, &mut writer, None, sink, &label)
        }
        CompressionAlgo::Lz4Frame => {
            let mut reader =
                lz4_flex::frame::FrameDecoder::new(BufReader::with_capacity(IO_BUF_SIZE, in_file));
            copy_with_progress(&mut reader, &mut writer, None, sink, &label)
        }
        CompressionAlgo::Lz4Legacy => {
            let mut raw = Vec::new();
            BufReader::new(in_file).read_to_end(&mut raw)?;
            let out = decompress_bytes(CompressionAlgo::Lz4Legacy, &raw)?;
            writer.write_all(&out)?;
            writer.flush()?;
            Ok(out.len() as u64)
        }
    }?;
    writer.flush()?;
    drop(writer);
    sink.check_canceled()?;
    crate::io_util::persist_temp_file(temp, dst)?;
    Ok(processed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concatenated_streams_and_in_place_transforms() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        let sink = crate::NoopSink::new();
        for algo in [CompressionAlgo::Gzip, CompressionAlgo::Bzip2] {
            std::fs::write(&path, b"first").unwrap();
            assert_eq!(compress_file(algo, &path, &path, 3, &sink).unwrap(), 5);
            let mut bytes = std::fs::read(&path).unwrap();
            bytes.extend(compress_bytes(algo, b"second", 3).unwrap());
            assert_eq!(decompress_bytes(algo, &bytes).unwrap(), b"firstsecond");
            std::fs::write(&path, &bytes).unwrap();
            assert_eq!(decompress_file(algo, &path, &path, &sink).unwrap(), 11);
            assert_eq!(std::fs::read(&path).unwrap(), b"firstsecond");
            bytes.pop();
            std::fs::write(&path, &bytes).unwrap();
            assert!(decompress_file(algo, &path, &path, &sink).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        sink.cancel_token().cancel();
        assert!(matches!(
            compress_file(CompressionAlgo::Gzip, &path, &path, 3, &sink),
            Err(CkError::Canceled)
        ));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn canceled_streams_leave_source_and_destination_untouched() {
        struct CancelOnCopy {
            token: crate::CancelToken,
            checks: std::sync::atomic::AtomicUsize,
        }
        impl ProgressSink for CancelOnCopy {
            fn log(&self, _: crate::LogLevel, _: &str) {}
            fn progress(&self, _: Option<f32>, _: &str) {}
            fn cancel_token(&self) -> &crate::CancelToken {
                &self.token
            }
            fn check_canceled(&self) -> CkResult<()> {
                if self
                    .checks
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                    == 2
                {
                    self.token.cancel();
                }
                self.token.check()
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        let data = vec![7; IO_BUF_SIZE + 1];
        let algo = CompressionAlgo::Gzip;
        for decode in [false, true] {
            let input = if decode {
                compress_bytes(algo, &data, 1).unwrap()
            } else {
                data.clone()
            };
            std::fs::write(&src, &input).unwrap();
            std::fs::write(&dst, b"original").unwrap();
            let sink = CancelOnCopy {
                token: crate::CancelToken::new(),
                checks: 0.into(),
            };
            let result = if decode {
                decompress_file(algo, &src, &dst, &sink)
            } else {
                compress_file(algo, &src, &dst, 1, &sink)
            };
            assert!(matches!(result, Err(CkError::Canceled)));
            assert_eq!(std::fs::read(&src).unwrap(), input);
            assert_eq!(std::fs::read(&dst).unwrap(), b"original");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn roundtrips_all_compression_codecs() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data");
        let sink = crate::NoopSink::new();
        let payload = b"Cervine Kitchen pure Rust compression verification payload ".repeat(128);
        for algo in [
            CompressionAlgo::Brotli,
            CompressionAlgo::Zstd,
            CompressionAlgo::Gzip,
            CompressionAlgo::Bzip2,
            CompressionAlgo::Xz,
            CompressionAlgo::Lz4Frame,
            CompressionAlgo::Lz4Legacy,
        ] {
            let compressed = compress_bytes(algo, &payload, 3).expect("compress");
            let restored = decompress_bytes(algo, &compressed).expect("decompress");
            assert_eq!(restored, payload, "mismatch for {algo:?}");
            std::fs::write(&file, &payload).unwrap();
            compress_file(algo, &file, &file, 3, &sink).unwrap();
            decompress_file(algo, &file, &file, &sink).unwrap();
            assert_eq!(
                std::fs::read(&file).unwrap(),
                payload,
                "file mismatch for {algo:?}"
            );
        }
    }

    #[test]
    fn lz4_legacy_hc_level_9_roundtrips_and_beats_level_1() {
        let mut sample = Vec::with_capacity(256 * 1024);
        for i in 0u32..512 {
            let entry_hdr = format!("070701{:08x}000081a4000000000000000000000001", i);
            sample.extend_from_slice(entry_hdr.as_bytes());
            let path = format!("lib/modules/vendor_dlkm_{:02}.ko\0", i % 32);
            sample.extend_from_slice(path.as_bytes());
            for w in 0u32..96 {
                let val = match w % 6 {
                    0 => 0x7f45_4c46u32,
                    1 => 0xa9bf_7bfdu32,
                    2 => 0x9100_03fdu32,
                    3 => (i.wrapping_mul(13) ^ w.wrapping_mul(29)) & 0x000f_ffff,
                    4 => 0x0000_0000u32,
                    _ => 0xd65f_03c0u32,
                };
                sample.extend_from_slice(&val.to_le_bytes());
            }
        }

        let fast = compress_bytes(CompressionAlgo::Lz4Legacy, &sample, 1).expect("lz4 level 1");
        let hc9 = compress_bytes(CompressionAlgo::Lz4Legacy, &sample, 9).expect("lz4 level 9");

        assert_eq!(
            decompress_bytes(CompressionAlgo::Lz4Legacy, &fast).expect("decompress fast"),
            sample
        );
        assert_eq!(
            decompress_bytes(CompressionAlgo::Lz4Legacy, &hc9).expect("decompress hc9"),
            sample
        );
        assert!(
            hc9.len() < fast.len(),
            "expected lz4_legacy level 9 ({}) to be strictly smaller than level 1 ({})",
            hc9.len(),
            fast.len()
        );

        // Also verify compress_file uses LZ4HC when level >= 3
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let src_path = tmp.path().join("sample.cpio");
        let dst_fast = tmp.path().join("sample_l1.lz4");
        let dst_hc9 = tmp.path().join("sample_l9.lz4");
        std::fs::write(&src_path, &sample).expect("write sample");
        let sink = crate::NoopSink::new();
        compress_file(CompressionAlgo::Lz4Legacy, &src_path, &dst_fast, 1, &sink)
            .expect("compress_file l1");
        compress_file(CompressionAlgo::Lz4Legacy, &src_path, &dst_hc9, 9, &sink)
            .expect("compress_file l9");
        let file_fast = std::fs::read(&dst_fast).expect("read l1");
        let file_hc9 = std::fs::read(&dst_hc9).expect("read l9");
        assert_eq!(file_fast, fast);
        assert_eq!(file_hc9, hc9);
    }

    #[test]
    fn lz4_legacy_hc_multi_chunk_parallel_matches_sequential_file() {
        // Exceed 8 MiB single-block boundary to exercise multi-chunk parallel compression.
        let unit = b"07070100000001000081a4lib/modules/vendor_dlkm.ko\0\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00";
        let total_len = LZ4_LEGACY_BLOCK_SIZE + 65_536;
        let mut payload = Vec::with_capacity(total_len);
        while payload.len() < total_len {
            let take = unit.len().min(total_len - payload.len());
            payload.extend_from_slice(&unit[..take]);
        }

        let mem_hc9 = compress_bytes(CompressionAlgo::Lz4Legacy, &payload, 9).expect("mem hc9");
        let restored = decompress_bytes(CompressionAlgo::Lz4Legacy, &mem_hc9).expect("decompress");
        assert_eq!(restored, payload);

        let tmp = tempfile::TempDir::new().expect("tempdir");
        let src_path = tmp.path().join("multi.cpio");
        let dst_path = tmp.path().join("multi.lz4");
        std::fs::write(&src_path, &payload).expect("write");
        let sink = crate::NoopSink::new();
        compress_file(CompressionAlgo::Lz4Legacy, &src_path, &dst_path, 9, &sink)
            .expect("compress_file");
        assert_eq!(std::fs::read(&dst_path).expect("read"), mem_hc9);
    }

    #[test]
    fn xz_decodes_arm_and_armthumb_bcj_filtered_streams() {
        let expected = b"\x00\x00\x00\x94\x04\x00\x00\x94".repeat(8);
        // Valid XZ stream using FilterType::BcjARM (0x07) + LZMA2
        let arm_bcj_xz: &[u8] = &[
            253, 55, 122, 88, 90, 0, 0, 4, 230, 214, 180, 70, 2, 1, 7, 0, 33, 1, 16, 0, 37, 83,
            251, 207, 224, 0, 63, 0, 12, 93, 0, 0, 104, 35, 95, 252, 133, 35, 127, 18, 245, 0, 0,
            0, 194, 192, 11, 185, 248, 156, 216, 149, 0, 1, 40, 64, 17, 90, 7, 11, 31, 182, 243,
            125, 1, 0, 0, 0, 0, 4, 89, 90,
        ];
        // Valid XZ stream using FilterType::BcjARMThumb (0x08) + LZMA2
        let thumb_bcj_xz: &[u8] = &[
            253, 55, 122, 88, 90, 0, 0, 4, 230, 214, 180, 70, 2, 1, 8, 0, 33, 1, 16, 0, 240, 225,
            173, 62, 224, 0, 63, 0, 12, 93, 0, 0, 104, 35, 95, 252, 133, 35, 127, 18, 245, 0, 0, 0,
            194, 192, 11, 185, 248, 156, 216, 149, 0, 1, 40, 64, 17, 90, 7, 11, 31, 182, 243, 125,
            1, 0, 0, 0, 0, 4, 89, 90,
        ];
        assert_eq!(
            decompress_bytes(CompressionAlgo::Xz, arm_bcj_xz).expect("arm bcj xz"),
            expected
        );
        assert_eq!(
            decompress_bytes(CompressionAlgo::Xz, thumb_bcj_xz).expect("armthumb bcj xz"),
            expected
        );
    }
}
