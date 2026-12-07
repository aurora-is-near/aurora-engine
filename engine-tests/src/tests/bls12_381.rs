//! # BLS12-381 precompiles tests
//!
//! Tests bases on parse data from:
//! <https://github.com/ethereum/execution-spec-tests/releases/tag/pectra-devnet-5%40v1.2.0>
//! for Prague hard fork.
//!
//! To generate test cases created special tool for dump data:
//! <https://github.com/aurora-is-near/sputnikvm/pull/78>
//! It generates full EVM state for transaction execution from `execution-spec-tests`
//! for BLS12-381 precompiles.
//!
//! Second kind of tests is `standalone`. It based on parsed `execution-spec-tests`
//! data for BLS12-381 precompiles but distilled to input/output data only.
//!
//! Full EVM state tests has only limited count. As we can't send big bunch of test
//! cases to NEAR VM, as it's extremely expensive operation from time
//! consumption point of view.
//!
//! Standalone data set fully represents all tests from `execution-spec-tests` for
//! BLS12-381 precompiles. We run this test in standalone manner.

use aurora_engine_precompiles::Precompile;
use aurora_engine_precompiles::bls12_381;
use aurora_engine_transactions::eip_2930;
use aurora_engine_transactions::eip_2930::{AccessTuple, Transaction2930};
use aurora_engine_transactions::legacy::TransactionLegacy;
use aurora_engine_types::borsh::BorshDeserialize;
use aurora_engine_types::parameters::engine::{SubmitResult, TransactionStatus};
use aurora_evm::backend::MemoryAccount;
use libsecp256k1::SecretKey;
use near_primitives_core::types::Gas;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::{fs, iter};

use crate::prelude::{Address, H160, H256, U256, Wei};
use crate::tests::sanity::initialize_transfer;
use crate::utils;

/// State test dump data struct for fully reproducing execution flow
/// with input & output and before & after state data.
#[allow(dead_code)]
#[derive(Default, Debug, Clone, serde::Deserialize)]
pub struct StateTestsDump {
    pub state: BTreeMap<H160, MemoryAccount>,
    pub caller: H160,
    pub gas_price: U256,
    pub effective_gas_price: U256,
    pub caller_secret_key: H256,
    pub used_gas: u64,
    pub state_hash: H256,
    pub result_state: BTreeMap<H160, MemoryAccount>,
    pub to: H160,
    pub value: U256,
    pub data: Vec<u8>,
    pub gas_limit: u64,
    pub access_list: Vec<(H160, Vec<H256>)>,
}

impl StateTestsDump {
    /// Transform `access_list` from test case data.
    fn get_access_list(&self) -> Vec<AccessTuple> {
        let al = self.access_list.clone();
        al.iter()
            .map(|(address, key)| AccessTuple {
                address: *address,
                storage_keys: key.clone(),
            })
            .collect()
    }

    /// Read State tests data from directory that contains JSON files
    /// with specific test cases for precompile.
    /// Return parsed state tests dump data for precompile.
    fn read_test_case(path: &str) -> Vec<Self> {
        fs::read_dir(path)
            .expect("Read source test directory failed")
            .map(|entry| entry.unwrap().path())
            .filter(|entry| fs::metadata(entry).unwrap().is_file())
            .filter(|entry| {
                let file_name = entry.file_name().unwrap();
                std::path::Path::new(file_name)
                    .extension()
                    .unwrap()
                    .to_str()
                    == Some("json")
            })
            .map(|entry| fs::read_to_string(entry).unwrap())
            .map(|data| serde_json::from_str(&data).unwrap())
            .collect::<Vec<_>>()
    }
}

/// Precompile input and output data struct
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PrecompileStandaloneData {
    pub input: String,
    pub output: String,
}

/// Standalone data for precompile tests.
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

/// Get secret key from hash
fn get_secret_key(hash: H256) -> SecretKey {
    let mut secret_key = [0; 32];
    secret_key.copy_from_slice(hash.as_bytes());
    SecretKey::parse(&secret_key).expect("Unable to parse secret key")
}

