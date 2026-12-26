#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../contracts/smart-wallet/src/client_data_json.rs"]
mod client_data_json;

/// The contract rejects anything longer before parsing.
const MAX_CLIENT_DATA_JSON_LEN: usize = 1024;

/// Reference view of the same fields; owned, so serde_json decodes escapes.
#[derive(serde::Deserialize)]
struct Reference {
    #[serde(rename = "type")]
    type_: String,
    challenge: String,
    origin: String,
}

/// Decodes the escapes the contract parser leaves in place.
fn unescape(raw: &str) -> String {
    serde_json::from_str(&format!("\"{raw}\"")).expect("serde_json accepted this string in context")
}

// Whenever both parsers accept, the checked fields must agree once escapes are
// decoded. One-sided acceptance is not a failure: serde-json-core is
// intentionally laxer about ignored values and control characters, does not
// decode escaped keys, and only serde_json accepts a struct as an array.
fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_CLIENT_DATA_JSON_LEN {
        return;
    }

    let mut buf = [0u8; CDJ_BUF_LEN];
    buf[..data.len()].copy_from_slice(data);
    let input = &buf[..data.len()];

    // Primary parse with the same library the contract uses.
    let core_result: Result<(ClientDataJson, usize), _> = from_slice(input);

    // Reference parse with serde_json.
    let ref_result: Result<ClientDataJson, _> = serde_json::from_slice(input);

    match (core_result, ref_result) {
        (Ok((core, _)), Ok(reference)) => {
            // Both parsers accepted: fields must agree.
            assert_eq!(core.ty, reference.ty);
            assert_eq!(core.challenge, reference.challenge);
            assert_eq!(core.origin, reference.origin);
        }
        (Err(_), Err(_)) => {}
        // Divergence between the contract parser and the reference parser is
        // exactly the class of bug this target exists to surface.
        (Ok(_), Err(_)) | (Err(_), Ok(_)) => {
            panic!("serde_json_core and serde_json disagree on CDJ parse");
        }
    }
});
