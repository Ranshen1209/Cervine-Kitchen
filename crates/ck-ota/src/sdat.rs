//! Android block OTA transfer lists, versions 1 through 4.
mod image;
#[cfg(test)]
mod tests;

use crate::{check_name, publish, staging_file, RangeSet};
use ck_common::{CkError, CkResult, ProgressSink};
use serde::Serialize;
use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    str::SplitWhitespace,
};

const BLOCK: u64 = 4096;
const BUFFER: usize = 128 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum TransferCommand {
    New(RangeSet),
    Zero(RangeSet),
    Erase(RangeSet),
    Stash { id: String, ranges: RangeSet },
    Free(String),
    Move(Transfer),
    Bsdiff(Patch),
    Imgdiff(Patch),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Transfer {
    pub target: RangeSet,
    pub source_blocks: u64,
    pub source: RangeSet,
    pub source_locations: Option<RangeSet>,
    pub stashes: Vec<(String, RangeSet)>,
    pub source_hash: Option<String>,
    pub target_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Patch {
    pub offset: u64,
    pub length: u64,
    pub transfer: Transfer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TransferList {
    pub version: u32,
    /// Blocks written, excluding erase. This is not the highest target address.
    pub total_blocks: u64,
    pub stash_entries: u64,
    pub max_stash_blocks: u64,
    pub commands: Vec<TransferCommand>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SdatOutput {
    pub transfer_list: PathBuf,
    /// Points to .new.dat.br for Brotli output.
    pub new_dat: PathBuf,
    pub patch_dat: PathBuf,
    pub version: u32,
    pub total_blocks: u64,
}

fn invalid(detail: impl Into<String>) -> CkError {
    CkError::invalid_format("block OTA", detail)
}

fn version_ok(version: u32) -> CkResult<()> {
    if !(1..=4).contains(&version) {
        return Err(CkError::Unsupported(format!(
            "transfer list version {version}"
        )));
    }
    Ok(())
}

fn word<'a>(it: &mut impl Iterator<Item = &'a str>) -> CkResult<&'a str> {
    it.next()
        .ok_or_else(|| invalid("missing transfer list field"))
}

fn number<'a>(it: &mut impl Iterator<Item = &'a str>) -> CkResult<u64> {
    word(it)?
        .parse()
        .map_err(|_| invalid("invalid unsigned integer"))
}

fn ranges(s: &str) -> CkResult<RangeSet> {
    let set = RangeSet::parse(s, true)?;
    if set.is_empty() {
        return Err(invalid("empty command ranges"));
    }
    Ok(set)
}

fn transfer(version: u32, parts: &mut SplitWhitespace<'_>, patch: bool) -> CkResult<Transfer> {
    let mut source_hash = None;
    let mut target_hash = None;
    if version >= 3 {
        if patch {
            source_hash = Some(word(parts)?.to_owned());
        }
        target_hash = Some(word(parts)?.to_owned());
    }
    let (source, target, source_blocks) = if version == 1 {
        let src = ranges(word(parts)?)?;
        let count = src.total_blocks();
        (src, ranges(word(parts)?)?, count)
    } else {
        let target = ranges(word(parts)?)?;
        let count = number(parts)?;
        let s = word(parts)?;
        let src = if s == "-" {
            RangeSet::new()
        } else {
            ranges(s)?
        };
        (src, target, count)
    };
    let mut source_locations = None;
    let mut stashes = vec![];
    if version >= 2 && parts.clone().next().is_some() {
        let mut locations = Vec::new();
        if !source.is_empty() {
            let map = ranges(word(parts)?)?;
            if map.total_blocks() != source.total_blocks() {
                return Err(invalid("inconsistent source locations"));
            }
            locations.extend(map.iter());
            source_locations = Some(map);
        }
        for token in parts.by_ref() {
            let (id, s) = token
                .split_once(':')
                .filter(|(id, _)| !id.is_empty())
                .ok_or_else(|| invalid("invalid stash reference"))?;
            let map = ranges(s)?;
            locations.extend(map.iter());
            stashes.push((id.to_owned(), map));
        }
        locations.sort_unstable();
        let mut pos = 0;
        for (a, b) in locations {
            if a != pos {
                return Err(invalid("source locations overlap or have gaps"));
            }
            pos = b;
        }
        if pos != source_blocks {
            return Err(invalid("incomplete source locations"));
        }
    } else if source_blocks != source.total_blocks() {
        return Err(invalid("inconsistent source block count"));
    }
    if source_blocks == 0 || (!patch && source_blocks != target.total_blocks()) {
        return Err(invalid("invalid transfer size"));
    }
    Ok(Transfer {
        target,
        source_blocks,
        source,
        source_locations,
        stashes,
        source_hash,
        target_hash,
    })
}

pub fn parse_transfer_list(text: &str) -> CkResult<TransferList> {
    let mut lines = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'));
    let version = u32::try_from(number(&mut lines)?).map_err(|_| invalid("version overflow"))?;
    version_ok(version)?;
    let total_blocks = number(&mut lines)?;
    let (stash_entries, max_stash_blocks) = if version >= 2 {
        (number(&mut lines)?, number(&mut lines)?)
    } else {
        (0, 0)
    };
    let mut commands = Vec::new();
    for line in lines {
        let mut args = line.split_whitespace();
        let cmd = word(&mut args)?;
        let command = match cmd {
            "new" => TransferCommand::New(ranges(word(&mut args)?)?),
            "zero" => TransferCommand::Zero(ranges(word(&mut args)?)?),
            "erase" => TransferCommand::Erase(ranges(word(&mut args)?)?),
            "stash" if version >= 2 => TransferCommand::Stash {
                id: word(&mut args)?.into(),
                ranges: ranges(word(&mut args)?)?,
            },
            "free" if version >= 2 => TransferCommand::Free(word(&mut args)?.into()),
            "move" => TransferCommand::Move(transfer(version, &mut args, false)?),
            "bsdiff" | "imgdiff" => {
                let offset = number(&mut args)?;
                let length = number(&mut args)?;
                offset
                    .checked_add(length)
                    .ok_or_else(|| invalid("patch end overflow"))?;
                let patch = Patch {
                    offset,
                    length,
                    transfer: transfer(version, &mut args, true)?,
                };
                if cmd == "bsdiff" {
                    TransferCommand::Bsdiff(patch)
                } else {
                    TransferCommand::Imgdiff(patch)
                }
            }
            _ => return Err(invalid(format!("unknown v{version} command {cmd}"))),
        };
        if args.next().is_some() {
            return Err(invalid("unexpected command arguments"));
        }
        commands.push(command);
    }
    Ok(TransferList {
        version,
        total_blocks,
        stash_entries,
        max_stash_blocks,
        commands,
    })
}

struct DatReader {
    current: File,
    next: Option<(PathBuf, u64)>,
}

fn numbered(base: &Path, index: u64) -> PathBuf {
    let mut name = base.as_os_str().to_owned();
    name.push(format!(".{index}"));
    name.into()
}

impl DatReader {
    fn open(path: &Path) -> CkResult<Self> {
        let first = path.extension().is_some_and(|ext| ext == "0");
        if !first && path.try_exists()? {
            return Ok(Self {
                current: File::open(path)?,
                next: None,
            });
        }
        let base = if first {
            path.with_extension("")
        } else {
            path.to_owned()
        };
        Ok(Self {
            current: File::open(numbered(&base, 0))?,
            next: Some((base, 1)),
        })
    }
}

impl Read for DatReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let n = self.current.read(buf)?;
            if n != 0 || buf.is_empty() {
                return Ok(n);
            }
            let Some((base, index)) = self.next.take() else {
                return Ok(0);
            };
            match File::open(numbered(&base, index)) {
                Ok(f) => self.current = f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
                Err(e) => return Err(e),
            }
            self.next = Some((
                base,
                index.checked_add(1).ok_or(io::ErrorKind::InvalidData)?,
            ));
        }
    }
}