/// Read test cases from directory, fill blockchain state
/// and send transaction that execute logic that touch precompile
/// logic. To validate correctness we check transaction status and
/// EVM gas consumption. We don't validate result state as it's extremely
/// expensive operation from execution time point. Most important part
/// of test case execution is controlled NEAR gas consumption.
fn run_bls12_381_transaction_call(path: &str) {
    for test_case in StateTestsDump::read_test_case(path) {
        // To avoid NEAR gas limit exceed exception
        if test_case.data.len() > 800 {
            continue;
        }

        let mut runner = utils::deploy_runner();
        runner.standalone_runner = None;
        // Get caller secret key
        let sk = get_secret_key(test_case.caller_secret_key);
        for (address, account) in &test_case.state {
            runner.create_address_with_code(
                Address::new(*address),
                Wei::new(account.balance),
                account.nonce,
                account.code.clone(),
            );
        }
        let transaction = Transaction2930 {
            chain_id: runner.chain_id,
            nonce: U256::zero(),
            gas_price: test_case.gas_price,
            gas_limit: test_case.gas_limit.into(),
            to: Some(Address::new(test_case.to)),
            value: Wei::new(test_case.value),
            data: test_case.data.clone(),
            access_list: test_case.get_access_list(),
        };
        let signed_tx = utils::sign_access_list_transaction(transaction.clone(), &sk);
        let tx_bytes: Vec<u8> = iter::once(eip_2930::TYPE_BYTE)
            .chain(rlp::encode(&signed_tx))
            .collect();
        let outcome = runner
            .call(utils::SUBMIT, "relay.aurora", tx_bytes)
            .unwrap();
        let result =
            SubmitResult::try_from_slice(&outcome.return_data.as_value().unwrap()).unwrap();
        assert!(result.status.is_ok());

        if result.gas_used == test_case.used_gas {
            assert_eq!(result.gas_used, test_case.used_gas);
        } else {
            // TODO: this test cases data skipped for test `test_bls12_381_g1_add`:
            // <https://github.com/near/nearcore/issues/12928>
            let hex_data = hex::encode(transaction.data);
            assert!(
                hex_data
                    == "00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000020000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002"
                    || hex_data
                        == "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001a0111ea397fe69a4b1ba7b6434bacd764774b84f38512bf6730d2a0f6b0f6241eabfffeb153ffffb9feffffffffaaa9"
            );
        }
    }
}

/// Run precompile with specific input data from the file.
/// It executes precompile it two ways:
///   1. Run directly and check result with expected output
///   2. Call transaction and validation expected output. To avoid NEAR gas limit errors
///      we only send input with limited expected size.
fn run_bls12_381_standalone(precompile: &impl Precompile, address: Address, data: &str) {
    for data in PrecompileStandalone::new(data).precompile_data {
        // TODO: this tests case skipping related to:
        // <https://github.com/near/nearcore/issues/12928>
        if &data.input
            == "00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000020000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002"
        {
            continue;
        }
        // TODO: this tests case skipping related to:
        // <https://github.com/near/nearcore/issues/12928>
        if data.input
            == "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001a0111ea397fe69a4b1ba7b6434bacd764774b84f38512bf6730d2a0f6b0f6241eabfffeb153ffffb9feffffffffaaa9"
        {
            continue;
        }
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

        // To avoid NEAR gas error "GasLimit" it makes sense to limit input size.
        if input.len() < 300000 {
            check_wasm_submit(address, input, &output);
        }
    }
}

/// Submit transaction to precompile address and check result with expected output.
fn check_wasm_submit(address: Address, input: Vec<u8>, expected_output: &[u8]) {
    let (mut runner, mut signer, _) = initialize_transfer();
    runner.context.prepaid_gas = Gas::MAX;

    let wasm_result = runner
        .submit_with_signer_profiled(&mut signer, |nonce| TransactionLegacy {
            nonce,
            gas_price: U256::zero(),
            gas_limit: u64::MAX.into(),
            to: Some(address),
            value: Wei::zero(),
            data: input,
        })
        .unwrap();

    // If `expected_output` is empty, the transaction is expected to fail.
    if expected_output.is_empty() {
        assert!(wasm_result.0.status.is_fail());
    } else {
        assert_eq!(expected_output, utils::unwrap_success_slice(&wasm_result.0));
    }
}

#[test]
fn test_bls12_381_g1_add() {
    run_bls12_381_transaction_call("src/tests/res/bls/bls12_381_g1_add/");
}

