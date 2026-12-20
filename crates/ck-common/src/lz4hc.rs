#![forbid(unsafe_code)]

//! Pure-Rust LZ4HC raw block encoder.
//!
//! Produces standard LZ4 raw blocks compatible with `lz4_flex::block::decompress`
//! and the Linux kernel `lz4_legacy` decompressor (`lib/lz4/lz4_decompress.c`).
//! Uses a cache-friendly 64 KiB sliding hash chain with multi-step lazy matching
//! and overlap back-cut to match `lz4 -l -9` compression ratios at high speed.

const HASH_LOG: u32 = 16;
const HASH_SIZE: usize = 1 << HASH_LOG;
const WINDOW_SIZE: usize = 1 << 16;
const WINDOW_MASK: usize = WINDOW_SIZE - 1;
const MAX_DISTANCE: usize = 65_535;
const MIN_MATCH: usize = 4;
const LAST_LITERALS: usize = 5;
const MFLIMIT: usize = 12;
const HASH_PRIME: u32 = 2_654_435_761;
const SENTINEL: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct LevelParams {
    max_attempts: usize,
    nice_len: usize,
    lazy_depth: u8,
}

fn level_params(level: u8) -> LevelParams {
    match level.clamp(1, 12) {
        1 => LevelParams {
            max_attempts: 2,
            nice_len: 32,
            lazy_depth: 0,
        },
        2 => LevelParams {
            max_attempts: 4,
            nice_len: 48,
            lazy_depth: 0,
        },
        3 => LevelParams {
            max_attempts: 8,
            nice_len: 64,
            lazy_depth: 1,
        },
        4 => LevelParams {
            max_attempts: 16,
            nice_len: 96,
            lazy_depth: 1,
        },
        5 => LevelParams {
            max_attempts: 32,
            nice_len: 128,
            lazy_depth: 1,
        },
        6 => LevelParams {
            max_attempts: 64,
            nice_len: 192,
            lazy_depth: 2,
        },
        7 => LevelParams {
            max_attempts: 128,
            nice_len: 256,
            lazy_depth: 2,
        },
        8 => LevelParams {
            max_attempts: 192,
            nice_len: 384,
            lazy_depth: 2,
        },
        9 => LevelParams {
            max_attempts: 256,
            nice_len: 512,
            lazy_depth: 2,
        },
        10 => LevelParams {
            max_attempts: 512,
            nice_len: 1024,
            lazy_depth: 2,
        },
        11 => LevelParams {
            max_attempts: 1024,
            nice_len: 2048,
            lazy_depth: 2,
        },
        _ => LevelParams {
            max_attempts: 4096,
            nice_len: 4096,
            lazy_depth: 2,
        },
    }
}

#[inline(always)]
fn read_u32_ne(src: &[u8], pos: usize) -> u32 {
    u32::from_ne_bytes([src[pos], src[pos + 1], src[pos + 2], src[pos + 3]])
}

#[inline(always)]
fn hash4(val: u32) -> usize {
    (val.wrapping_mul(HASH_PRIME) >> (32 - HASH_LOG)) as usize
}

#[inline(always)]
fn count_match(a: &[u8], b: &[u8]) -> usize {
    let max_len = a.len().min(b.len());
    let mut len = 0usize;
    while len + 8 <= max_len {
        let va = u64::from_ne_bytes(a[len..len + 8].try_into().unwrap());
        let vb = u64::from_ne_bytes(b[len..len + 8].try_into().unwrap());
        let diff = va ^ vb;
        if diff != 0 {
            #[cfg(target_endian = "little")]
            return len + ((diff.trailing_zeros() as usize) >> 3);
            #[cfg(target_endian = "big")]
            return len + ((diff.leading_zeros() as usize) >> 3);
        }
        len += 8;
    }
    while len < max_len && a[len] == b[len] {
        len += 1;
    }
    len
}

#[inline]
fn write_extra_len(out: &mut Vec<u8>, extra: usize) {
    out.resize(out.len() + extra / 255, 255);
    out.push((extra % 255) as u8);
}

#[inline]
fn emit_sequence(out: &mut Vec<u8>, literals: &[u8], dist: usize, match_len: usize) {
    debug_assert!(match_len >= MIN_MATCH);
    debug_assert!((1..=MAX_DISTANCE).contains(&dist));

    let lit_len = literals.len();
    let ml_code = match_len - MIN_MATCH;
    out.push(((lit_len.min(15) << 4) | ml_code.min(15)) as u8);
    if lit_len >= 15 {
        write_extra_len(out, lit_len - 15);
    }
    out.extend_from_slice(literals);
    out.extend_from_slice(&(dist as u16).to_le_bytes());
    if ml_code >= 15 {
        write_extra_len(out, ml_code - 15);
    }
}

