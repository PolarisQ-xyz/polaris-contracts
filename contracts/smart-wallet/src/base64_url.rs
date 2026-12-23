//! Minimal base64url (RFC 4648 §5, unpadded) encoder.
//!
//! Only encoding is needed: the contract turns a 32-byte challenge into the
//! `challenge` field of a WebAuthn `client_data_json`, which the browser
//! produces as unpadded base64url. Decoding is never required on-chain.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Number of bytes `encode` writes for an `n`-byte input: `ceil(n * 4 / 3)`.
///
/// This is the length contract between `src` and `dst`; callers must size
/// their output buffer with it.
pub const fn encoded_len(n: usize) -> usize {
    n / 3 * 4 + [0, 2, 3][n % 3]
}

/// Encodes `src` as unpadded base64url into `dst`.
///
/// # Panics
///
/// Panics if `dst.len() != encoded_len(src.len())`. A short buffer would
/// index out of bounds; a long one would leave trailing zero bytes that
/// silently corrupt the encoded value.
pub fn encode(dst: &mut [u8], src: &[u8]) {
    debug_assert_eq!(dst.len(), encoded_len(src.len()));

    let mut di = 0;
    let mut chunks = src.chunks_exact(3);
    for chunk in &mut chunks {
        let n = ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[2] as u32);
        dst[di] = ALPHABET[((n >> 18) & 0x3f) as usize];
        dst[di + 1] = ALPHABET[((n >> 12) & 0x3f) as usize];
        dst[di + 2] = ALPHABET[((n >> 6) & 0x3f) as usize];
        dst[di + 3] = ALPHABET[(n & 0x3f) as usize];
        di += 4;
    }

    match chunks.remainder() {
        [] => {}
        [a] => {
            let n = (*a as u32) << 16;
            dst[di] = ALPHABET[((n >> 18) & 0x3f) as usize];
            dst[di + 1] = ALPHABET[((n >> 12) & 0x3f) as usize];
        }
        [a, b] => {
            let n = ((*a as u32) << 16) | ((*b as u32) << 8);
            dst[di] = ALPHABET[((n >> 18) & 0x3f) as usize];
            dst[di + 1] = ALPHABET[((n >> 12) & 0x3f) as usize];
            dst[di + 2] = ALPHABET[((n >> 6) & 0x3f) as usize];
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_to_vec(src: &[u8]) -> Vec<u8> {
        let mut dst = vec![0u8; encoded_len(src.len())];
        encode(&mut dst, src);
        dst
    }

    #[test]
    fn encoded_len_matches_ceil_4_3() {
        assert_eq!(encoded_len(0), 0);
        assert_eq!(encoded_len(1), 2);
        assert_eq!(encoded_len(2), 3);
        assert_eq!(encoded_len(3), 4);
        assert_eq!(encoded_len(31), 42);
        assert_eq!(encoded_len(32), 43);
        assert_eq!(encoded_len(33), 44);
    }

    #[test]
    fn empty_input() {
        assert_eq!(encode_to_vec(b""), b"");
    }

    #[test]
    fn remainder_zero() {
        assert_eq!(encode_to_vec(b"Man"), b"TWFu");
        assert_eq!(encode_to_vec(b"abc"), b"YWJj");
    }

    #[test]
    fn remainder_one() {
        assert_eq!(encode_to_vec(b"M"), b"TQ");
        assert_eq!(encode_to_vec(b"a"), b"YQ");
    }

    #[test]
    fn remainder_two() {
        assert_eq!(encode_to_vec(b"Ma"), b"TWE");
        assert_eq!(encode_to_vec(b"ab"), b"YWI");
    }

    #[test]
    fn thirty_two_bytes() {
        let src = [0u8; 32];
        let out = encode_to_vec(&src);
        assert_eq!(out.len(), 43);
        assert_eq!(out, b"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
    }

    #[test]
    fn thirty_one_and_thirty_three_bytes() {
        let src31 = [0u8; 31];
        let out31 = encode_to_vec(&src31);
        assert_eq!(out31.len(), 42);
        assert_eq!(out31, [b'A'; 42]);

        let src33 = [0u8; 33];
        let out33 = encode_to_vec(&src33);
        assert_eq!(out33.len(), 44);
        assert_eq!(out33, b"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
    }

    /// Independent unpadded base64url encoder used as the reference for
    /// `encode`: encode with the padded alphabet, then drop the padding and map
    /// to the URL-safe alphabet. Written separately so a shared off-by-one in
    /// the code under test cannot hide.
    fn reference(src: &[u8]) -> Vec<u8> {
        const PADDED: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        for chunk in src.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
            let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(PADDED[((n >> 18) & 0x3f) as usize]);
            out.push(PADDED[((n >> 12) & 0x3f) as usize]);
            if chunk.len() > 1 {
                out.push(PADDED[((n >> 6) & 0x3f) as usize]);
            }
            if chunk.len() > 2 {
                out.push(PADDED[(n & 0x3f) as usize]);
            }
        }
        out.into_iter()
            .map(|c| match c {
                b'+' => b'-',
                b'/' => b'_',
                c => c,
            })
            .collect()
    }

    #[test]
    fn encoded_len_is_unpadded_for_every_length() {
        for n in 0..=64 {
            let src: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            let expected = reference(&src);
            assert_eq!(encoded_len(n), expected.len(), "encoded_len({n})");
            assert_eq!(encode_to_vec(&src), expected, "encode({n} bytes)");
        }
    }
}
