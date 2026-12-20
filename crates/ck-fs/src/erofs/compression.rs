//! Sequential z_erofs index decoding. One pending HEAD is enough to
//! determine its decoded size when we reach the next HEAD or EOF.
use super::*;
use std::io::Read;

const CBLK: u32 = 1 << 11;
const MAX_DECODED: u64 = 12 << 20;
struct Index {
    kind: u32,
    offset: u32,
    addr: u32,
}
struct Pcluster {
    start: u64,
    addr: u32,
    kind: u32,
    blocks: u32,
}
struct Map {
    advise: u16,
    algorithms: u8,
    bits: u32,
    inline: u16,
}
impl Map {
    fn compact(&self, b: &[u8], count: usize, i: usize) -> CkResult<Index> {
        let width = (b.len() - 4) * 8 / count;
        let bits = self.bits.max(12) as usize;
        check(bits + 2 <= width, "unsupported compact index width")?;
        let decode = |n: usize| {
            let pos = n * width;
            let code = u32at(b, pos / 8) >> (pos % 8);
            ((code >> bits) & 3, code & ((1 << bits) - 1))
        };
        let (kind, offset) = decode(i);
        if kind == 2 {
            return Ok(Index {
                kind,
                offset,
                addr: 0,
            });
        }
        let big = self.advise & 2 != 0;
        let mut advance = u32::from(!big);
        let mut j = i as i32 - 1;
        // The base is relative to the start of this 8- or 32-byte pack.
        // In big-pcluster mode the first NONHEAD carries the physical length.
        while j >= 0 {
            let (k, d) = decode(j as usize);
            if k != 2 {
                advance += 1;
            } else if !big {
                j -= d as i32;
                if j >= 0 {
                    advance += 1;
                }
            } else if d & CBLK != 0 {
                advance += d & !CBLK;
                j -= 1;
            } else {
                check(d >= 2, "bad compact backwards distance")?;
                j -= d as i32 - 2;
            }
            j -= 1;
        }
        let base = u32at(b, b.len() - 4);
        let addr = if base == u32::MAX && !big {
            advance - 1
        } else {
            base.checked_add(advance)
                .ok_or_else(|| invalid("compressed address overflow"))?
        };
        Ok(Index { kind, offset, addr })
    }
}
// Older LZ4 images pad the end of the block. Locate the final literal
// sequence using the decoded length, since literal data can itself end in zeros.
fn unpadded_lz4(src: &[u8], expected: usize) -> CkResult<&[u8]> {
    let mut pos = 0;
    let mut produced = 0;
    let length = |pos: &mut usize, base: u8| -> CkResult<usize> {
        let mut len = base as usize;
        if base == 15 {
            loop {
                let val = field(src, *pos, 1)?[0];
                *pos += 1;
                len += val as usize;
                if val != 255 {
                    break;
                }
            }
        }
        Ok(len)
    };
    while produced < expected {
        let token = field(src, pos, 1)?[0];
        pos += 1;
        let literals = length(&mut pos, token >> 4)?;
        field(src, pos, literals)?;
        pos += literals;
        produced += literals;
        if produced == expected {
            return Ok(&src[..pos]);
        }
        check(produced < expected, "overlong LZ4 literals")?;
        field(src, pos, 2)?;
        pos += 2;
        produced += 4 + length(&mut pos, token & 15)?;
    }
    Err(invalid("bad LZ4 sequence"))
}

