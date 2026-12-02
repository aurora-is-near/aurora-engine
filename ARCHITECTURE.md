# Aurora Engine Architecture

## Purpose

Aurora Engine implements Ethereum execution as a smart contract on NEAR. It accepts Ethereum transactions and direct contract calls, executes them with Ethereum semantics, stores EVM state in NEAR contract storage, and translates selected EVM operations into NEAR promises.

The repository also provides a native replay path. The same engine logic can run against RocksDB and a supplied block context, allowing off-chain consumers to reproduce contract state and extract traces without executing the WASM contract.

The design is driven by four constraints:

1. EVM execution and gas behavior must be deterministic and compatible with the selected Ethereum hard fork.
2. Production code must fit a `no_std` WebAssembly contract and interact with NEAR only through host functions.
3. On-chain and standalone execution must share the same business logic.
4. Contract APIs, storage keys, and serialized values must remain backward compatible across upgrades.

## System context

```mermaid
flowchart LR
    Eth["Ethereum clients / relayers"] -->|signed Ethereum transactions| Engine
    Near["NEAR users and contracts"] -->|contract calls and NEP-141 transfers| Engine
    Admin["Owner / key manager"] -->|configuration, upgrades, and admin calls| Engine

    subgraph NearRuntime["NEAR runtime"]
        Engine["Aurora Engine WASM"]
        Storage["NEAR contract storage"]
        Promises["NEAR promises"]
        Engine <--> Storage
        Engine --> Promises
    end

    Promises --> Connector["ETH connector / NEP-141 contracts"]
    Promises --> Router["XCC router subaccounts"]
    Promises --> Other["Other NEAR contracts"]

    ChainData["Indexed NEAR transactions"] --> Standalone["Standalone engine"]
    Standalone <--> RocksDB["Versioned RocksDB state"]
    Standalone --> Traces["Outcomes and EVM traces"]
```

The on-chain contract is authoritative. Standalone execution is a deterministic replay and inspection facility; it does not replace NEAR consensus or contract storage.

## Component model

The workspace is layered so that portable types and runtime traits sit below execution code, while native tools and tests sit above it.

```mermaid
flowchart TD
    Tests["engine-tests / connector tests"] --> Engine
    Tests --> Standalone
    Tests --> TestDoubles["engine-test-doubles"]
    Tests --> Workspace["engine-workspace"]

    Standalone["standalone storage + tracing"] --> Engine["aurora-engine"]
    Engine --> Transactions["engine-transactions"]
    Engine --> Precompiles["engine-precompiles"]
    Engine --> Hashchain["engine-hashchain"]
    Engine --> SDK["engine-sdk"]
    Engine --> Types["engine-types"]

    Transactions --> SDK
    Transactions --> Types
    Precompiles --> Modexp["engine-modexp"]
    Precompiles --> SDK
    Precompiles --> Types
    Hashchain --> SDK
    Hashchain --> Types
    SDK --> Types

    Engine --> EVM["aurora-evm"]
    Transactions --> EVM
    Precompiles --> EVM
    Standalone --> EVM
```

The main responsibilities are:

| Component | Responsibility |
| --- | --- |
| [`engine`](engine/) | Contract entry points, authorization, EVM backend, state application, gas payment/refunds, connector logic, hashchain integration, and XCC coordination. |
| [`engine-types`](engine-types/) | Shared domain types, contract parameters, serialization formats, Ethereum numeric/address wrappers, and persistent storage-key construction. |
| [`engine-sdk`](engine-sdk/) | Abstract runtime interfaces and their NEAR host implementation, plus cryptographic and utility functions used by the engine. |
| [`engine-transactions`](engine-transactions/) | RLP decoding, signature recovery, normalization, and intrinsic/floor gas calculation for supported Ethereum transaction envelopes. |
| [`engine-precompiles`](engine-precompiles/) | Standard Ethereum cryptographic precompiles and Aurora-specific precompiles that expose NEAR context or request cross-contract actions. |
| [`engine-hashchain`](engine-hashchain/) | Optional per-transaction/per-block hashchain and log bloom accumulation. |
| [`engine-modexp`](engine-modexp/) | WASM-friendly modular exponentiation implementation used by the ModExp precompile. |
| [`engine-standalone-storage`](engine-standalone-storage/) | RocksDB-backed historical state, transaction metadata, snapshots, diffs, and an `IO` adapter for replay. |
| [`engine-standalone-tracing`](engine-standalone-tracing/) | Geth-like trace construction from `aurora-evm` tracing events. |
| [`engine-test-doubles`](engine-test-doubles/) | In-memory implementations of runtime abstractions for unit tests. |
| [`engine-workspace`](engine-workspace/) | Typed wrappers for deploying and calling the contract with NEAR sandbox. |
| [`engine-tests`](engine-tests/) | WASM, native, standalone-equivalence, Solidity integration, and gas/benchmark coverage. |

