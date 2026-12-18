#![no_main]

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use libfuzzer_sys::fuzz_target;

#[allow(dead_code)]
#[path = "../../contracts/smart-wallet/src/base64_url.rs"]
mod base64_url;

fuzz_target!(|data: &[u8]| {
    // `base64_url::encode` indexes `dst` without bounds checks against
    // `src.len()`. Exercise it with exactly matching src/dst sizes so any
    // out-of-bounds indexing or panic surfaces here.
    let src_len = data.len();
    let dst_len = base64_url::encoded_len(src_len);
    let mut dst = vec![0u8; dst_len];

    base64_url::encode(&mut dst, data);

    // Compare against the reference URL-safe (no padding) encoding.
    let reference = URL_SAFE_NO_PAD.encode(data);
    assert_eq!(dst.as_slice(), reference.as_bytes());
});