#[test]
fn test_bls12_381_g1_mul() {
    run_bls12_381_transaction_call("src/tests/res/bls/bls12_381_g1_mul/");
}

#[test]
fn test_bls12_381_g2_add() {
    run_bls12_381_transaction_call("src/tests/res/bls/bls12_381_g2_add/");
}

#[test]
fn test_bls12_381_g2_mul() {
    run_bls12_381_transaction_call("src/tests/res/bls/bls12_381_g2_mul/");
}

#[test]
fn test_bls12_381_pairing() {
    run_bls12_381_transaction_call("src/tests/res/bls/bls12_381_pair/");
}

#[test]
fn test_bls12_381_map_fp_to_g1() {
    run_bls12_381_transaction_call("src/tests/res/bls/bls12_381_map_fp_to_g1/");
}

#[test]
fn test_bls12_381_map_fp2_to_g2() {
    run_bls12_381_transaction_call("src/tests/res/bls/bls12_381_map_fp2_to_g2/");
}

#[test]
fn test_bls12_381_g1_add_standalone() {
    run_bls12_381_standalone(
        &bls12_381::BlsG1Add,
        bls12_381::BlsG1Add::ADDRESS,
        include_str!("res/bls/standalone/bls12_381_g1_add.json"),
    );
}

#[test]
fn test_bls12_381_g1_mul_standalone() {
    run_bls12_381_standalone(
        &bls12_381::BlsG1Msm,
        bls12_381::BlsG1Msm::ADDRESS,
        include_str!("res/bls/standalone/bls12_381_g1_mul.json"),
    );
}

#[test]
fn test_bls12_381_g2_add_standalone() {
    run_bls12_381_standalone(
        &bls12_381::BlsG2Add,
        bls12_381::BlsG2Add::ADDRESS,
        include_str!("res/bls/standalone/bls12_381_g2_add.json"),
    );
}

#[test]
fn test_bls12_381_g2_mul_standalone() {
    run_bls12_381_standalone(
        &bls12_381::BlsG2Msm,
        bls12_381::BlsG2Msm::ADDRESS,
        include_str!("res/bls/standalone/bls12_381_g2_mul.json"),
    );
}

#[test]
fn test_bls12_381_pair_standalone() {
    run_bls12_381_standalone(
        &bls12_381::BlsPairingCheck,
        bls12_381::BlsPairingCheck::ADDRESS,
        include_str!("res/bls/standalone/bls12_381_pair.json"),
    );
}

#[test]
fn test_bls12_381_map_fp_to_g1_standalone() {
    run_bls12_381_standalone(
        &bls12_381::BlsMapFpToG1,
        bls12_381::BlsMapFpToG1::ADDRESS,
        include_str!("res/bls/standalone/bls12_381_map_fp_to_g1.json"),
    );
}

#[test]
fn test_bls12_381_map_fp2_to_g2_standalone() {
    run_bls12_381_standalone(
        &bls12_381::BlsMapFp2ToG2,
        bls12_381::BlsMapFp2ToG2::ADDRESS,
        include_str!("res/bls/standalone/bls12_381_map_fp2_to_g2.json"),
    );
}

/// EELS vector test cases for EIP-2537
/// JSON sources: <https://github.com/ethereum/execution-specs/tree/forks/amsterdam/tests/prague/eip2537_bls_12_381_precompiles/vectors>
mod vectors {
    use crate::tests::bls12_381::check_wasm_submit;
    use aurora_engine_precompiles::Precompile;
    use aurora_engine_precompiles::bls12_381::BlsG2Msm;
    use aurora_engine_types::types::Address;
    use aurora_engine_types::{H160, U256};
    use serde::Deserialize;

