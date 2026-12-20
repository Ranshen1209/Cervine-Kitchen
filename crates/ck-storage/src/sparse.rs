//! Android sparse v1 codec. Sparse offsets refer to the expanded address space.
use crate::{add, mul, output, overflow, report, BUFFER};
use byteorder::{LittleEndian as Le, ReadBytesExt, WriteBytesExt};
use ck_common::{CkError, CkResult, NoopSink, ProgressSink};
use crc32fast::Hasher;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const SPARSE_HEADER_MAGIC: u32 = 0xed26ff3a;
const HEADER: u16 = 28;
const CHUNK: u16 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SparseHeader {
    pub magic: u32,
    pub major_version: u16,
    pub minor_version: u16,
    pub file_header_size: u16,
    pub chunk_header_size: u16,
    pub block_size: u32,
    pub total_blocks: u32,
    pub total_chunks: u32,
    pub image_checksum: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u16)]
pub enum SparseChunkType {
    Raw = 0xcac1,
    Fill = 0xcac2,
    DontCare = 0xcac3,
    Crc32 = 0xcac4,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SparseInfo {
    pub header: SparseHeader,
    pub raw_size: u64,
    pub sparse_size: u64,
    pub raw_chunks: u32,
    pub fill_chunks: u32,
    pub dont_care_chunks: u32,
    pub crc32_chunks: u32,
}

fn invalid(detail: &str) -> CkError {
    CkError::invalid_format("sparse", detail)
}

impl SparseInfo {
    fn new(header: SparseHeader, sparse_size: u64) -> CkResult<Self> {
        let raw_size = mul(header.total_blocks.into(), header.block_size.into())?;
        if raw_size > i64::MAX as u64 {
            return Err(overflow());
        }
        Ok(Self {
            header,
            raw_size,
            sparse_size,
            raw_chunks: 0,
            fill_chunks: 0,
            dont_care_chunks: 0,
            crc32_chunks: 0,
        })
    }
    fn count(&mut self, kind: SparseChunkType) -> CkResult<()> {
        let field = match kind {
            SparseChunkType::Raw => &mut self.raw_chunks,
            SparseChunkType::Fill => &mut self.fill_chunks,
            SparseChunkType::DontCare => &mut self.dont_care_chunks,
            SparseChunkType::Crc32 => &mut self.crc32_chunks,
        };
        *field = field.checked_add(1).ok_or_else(overflow)?;
        Ok(())
    }
}

fn has_magic(f: &mut File) -> CkResult<bool> {
    if f.metadata()?.len() < 4 {
        return Ok(false);
    }
    let magic = f.read_u32::<Le>()?;
    f.rewind()?;
    Ok(magic == SPARSE_HEADER_MAGIC)
}

pub fn is_sparse_file(path: &Path) -> CkResult<bool> {
    has_magic(&mut File::open(path)?)
}

#[derive(Clone, Copy)]
enum Data {
    Raw(u64),
    Fill([u8; 4]),
    Hole,
    Crc(u32),
}
#[derive(Clone, Copy)]
struct Segment {
    start: u64,
    end: u64,
    data: Data,
}

fn scan(
    input: &mut BufReader<File>,
    sink: &dyn ProgressSink,
    mut visit: impl FnMut(&mut BufReader<File>, Segment, u64) -> CkResult<()>,
) -> CkResult<SparseInfo> {
    sink.check_canceled()?;
    let size = input.get_ref().metadata()?.len();
    let h = SparseHeader {
        magic: input.read_u32::<Le>()?,
        major_version: input.read_u16::<Le>()?,
        minor_version: input.read_u16::<Le>()?,
        file_header_size: input.read_u16::<Le>()?,
        chunk_header_size: input.read_u16::<Le>()?,
        block_size: input.read_u32::<Le>()?,
        total_blocks: input.read_u32::<Le>()?,
        total_chunks: input.read_u32::<Le>()?,
        image_checksum: input.read_u32::<Le>()?,
    };
    if h.magic != SPARSE_HEADER_MAGIC
        || h.major_version != 1
        || h.file_header_size < HEADER
        || h.chunk_header_size < CHUNK
        || h.block_size == 0
        || h.block_size % 4 != 0
    {
        return Err(invalid("invalid magic, version, header or block size"));
    }
    let mut pos = u64::from(h.file_header_size);
    if add(pos, mul(h.total_chunks.into(), h.chunk_header_size.into())?)? > size {
        return Err(invalid("truncated headers"));
    }
    input.seek_relative(i64::from(h.file_header_size - HEADER))?;
    let mut info = SparseInfo::new(h, size)?;
    let mut start = 0;
    for _ in 0..h.total_chunks {
        sink.check_canceled()?;
        let kind = match input.read_u16::<Le>()? {
            0xcac1 => SparseChunkType::Raw,
            0xcac2 => SparseChunkType::Fill,
            0xcac3 => SparseChunkType::DontCare,
            0xcac4 => SparseChunkType::Crc32,
            _ => return Err(invalid("unknown chunk type")),
        };
        let _reserved = input.read_u16::<Le>()?;
        let blocks = input.read_u32::<Le>()?;
        let bytes = input.read_u32::<Le>()?;
        input.seek_relative(i64::from(h.chunk_header_size - CHUNK))?;
        let body = add(pos, h.chunk_header_size.into())?;
        pos = add(pos, bytes.into())?;
        let len = mul(blocks.into(), h.block_size.into())?;
        let end = add(start, len)?;
        let expected = match kind {
            SparseChunkType::Raw => len,
            SparseChunkType::Fill | SparseChunkType::Crc32 => 4,
            SparseChunkType::DontCare => 0,
        };
        if end > info.raw_size
            || pos > size
            || add(body, expected)? != pos
            || (kind == SparseChunkType::Crc32 && blocks != 0)
        {
            return Err(invalid("chunk size out of bounds"));
        }
        let data = match kind {
            SparseChunkType::Raw => Data::Raw(body),
            SparseChunkType::Fill => Data::Fill(input.read_u32::<Le>()?.to_le_bytes()),
            SparseChunkType::DontCare => Data::Hole,
            SparseChunkType::Crc32 => Data::Crc(input.read_u32::<Le>()?),
        };
        info.count(kind)?;
        visit(input, Segment { start, end, data }, info.raw_size)?;
        if matches!(data, Data::Raw(_)) && input.stream_position()? != pos {
            input.seek(SeekFrom::Start(pos))?;
        }
        start = end;
    }
    if start != info.raw_size || pos != size {
        return Err(invalid("inconsistent block count or trailing data"));
    }
    Ok(info)
}

// CRC chunks may first appear at the end of a sparse file. Keep indexing
// lazy for images without checksums and verify only those that declare one.
fn scan_index(
    input: &mut BufReader<File>,
    sink: &dyn ProgressSink,
    mut visit: impl FnMut(Segment) -> CkResult<()>,
) -> CkResult<SparseInfo> {
    let info = scan(input, sink, |_, seg, _| visit(seg))?;
    if info.header.image_checksum != 0 || info.crc32_chunks != 0 {
        input.rewind()?;
        expand(input, sink, &mut vec![0; BUFFER], None, |_, _| Ok(()))?;
    }
    Ok(info)
}

/// Inspect structure and sizes, verifying any declared CRC32 checksums.
pub fn inspect_sparse(path: &Path) -> CkResult<SparseInfo> {
    scan_index(
        &mut BufReader::new(File::open(path)?),
        &NoopSink::new(),
        |_| Ok(()),
    )
}

fn fill(buf: &mut [u8], mut word: [u8; 4], offset: u64) {
    word.rotate_left((offset % 4) as usize);
    if word == [word[0]; 4] {
        buf.fill(word[0]);
        return;
    }
    let mut n = buf.len().min(4);
    buf[..n].copy_from_slice(&word[..n]);
    while n < buf.len() {
        let count = n.min(buf.len() - n);
        buf.copy_within(..count, n);
        n += count;
    }
}

// A sparse super needs only a chunk map, never a temporary expanded image.
pub(crate) struct Image {
    input: BufReader<File>,
    pub(crate) len: u64,
    index: Option<Vec<Segment>>,
}

impl Image {
    pub(crate) fn open(path: &Path, sink: &dyn ProgressSink) -> CkResult<Self> {
        sink.check_canceled()?;
        Self::from_file(File::open(path)?, sink)
    }
    pub(crate) fn from_file(mut file: File, sink: &dyn ProgressSink) -> CkResult<Self> {
        sink.check_canceled()?;
        file.rewind()?;
        let sparse = has_magic(&mut file)?;
        let mut input = BufReader::new(file);
        if !sparse {
            let len = input.get_ref().metadata()?.len();
            return Ok(Self {
                input,
                len,
                index: None,
            });
        }
        let mut index = Vec::new();
        let info = scan_index(&mut input, sink, |seg| {
            if seg.start < seg.end {
                index.try_reserve(1).map_err(|_| overflow())?;
                index.push(seg);
            }
            Ok(())
        })?;
        Ok(Self {
            input,
            len: info.raw_size,
            index: Some(index),
        })
    }
    pub(crate) fn sparse(&self) -> bool {
        self.index.is_some()
    }
    pub(crate) fn read_at(&mut self, mut pos: u64, mut buf: &mut [u8]) -> CkResult<()> {
        if add(pos, buf.len() as u64)? > self.len {
            return Err(invalid("read beyond image"));
        }
        let mut i = self
            .index
            .as_ref()
            .map_or(0, |v| v.partition_point(|s| s.end <= pos));
        while !buf.is_empty() {
            let seg = match &self.index {
                Some(index) => *index.get(i).ok_or_else(|| invalid("missing segment"))?,
                None => Segment {
                    start: 0,
                    end: self.len,
                    data: Data::Raw(0),
                },
            };
            let n = seg
                .end
                .checked_sub(pos)
                .ok_or_else(overflow)?
                .min(buf.len() as u64) as usize;
            let (part, rest) = buf.split_at_mut(n);
            let off = pos.checked_sub(seg.start).ok_or_else(overflow)?;
            match seg.data {
                Data::Raw(base) => {
                    let target = add(base, off)?;
                    if self.input.stream_position()? != target {
                        self.input.seek(SeekFrom::Start(target))?;
                    }
                    self.input.read_exact(part)?;
                }
                Data::Hole => part.fill(0),
                Data::Fill(word) => fill(part, word, off),
                Data::Crc(_) => return Err(invalid("CRC in data index")),
            }
            buf = rest;
            pos = add(pos, n as u64)?;
            i = i.checked_add(1).ok_or_else(overflow)?;
        }
        Ok(())
    }
}

// Combine powers of two so multi-gigabyte holes and fills take logarithmic time.
fn crc_repeat(crc: &mut Hasher, word: &[u8], mut count: u64) {
    let mut run = Hasher::new();
    run.update(word);
    while count > 0 {
        if count & 1 != 0 {
            crc.combine(&run);
        }
        count >>= 1;
        if count > 0 {
            run.combine(&run.clone());
        }
    }
}

// Decode and verify one independent sparse stream. Indexers omit the destination.
fn expand(
    input: &mut BufReader<File>,
    sink: &dyn ProgressSink,
    buf: &mut [u8],
    mut output: Option<&mut File>,
    progress: impl Fn(u64, u64) -> CkResult<()>,
) -> CkResult<SparseInfo> {
    let mut crc = Hasher::new();
    let info = scan(input, sink, |file, seg, total| {
        let mut remain = seg.end - seg.start;
        match seg.data {
            Data::Crc(value) => {
                if crc.clone().finalize() != value {
                    return Err(CkError::Integrity("sparse chunk CRC32".into()));
                }
            }
            Data::Hole => {
                crc_repeat(&mut crc, &[0], remain);
                progress(seg.end, total)?;
            }
            Data::Fill(word) if output.is_none() => crc_repeat(&mut crc, &word, remain / 4),
            Data::Raw(_) | Data::Fill(_) => {
                if let Some(out) = &mut output {
                    out.seek(SeekFrom::Start(seg.start))?;
                }
                if let Data::Fill(word) = seg.data {
                    fill(&mut buf[..remain.min(BUFFER as u64) as usize], word, 0);
                }
                while remain > 0 {
                    sink.check_canceled()?;
                    let n = remain.min(BUFFER as u64) as usize;
                    if matches!(seg.data, Data::Raw(_)) {
                        file.read_exact(&mut buf[..n])?;
                    }
                    crc.update(&buf[..n]);
                    if let Some(out) = &mut output {
                        out.write_all(&buf[..n])?;
                    }
                    remain -= n as u64;
                    progress(seg.end - remain, total)?;
                }
            }
        }
        Ok(())
    })?;
    if info.header.image_checksum != 0 && crc.finalize() != info.header.image_checksum {
        return Err(CkError::Integrity("sparse image CRC32".into()));
    }
    Ok(info)
}

fn decode(paths: &[PathBuf], dst: &Path, sink: &dyn ProgressSink) -> CkResult<u64> {
    if paths.is_empty() {
        return Err(CkError::InvalidArgument("no sparse segments".into()));
    }
    sink.check_canceled()?;
    output(dst, |out| {
        let mut buf = vec![0; BUFFER];
        let mut size = 0;
        let mut block_size = None;
        for (index, path) in paths.iter().enumerate() {
            let mut input = BufReader::new(File::open(path)?);
            let progress = |done: u64, total: u64| {
                let frac = if total == 0 {
                    1.0
                } else {
                    done as f64 / total as f64
                };
                sink.progress(
                    Some(((index as f64 + frac) * 100.0 / paths.len() as f64) as f32),
                    "simg2img",
                );
                sink.check_canceled()
            };
            let info = expand(&mut input, sink, &mut buf, Some(out), progress)?;
            if block_size
                .replace(info.header.block_size)
                .is_some_and(|bs| bs != info.header.block_size)
            {
                return Err(invalid("incompatible segment block sizes"));
            }
            size = size.max(info.raw_size);
        }
        out.set_len(size)?;
        report(sink, size, size, "simg2img")?;
        Ok(size)
    })
}

pub fn simg2img(src: &Path, dst: &Path, sink: &dyn ProgressSink) -> CkResult<u64> {
    decode(&[src.to_owned()], dst, sink)
}

/// Overlay sparse segments from offset zero. Later writes win, holes never
/// overwrite previous segments. Numeric filename suffixes are ordered naturally.
pub fn merge_sparse_images(
    inputs: &[PathBuf],
    dst: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<u64> {
    merge_sparse_images_with_sort(inputs, dst, true, sink)
}

pub fn merge_sparse_images_with_sort(
    inputs: &[PathBuf],
    dst: &Path,
    sort: bool,
    sink: &dyn ProgressSink,
) -> CkResult<u64> {
    let mut paths = inputs.to_vec();
    if sort {
        paths.sort_by_cached_key(|p| {
            let s = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            let prefix = s.trim_end_matches(|c: char| c.is_ascii_digit());
            let num = s[prefix.len()..].trim_start_matches('0');
            (prefix.to_string(), num.len(), num.to_string())
        });
    }
    decode(&paths, dst, sink)
}

/// Shared block encoder. Each input window is emitted immediately, including
/// its final run, so memory use is independent of the configured chunk limit.
pub(crate) struct Encoder<'a> {
    out: BufWriter<&'a mut File>,
    info: SparseInfo,
    limit: u32,
    blocks: u32,
}

impl<'a> Encoder<'a> {
    pub(crate) fn new(out: &'a mut File, size: u64, bs: u32, max: usize) -> CkResult<Self> {
        if bs == 0
            || bs % 4 != 0
            || size % u64::from(bs) != 0
            || max < bs as usize
            || bs > u32::MAX - u32::from(CHUNK)
        {
            return Err(CkError::InvalidArgument(
                "invalid sparse block size, input alignment or chunk limit".into(),
            ));
        }
        let limit = (max.min((u32::MAX - u32::from(CHUNK)) as usize) / bs as usize) as u32;
        let header = SparseHeader {
            magic: SPARSE_HEADER_MAGIC,
            major_version: 1,
            minor_version: 0,
            file_header_size: HEADER,
            chunk_header_size: CHUNK,
            block_size: bs,
            total_blocks: u32::try_from(size / u64::from(bs)).map_err(|_| overflow())?,
            total_chunks: 0,
            image_checksum: 0,
        };
        let mut out = BufWriter::with_capacity(BUFFER, out);
        out.write_all(&[0; HEADER as usize])?;
        Ok(Self {
            out,
            info: SparseInfo::new(header, HEADER.into())?,
            limit,
            blocks: 0,
        })
    }

