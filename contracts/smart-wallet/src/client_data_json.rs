//! The wallet's `client_data_json` parser. Kept free of `soroban-sdk` so the
//! fuzz targets in `fuzz/` can compile this exact file.

#[derive(serde::Deserialize)]
pub struct ClientDataJson<'a> {
    #[serde(rename = "type")]
    pub type_: &'a str,
    pub challenge: &'a str,
    pub origin: &'a str,
    /// Absent in older browsers, which only allowed same-origin prompts.
    #[serde(rename = "crossOrigin", default)]
    pub cross_origin: bool,
}

/// Parses the checked fields. String values are returned as they appear in
/// the input: escape sequences are *not* decoded. A repeated checked key is
/// an error, so neither duplicate wins.
pub fn parse(input: &[u8]) -> Result<ClientDataJson<'_>, serde_json_core::de::Error> {
    serde_json_core::de::from_slice(input).map(|(parsed, _)| parsed)
}