    fn deserialize_hex<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s: String = Deserialize::deserialize(deserializer)?;
        hex::decode(&s).map_err(serde::de::Error::custom)
    }

    fn deserialize_hex_option<'de, D>(deserializer: D) -> Result<Option<Vec<u8>>, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s: Option<String> = Option::deserialize(deserializer)?;
        s.map_or_else(
            || Ok(None),
            |s| hex::decode(&s).map(Some).map_err(serde::de::Error::custom),
        )
    }

    #[allow(dead_code)]
    #[derive(Debug, Deserialize)]
    pub struct Bls12381TestVectorCase {
        #[serde(rename = "Name")]
        pub name: String,

        #[serde(rename = "Input", deserialize_with = "deserialize_hex")]
        pub input: Vec<u8>,

        #[serde(
            rename = "Expected",
            default,
            deserialize_with = "deserialize_hex_option"
        )]
        pub expected: Option<Vec<u8>>,

        #[serde(rename = "ExpectedError", default)]
        pub expected_error: Option<String>,

        #[serde(rename = "Gas", default)]
        pub gas: Option<u64>,

        #[serde(rename = "NoBenchmark", default)]
        pub no_benchmark: bool,
    }

    #[derive(Debug, Deserialize)]
    pub struct Bls12381TestVectorCases(Vec<Bls12381TestVectorCase>);

    impl Bls12381TestVectorCases {
        #[must_use]
        pub fn new(data: &str) -> Self {
            serde_json::from_str(data).unwrap()
        }

        /// Run precompile with specific input data from the file.
        pub fn run_bls12_381_vectors(&self, precompile: &impl Precompile, address: Address) {
            // Maximum input size for BlsG2Msm before NEAR gas limits are exceeded.
            // G2 MSM has higher gas costs due to the larger point size.
            const BLS_G2_MSM_MAX_INPUT_SIZE: usize = 41000;

            for data in &self.0 {
                let ctx = aurora_evm::Context {
                    address: H160::default(),
                    caller: H160::default(),
                    apparent_value: U256::zero(),
                };
                // Run precompile directly with specific input and validate output result
                if let Ok(standalone_result) = precompile.run(&data.input, None, &ctx, false) {
                    assert_eq!(
                        standalone_result.output,
                        data.expected.clone().expect("no expected result")
                    );
                    // To avoid NEAR gas error "GasLimit" it makes sense to limit input size.
                    if !(data.input.len() > BLS_G2_MSM_MAX_INPUT_SIZE
                        && address == BlsG2Msm::ADDRESS)
                    {
                        check_wasm_submit(
                            address,
                            data.input.clone(),
                            &data.expected.clone().unwrap(),
                        );
                    }
                } else {
                    let _ = data.expected_error.clone().expect("no expected result");

                    // To avoid NEAR gas error "GasLimit" it makes sense to limit input size.
                    check_wasm_submit(address, data.input.clone(), &[]);
                }
            }
        }
    }
}

#[test]
fn test_bls12_381_vector_add_g1() {
    vectors::Bls12381TestVectorCases::new(include_str!("res/bls/eels-vectors/add_G1_bls.json"))
        .run_bls12_381_vectors(&bls12_381::BlsG1Add, bls12_381::BlsG1Add::ADDRESS);
}

#[test]
fn test_bls12_381_vector_mul_g1() {
    vectors::Bls12381TestVectorCases::new(include_str!("res/bls/eels-vectors/mul_G1_bls.json"))
        .run_bls12_381_vectors(&bls12_381::BlsG1Msm, bls12_381::BlsG1Msm::ADDRESS);
}

#[test]
fn test_bls12_381_vector_msm_g1() {
    vectors::Bls12381TestVectorCases::new(include_str!("res/bls/eels-vectors/msm_G1_bls.json"))
        .run_bls12_381_vectors(&bls12_381::BlsG1Msm, bls12_381::BlsG1Msm::ADDRESS);
}

#[test]
fn test_bls12_381_vector_add_g2() {
    vectors::Bls12381TestVectorCases::new(include_str!("res/bls/eels-vectors/add_G2_bls.json"))
        .run_bls12_381_vectors(&bls12_381::BlsG2Add, bls12_381::BlsG2Add::ADDRESS);
}

#[test]
fn test_bls12_381_vector_mul_g2() {
    vectors::Bls12381TestVectorCases::new(include_str!("res/bls/eels-vectors/mul_G2_bls.json"))
        .run_bls12_381_vectors(&bls12_381::BlsG2Msm, bls12_381::BlsG2Msm::ADDRESS);
}

#[test]
fn test_bls12_381_vector_msm_g2() {
    vectors::Bls12381TestVectorCases::new(include_str!("res/bls/eels-vectors/msm_G2_bls.json"))
        .run_bls12_381_vectors(&bls12_381::BlsG2Msm, bls12_381::BlsG2Msm::ADDRESS);
}