The contracts under [`etc/xcc-router`](etc/xcc-router/) and [`etc/tests`](etc/tests/) are separate Cargo projects rather than root workspace members. Solidity sources and embedded ERC-20 artifacts live under [`etc/eth-contracts`](etc/eth-contracts/).

## Runtime abstraction boundary

Production logic does not call NEAR host functions directly. Production code uses three traits from `engine-sdk`:

- `IO` reads method input, writes method output, and accesses key/value storage. Its `StorageIntermediate` type permits register-backed values to be copied lazily rather than eagerly allocated in WASM.
- `Env` supplies signer, predecessor, current account, block metadata, attached deposit, randomness, and gas information.
- `PromiseHandler` reads callback results and creates, combines, attaches, and returns NEAR promises. `ReadOnlyPromiseHandler` lets precompiles inspect results without gaining promise-creation authority.

[`engine-sdk/src/near_runtime.rs`](engine-sdk/src/near_runtime.rs) implements all three traits for the NEAR host ABI. Tests use fixed environments and in-memory IO. Standalone replay uses an `IO` implementation backed by a historical RocksDB view and an explicit `Env` value.

This boundary is what allows the functions in [`engine/src/contract_methods`](engine/src/contract_methods/) to be shared between the deployed contract and native execution.

Transactions and views share one WASM executor specialization with `Runtime` IO. Engine and contract methods take a separate environment as `&dyn Env`. Connector methods that use their IO as the environment keep the `Env` bound on IO. Precompiles borrow `&dyn ReadOnlyPromiseHandler`. The view methods use `ViewEnv` and supply `Noop` to the promise-result precompile.

## On-chain call flow

1. A `#[no_mangle]` export in [`engine/src/lib.rs`](engine/src/lib.rs) is invoked by NEAR. Exports are compiled only with the `contract` feature.
2. The export creates the zero-sized NEAR `Runtime` adapter and delegates to a generic function in `contract_methods`.
3. The contract method reads raw, Borsh, or JSON input as required, loads `EngineState`, applies pause and authorization checks, and constructs an `Engine` when EVM execution is needed.
4. The `Engine` acts as both the `aurora-evm` `Backend` and `ApplyBackend`. Reads are served from namespaced contract storage with per-execution caches.
5. `aurora-evm` executes with the configured hard-fork rules and the precompile set assembled by `engine-precompiles`.
6. The executor returns account/code/storage changes and logs. `ApplyBackend` persists changes, using checked balance accounting to prevent an unintended increase in ETH supply.
7. Aurora-specific internal logs are interpreted as trusted promise instructions. They are converted through `PromiseHandler` into NEAR calls/callbacks and removed from the user-visible EVM log list. Ordinary EVM logs remain in `SubmitResult`.
8. The result is serialized to the method output. Mutating calls wrapped by the hashchain layer also record the observed input, output, and log bloom when hashchain tracking is enabled.

The contract method layer intentionally returns `Result` rather than panicking. The thin export layer converts an error into the contract's established panic behavior with `sdk_unwrap`.

## Ethereum transaction pipeline

The `submit` and `submit_with_args` methods follow this path:

1. `engine-transactions` parses the EIP-2718 envelope and normalizes Legacy, EIP-2930, EIP-1559, or EIP-7702 fields into `NormalizedEthTransaction`. EIP-4844 is recognized but not executed.
2. Signature recovery determines the EVM sender. The engine validates access policy, chain ID, nonce, fee relationships, intrinsic gas, floor gas, and EIP-specific sender rules. A contract creation is additionally rejected when its init code exceeds the EIP-3860 limit.
3. Gas payment is deducted before execution using the effective gas price or configured silo fixed-gas policy. A contract creation whose `value` is not covered by the remaining balance is rejected at this point, because the EVM would fail it without consuming the nonce, which would make the charged failure replayable.
4. The engine dispatches to either EVM call or contract creation. Access lists and EIP-7702 authorizations are passed to `aurora-evm`.
5. The Osaka EVM configuration and Osaka precompile set are currently selected in [`engine/src/engine.rs`](engine/src/engine.rs). Precompiles can be filtered by stored pause flags.
6. State changes are applied, promise-producing logs are processed, and unused gas is refunded. The priority-fee portion is credited to the relayer address.

