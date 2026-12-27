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
    cargo build --locked --release --target {{target}} -p {{market}}
    cargo build --locked --release --target {{target}} {{rest}}

# Build the diagnostic (release-with-logs) wasm.
build-wasm-logs:
    cargo build --locked --profile release-with-logs --target {{target}} -p {{market}}
    cargo build --locked --profile release-with-logs --target {{target}} {{rest}}

# Run the workspace test suite (builds the wasm it needs first).
test: build-wasm
    cargo test --locked --workspace

# Print sha256 hashes of the release wasm artifacts.
hashes: build-wasm
    shasum -a 256 target/{{target}}/release/*.wasm

# Format the whole workspace.
fmt:
    cargo fmt --all

# Check formatting without modifying files.
fmt-check:
    cargo fmt --all -- --check

# Run clippy across the workspace, denying warnings (builds wasm first).
lint: build-wasm
    cargo clippy --workspace --all-targets -- -D warnings

# Build the fuzz targets with nightly cargo-fuzz.
fuzz-build:
    cd fuzz && cargo +nightly fuzz build

# Audit dependencies for known vulnerabilities.
audit:
    cargo audit

# Verify deployed contracts' on-chain wasm hashes against release hashes.
# Usage: just verify-deployment <network>
verify-deployment network:
    scripts/verify-deployment.sh {{network}}

# Everything CI runs.
ci: fmt-check build-wasm-logs hashes
    POLARIS_REQUIRE_SPEC_CHECK=1 just test