#[test]
fn test_bls12_381_vector_pairing_check() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/pairing_check_bls.json"
    ))
    .run_bls12_381_vectors(
        &bls12_381::BlsPairingCheck,
        bls12_381::BlsPairingCheck::ADDRESS,
    );
}

#[test]
fn test_bls12_381_vector_map_fp_to_g1() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/map_fp_to_G1_bls.json"
    ))
    .run_bls12_381_vectors(&bls12_381::BlsMapFpToG1, bls12_381::BlsMapFpToG1::ADDRESS);
}

#[test]
fn test_bls12_381_vector_map_fp2_to_g2() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/map_fp2_to_G2_bls.json"
    ))
    .run_bls12_381_vectors(&bls12_381::BlsMapFp2ToG2, bls12_381::BlsMapFp2ToG2::ADDRESS);
}

#[test]
fn test_bls12_381_vector_fail_add_g1() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/fail-add_G1_bls.json"
    ))
    .run_bls12_381_vectors(&bls12_381::BlsG1Add, bls12_381::BlsG1Add::ADDRESS);
}

#[test]
fn test_bls12_381_vector_fail_add_g2() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/fail-add_G2_bls.json"
    ))
    .run_bls12_381_vectors(&bls12_381::BlsG2Add, bls12_381::BlsG2Add::ADDRESS);
}

#[test]
fn test_bls12_381_vector_fail_mul_g1() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/fail-mul_G1_bls.json"
    ))
    .run_bls12_381_vectors(&bls12_381::BlsG1Msm, bls12_381::BlsG1Msm::ADDRESS);
}

#[test]
fn test_bls12_381_vector_fail_mul_g2() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/fail-mul_G2_bls.json"
    ))
    .run_bls12_381_vectors(&bls12_381::BlsG2Msm, bls12_381::BlsG2Msm::ADDRESS);
}

#[test]
fn test_bls12_381_vector_fail_msm_g1() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/fail-msm_G1_bls.json"
    ))
    .run_bls12_381_vectors(&bls12_381::BlsG1Msm, bls12_381::BlsG1Msm::ADDRESS);
}

#[test]
fn test_bls12_381_vector_fail_msm_g2() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/fail-msm_G2_bls.json"
    ))
    .run_bls12_381_vectors(&bls12_381::BlsG2Msm, bls12_381::BlsG2Msm::ADDRESS);
}

#[test]
fn test_bls12_381_vector_fail_map_fp_to_g1() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/fail-map_fp_to_G1_bls.json"
    ))
    .run_bls12_381_vectors(&bls12_381::BlsMapFpToG1, bls12_381::BlsMapFpToG1::ADDRESS);
}

#[test]
fn test_bls12_381_vector_fail_map_fp2_to_g2() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/fail-map_fp2_to_G2_bls.json"
    ))
    .run_bls12_381_vectors(&bls12_381::BlsMapFp2ToG2, bls12_381::BlsMapFp2ToG2::ADDRESS);
}

#[test]
fn test_bls12_381_vector_fail_pairing_check() {
    vectors::Bls12381TestVectorCases::new(include_str!(
        "res/bls/eels-vectors/fail-pairing_check_bls.json"
    ))
    .run_bls12_381_vectors(
        &bls12_381::BlsPairingCheck,
        bls12_381::BlsPairingCheck::ADDRESS,
    );
}

/// Generator of G1.
const G1: &str = "\
    0000000000000000000000000000000017f1d3a73197d7942695638c4fa9ac0fc3688c4f9774b905a14e3a3f171bac586c55e83ff97a1aeffb3af00adb22c6bb\
    0000000000000000000000000000000008b3f481e3aaa0f1a09e30ed741d8ae4fcf5e095d5d00af600db18cb2c04b3edd03cc744a2888ae40caa232946c5e7e1";
/// Generator of G2.
const G2: &str = "\
    00000000000000000000000000000000024aa2b2f08f0a91260805272dc51051c6e47ad4fa403b02b4510b647ae3d1770bac0326a805bbefd48056c8c121bdb8\
    0000000000000000000000000000000013e02b6052719f607dacd3a088274f65596bd0d09920b61ab5da61bbdc7f5049334cf11213945d57e5ac7d055d042b7e\
    000000000000000000000000000000000ce5d527727d6e118cc9cdc6da2e351aadfd9baa8cbdd3a76d429a695160d12c923ac9cc3baca289e193548608b82801\
    000000000000000000000000000000000606c4a02ea734cc32acd2b02bc28b99cb3e287e85a763af267492ab572e99ab3f370d275cec1da1aaa9075ff05f79be";
