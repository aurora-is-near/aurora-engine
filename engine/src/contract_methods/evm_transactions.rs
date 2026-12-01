use crate::{
    contract_methods::{ContractError, parse_borsh_input, predecessor_address, require_running},
    engine::{self, Engine},
    errors,
    hashchain::{Tracked, with_logs_hashchain},
    state,
};
use aurora_engine_modexp::AuroraModExp;
use aurora_engine_sdk::{env::Env, io::IO, promise::PromiseHandler};
use aurora_engine_types::{
    borsh,
    parameters::engine::{CallArgs, SubmitArgs, SubmitResult},
};
use function_name::named;

#[named]
pub fn deploy_code<I: IO + Copy, H: PromiseHandler>(
    io: I,
    env: &dyn Env,
    handler: &mut H,
) -> Result<SubmitResult, ContractError> {
    with_logs_hashchain(io, env, function_name!(), |io, input| {
        let state = state::get_state(&io)?;
        require_running(&state)?;
        let input = input.to_vec();
        let current_account_id = env.current_account_id();
        let mut engine: Engine<_, AuroraModExp> = Engine::new_with_state(
            state,
            predecessor_address(&env.predecessor_account_id()),
            current_account_id,
            io,
            env,
        );
        let result = engine.deploy_code_with_input(input, None, handler)?;
        let result_bytes = borsh::to_vec(&result).map_err(|_| errors::ERR_SERIALIZE)?;
        Ok(Tracked::with_output(result, result_bytes))
    })
}

#[named]
pub fn call<I: IO + Copy, H: PromiseHandler>(
    io: I,
    env: &dyn Env,
    handler: &mut H,
) -> Result<SubmitResult, ContractError> {
    with_logs_hashchain(io, env, function_name!(), |io, input| {
        let state = state::get_state(&io)?;
        require_running(&state)?;
        let args = CallArgs::deserialize(input).ok_or(errors::ERR_BORSH_DESERIALIZE)?;
        let current_account_id = env.current_account_id();
        let predecessor_account_id = env.predecessor_account_id();

        let mut engine: Engine<_, AuroraModExp> = Engine::new_with_state(
            state,
            predecessor_address(&predecessor_account_id),
            current_account_id,
            io,
            env,
        );
        let result = engine.call_with_args(args, handler)?;
        let result_bytes = borsh::to_vec(&result).map_err(|_| errors::ERR_SERIALIZE)?;
        Ok(Tracked::with_output(result, result_bytes))
    })
}

#[named]
pub fn submit<I: IO + Copy, H: PromiseHandler>(
    io: I,
    env: &dyn Env,
    handler: &mut H,
) -> Result<SubmitResult, ContractError> {
    with_logs_hashchain(io, env, function_name!(), |io, input| {
        let state = state::get_state(&io)?;
        require_running(&state)?;
        let tx_data = input.to_vec();
        let current_account_id = env.current_account_id();
        let relayer_address = predecessor_address(&env.predecessor_account_id());
        let args = SubmitArgs {
            tx_data,
            ..Default::default()
        };
        let result = engine::submit(
            io,
            env,
            &args,
            state,
            current_account_id,
            relayer_address,
            handler,
        )?;
        let result_bytes = borsh::to_vec(&result).map_err(|_| errors::ERR_SERIALIZE)?;
        Ok(Tracked::with_output(result, result_bytes))
    })
}

#[named]
pub fn submit_with_args<I: IO + Copy, H: PromiseHandler>(
    io: I,
    env: &dyn Env,
    handler: &mut H,
) -> Result<SubmitResult, ContractError> {
    with_logs_hashchain(io, env, function_name!(), |io, input| {
        let state = state::get_state(&io)?;
        require_running(&state)?;
        let args: SubmitArgs = parse_borsh_input(input)?;
        let current_account_id = env.current_account_id();
        let relayer_address = predecessor_address(&env.predecessor_account_id());
        let result = engine::submit(
            io,
            env,
            &args,
            state,
            current_account_id,
            relayer_address,
            handler,
        )?;
        let result_bytes = borsh::to_vec(&result).map_err(|_| errors::ERR_SERIALIZE)?;
        Ok(Tracked::with_output(result, result_bytes))
    })
}
