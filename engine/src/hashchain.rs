use aurora_engine_hashchain::{
    bloom::{self, Bloom},
    error::BlockchainHashchainError,
    hashchain::Hashchain,
};
use aurora_engine_sdk::{
    env::Env,
    io::{IO, StorageIntermediate},
};
use aurora_engine_types::{
    Vec,
    parameters::engine::SubmitResult,
    storage::{self, KeyPrefix},
};

use crate::contract_methods::ContractError;

pub const HASHCHAIN_STATE: &[u8] = b"HC_STATE";

/// The value of a hashchain-tracked call and the bytes it returns to NEAR, if any.
///
/// A call without output returns nothing or returns a promise, and records an empty output.
pub struct Tracked<T> {
    value: T,
    output: Option<Vec<u8>>,
}

impl<T> Tracked<T> {
    /// A call that returns no bytes to NEAR.
    pub const fn new(value: T) -> Self {
        Self {
            value,
            output: None,
        }
    }

    /// A call that returns `output` to NEAR.
    pub const fn with_output(value: T, output: Vec<u8>) -> Self {
        Self {
            value,
            output: Some(output),
        }
    }
}

impl Tracked<()> {
    /// A call that returns nothing to NEAR and without a value.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            value: (),
            output: None,
        }
    }
}

/// Runs a call and records it in the hashchain.
///
/// The wrapper reads the call input and passes it to `f`. It returns the output of `f` to NEAR
/// and records both in the hashchain, so `f` must not read the input or return output itself.
pub fn with_hashchain<I, T, F>(
    io: I,
    env: &dyn Env,
    function_name: &str,
    f: F,
) -> Result<T, ContractError>
where
    I: IO + Copy,
    F: FnOnce(I, &[u8]) -> Result<Tracked<T>, ContractError>,
{
    let input = io.read_input().to_vec();
    record(
        io,
        env,
        function_name,
        &input,
        |io| f(io, &input),
        |_| Bloom::default(),
    )
}

/// Runs a call that takes no input and records it in the hashchain with an empty input and
/// output, whatever input the caller passed.
pub(crate) fn with_hashchain_without_input<I, T, F>(
    io: I,
    env: &dyn Env,
    function_name: &str,
    f: F,
) -> Result<T, ContractError>
where
    I: IO + Copy,
    F: FnOnce(I) -> Result<T, ContractError>,
{
    record(
        io,
        env,
        function_name,
        &[],
        |io| f(io).map(Tracked::new),
        |_| Bloom::default(),
    )
}

/// Runs an EVM call and records it in the hashchain together with the bloom of its logs.
///
/// The input and output are handled as in [`with_hashchain`].
pub fn with_logs_hashchain<I, F>(
    io: I,
    env: &dyn Env,
    function_name: &str,
    f: F,
) -> Result<SubmitResult, ContractError>
where
    I: IO + Copy,
    F: FnOnce(I, &[u8]) -> Result<Tracked<SubmitResult>, ContractError>,
{
    let input = io.read_input().to_vec();
    record(
        io,
        env,
        function_name,
        &input,
        |io| f(io, &input),
        |result| bloom::get_logs_bloom(&result.logs),
    )
}

fn record<I, T>(
    mut io: I,
    env: &dyn Env,
    function_name: &str,
    input: &[u8],
    call: impl FnOnce(I) -> Result<Tracked<T>, ContractError>,
    log_bloom: impl FnOnce(&T) -> Bloom,
) -> Result<T, ContractError>
where
    I: IO + Copy,
{
    let block_height = env.block_height();
    let maybe_hashchain = load_hashchain(&io, block_height)?;

    let Tracked { value, output } = call(io)?;

    if let Some(output) = &output {
        io.return_output(output);
    }

    if let Some(mut hashchain) = maybe_hashchain {
        hashchain.add_block_tx(
            block_height,
            function_name,
            input,
            output.as_deref().unwrap_or_default(),
            &log_bloom(&value),
        )?;
        save_hashchain(&mut io, &hashchain)?;
    }

    Ok(value)
}

fn load_hashchain<I: IO>(io: &I, block_height: u64) -> Result<Option<Hashchain>, ContractError> {
    let mut maybe_hashchain = read_current_hashchain(io)?;
    if let Some(hashchain) = maybe_hashchain.as_mut()
        && block_height > hashchain.get_current_block_height()
    {
        hashchain.move_to_block(block_height)?;
    }
    Ok(maybe_hashchain)
}

pub fn read_current_hashchain<I: IO>(io: &I) -> Result<Option<Hashchain>, ContractError> {
    let key = storage::bytes_to_key(KeyPrefix::Hashchain, HASHCHAIN_STATE);
    let maybe_hashchain = io.read_storage(&key).map_or(Ok(None), |value| {
        let bytes = value.to_vec();
        Hashchain::try_deserialize(&bytes)
            .map(Some)
            .map_err(|_| BlockchainHashchainError::DeserializationFailed)
    })?;
    Ok(maybe_hashchain)
}

pub fn save_hashchain<I: IO>(io: &mut I, hashchain: &Hashchain) -> Result<(), ContractError> {
    let key = storage::bytes_to_key(KeyPrefix::Hashchain, HASHCHAIN_STATE);
    let bytes = hashchain
        .try_serialize()
        .map_err(|_| BlockchainHashchainError::SerializationFailed)?;
    io.write_storage(&key, &bytes);
    Ok(())
}
