#![no_main]

//! Duplicate checked keys, e.g. `{"origin":"good","origin":"evil"}`.
//!
//! Which duplicate wins? Neither: the contract parser rejects the document.
//! (A browser's `JSON.parse` keeps the last one, so accepting either value
//! on-chain could disagree with an off-chain verifier.)

use libfuzzer_sys::fuzz_target;

#[allow(dead_code)]
#[path = "../../contracts/smart-wallet/src/client_data_json.rs"]
mod client_data_json;

const KEYS: [&str; 3] = ["type", "challenge", "origin"];

fuzz_target!(|input: (u8, u8, String, String)| {
    let (key, position, first, second) = input;
    let duplicate = KEYS[key as usize % KEYS.len()];

    let mut fields: Vec<(&str, &str)> = KEYS.iter().map(|k| (*k, first.as_str())).collect();
    let render = |fields: &[(&str, &str)]| {
        let body: Vec<String> = fields
            .iter()
            .map(|(k, v)| format!("\"{k}\":{}", serde_json::to_string(v).unwrap()))
            .collect();
        format!("{{{}}}", body.join(","))
    };

    // Control: without the duplicate the same document is accepted.
    assert!(client_data_json::parse(render(&fields).as_bytes()).is_ok());

    fields.insert(position as usize % (fields.len() + 1), (duplicate, &second));
    let json = render(&fields);
    assert!(
        client_data_json::parse(json.as_bytes()).is_err(),
        "duplicate `{duplicate}` accepted: {json}"
    );
});