Standalone replay uses a block-height-aware compatibility transaction parser so historical transactions continue to reproduce the behavior of the contract version that originally processed them. For the same reason only the contract applies the creation-transaction checks: a creation they reject fails its NEAR receipt, which standalone sync never executes, while creations that earlier contract versions executed are replayed as they were.

## State and persistence

### On-chain key space

[`engine-types/src/storage.rs`](engine-types/src/storage.rs) owns persistent key construction. Current keys begin with a storage-format version byte and a namespace byte (`KeyPrefix`), followed by the namespace-specific key material.

Major namespaces include configuration, nonce, balance, bytecode, EVM storage, address mappings, connector data, XCC data, hashchain state, silo settings, and whitelists. EVM account storage keys include the 20-byte address and 32-byte slot.

Contract storage cannot be enumerated cheaply. Clearing all storage for an EVM account therefore increments an account generation and writes future slots under that generation, making prior slots unreachable without scanning and deleting them.

### Engine configuration

`EngineState` contains the chain ID, owner, upgrade delay, pause state, and optional key manager. It is stored under the configuration namespace with a versioned Borsh representation. Deserialization accepts earlier layouts and performs the established lazy migration to the latest representation.

Adding a field is not a normal struct edit: it requires a new serialized version, conversion logic from older versions, and migration tests. The same caution applies to `KeyPrefix`, contract parameter enums, and any Borsh type stored on-chain or exchanged with callers.

### Standalone history

The standalone storage records block metadata, transaction positions, inputs, outputs, and per-transaction state diffs in RocksDB. An execution can run against state at a particular block and transaction position, produce an in-memory diff, and then either be inspected or committed. Deleted values remain representable in history so earlier states can be reconstructed.

This design supports deterministic replay, snapshot import/export, and comparison of native execution with the state produced by the WASM contract.

## NEAR interoperability

### Token connector

The connector layer maps NEP-141 account IDs and NEP-245 `(account_id, token_id)` pairs to ERC-20 addresses, receives token transfers, deploys embedded ERC-20 bytecode, mints or burns the EVM representation, and schedules calls to the configured ETH connector or token contract. Standard token entry points use their required JSON formats; internal Aurora parameters are generally Borsh encoded.

Both standards share one bridge flow keyed by the Borsh `BridgedToken` enum. NEP-245 mappings are stored as Borsh `(account_id, token_id)` pairs under their own key prefixes, so existing NEP-141 mapping bytes are unchanged. The JSON `Erc20Identifier` selects the standard by its fields: `address`, `account_id`, or `account_id` with `token_id`.

`mt_on_transfer` accepts exactly one token, so each bridge deposit stays one EVM transaction per NEAR receipt. Unlike `ft_on_transfer`, which returns a failed deposit as an unused amount, any `mt_on_transfer` failure fails the receipt and the token contract refunds the transfer.

`deploy_erc20_token` reads NEP-245 metadata with `mt_metadata_base_by_token_id`. Unlike NEP-141, missing or unavailable NEP-245 metadata falls back to the default ERC-20 metadata, while malformed metadata fails before deployment. Mirroring queries the source engine's standard-specific address getter and its metadata getter. The deployment and mirroring callbacks, and `mirror_erc20_token`, also accept the pre-NEP-245 NEP-141 Borsh arguments, so receipts in flight during an upgrade and recorded history still decode.

Standalone replay runs these callbacks and `mt_on_transfer` through the same contract methods on the recorded `raw_input`. Persisted transaction kinds keep legacy callback variants at their original Borsh discriminants and append new ones, so existing records need no migration.

`ExitToNear` resolves an ERC-20 caller through the reverse NEP-141 or NEP-245 mapping. Its EVM input format is unchanged: the NEP-245 token ID comes from storage. It calls `ft_transfer`/`ft_transfer_call` or `mt_transfer`/`mt_transfer_call` accordingly; only the configured NEP-141 wNEAR token can use `near_withdraw`. The base-token branch still uses the configured NEP-141 ETH connector.