fn decode(alg: u8, src: &[u8], len: usize) -> CkResult<Vec<u8>> {
    let mut out = vec![0; len];
    match alg {
        0 => {
            let n = lz4_flex::block::decompress_into(src, &mut out)
                .map_err(|e| invalid(&format!("EROFS LZ4: {e}")))?;
            check(n == len, "short EROFS LZ4 output")?;
        }
        1 => {
            let (&first, rest) = src
                .split_first()
                .ok_or_else(|| invalid("empty MicroLZMA stream"))?;
            let props = !first;
            check(
                props < 225 && (props % 9) + (props / 9) % 5 <= 4,
                "invalid MicroLZMA properties",
            )?;
            // MicroLZMA replaces the initial range coder zero with inverted properties.
            let input = (&[0u8][..]).chain(rest);
            let mut dec =
                lzma_rust2::LzmaReader::new_with_props(input, len as u64, props, 8 << 20, None)?;
            dec.read_exact(&mut out)?;
        }
        2 => flate2::read::DeflateDecoder::new(src).read_exact(&mut out)?,
        3 => {
            let h = field(src, 0, 6)?;
            check(u32at(h, 0) == 0xfd2fb528, "bad ZSTD frame")?;
            if h[4] & 0x20 == 0 {
                check(h[5] <= 80, "ZSTD window exceeds EROFS limits")?;
            } else {
                let pos = 5 + [0, 1, 2, 4][(h[4] & 3) as usize];
                let n = 1 << (h[4] >> 6);
                let mut bytes = [0u8; 8];
                bytes[..n].copy_from_slice(field(src, pos, n)?);
                check(
                    u64::from_le_bytes(bytes) <= MAX_DECODED,
                    "oversized ZSTD frame",
                )?;
            }
            let mut dec = ruzstd::decoding::StreamingDecoder::new(src)
                .map_err(|e| invalid(&format!("EROFS ZSTD: {e}")))?;
            dec.read_exact(&mut out)?;
        }
        _ => return Err(unsupported("EROFS compression algorithm")),
    }
    Ok(out)
}
impl Erofs {
    fn emit(
        &mut self,
        map: &Map,
        p: Pcluster,
        end: u64,
        inline_at: Option<u64>,
        out: &mut dyn Output,
    ) -> CkResult<()> {
        let len = end
            .checked_sub(p.start)
            .ok_or_else(|| invalid("unordered pclusters"))?;
        check(
            (1..=MAX_DECODED).contains(&len),
            "bad decoded pcluster size",
        )?;
        let (pos, n) = match inline_at {
            Some(off) => (off, map.inline as u64),
            None => (p.addr as u64 * self.bs, p.blocks as u64 * self.bs),
        };
        check((1..=1 << 20).contains(&n), "bad physical pcluster size")?;
        let mut bytes = self.image.read(pos, n as usize)?;
        if p.kind == 0 {
            if map.advise & 16 != 0 {
                let shift = (p.start % self.bs) as usize;
                check(shift < bytes.len(), "bad interlaced pcluster")?;
                bytes.rotate_left(shift);
            }
            out.write_all(field(&bytes, 0, len as usize)?)?;
        } else {
            let alg = if p.kind == 3 {
                map.algorithms >> 4
            } else {
                map.algorithms & 15
            };
            let skip = if self.info.feature_incompat & 1 != 0 || alg != 0 {
                bytes
                    .iter()
                    .position(|&v| v != 0)
                    .ok_or_else(|| invalid("empty EROFS pcluster"))?
            } else {
                0
            };
            let input = if alg == 0 && self.info.feature_incompat & 1 == 0 {
                unpadded_lz4(&bytes, len as usize)?
            } else {
                &bytes[skip..]
            };
            let data = decode(alg, input, len as usize)?;
            out.write_all(&data)?;
        }
        Ok(())
    }
    pub(super) fn compressed(
        &mut self,
        i: &Inode,
        size: u64,
        out: &mut dyn Output,
        sink: &dyn ProgressSink,
    ) -> CkResult<()> {
        let mut pos = align_up(i.tail, 8);
        let header = self.image.read(pos, 8)?;
        let map = Map {
            advise: u16at(&header, 4),
            algorithms: header[6],
            bits: self.bs.trailing_zeros() + (header[7] & 7) as u32,
            inline: u16at(&header, 2),
        };
        if header[7] & 0x80 != 0 || map.advise & !31 != 0 {
            return Err(unsupported("EROFS packed fragments or extended extent map"));
        }
        let cluster = 1u64 << map.bits;
        let count = size.div_ceil(cluster);
        let full = i.layout == 1;
        pos = add(pos, if full { 16 } else { 8 })?;
        let initial = ((32 - pos % 32) % 32) / 4;
        let compact = if map.advise & 1 != 0 {
            count.saturating_sub(initial) / 16 * 16
        } else {
            0
        };
        let mut current: Option<Pcluster> = None;
        let mut lcn = 0;
        while lcn < count {
            sink.check_canceled()?;
            let long_pack = !full && lcn >= initial && lcn < initial + compact;
            let items = if full {
                1
            } else if long_pack {
                16
            } else {
                2
            };
            let bytes = if long_pack { 32 } else { 8 };
            let b = self.image.read(pos, bytes)?;
            pos = add(pos, bytes as u64)?;
            for j in 0..items {
                if lcn == count {
                    break;
                }
                let entry = if full {
                    let kind = (u16at(&b, 0) & 3) as u32;
                    Index {
                        kind,
                        offset: u16at(&b, if kind == 2 { 4 } else { 2 }) as u32,
                        addr: u32at(&b, 4),
                    }
                } else {
                    map.compact(&b, items, j)?
                };
                if entry.kind == 2 {
                    let p = current
                        .as_mut()
                        .ok_or_else(|| invalid("missing pcluster head"))?;
                    if entry.offset & CBLK != 0 {
                        check(map.advise & 6 != 0, "unexpected big pcluster")?;
                        p.blocks = entry.offset & !CBLK;
                    }
                } else {
                    let start = lcn * cluster + entry.offset as u64;
                    check(
                        (entry.offset as u64) < cluster && start <= size,
                        "bad logical cluster offset",
                    )?;
                    if start < size {
                        if let Some(prev) = current.take() {
                            self.emit(&map, prev, start, None, out)?;
                        } else {
                            check(start == 0, "missing initial pcluster")?;
                        }
                        current = Some(Pcluster {
                            start,
                            kind: entry.kind,
                            addr: entry.addr,
                            blocks: 1,
                        });
                    }
                }
                lcn += 1;
            }
        }
        if let Some(prev) = current {
            self.emit(&map, prev, size, (map.advise & 8 != 0).then_some(pos), out)?;
        } else {
            check(size == 0, "missing compressed data")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_pcluster_codecs() -> CkResult<()> {
        // Single physical clusters from mkfs.erofs, without leading zero padding.
        let micro = [
            162, 48, 152, 136, 152, 76, 2, 24, 157, 9, 14, 31, 253, 133, 149, 144, 19, 227, 166,
            135, 176, 117, 198, 71, 0, 186, 144, 82, 50, 43, 111, 163, 1, 136, 49, 19, 180, 197,
            127, 155, 162, 228, 32, 215,
        ];
        let zstd = [
            40, 181, 47, 253, 96, 0, 31, 93, 0, 0, 32, 97, 98, 99, 100, 1, 0, 249, 127, 239, 136,
        ];
        let expected = b"abcd".repeat(2048);
        let mut deflate =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        deflate.write_all(&expected)?;
        let mut lz4 = lz4_flex::block::compress(&expected);
        lz4.resize(4096, 0);
        assert_eq!(decode(0, unpadded_lz4(&lz4, 8192)?, 8192)?, expected);
        assert_eq!(decode(1, &micro, 8192)?, expected);
        assert_eq!(decode(2, &deflate.finish()?, 8192)?, expected);
        assert_eq!(decode(3, &zstd, 8192)?, expected);
        for alg in 0..4 {
            assert!(decode(alg, &[], 4096).is_err());
        }
        Ok(())
    }
    #[test]
    fn compact_packs_map_heads_and_big_clusters() -> CkResult<()> {
        let mut map = Map {
            advise: 1,
            bits: 12,
            algorithms: 0,
            inline: 0,
        };
        let mut b = [0u8; 32];
        put32(&mut b, 28, 76);
        for j in 0..16 {
            assert_eq!(map.compact(&b, 16, j)?.addr, 77 + j as u32);
        }
        map.advise = 7;
        put16(&mut b, 0, 0x1000);
        // Second 14-bit item is a NONHEAD carrying the physical count 3.
        let v = u32at(&b, 0) | (0x2803 << 14);
        put32(&mut b, 0, v);
        assert_eq!(map.compact(&b, 16, 2)?.addr, 79);
        Ok(())
    }
}