/// The generator of G1 moved to the isomorphic curve `y^2 = x^3 + 4 * 2^6` as `(4x, 8y)`.
/// It is not on the G1 curve, but the subgroup check of `blst` alone accepts it.
const G1_ISOMORPHIC: &str = "\
    0000000000000000000000000000000011c418de19dfaa81b902970e74c3a9b8e03c4eaf8343abd84fa67119785bcef55553a103d1ec6bc0beeec02b6c8c1aeb\
    00000000000000000000000000000000119d803aaa553a586eba37ff1a54fd791ec06da4c77632313877211772c3b326448e3a27b19c5720f153194a362fe9b2";
/// The generator of G2 moved to the isomorphic curve `y^2 = x^3 + 4 * (1 + i) * 2^6` in the
/// same way.
const G2_ISOMORPHIC: &str = "\
    00000000000000000000000000000000092a8acbc23c2a449820149cb71441471b91eb53e900ec0ad1442d91eb8f45dc2eb00c9aa016efbf52015b230486f6e0\
    00000000000000000000000000000000017d77c29d46c9b31560575f56ba370f384960b389f3a02ca1d70f0c8dea5eb8712fc44c3a55756068b4f4157411adf7\
    00000000000000000000000000000000192b737ce76bbcbd84fb7714078ea24f4286fac58b5f64fd34825b67a6f3a6f835d24e65c969144fde9da43045c24007\
    00000000000000000000000000000000163513173bb9bfc74a4aedcb1ac8aff6f579f86f39b60ab9cc73c2b9c2c3d735db0c693c360ced0d9b493aff82fc2345";
/// A point of the G1 curve outside the subgroup.
const G1_NOT_IN_SUBGROUP: &str = "\
    00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000004\
    000000000000000000000000000000000a989badd40d6212b33cffc3f3763e9bc760f988c9926b26da9dd85e928483446346b8ed00e1de5d5ea93e354abe706c";
/// A point of the G2 curve outside the subgroup.
const G2_NOT_IN_SUBGROUP: &str = "\
    00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002\
    00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000\
    0000000000000000000000000000000018c6b864ae17dc9da64203ffefb966306425a7bc6aeb7c75247438372716284a4173830420cd476ba1a365b95bfcec38\
    00000000000000000000000000000000172e93db764a8400a7d5071b6b6f5de0da2f0f4a063119abca014006b7c40a2cfe291a1924e65db0d6d0fcfbf3bf3d5c";
/// Modulus of the base field as a padded coordinate.
const MODULUS: &str = "000000000000000000000000000000001a0111ea397fe69a4b1ba7b6434bacd764774b84f38512bf6730d2a0f6b0f6241eabfffeb153ffffb9feffffffffaaab";
/// Scalar `1`.
const ONE: &str = "0000000000000000000000000000000000000000000000000000000000000001";

/// Submits a transaction to the precompile. The standalone runner stays enabled, so the
/// runner also checks that the standalone engine returns the same result.
fn call_precompile(
    runner: &mut utils::AuroraRunner,
    signer: &mut utils::Signer,
    address: Address,
    input: Vec<u8>,
) -> SubmitResult {
    runner
        .submit_with_signer(signer, |nonce| TransactionLegacy {
            nonce,
            gas_price: U256::zero(),
            gas_limit: u64::MAX.into(),
            to: Some(address),
            value: Wei::zero(),
            data: input,
        })
        .unwrap()
}

