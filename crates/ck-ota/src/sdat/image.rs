//! Stream raw or Android sparse v1 input into 4096-byte OTA blocks.
use super::{
    invalid, BufReader, CkResult, File, Path, ProgressSink, RangeSet, Read, Seek, Write, BLOCK,
    BUFFER,
};
use byteorder::{LittleEndian as Le, ReadBytesExt};

const MAGIC: u32 = 0xed26_ff3a;
const RAW: u16 = 0xcac1;
const FILL: u16 = 0xcac2;
const HOLE: u16 = 0xcac3;
const CRC: u16 = 0xcac4;

#[derive(Default)]
pub(super) struct BlockMap {
    pub new: RangeSet,
    pub zero: RangeSet,
    pub erase: RangeSet,
}

enum Chunk {
    Raw,
    Fill([u8; 4]),
    Hole,
}

struct Blocks<'a> {
    map: BlockMap,
    block: [u8; BLOCK as usize],
    used: usize,
    index: u64,
    total: u64,
    sink: &'a dyn ProgressSink,
    output: &'a mut dyn Write,
}

impl Blocks<'_> {
    fn finish_block(&mut self) -> CkResult<()> {
        if self.block.iter().all(|&b| b == 0) {
            self.map.zero.append(self.index, self.index + 1);
        } else {
            self.output.write_all(&self.block)?;
            self.map.new.append(self.index, self.index + 1);
        }
        self.used = 0;
        self.index += 1;
        if self.index % 256 == 0 {
            self.sink.progress(
                Some(99.0 * self.index as f32 / self.total as f32),
                "img2sdat",
            );
        }
        Ok(())
    }

    fn push(&mut self, input: &mut impl Read, kind: Chunk, mut len: u64) -> CkResult<()> {
        while len != 0 {
            self.sink.check_canceled()?;
            // Sparse holes and zero fills need no per-block allocation or writes.
            if self.used == 0 && len >= BLOCK {
                let end = self.index + len / BLOCK;
                match kind {
                    Chunk::Hole => self.map.erase.append(self.index, end),
                    Chunk::Fill([0, 0, 0, 0]) => self.map.zero.append(self.index, end),
                    _ => {
                        self.copy_part(input, &kind, &mut len)?;
                        continue;
                    }
                }
                self.index = end;
                len %= BLOCK;
            } else {
                self.copy_part(input, &kind, &mut len)?;
            }
        }
        Ok(())
    }

    fn copy_part(&mut self, input: &mut impl Read, kind: &Chunk, len: &mut u64) -> CkResult<()> {
        let count = (*len).min(BLOCK - self.used as u64) as usize;
        let dest = &mut self.block[self.used..self.used + count];
        match kind {
            Chunk::Raw => input.read_exact(dest)?,
            Chunk::Hole => dest.fill(0),
            Chunk::Fill(pattern) => {
                for word in dest.chunks_exact_mut(4) {
                    word.copy_from_slice(pattern);
                }
            }
        }
        *len -= count as u64;
        self.used += count;
        if self.used == BLOCK as usize {
            self.finish_block()?;
        }
        Ok(())
    }
}

pub(super) fn scan(
    path: &Path,
    output: &mut dyn Write,
    sink: &dyn ProgressSink,
) -> CkResult<BlockMap> {
    let mut input = BufReader::with_capacity(BUFFER, File::open(path)?);
    let size = input.get_ref().metadata()?.len();
    let sparse = size >= 4 && input.read_u32::<Le>()? == MAGIC;
    let mut blocks = Blocks {
        map: BlockMap::default(),
        block: [0; BLOCK as usize],
        used: 0,
        index: 0,
        total: size.div_ceil(BLOCK),
        sink,
        output,
    };
    if !sparse {
        input.rewind()?;
        blocks.push(&mut input, Chunk::Raw, size)?;
    } else {
        let major = input.read_u16::<Le>()?;
        let _minor = input.read_u16::<Le>()?;
        let header = input.read_u16::<Le>()?;
        let chunk_header = input.read_u16::<Le>()?;
        let block_size = u64::from(input.read_u32::<Le>()?);
        let total = block_size * u64::from(input.read_u32::<Le>()?);
        let count = input.read_u32::<Le>()?;
        let _checksum = input.read_u32::<Le>()?;
        if major != 1
            || header < 28
            || chunk_header < 12
            || block_size == 0
            || block_size % 4 != 0
            || total > i64::MAX as u64
            || u64::from(header) + u64::from(count) * u64::from(chunk_header) > size
        {
            return Err(invalid("invalid sparse header"));
        }
        input.seek_relative(i64::from(header - 28))?;
        blocks.total = total.div_ceil(BLOCK);
        let mut remaining = total;
        let mut pos = u64::from(header);
        for _ in 0..count {
            sink.check_canceled()?;
            let kind = input.read_u16::<Le>()?;
            let _reserved = input.read_u16::<Le>()?;
            let len = block_size * u64::from(input.read_u32::<Le>()?);
            let bytes = u64::from(input.read_u32::<Le>()?);
            let body = bytes
                .checked_sub(u64::from(chunk_header))
                .ok_or_else(|| invalid("short sparse chunk"))?;
            pos = pos
                .checked_add(bytes)
                .filter(|&n| n <= size)
                .ok_or_else(|| invalid("truncated sparse chunk"))?;
            remaining = remaining
                .checked_sub(len)
                .ok_or_else(|| invalid("sparse chunk exceeds image"))?;
            input.seek_relative(i64::from(chunk_header - 12))?;
            let chunk = match kind {
                RAW if body == len => Chunk::Raw,
                FILL if body == 4 => Chunk::Fill(input.read_u32::<Le>()?.to_le_bytes()),
                HOLE if body == 0 => Chunk::Hole,
                CRC if body == 4 && len == 0 => {
                    let _checksum = input.read_u32::<Le>()?;
                    continue;
                }
                _ => return Err(invalid("unknown or inconsistent sparse chunk")),
            };
            blocks.push(&mut input, chunk, len)?;
        }
        if remaining != 0 || pos != size {
            return Err(invalid("inconsistent sparse image length"));
        }
    }
    if blocks.used != 0 {
        blocks.block[blocks.used..].fill(0);
        blocks.finish_block()?;
    }
    Ok(blocks.map)
}
