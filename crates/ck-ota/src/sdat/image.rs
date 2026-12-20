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

// Reflected IEEE CRC32 over the expanded sparse stream, before OTA block padding.
struct SparseCrc(u32);

impl SparseCrc {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < table.len() {
            let mut crc = i as u32;
            let mut bit = 0;
            while bit < 8 {
                crc = (crc >> 1) ^ if crc & 1 == 0 { 0 } else { 0xedb8_8320 };
                bit += 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };

    fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 >> 8) ^ Self::TABLE[(self.0 as u8 ^ b) as usize];
        }
    }

    fn zeros(&mut self, mut len: u64) {
        // Advance across arbitrarily large holes by squaring the one-byte
        // zero-input transition. Each column is the result for one set bit.
        fn apply(columns: &[u32; 32], mut value: u32) -> u32 {
            let mut result = 0;
            while value != 0 {
                result ^= columns[value.trailing_zeros() as usize];
                value &= value - 1;
            }
            result
        }
        static POWERS: std::sync::LazyLock<[[u32; 32]; 64]> = std::sync::LazyLock::new(|| {
            let mut powers = [[0; 32]; 64];
            powers[0] = std::array::from_fn(|i| {
                let bit = 1u32 << i;
                (bit >> 8) ^ SparseCrc::TABLE[bit as u8 as usize]
            });
            for i in 1..powers.len() {
                let prev = powers[i - 1];
                powers[i] = prev.map(|column| apply(&prev, column));
            }
            powers
        });
        while len != 0 {
            self.0 = apply(&POWERS[len.trailing_zeros() as usize], self.0);
            len &= len - 1;
        }
    }

    fn verify(&self, expected: u32) -> CkResult<()> {
        let actual = !self.0;
        if actual != expected {
            return Err(ck_common::CkError::Integrity(
                "sparse CRC32 mismatch".into(),
            ));
        }
        Ok(())
    }
}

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
    crc: Option<SparseCrc>,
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
                if let Some(crc) = &mut self.crc {
                    crc.zeros(len / BLOCK * BLOCK);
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
        if let Some(crc) = &mut self.crc {
            crc.update(dest);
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
        crc: sparse.then_some(SparseCrc(!0)),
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
        let checksum = input.read_u32::<Le>()?;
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
                    let expected = input.read_u32::<Le>()?;
                    if let Some(crc) = &blocks.crc {
                        crc.verify(expected)?;
                    }
                    continue;
                }
                _ => return Err(invalid("unknown or inconsistent sparse chunk")),
            };
            blocks.push(&mut input, chunk, len)?;
        }
        if remaining != 0 || pos != size {
            return Err(invalid("inconsistent sparse image length"));
        }
        if let Some(crc) = blocks.crc.as_ref().filter(|_| checksum != 0) {
            crc.verify(checksum)?;
        }
    }
    if blocks.used != 0 {
        blocks.block[blocks.used..].fill(0);
        blocks.finish_block()?;
    }
    Ok(blocks.map)
}