/// A coordinate equal to `2^382` is not a canonical field element, but its bytes (`0x40`
/// followed by zeros) are the point at infinity for the NEAR host functions. The contract
/// has to reject it like the standalone engine does.
#[test]
fn test_bls12_381_non_canonical_infinity() {
    let join = |parts: &[&[u8]]| parts.concat();
    let g1 = hex::decode(G1).unwrap();
    let g2 = hex::decode(G2).unwrap();
    let one = hex::decode(ONE).unwrap();
    // G1 point with `x = 2^382`.
    let mut bad_g1 = vec![0; 128];
    bad_g1[16] = 0x40;
    // G2 point with `x.c1 = 2^382`: the host functions take `c1` first.
    let mut bad_g2 = vec![0; 256];
    bad_g2[80] = 0x40;

    let cases = [
        (bls12_381::BlsG1Add::ADDRESS, join(&[&bad_g1, &g1])),
        (bls12_381::BlsG1Msm::ADDRESS, join(&[&bad_g1, &one])),
        (bls12_381::BlsG2Add::ADDRESS, join(&[&bad_g2, &g2])),
        (bls12_381::BlsG2Msm::ADDRESS, join(&[&bad_g2, &one])),
        (bls12_381::BlsPairingCheck::ADDRESS, join(&[&bad_g1, &g2])),
        (bls12_381::BlsPairingCheck::ADDRESS, join(&[&g1, &bad_g2])),
    ];

    let (mut runner, mut signer, _) = initialize_transfer();
    runner.context.prepaid_gas = Gas::MAX;

    for (address, input) in cases {
        let result = call_precompile(&mut runner, &mut signer, address, input);

        assert_eq!(
            result.status,
            TransactionStatus::Other("ERR_BLS12_FP_VALUE".into()),
            "precompile {address:?}"
        );
    }
}

/// Invalid inputs the standalone engine used to answer differently from the contract: it
/// accepted points outside the curve in the multiplication and the pairing, and it failed with
/// another error for the pairing and for an input that is invalid in more than one way.
#[test]
fn test_bls12_381_invalid_input_matches_standalone() {
    const NOT_IN_G1: &str = "ERR_BLS12_ELEMENT_NOT_IN_G1";
    const NOT_IN_G2: &str = "ERR_BLS12_ELEMENT_NOT_IN_G2";
    const FP_VALUE: &str = "ERR_BLS12_FP_VALUE";
    const PADDING: &str = "ERR_BLS12_PADDING";

    let join = |parts: &[&[u8]]| parts.concat();
    let g1 = hex::decode(G1).unwrap();
    let g2 = hex::decode(G2).unwrap();
    let one = hex::decode(ONE).unwrap();
    let g1_isomorphic = hex::decode(G1_ISOMORPHIC).unwrap();
    let g2_isomorphic = hex::decode(G2_ISOMORPHIC).unwrap();
    let g1_not_in_subgroup = hex::decode(G1_NOT_IN_SUBGROUP).unwrap();
    let g2_not_in_subgroup = hex::decode(G2_NOT_IN_SUBGROUP).unwrap();
    // The generators with `y + 1` and `y.c0 + 1`: outside the curves and the subgroups.
    let mut g1_off_curve = g1.clone();
    g1_off_curve[127] += 1;
    let mut g2_off_curve = g2.clone();
    g2_off_curve[191] += 1;
    // The generators with a non-zero byte in the padding of `x`.
    let mut g1_padding = g1.clone();
    g1_padding[0] = 1;
    let mut g2_padding = g2.clone();
    g2_padding[0] = 1;
    // The generator of G1 with `x` replaced by the modulus.
    let g1_modulus = join(&[&hex::decode(MODULUS).unwrap(), &g1[64..]]);

    let g1_add = bls12_381::BlsG1Add::ADDRESS;
    let g1_msm = bls12_381::BlsG1Msm::ADDRESS;
    let g2_add = bls12_381::BlsG2Add::ADDRESS;
    let g2_msm = bls12_381::BlsG2Msm::ADDRESS;
    let pairing = bls12_381::BlsPairingCheck::ADDRESS;

    let cases = [
        // Points outside the curve that pass the subgroup check of `blst`.
        (g1_msm, join(&[&g1_isomorphic, &one]), NOT_IN_G1),
        (g2_msm, join(&[&g2_isomorphic, &one]), NOT_IN_G2),
        (pairing, join(&[&g1_isomorphic, &g2]), FP_VALUE),
        (pairing, join(&[&g1, &g2_isomorphic]), FP_VALUE),
        // The contract cannot tell which point of a pairing the host function rejected.
        (pairing, join(&[&g1_off_curve, &g2]), FP_VALUE),
        (pairing, join(&[&g1, &g2_off_curve]), FP_VALUE),
        (pairing, join(&[&g1_not_in_subgroup, &g2]), FP_VALUE),
        (pairing, join(&[&g1, &g2_not_in_subgroup]), FP_VALUE),
        // The coordinates of all the points are checked before the points themselves.
        (g1_add, join(&[&g1_off_curve, &g1_padding]), PADDING),
        (g1_add, join(&[&g1_off_curve, &g1_modulus]), FP_VALUE),
        (
            g1_msm,
            join(&[&g1_off_curve, &one, &g1_padding, &one]),
            PADDING,
        ),
        (
            g1_msm,
            join(&[&g1_not_in_subgroup, &one, &g1_modulus, &one]),
            FP_VALUE,
        ),
        (g2_add, join(&[&g2_off_curve, &g2_padding]), PADDING),
        (
            g2_msm,
            join(&[&g2_off_curve, &one, &g2_padding, &one]),
            PADDING,
        ),
        (pairing, join(&[&g1_off_curve, &g2_padding]), PADDING),
        (
            pairing,
            join(&[&g1, &g2_not_in_subgroup, &g1_padding, &g2]),
            PADDING,
        ),
    ];

    let (mut runner, mut signer, _) = initialize_transfer();
    runner.context.prepaid_gas = Gas::MAX;

    for (index, (address, input, error)) in cases.into_iter().enumerate() {
        let result = call_precompile(&mut runner, &mut signer, address, input);

        assert_eq!(
            result.status,
            TransactionStatus::Other(error.into()),
            "case {index}, precompile {address:?}"
        );
    }
}

