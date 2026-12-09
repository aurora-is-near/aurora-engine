//! # alt-bn-256 precompiles tests
//!
//! Tests based on parse data from:
//! <https://github.com/ethereum/execution-spec-tests/releases/tag/pectra-devnet-5%40v1.2.0>
//! for Prague hard fork.
//!
//! Tests based on parsed `execution-spec-tests`
//! data for `alt-bn-256` precompiles but distilled to input/output data only.
//!
//! Full EVM state tests has only limited count. As we can't send big bunch of test
//! cases to NEAR VM, as it's extremely expensive operation from time
//! consumption point of view.
//!
//! JSON test data set fully represents all tests from `execution-spec-tests` for
//! `alt-bn-128` precompiles. We run this test in standalone manner.

use aurora_engine_precompiles::Istanbul;
use aurora_engine_precompiles::Precompile;
use aurora_engine_precompiles::alt_bn256::{Bn256Add, Bn256Mul, Bn256Pair};
use aurora_engine_transactions::legacy::TransactionLegacy;
use aurora_engine_types::parameters::engine::TransactionStatus;
use near_primitives_core::gas::Gas;

use crate::prelude::{Address, H160, U256, Wei};
use crate::tests::sanity::initialize_transfer;
use crate::utils;

/// Precompile input and output data struct
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PrecompileStandaloneData {
    pub input: String,
    pub output: String,
}

/// JSON distilled data for precompile tests.
/// It contains input data for precompile and expected
/// output after precompile execution.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PrecompileStandalone {
    pub precompile_data: Vec<PrecompileStandaloneData>,
}

impl PrecompileStandalone {
    fn new(data: &str) -> Self {
        serde_json::from_str(data).unwrap()
    }
}

/// Run precompile with specific input data from the file.
/// It executes precompile it two ways: run directly and check result with expected output
fn run_alt_bn128(precompile: &impl Precompile, address: Address, data: &str, gas_limit: u64) {
    for data in PrecompileStandalone::new(data).precompile_data {
        let input = hex::decode(data.input).unwrap();
        let output = hex::decode(data.output).unwrap();

        let ctx = aurora_evm::Context {
            address: H160::default(),
            caller: H160::default(),
            apparent_value: U256::zero(),
        };
        // Run precompile directly with specific input and validate output result
        let standalone_result = precompile.run(&input, None, &ctx, false).unwrap();
        assert_eq!(standalone_result.output, output);

        check_wasm_submit(address, input, &output, gas_limit);
    }
}

/// Submit transaction to precompile address and check result with expected output.
#[track_caller]
fn check_wasm_submit(address: Address, input: Vec<u8>, expected_output: &[u8], gas_limit: u64) {
    let (mut runner, mut signer, _) = initialize_transfer();
    runner.context.prepaid_gas = Gas::MAX;

    let (submit_res, wasm_result) = runner
        .submit_with_signer_profiled(&mut signer, |nonce| TransactionLegacy {
            nonce,
            gas_price: U256::zero(),
            gas_limit: u64::MAX.into(),
            to: Some(address),
            value: Wei::zero(),
            data: input,
        })
        .unwrap();

    assert_gas_bound(wasm_result.all_gas(), gas_limit);
    assert_eq!(expected_output, utils::unwrap_success_slice(&submit_res));
}

/// Checks if `total_gas` is within 1 `GGas` of `ggas_bound`.
#[track_caller]
fn assert_gas_bound(total_gas: u64, bound_ggas: u64) {
    const GIGA: i128 = 1_000_000_000;
    let total_gas: i128 = total_gas.into();
    let bound_gas: i128 = i128::from(bound_ggas) * GIGA;

    assert!(
        total_gas <= bound_gas,
        "total: {} > bound: {bound_ggas} GGas",
        total_gas / GIGA
    );
}

