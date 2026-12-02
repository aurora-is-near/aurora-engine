use aurora_engine_modexp::AuroraModExp;
use aurora_engine_sdk::{env::Env, io::IO, promise::PromiseHandler};
use aurora_engine_types::{
    account_id::AccountId,
    borsh, format,
    parameters::{engine::SubmitResult, xcc::WithdrawWnearToRouterArgs},
    types::Address,
};
use function_name::named;

use crate::{
    contract_methods::{
        ContractError, parse_arr20_input, parse_borsh_input, predecessor_address,
        require_owner_only, require_running,
    },
    engine::Engine,
    errors,
    hashchain::{Tracked, with_hashchain, with_logs_hashchain},
    state, xcc,
};

#[named]
pub fn withdraw_wnear_to_router<I: IO + Copy, H: PromiseHandler>(
    io: I,
    env: &dyn Env,
    handler: &mut H,
) -> Result<SubmitResult, ContractError> {
    with_logs_hashchain(io, env, function_name!(), |io, input| {
        let state = state::get_state(&io)?;
        require_running(&state)?;
        env.assert_private_call()?;
        if matches!(handler.promise_result_check(), Some(false)) {
            return Err(b"ERR_CALLBACK_OF_FAILED_PROMISE".into());
        }
        let args: WithdrawWnearToRouterArgs = parse_borsh_input(input)?;
        let current_account_id = env.current_account_id();
        let recipient = AccountId::try_from(format!(
            "{}.{}",
            args.target.encode(),
            current_account_id.as_ref()
        ))?;
        let wnear_address = aurora_engine_precompiles::xcc::state::get_wnear_address(&io);
        let mut engine: Engine<_, AuroraModExp> = Engine::new_with_state(
            state,
            predecessor_address(&current_account_id),
            current_account_id,
            io,
            env,
        );
        let (result, ids) = xcc::withdraw_wnear_to_router(
            &recipient,
            args.amount,
            wnear_address,
            &mut engine,
            handler,
        )?;
        if !result.status.is_ok() {
            return Err(b"ERR_WITHDRAW_FAILED".into());
        }
        let id = ids.last().ok_or(b"ERR_NO_PROMISE_CREATED")?;
        handler.promise_return(*id);
        Ok(Tracked::new(result))
    })
}

#[named]
pub fn factory_update<I: IO + Copy>(io: I, env: &dyn Env) -> Result<(), ContractError> {
    with_hashchain(io, env, function_name!(), |mut io, input| {
        let state = state::get_state(&io)?;
        require_running(&state)?;
        require_owner_only(&state, &env.predecessor_account_id())?;
        let router_bytecode = xcc::RouterCode::borrowed(input);
        xcc::update_router_code(&mut io, &router_bytecode);
        Ok(Tracked::empty())
    })
}

#[named]
pub fn factory_update_address_version<I: IO + Copy, H: PromiseHandler>(
    io: I,
    env: &dyn Env,
    handler: &H,
) -> Result<(), ContractError> {
    with_hashchain(io, env, function_name!(), |mut io, input| {
        require_running(&state::get_state(&io)?)?;
        // The function is only set to be private, otherwise callback error will happen.
        env.assert_private_call()?;
        let check_deploy: Result<(), &[u8]> = match handler.promise_result_check() {
            Some(true) => Ok(()),
            Some(false) => Err(b"ERR_ROUTER_DEPLOY_FAILED"),
            None => Err(b"ERR_ROUTER_UPDATE_NOT_CALLBACK"),
        };
        check_deploy?;
        let args: xcc::AddressVersionUpdateArgs = parse_borsh_input(input)?;
        xcc::set_code_version_of_address(&mut io, &args.address, args.version);
        Ok(Tracked::empty())
    })
}

#[named]
pub fn factory_set_wnear_address<I: IO + Copy>(io: I, env: &dyn Env) -> Result<(), ContractError> {
    with_hashchain(io, env, function_name!(), |mut io, input| {
        let state = state::get_state(&io)?;
        require_running(&state)?;
        require_owner_only(&state, &env.predecessor_account_id())?;
        let address = parse_arr20_input(input)?;
        xcc::set_wnear_address(&mut io, &Address::from_array(address));
        Ok(Tracked::empty())
    })
}

pub fn factory_get_wnear_address<I: IO + Copy>(mut io: I) -> Result<(), ContractError> {
    let address = aurora_engine_precompiles::xcc::state::get_wnear_address(&io);
    let bytes = borsh::to_vec(&address).map_err(|_| errors::ERR_SERIALIZE)?;
    io.return_output(&bytes);
    Ok(())
}

#[named]
pub fn fund_xcc_sub_account<I: IO + Copy, H: PromiseHandler>(
    io: I,
    env: &dyn Env,
    handler: &mut H,
) -> Result<(), ContractError> {
    with_hashchain(io, env, function_name!(), |io, input| {
        let state = state::get_state(&io)?;
        require_running(&state)?;

        let args: xcc::FundXccArgs = parse_borsh_input(input)?;

        // If a specific wNEAR account is specified then this transaction must
        // come from a trusted user. The wNEAR account must be accurate for the
        // XCC sub-account to work properly.
        // This method can be public when `args.wnear_account_id.is_none()`
        // because then the Engine figures out the correct wNEAR account on
        // its own.
        if args.wnear_account_id.is_some() {
            require_owner_only(&state, &env.predecessor_account_id())?;
        }

        xcc::fund_xcc_sub_account(&io, handler, env, args)?;
        Ok(Tracked::empty())
    })
}
