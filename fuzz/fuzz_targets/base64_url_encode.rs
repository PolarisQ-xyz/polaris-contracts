#![no_main]

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use libfuzzer_sys::fuzz_target;
use polaris_smart_wallet::base64_url;

fuzz_target!(|data: &[u8]| {
    // `base64_url::encode` indexes `dst` directly. Size it exactly as the
    // contract does so any out-of-bounds indexing or panic surfaces here.
    let mut dst = vec![0u8; base64_url::encoded_len(data.len())];
    base64_url::encode(&mut dst, data);
    // `encoded_len` rounds up to a padded length; unpadded output is shorter.
    let written = (data.len() * 4 + 2) / 3;
    assert!(dst[written..].iter().all(|&b| b == 0));

    // Compare against the reference URL-safe (no padding) encoding.
    let reference = URL_SAFE_NO_PAD.encode(data);
    assert_eq!(&dst[..written], reference.as_bytes());
});