#[test]
fn test_alt_bn128_add() {
    run_alt_bn128(
        &Bn256Add::<Istanbul>::new(),
        Bn256Add::<Istanbul>::ADDRESS,
        include_str!("res/alt_bn_128/bn256_add.json"),
        3590, // 3.590 TGas
    );
}

#[test]
fn test_alt_bn128_mul() {
    run_alt_bn128(
        &Bn256Mul::<Istanbul>::new(),
        Bn256Mul::<Istanbul>::ADDRESS,
        include_str!("res/alt_bn_128/bn256_mul.json"),
        10380, // 10.380 GGas
    );
}

#[test]
fn test_alt_bn128_pairing() {
    run_alt_bn128(
        &Bn256Pair::<Istanbul>::new(),
        Bn256Pair::<Istanbul>::ADDRESS,
        include_str!("res/alt_bn_128/bn256_pairing.json"),
        58400, // 58.400 TGas
    );
}

/// The modulus of the base field.
const FQ_MODULUS: &str = "30644e72e131a029b85045b68181585d97816a916871ca8d3c208c16d87cfd47";

/// The generator of `G1`.
const G1: &str = "\
    0000000000000000000000000000000000000000000000000000000000000001\
    0000000000000000000000000000000000000000000000000000000000000002";

/// A point that is not on the curve.
const G1_NOT_ON_CURVE: &str = "\
    0000000000000000000000000000000000000000000000000000000000000001\
    0000000000000000000000000000000000000000000000000000000000000001";

/// The generator of `G2`.
const G2: &str = "\
    198e9393920d483a7260bfb731fb5d25f1aa493335a9e71297e485b7aef312c2\
    1800deef121f1e76426a00665e5c4479674322d4f75edadd46debd5cd992f6ed\
    090689d0585ff075ec9e99ad690c3395bc4b313370b38ef355acdadcd122975b\
    12c85ea5db8c6deb4aab71808dcb408fe3d1e7690c43d37b4ce6cc0166fa7daa";

/// A point of the twist with `x = 1` that is not in `G2`.
const G2_NOT_IN_SUBGROUP: &str = "\
    0000000000000000000000000000000000000000000000000000000000000000\
    0000000000000000000000000000000000000000000000000000000000000001\
    0d1271953ed9ea0836846e70a1934187998c7f790cb4d7511b7f8da82de048a4\
    2869111d5381f072f8e2728fdb825a51aadd70e52c9830e9ab4b871c0531f1bb";

const ERR_NOT_A_MEMBER: &str = "ERR_BN_FIELD_POINT_NOT_A_MEMBER";
const ERR_INVALID_POINT: &str = "ERR_BN_AFFINE_G_FAILED_TO_CREATE";

fn word(value: u8) -> String {
    format!("{value:064x}")
}

