#![no_main]

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use libfuzzer_sys::fuzz_target;
use polaris_smart_wallet::base64_url;

// Compiled straight from the contract's source: the module is private to
// `polaris-smart-wallet` and has no dependencies, so this fuzzes the real code
// without widening the contract's API or building the Soroban SDK.
#[path = "../../contracts/smart-wallet/src/base64_url.rs"]
mod base64_url;

fuzz_target!(|data: &[u8]| {
    // Size `dst` exactly as the contract does.
    let mut dst = vec![0u8; base64_url::encoded_len(data.len())];
    base64_url::encode(&mut dst, data);

    // Compare all of `dst`, so a wrong `encoded_len` (which leaves trailing
    // zero bytes) fails as well as a wrong encoding.
    assert_eq!(dst, URL_SAFE_NO_PAD.encode(data).as_bytes());
});
