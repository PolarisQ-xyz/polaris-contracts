# Note to maintainers: ClientDataJsonParseError test coverage (#21)

`contracts/smart-wallet/src/test.rs` already contains
`malformed_client_data_json_rejected`, which feeds `CDJ_TRUNCATED`,
`CDJ_NON_STRING_CHALLENGE` and `CDJ_MISSING_ORIGIN` through `check_auth` and
asserts `Err(Ok(Error::ClientDataJsonParseError))`. That is exactly what #21
asks for, so no new test was added here.

Caveats:

- The same block (constants, helpers and tests) appears three times in
  `test.rs`, which PR #322 addresses. Until it merges the file defines
  duplicate items and will not compile.
- `contracts/smart-wallet/src/lib.rs` contains a literal
  `/* ... truncated 2794 chars ... */` marker at line 275, so the crate cannot
  build until that section is restored. Neither file was edited here.
- Not covered (and not added, as the oversize path sits in the truncated
  section): a `client_data_json` longer than the 1024-byte buffer, which the
  `Signature` doc says also returns `ClientDataJsonParseError`.

Nothing was compiled or run when writing this note.
