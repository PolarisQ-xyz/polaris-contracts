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
    let contract = client_data_json::parse(data);
    let reference = serde_json::from_slice::<Reference>(data);
    if let (Ok(contract), Ok(reference)) = (contract, reference) {
        assert_eq!(unescape(contract.type_), reference.type_);
        assert_eq!(unescape(contract.challenge), reference.challenge);
        assert_eq!(unescape(contract.origin), reference.origin);
    }
});