#[inline]
fn emit_last_literals(out: &mut Vec<u8>, literals: &[u8]) {
    let lit_len = literals.len();
    out.push((lit_len.min(15) << 4) as u8);
    if lit_len >= 15 {
        write_extra_len(out, lit_len - 15);
    }
    out.extend_from_slice(literals);
}

struct HashChain {
    head: Vec<u32>,
    chain: Vec<u32>,
    next_to_insert: usize,
}

impl HashChain {
    fn new() -> Self {
        Self {
            head: vec![SENTINEL; HASH_SIZE],
            chain: vec![SENTINEL; WINDOW_SIZE],
            next_to_insert: 0,
        }
    }

    #[inline]
    fn insert_up_to(&mut self, src: &[u8], target: usize) {
        if target > self.next_to_insert + MAX_DISTANCE {
            self.next_to_insert = target - MAX_DISTANCE;
        }
        let mut p = self.next_to_insert;
        while p <= target {
            let h = hash4(read_u32_ne(src, p));
            let prev = self.head[h];
            self.head[h] = p as u32;
            self.chain[p & WINDOW_MASK] = prev;
            p += 1;
        }
        self.next_to_insert = p;
    }

    #[inline]
    fn find_longer(
        &mut self,
        src: &[u8],
        pos: usize,
        min_len: usize,
        params: LevelParams,
    ) -> Option<(usize, usize)> {
        debug_assert!(pos + MFLIMIT <= src.len());
        debug_assert!(pos + 1 >= self.next_to_insert);

        self.insert_up_to(src, pos);

        let match_limit = src.len() - LAST_LITERALS;
        let max_match = match_limit - pos;
        if max_match <= min_len {
            return None;
        }

        let mut best_len = min_len;
        let mut best_dist = 0usize;
        let mut prev = self.chain[pos & WINDOW_MASK];
        let pos_u32 = pos as u32;
        let target_u32 = read_u32_ne(src, pos);
        let mut check_byte = src[pos + best_len];

        for _ in 0..params.max_attempts {
            if prev == SENTINEL || prev >= pos_u32 {
                break;
            }
            let dist = (pos_u32 - prev) as usize;
            if dist > MAX_DISTANCE {
                break;
            }
            let prev_idx = prev as usize;
            if src[prev_idx + best_len] == check_byte && read_u32_ne(src, prev_idx) == target_u32 {
                let len = 4 + count_match(
                    &src[prev_idx + 4..prev_idx + max_match],
                    &src[pos + 4..match_limit],
                );
                if len > best_len {
                    best_len = len;
                    best_dist = dist;
                    if best_len >= max_match || best_len >= params.nice_len {
                        break;
                    }
                    check_byte = src[pos + best_len];
                }
            }
            let next_prev = self.chain[prev_idx & WINDOW_MASK];
            if next_prev >= prev {
                break;
            }
            prev = next_prev;
        }

        if best_dist > 0 {
            Some((best_len, best_dist))
        } else {
            None
        }
    }
}