/// The points `(0, 2)` and `(0, -2)` are on the G1 curve, but outside the subgroup, which the
/// G1 addition does not check. The `bls12381_p1_sum` host function returns an error for them
/// before the NEAR protocol version 89: <https://github.com/near/nearcore/pull/14550>.
/// The vectors with these points are skipped above for that reason. The test sets the
/// `bls12381_not_in_group_fix` flag of the runtime config, which nearcore 2.15.0 turns on in
/// the protocol version 89, to check both sides of the activation.
#[test]
fn test_bls12_381_g1_add_zero_x() {
    /// `(0, 2)` plus the generator of G1.
    const SUM_WITH_G1: &str = "\
        0000000000000000000000000000000005020378a6838af221e734b3a81940eb3ff19c2a7f8cf26150dfc38fc41c37551dc92bb5593d30d4dfc2ee4bb09ad05b\
        00000000000000000000000000000000076f64915185eb7884a368612afcdeb1256b5cda1f116babef88edcf9f60ba73c78b7b2b5fdc41d24e605bf15470ee66";

    let g1 = hex::decode(G1).unwrap();
    let sum_with_g1 = hex::decode(SUM_WITH_G1).unwrap();
    let infinity = vec![0; 128];
    // `(0, 2)`
    let mut plus = vec![0; 128];
    plus[127] = 2;
    // `(0, -2)`: `y` is the modulus minus two.
    let mut minus = [vec![0; 64], hex::decode(MODULUS).unwrap()].concat();
    minus[127] -= 2;

    let cases = [
        (&plus, &plus, &minus),
        (&minus, &minus, &plus),
        (&plus, &minus, &infinity),
        (&plus, &infinity, &plus),
        (&plus, &g1, &sum_with_g1),
        (&g1, &plus, &sum_with_g1),
    ];

    for fix in [false, true] {
        let (mut runner, mut signer, _) = initialize_transfer();
        runner.context.prepaid_gas = Gas::MAX;
        Arc::make_mut(&mut runner.wasm_config).bls12381_not_in_group_fix = fix;
        if !fix {
            // The standalone engine already returns the sums, so the runner cannot compare
            // its result with the contract before the fix.
            runner.standalone_runner = None;
        }

        for (index, (a, b, sum)) in cases.iter().enumerate() {
            let input = [a.as_slice(), b.as_slice()].concat();
            let result = call_precompile(
                &mut runner,
                &mut signer,
                bls12_381::BlsG1Add::ADDRESS,
                input,
            );

            if fix {
                assert_eq!(
                    utils::unwrap_success_slice(&result),
                    sum.as_slice(),
                    "flag {fix}, case {index}"
                );
            } else {
                assert_eq!(
                    result.status,
                    TransactionStatus::Other("ERR_BLS12_ELEMENT_NOT_IN_G1".into()),
                    "flag {fix}, case {index}"
                );
            }
        }
    }
}