    fn chunk(&mut self, kind: SparseChunkType, count: u32, data: &[u8]) -> CkResult<()> {
        let size = u32::try_from(add(CHUNK.into(), data.len() as u64)?).map_err(|_| overflow())?;
        self.blocks = self.blocks.checked_add(count).ok_or_else(overflow)?;
        if self.blocks > self.info.header.total_blocks {
            return Err(invalid("too many input blocks"));
        }
        self.out.write_u16::<Le>(kind as u16)?;
        self.out.write_u16::<Le>(0)?;
        self.out.write_u32::<Le>(count)?;
        self.out.write_u32::<Le>(size)?;
        self.out.write_all(data)?;
        self.info.count(kind)?;
        self.info.header.total_chunks = self
            .info
            .header
            .total_chunks
            .checked_add(1)
            .ok_or_else(overflow)?;
        self.info.sparse_size = add(self.info.sparse_size, size.into())?;
        Ok(())
    }

    pub(crate) fn skip(&mut self, bytes: u64) -> CkResult<()> {
        let bs = u64::from(self.info.header.block_size);
        if bytes % bs != 0 {
            return Err(invalid("unaligned gap"));
        }
        let mut remain = bytes / bs;
        while remain > 0 {
            let n = remain.min(self.limit.into()) as u32;
            self.chunk(SparseChunkType::DontCare, n, &[])?;
            remain -= u64::from(n);
        }
        Ok(())
    }