/// Compress `src` into a raw LZ4 block at HC level `1..=12`.
pub fn encode(src: &[u8], level: u8) -> Vec<u8> {
    assert!(
        src.len() < u32::MAX as usize,
        "LZ4 block input exceeds maximum 32-bit length"
    );

    let mut out = Vec::with_capacity((src.len() / 2).max(16));
    if src.len() < MFLIMIT {
        emit_last_literals(&mut out, src);
        return out;
    }

    let params = level_params(level);
    let mut hc = HashChain::new();
    let mut anchor = 0usize;
    let mut pos = 0usize;
    let mut pending: Option<(usize, usize)> = None;

    while pos + MFLIMIT <= src.len() {
        let Some((mut ml, mut dist)) = pending
            .take()
            .or_else(|| hc.find_longer(src, pos, MIN_MATCH - 1, params))
        else {
            pos += 1;
            continue;
        };

        if params.lazy_depth > 0 {
            loop {
                if ml >= params.nice_len {
                    break;
                }
                if pos + 1 + MFLIMIT <= src.len() {
                    if let Some((ml2, dist2)) = hc.find_longer(src, pos + 1, ml, params) {
                        pos += 1;
                        ml = ml2;
                        dist = dist2;
                        continue;
                    }
                }
                if params.lazy_depth >= 2 && pos + 2 + MFLIMIT <= src.len() {
                    if let Some((ml2, dist2)) = hc.find_longer(src, pos + 2, ml + 1, params) {
                        pos += 2;
                        ml = ml2;
                        dist = dist2;
                        continue;
                    }
                }
                break;
            }
        }

        if params.lazy_depth >= 2 && ml >= 6 && ml < params.nice_len {
            let cut_pos = pos + ml - 2;
            if cut_pos + MFLIMIT <= src.len() {
                if let Some((ml2, dist2)) = hc.find_longer(src, cut_pos, ml, params) {
                    emit_sequence(&mut out, &src[anchor..pos], dist, ml - 2);
                    pos = cut_pos;
                    anchor = cut_pos;
                    pending = Some((ml2, dist2));
                    continue;
                }
            }
        }

        emit_sequence(&mut out, &src[anchor..pos], dist, ml);
        pos += ml;
        anchor = pos;
    }

    emit_last_literals(&mut out, &src[anchor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_all_levels_and_edge_cases() {
        let mut mixed = (0..70_000u32)
            .flat_map(|n| n.wrapping_mul(314_159).to_le_bytes())
            .collect::<Vec<_>>();
        mixed.extend_from_within(230_000..);

        let tiny_cases: Vec<Vec<u8>> = (0..=32)
            .map(|len| (0..len).map(|i| (i % 7) as u8).collect())
            .collect();

        for level in 1..=12 {
            for tiny in &tiny_cases {
                let encoded = encode(tiny, level);
                let decoded = lz4_flex::block::decompress(&encoded, tiny.len())
                    .expect("decompress tiny case");
                assert_eq!(
                    decoded,
                    *tiny,
                    "mismatch at level {level} len {}",
                    tiny.len()
                );
            }

            for src in [
                b"abcdabcdabcdabcdabc".as_slice(),
                &[7u8; 275],
                &[0u8; 65_536],
                &[0xA5u8; 70_000],
                &mixed,
            ] {
                let encoded = encode(src, level);
                let decoded = lz4_flex::block::decompress(&encoded, src.len())
                    .expect("decompress structured case");
                assert_eq!(decoded, src, "mismatch at level {level} len {}", src.len());
            }
        }
    }

    #[test]
    fn level_9_beats_fast_lz4_on_cpio_like_binary() {
        // Synthesize a structured CPIO/ELF-like payload with repeating paths,
        // symbol tables, and near-duplicate code blocks separated by >4 KiB.
        let mut payload = Vec::with_capacity(512 * 1024);
        for i in 0u32..1024 {
            let hdr = format!("070701{:08x}000081a4000000000000000000000001", i);
            payload.extend_from_slice(hdr.as_bytes());
            let name = format!("lib/modules/6.6.30-android15/vendor_mod_{:03}.ko\0", i % 64);
            payload.extend_from_slice(name.as_bytes());
            // Mix deterministic pseudo-code with repeating prologues/epilogues
            payload.extend_from_slice(&[0x7f, b'E', b'L', b'F', 0x02, 0x01, 0x01, 0x00]);
            for w in 0u32..96 {
                let word = match w % 8 {
                    0 => 0xd503_201fu32,
                    1 => 0xa9bf_7bfdu32,
                    2 => 0x9100_03fdu32,
                    3 => (i.wrapping_mul(17) ^ w.wrapping_mul(31)) & 0x00ff_ffff,
                    4 => 0x0000_0000u32,
                    5 => 0xaa00_03e1u32,
                    6 => (w.wrapping_mul(2654435761) >> 12) ^ (i & 0x0f),
                    _ => 0xd65f_03c0u32,
                };
                payload.extend_from_slice(&word.to_le_bytes());
            }
        }

        let fast = lz4_flex::block::compress(&payload);
        let hc9 = encode(&payload, 9);
        assert_eq!(
            lz4_flex::block::decompress(&hc9, payload.len()).expect("decompress hc9"),
            payload
        );
        assert!(
            hc9.len() < fast.len(),
            "expected LZ4HC level 9 ({}) to be strictly smaller than fast LZ4 ({})",
            hc9.len(),
            fast.len()
        );
    }
}
