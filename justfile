# Build/test recipes for polaris-contracts.
#
# The wasm must be built before `cargo test`: these test modules embed sibling
# contracts' release wasm from target/ with `include_bytes!`, a file dependency
# Cargo's own build graph does not know about:
#   contracts/vault/src/test.rs                 polaris_market.wasm
#   contracts/smart-wallet-factory/src/test.rs  polaris_smart_wallet.wasm,
#                                               polaris_mock_lazer.wasm
# The wasm builds themselves don't depend on each other's output.
# That rule lives here, once; CI and the docs call these recipes.

target := "wasm32v1-none"
market := "polaris-market"
rest := "-p polaris-mock-lazer -p polaris-mock-redstone -p polaris-smart-wallet -p polaris-smart-wallet-factory -p polaris-vault -p polaris-perpetual"

# Build every contract's release wasm.
build-wasm:
    cargo build --release --target {{target}} -p {{market}}
    cargo build --release --target {{target}} {{rest}}

# Build the diagnostic (release-with-logs) wasm.
build-wasm-logs:
    cargo build --profile release-with-logs --target {{target}} -p {{market}}
    cargo build --profile release-with-logs --target {{target}} {{rest}}

# Run the workspace test suite (builds the wasm it needs first).
test: build-wasm
    cargo test --workspace

# Print sha256 hashes of the release wasm artifacts.
hashes: build-wasm
    shasum -a 256 target/{{target}}/release/*.wasm

# Everything CI runs.
ci: test build-wasm-logs hashes