fn byte_offset(block: u64) -> CkResult<u64> {
    block
        .checked_mul(BLOCK)
        .filter(|&n| n <= i64::MAX as u64)
        .ok_or_else(|| invalid("block address overflow"))
}

fn reconstruct<R: Read>(
    list_path: &Path,
    mut input: R,
    finish: impl FnOnce(R) -> CkResult<()>,
    output: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<u32> {
    use TransferCommand::*;
    sink.check_canceled()?;
    let list = parse_transfer_list(&fs::read_to_string(list_path)?)?;
    let mut end = 0;
    let mut new_bytes = 0u64;
    let mut written = Vec::new();
    let mut written_blocks = 0u64;
    for cmd in &list.commands {
        let ranges = match cmd {
            New(r) | Zero(r) | Erase(r) => r,
            _ => {
                return Err(CkError::Unsupported(
                    "incremental transfer requires an old image and patch data".into(),
                ))
            }
        };
        end = end.max(ranges.iter().next_back().map_or(0, |r| r.1));
        if matches!(cmd, New(_) | Zero(_)) {
            written_blocks = written_blocks
                .checked_add(ranges.total_blocks())
                .ok_or_else(|| invalid("written block count overflow"))?;
        }
        if matches!(cmd, New(_)) {
            new_bytes = new_bytes
                .checked_add(byte_offset(ranges.total_blocks())?)
                .ok_or_else(|| invalid("data size overflow"))?;
            written.extend(ranges.iter());
        }
    }
    if written_blocks != list.total_blocks {
        return Err(invalid(format!(
            "total_blocks mismatch: declared {}, new and zero commands write {written_blocks}",
            list.total_blocks
        )));
    }
    let size = byte_offset(end)?;
    let mut tmp = staging_file(output)?;
    tmp.as_file().set_len(size)?;
    let mut buf = vec![0; BUFFER];
    let mut done = 0;
    // Clear only blocks which may have been written in the fresh file.
    let all_new = RangeSet::from_ranges(written)?;
    for cmd in &list.commands {
        sink.check_canceled()?;
        let new_ranges;
        let (ranges, clear) = match cmd {
            New(r) => (r, false),
            Zero(r) | Erase(r) => {
                new_ranges = all_new.intersect(r);
                if new_ranges.is_empty() {
                    continue;
                }
                buf.fill(0);
                (&new_ranges, true)
            }
            _ => return Err(invalid("incremental transfer")),
        };
        for (a, b) in ranges {
            tmp.seek(SeekFrom::Start(byte_offset(a)?))?;
            let mut remaining = byte_offset(b - a)?;
            while remaining > 0 {
                sink.check_canceled()?;
                let n = remaining.min(BUFFER as u64) as usize;
                if !clear {
                    input.read_exact(&mut buf[..n])?;
                    done += n as u64;
                    sink.progress(Some(99.0 * done as f32 / new_bytes as f32), "sdat2img");
                }
                tmp.write_all(&buf[..n])?;
                remaining -= n as u64;
            }
        }
    }
    if input.read(&mut [0])? != 0 {
        return Err(invalid("trailing new.dat data"));
    }
    finish(input)?;
    sink.check_canceled()?;
    publish(tmp, output)?;
    sink.progress(Some(100.0), "sdat2img");
    Ok(list.version)
}

pub fn sdat2img(
    transfer_list_path: &Path,
    new_dat_path: &Path,
    out_img_path: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<u32> {
    sink.check_canceled()?;
    reconstruct(
        transfer_list_path,
        DatReader::open(new_dat_path)?,
        |_| Ok(()),
        out_img_path,
        sink,
    )
}

pub fn sdat_br_to_img(
    transfer_list_path: &Path,
    new_dat_br_path: &Path,
    out_img_path: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<u32> {
    sink.check_canceled()?;
    let decoder = brotli::Decompressor::new(DatReader::open(new_dat_br_path)?, BUFFER);
    reconstruct(
        transfer_list_path,
        decoder,
        |mut decoder| {
            // brotli-decompressor 4.0.3 reports buffered trailing bytes only on
            // the read AFTER its first EOF. Also check unread input (including parts).
            if decoder.read(&mut [0])? != 0 || decoder.into_inner().read(&mut [0])? != 0 {
                return Err(invalid("trailing Brotli data"));
            }
            Ok(())
        },
        out_img_path,
        sink,
    )
}

fn command_lines(
    out: &mut impl Write,
    cmd: &str,
    set: &RangeSet,
    sink: &dyn ProgressSink,
) -> CkResult<()> {
    // Bound recovery's write buffers by block count. Erase only needs a line limit.
    let by_block = matches!(cmd, "new" | "zero");
    let mut batch = RangeSet::new();
    let mut capacity = 1024;
    for (mut a, b) in set {
        while a < b {
            let take = if by_block {
                (b - a).min(capacity)
            } else {
                b - a
            };
            batch.append(a, a + take);
            a += take;
            capacity -= if by_block { take } else { 1 };
            if capacity == 0 {
                sink.check_canceled()?;
                writeln!(out, "{cmd} {}", batch.to_str_spec())?;
                batch = RangeSet::new();
                capacity = 1024;
            }
        }
    }
    if !batch.is_empty() {
        writeln!(out, "{cmd} {}", batch.to_str_spec())?;
    }
    Ok(())
}

// CompressorWriter::into_inner discards errors from its final write. Remember
// failures here so a short output cannot be published as a valid Brotli stream.
struct CheckedWriter<W> {
    inner: W,
    failed: bool,
}

impl<W: Write> Write for CheckedWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let result = self.inner.write_all(buf);
        self.failed |= result.is_err();
        result.map(|_| buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        let result = self.inner.flush();
        self.failed |= result.is_err();
        result
    }
}

fn encode(
    src: &Path,
    dir: &Path,
    name: &str,
    version: u32,
    quality: Option<u32>,
    sink: &dyn ProgressSink,
) -> CkResult<SdatOutput> {
    version_ok(version)?;
    check_name(name)?;
    sink.check_canceled()?;
    let suffix = if quality.is_some() {
        "new.dat.br"
    } else {
        "new.dat"
    };
    let new_dat = dir.join(format!("{name}.{suffix}"));
    let transfer_list = dir.join(format!("{name}.transfer.list"));
    let patch_dat = dir.join(format!("{name}.patch.dat"));
    let mut data = staging_file(&new_dat)?;
    let mut list = staging_file(&transfer_list)?;
    let patch = staging_file(&patch_dat)?;
    let mut writer = BufWriter::with_capacity(BUFFER, data.as_file_mut());
    let map = if let Some(q) = quality {
        let checked = CheckedWriter {
            inner: &mut writer,
            failed: false,
        };
        let mut encoder = brotli::CompressorWriter::new(checked, BUFFER, q.min(11), 22);
        let map = image::scan(src, &mut encoder, sink)?;
        if encoder.into_inner().failed {
            return Err(io::Error::other("Brotli finalization failed").into());
        }
        map
    } else {
        image::scan(src, &mut writer, sink)?
    };
    writer.flush()?;
    drop(writer);
    let total_blocks = map.new.total_blocks() + map.zero.total_blocks();
    writeln!(list, "{version}\n{total_blocks}")?;
    if version >= 2 {
        writeln!(list, "0\n0")?;
    }
    command_lines(&mut list, "erase", &map.erase, sink)?;
    command_lines(&mut list, "new", &map.new, sink)?;
    command_lines(&mut list, "zero", &map.zero, sink)?;
    sink.check_canceled()?;
    publish(data, &new_dat)?;
    publish(patch, &patch_dat)?;
    publish(list, &transfer_list)?;
    sink.progress(Some(100.0), "img2sdat");
    Ok(SdatOutput {
        transfer_list,
        new_dat,
        patch_dat,
        version,
        total_blocks,
    })
}

/// Raw images with an incomplete final block are padded with zeros to 4096 bytes.
pub fn img2sdat(
    src_img_path: &Path,
    out_dir: &Path,
    partition_name: &str,
    version: u32,
    sink: &dyn ProgressSink,
) -> CkResult<SdatOutput> {
    encode(src_img_path, out_dir, partition_name, version, None, sink)
}

pub fn img_to_sdat_br(
    src_img_path: &Path,
    out_dir: &Path,
    partition_name: &str,
    version: u32,
    brotli_quality: u32,
    sink: &dyn ProgressSink,
) -> CkResult<SdatOutput> {
    encode(
        src_img_path,
        out_dir,
        partition_name,
        version,
        Some(brotli_quality),
        sink,
    )
}