/// An invalid point must fail the precompile and nothing else. The NEAR host functions abort the
/// whole receipt on such input, so the contract has to reject it before calling them. The runner
/// also checks that the standalone engine returns the same result.
#[test]
fn test_alt_bn128_invalid_points() {
    let add = Bn256Add::<Istanbul>::ADDRESS;
    let mul = Bn256Mul::<Istanbul>::ADDRESS;
    let pair = Bn256Pair::<Istanbul>::ADDRESS;
    let g2_not_on_curve = [G1_NOT_ON_CURVE, G1_NOT_ON_CURVE].concat();
    let g2_out_of_field = [FQ_MODULUS, &G2[64..]].concat();

    let cases = [
        (add, [G1_NOT_ON_CURVE, G1].concat(), ERR_INVALID_POINT),
        (add, [G1, G1_NOT_ON_CURVE].concat(), ERR_INVALID_POINT),
        // The input is padded with zeros, that is with the point at infinity.
        (add, G1_NOT_ON_CURVE.to_string(), ERR_INVALID_POINT),
        (add, [FQ_MODULUS, &word(0), G1].concat(), ERR_NOT_A_MEMBER),
        (add, [G1, &word(1), FQ_MODULUS].concat(), ERR_NOT_A_MEMBER),
        (mul, [G1_NOT_ON_CURVE, &word(2)].concat(), ERR_INVALID_POINT),
        (mul, G1_NOT_ON_CURVE.to_string(), ERR_INVALID_POINT),
        (
            mul,
            [&word(0), FQ_MODULUS, &word(2)].concat(),
            ERR_NOT_A_MEMBER,
        ),
        (pair, [G1_NOT_ON_CURVE, G2].concat(), ERR_INVALID_POINT),
        (pair, [G1, &g2_not_on_curve].concat(), ERR_INVALID_POINT),
        (pair, [G1, G2_NOT_IN_SUBGROUP].concat(), ERR_INVALID_POINT),
        (pair, [G1, &g2_out_of_field].concat(), ERR_NOT_A_MEMBER),
        (pair, [FQ_MODULUS, &word(0), G2].concat(), ERR_NOT_A_MEMBER),
        // Points at infinity do not hide an invalid point in the same pair.
        (
            pair,
            [&word(0), &word(0), G2_NOT_IN_SUBGROUP].concat(),
            ERR_INVALID_POINT,
        ),
        (
            pair,
            [G1_NOT_ON_CURVE, &word(0).repeat(4)].concat(),
            ERR_INVALID_POINT,
        ),
        // The first invalid element defines the error.
        (
            pair,
            [G1, G2, G1, G2_NOT_IN_SUBGROUP].concat(),
            ERR_INVALID_POINT,
        ),
        (
            pair,
            [G1_NOT_ON_CURVE, G2, G1, &g2_out_of_field].concat(),
            ERR_INVALID_POINT,
        ),
        (
            pair,
            [G1, &g2_out_of_field, G1_NOT_ON_CURVE, G2].concat(),
            ERR_NOT_A_MEMBER,
        ),
    ];

    let (mut runner, mut signer, _) = initialize_transfer();
    let sender = utils::address_from_secret_key(&signer.secret_key);

    for (address, input, expected) in cases {
        let data = hex::decode(&input).unwrap();
        let result = runner
            .submit_with_signer(&mut signer, |nonce| TransactionLegacy {
                nonce,
                gas_price: U256::zero(),
                gas_limit: u64::MAX.into(),
                to: Some(address),
                value: Wei::zero(),
                data,
            })
            .unwrap();

        assert_eq!(
            result.status,
            TransactionStatus::Other(expected.into()),
            "precompile {address:?} with input {input}"
        );
    }

    // Every transaction was executed and took its nonce.
    assert_eq!(runner.get_nonce(sender), signer.nonce.into());
}

/// A contract that calls a precompile with an invalid point sees a failed call and continues.
#[test]
fn test_alt_bn128_invalid_point_in_subcall() {
    // mstore(0x00, 1)
    // mstore(0x20, 1)
    // mstore(0x00, staticcall(10000, 0x06, 0x00, 0x80, 0x80, 0x40))
    // return(0x00, 0x20)
    const CODE: &str = "\
        6001600052\
        6001602052\
        6040608060806000600661271\
        0fa600052\
        60206000f3";

    let (mut runner, mut signer, _) = initialize_transfer();
    let result = runner
        .submit_with_signer(&mut signer, |nonce| {
            utils::create_deploy_transaction(hex::decode(CODE).unwrap(), nonce)
        })
        .unwrap();
    let contract = Address::try_from_slice(utils::unwrap_success_slice(&result)).unwrap();

    let result = runner
        .submit_with_signer(&mut signer, |nonce| TransactionLegacy {
            nonce,
            gas_price: U256::zero(),
            gas_limit: 100_000.into(),
            to: Some(contract),
            value: Wei::zero(),
            data: Vec::new(),
        })
        .unwrap();

    assert_eq!(utils::unwrap_success_slice(&result), [0u8; 32]);
}