With `error_refund`, plain `ft_transfer`/`mt_transfer` and wNEAR unwrap use `TransferCall::None`: a failed promise refunds the full amount, and success does not refund. `ft_transfer_call` uses `TransferCall::Nep141` and reads a single used amount; `mt_transfer_call` uses `TransferCall::Nep245` and reads a one-element used-amount array. Only a successful resolver result with a used amount at most the withdrawn amount permits refunding the unused remainder. A failed or malformed transfer-call result fails the callback without minting: resolver failure does not prove that the preceding transfer was reversed. Such unresolved withdrawals require separate recovery; without `error_refund`, exits do not schedule refunds.

Callback arguments append the `transfer_call` field; old two-field arguments decode with the default `TransferCall::None`, retaining their legacy behavior. Callback mode tag 0 retains that behavior, tag 1 remains NEP-245 settlement, and tag 2 adds NEP-141 settlement. Standalone preserves the old stored transaction tag and raw callback input. New callback records require exactly one promise result and store it for both plain transfers and transfer calls, so their EVM representation uses the same refund calculation as contract execution. Only historical records omit the result and use the legacy representation.

The bytecode embedded by the engine is generated from [`etc/eth-contracts/contracts`](etc/eth-contracts/contracts/) and committed under `etc/eth-contracts/res/`. The `error_refund` feature selects the ERC-20 variant that supports the corresponding refund behavior.

Only the precompile depends on `error_refund`: it decides whether exit callbacks carry refund arguments. The callback and standalone replay settle refunds from those recorded arguments in every build, so replay does not depend on how it was compiled.

### Cross-contract calls

The XCC precompile lets EVM contracts request NEAR calls without exposing unrestricted access to the engine account. It emits a specially structured internal log; the engine recognizes that log, applies XCC funding/router rules, and schedules the permitted promise chain.

Router code and version mappings are managed by owner-controlled factory methods. Per-address router contracts are deployed under subaccounts of the engine account, with wNEAR configuration used for attached-value flows.

### Administrative calls

`admin_call` lets the owner make the engine account send one batch of NEAR actions to another account. Here the caller, not engine code, chooses the receiver, method, and arguments of a promise created by the engine account, so the method is deliberately narrow:

- The input is the JSON-encoded `AdminCallArgs` from `engine-types`. The type can express only transfers and function calls, so deploying code, managing access keys, staking, and creating or deleting accounts fail at deserialization rather than at a runtime check.
- The engine must be running, the predecessor must be the owner, and the call must attach a non-zero deposit, which a function-call access key cannot do.
- The receiver must not be the engine account. A receipt from the engine to itself passes the private-call checks of the engine's own callbacks, and its EVM calls are sent from the engine's address, which is the admin of the bridged ERC-20 contracts.
- Subaccounts of the engine, including XCC routers, are allowed receivers. A router runs `execute` and `schedule` only for its parent, so the owner can act through any router. This is accepted so that funds stuck on a router can be recovered.

The engine logs the validated receiver and actions as compact JSON, then schedules the batch and returns its promise to the caller. The log encodes function-call arguments of up to 512 raw bytes as base64. For longer arguments, it writes `"args":"<omitted: too long>"` and reports the raw byte count in `args_len`. The receipt always carries the full arguments. The method writes no engine state and is not recorded in the hashchain. Standalone replay therefore has no transaction kind for it, like the other owner calls that only schedule a promise (`upgrade`, `attach_full_access_key`).

### Hashchain

Hashchain recording is optional and begins only after the administrative `start_hashchain` flow. The wrappers read the raw input, pass it to each tracked method, and return the output the method gives back to NEAR, so they record exactly the bytes that enter and leave the call. `pause_contract` and `resume_contract` take no input and record an empty one. The engine combines those values with method name and log bloom, accumulates transactions within the NEAR block height, and persists the current hashchain under its own storage namespace.

## Test architecture

The test suite exercises the same behavior at progressively wider boundaries:

