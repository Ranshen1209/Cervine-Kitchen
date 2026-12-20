//! LZ4 block encoder. The chain stores earlier offsets with the same
//! four-byte hash. Search depth and lazy matching depend on the HC level.
use super::u32at;

fn length(out: &mut Vec<u8>, n: usize) {
    if n >= 15 {
        let extra = n - 15;
        out.resize(out.len() + extra / 255, 255);
        out.push((extra % 255) as u8);
    }
}

fn literals(out: &mut Vec<u8>, bytes: &[u8], match_len: usize) {
    out.push((bytes.len().min(15) << 4 | match_len.min(15)) as u8);
    length(out, bytes.len());
    out.extend_from_slice(bytes);
}

pub(super) fn encode(src: &[u8], level: u8) -> Vec<u8> {
    // Leave five final literals and start the last match at least 12 bytes
    // before EOF, as required by interoperable LZ4 block decoders.
    let mut out = Vec::with_capacity(src.len() / 4);
    let mut head = vec![u32::MAX; 1 << 16];
    let mut chain = Vec::with_capacity(src.len());
    for i in 0..src.len().saturating_sub(3) {
        let h = (u32at(src, i).wrapping_mul(2654435761) >> 16) as usize;
        chain.push(std::mem::replace(&mut head[h], i as u32));
    }
    let find = |pos: usize| {
        let mut prev = chain[pos] as usize;
        let mut best = (0, 0);
        let end = src.len() - 5;
        for _ in 0..(1usize << level) {
            if prev >= pos || pos - prev > 65535 {
                break;
            }
            if src[prev + best.0] == src[pos + best.0] && u32at(src, prev) == u32at(src, pos) {
                let mut len = 4;
                while pos + len < end && src[prev + len] == src[pos + len] {
                    len += 1;
                }
                if len > best.0 {
                    best = (len, pos - prev);
                    if pos + len == end || len >= 32 * level as usize {
                        break;
                    }
                }
            }
            prev = chain[prev] as usize;
        }
        best
    };
    let (mut anchor, mut pos) = (0, 0);
    while pos + 12 <= src.len() {
        let (len, distance) = find(pos);
        if len == 0
            || (level >= 4 && pos + 12 < src.len() && len < 512 && find(pos + 1).0 > len + 1)
        {
            pos += 1;
            continue;
        }
        literals(&mut out, &src[anchor..pos], len - 4);
        out.extend((distance as u16).to_le_bytes());
        length(&mut out, len - 4);
        pos += len;
        anchor = pos;
    }
    literals(&mut out, &src[anchor..], 0);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn all_levels_and_length_boundaries() {
        let mut mixed = (0..70000u32)
            .flat_map(|n| n.wrapping_mul(314159).to_le_bytes())
            .collect::<Vec<_>>();
        mixed.extend_from_within(230000..);
        for level in 1..=12 {
            for src in [
                &[][..],
                b"abcdabcdabcdabcdabc",
                &[7; 275],
                &[0; 65536],
                &mixed,
            ] {
                let encoded = super::encode(src, level);
                assert_eq!(
                    lz4_flex::block::decompress(&encoded, src.len()).expect("LZ4 block"),
                    src
                );
            }
        }
    }
}