    pub(crate) fn push(&mut self, mut buf: &[u8]) -> CkResult<()> {
        let bs = self.info.header.block_size as usize;
        if buf.len() % bs != 0 {
            return Err(invalid("unaligned data"));
        }
        while !buf.is_empty() {
            let word = uniform(&buf[..bs]);
            let count = buf
                .chunks_exact(bs)
                .take(self.limit as usize)
                .take_while(|block| uniform(block) == word)
                .count();
            let (run, rest) = buf.split_at(count.checked_mul(bs).ok_or_else(overflow)?);
            let count = u32::try_from(count).map_err(|_| overflow())?;
            match word {
                None => self.chunk(SparseChunkType::Raw, count, run)?,
                Some([0, 0, 0, 0]) => self.chunk(SparseChunkType::DontCare, count, &[])?,
                Some(bytes) => self.chunk(SparseChunkType::Fill, count, &bytes)?,
            }
            buf = rest;
        }
        Ok(())
    }

    pub(crate) fn finish(mut self) -> CkResult<SparseInfo> {
        let h = self.info.header;
        if self.blocks != h.total_blocks {
            return Err(invalid("missing input blocks"));
        }
        self.out.rewind()?;
        self.out.write_u32::<Le>(h.magic)?;
        for v in [
            h.major_version,
            h.minor_version,
            h.file_header_size,
            h.chunk_header_size,
        ] {
            self.out.write_u16::<Le>(v)?;
        }
        for v in [
            h.block_size,
            h.total_blocks,
            h.total_chunks,
            h.image_checksum,
        ] {
            self.out.write_u32::<Le>(v)?;
        }
        self.out.flush()?;
        Ok(self.info)
    }
}

fn uniform(block: &[u8]) -> Option<[u8; 4]> {
    if block[4..] == block[..block.len() - 4] {
        block[..4].try_into().ok()
    } else {
        None
    }
}

/// The source must contain a whole number of blocks. The limit applies to
/// expanded bytes per chunk, rounded down to a whole number of blocks.
pub fn img2simg(
    src: &Path,
    dst: &Path,
    block_size: u32,
    max_chunk_bytes: usize,
    sink: &dyn ProgressSink,
) -> CkResult<SparseInfo> {
    sink.check_canceled()?;
    let mut input = File::open(src)?;
    let size = input.metadata()?.len();
    output(dst, |out| {
        let mut encoder = Encoder::new(out, size, block_size, max_chunk_bytes)?;
        let bs = block_size as usize;
        if bs > 16 * BUFFER {
            return Err(CkError::InvalidArgument("block size exceeds 16 MiB".into()));
        }
        let mut buf = vec![0; (BUFFER / bs).max(1) * bs];
        let mut pos = 0;
        while pos < size {
            sink.check_canceled()?;
            let n = (size - pos).min(buf.len() as u64) as usize;
            input.read_exact(&mut buf[..n])?;
            encoder.push(&buf[..n])?;
            pos = add(pos, n as u64)?;
            report(sink, pos, size, "img2simg")?;
        }
        if size == 0 {
            report(sink, 0, 0, "img2simg")?;
        }
        encoder.finish()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_reads_cross_unaligned_fill_raw_and_holes() -> CkResult<()> {
        let tmp = tempfile::tempdir()?;
        let raw = tmp.path().join("source");
        let sparse = tmp.path().join("indexed");
        let bytes = [[1, 2, 3, 4].repeat(4), (0..16).collect(), vec![0; 16]].concat();
        std::fs::write(&raw, &bytes)?;
        let sink = NoopSink::new();
        img2simg(&raw, &sparse, 16, 48, &sink)?;
        let mut image = Image::open(&sparse, &sink)?;
        for start in (0..bytes.len()).rev() {
            let mut data = vec![0; bytes.len() - start];
            image.read_at(start as u64, &mut data)?;
            assert_eq!(data, bytes[start..]);
        }
        assert!(image.read_at(u64::MAX, &mut [0]).is_err());
        assert!(image.read_at(image.len, &mut [0]).is_err());
        Ok(())
    }

    #[test]
    fn hole_checksum_matches_literal_zeros() {
        let mut crc = Hasher::new();
        crc.update(b"prefix");
        let mut reference = crc.clone();
        for len in [0, 1, 4, 511, 4096, 65535, 1_048_577] {
            crc_repeat(&mut crc, &[0], len);
            reference.update(&vec![0; len as usize]);
            assert_eq!(crc.clone().finalize(), reference.clone().finalize());
        }
    }
}