| Layer | Main mechanism | Best suited for |
| --- | --- | --- |
| Crate unit tests | In-memory `IO`, fixed `Env`, and test promise handlers | Parsing, arithmetic, storage helpers, precompiles, and focused engine behavior. |
| `AuroraRunner` | Executes the compiled engine WASM through `near-vm-runner` with mocked external storage | Contract ABI, host behavior, gas profiling, and broad EVM integration tests. |
| `StandaloneRunner` | Runs shared engine methods against RocksDB-backed state | Replay behavior and equivalence with the WASM/native runner. |
| `engine-workspace` | Deploys contracts to a real NEAR sandbox through `near-workspaces` | Promises, callbacks, access keys, upgrades, connector flows, and multi-contract behavior. |
| Solidity fixtures | Compiles or loads Solidity contracts and drives them through Ethereum transactions | ERC-20, Uniswap, precompile, and application-level compatibility. |

Many `AuroraRunner` tests also maintain a standalone runner and compare resulting key/value state. This catches divergence between on-chain execution semantics and the replay path.

Standalone connector replay is tested in `engine-tests/src/tests/standalone/sync.rs`; Borsh transaction-kind compatibility fixtures live beside their types in `engine-standalone-storage`.

NEP-245 connector flows are tested in `engine-tests/src/tests/nep245/` against the `etc/tests/mt-token` and `etc/tests/ft-receiver` fixtures. One sandbox test downloads the pinned Defuse release WASM to check exit gas against a real multi-token contract.

The canonical validation tasks and their prerequisites are documented in [`AGENTS.md`](AGENTS.md) and [`README.md`](README.md).

## Build and deployment shape

The root [`Makefile.toml`](Makefile.toml) orchestrates builds:

- `cargo make build` compiles Solidity artifacts, builds `aurora-engine` for `wasm32-unknown-unknown` with `--no-default-features --features contract`, and optimizes the result with `wasm-opt`.
- `cargo make build-test` adds the `integration-test` feature and creates the WASM used by integration tests.
- `cargo make test-workspace-refund` enables `error_refund` in both native tests and the test WASM. The two test modes share the test WASM filename and must run sequentially.
- `cargo make build-xcc-router` builds the separate router contract.
- `cargo make test-flow` prepares Solidity artifacts once, tests the root workspace, and runs the separate XCC router unit tests with default and all features. Formatting checks also cover the router.
- Rust validation/build tasks enforce committed lockfiles, and Solidity tasks share a frozen Yarn dependency installation. WASM builds check that `wasm-opt` is available on `PATH` before compilation.
- Engine builds explicitly use Cargo's resolved workspace target directory; router builds explicitly use `etc/xcc-router/target`. Artifact copying uses these same directories.
- Docker tasks use the pinned contract-builder image and cargo-make version to produce reproducible release binaries.

Release builds enable LTO, a single codegen unit, overflow checks, abort-on-panic, and symbol stripping. The production artifact is `bin/aurora-engine.wasm`.

## Change placement guide

- Add or change a NEAR entry point in `engine/src/lib.rs`, but keep its reusable implementation in the appropriate `engine/src/contract_methods/` module.
- Put contract inputs, outputs, and shared wire types in `engine-types`; explicitly decide whether their format is Borsh, JSON, RLP, or Ethereum ABI.
- Add runtime-dependent behavior through an `engine-sdk` abstraction rather than a direct host call in core execution code.
- Add transaction envelope parsing and normalization in `engine-transactions`, then integrate it into the engine's common validation pipeline.
- Implement a precompile in `engine-precompiles`, register it in the appropriate hard-fork constructor, and cover address, gas, output, and failure semantics.
- Put EVM account/state reads and writes behind the helpers in `engine/src/engine.rs` and the key constructors in `engine-types/src/storage.rs`.
- Update standalone message decoding and compatibility logic whenever an on-chain method or historical input format affects replay.
- Use `engine-tests` for behavior spanning crates or runtimes; use `engine-workspace` when actual NEAR receipts or callbacks are part of the behavior.

## Architectural invariants

- On-chain and standalone execution must produce equivalent EVM state for the same ordered inputs and environment.
- Only validated engine-owned encodings may cause the engine account to create privileged NEAR promises. The single caller-defined path is the owner-only `admin_call`, which is limited to transfers and function calls and never targets the engine account itself.
- Persistent keys and serialized layouts are append-only compatibility surfaces unless accompanied by an explicit migration.
- EVM state application must not create ETH except through an authorized mint/bridge path.
- Gas charging, refunding, and relayer rewards use checked arithmetic and must remain consistent across success, revert, and error paths.
- `no_std` support and explicit feature selection are part of the production architecture, not optional portability work.
- Public contract methods remain thin adapters; business logic stays testable through generic runtime traits.
