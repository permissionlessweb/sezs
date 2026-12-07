//! Gas meter for the pq-hosts image.
//!
//! `Ragu` calls the `ragu_verify` import. `Ligerito` calls `proof_instance_verify`
//! for a stored Flock verifying key. A host reject fails the transaction.
//! The import is declared here so this crate can build against crates.io
//! cosmwasm-std; the chain image supplies the host.

use cosmwasm_schema::cw_serde;
use cosmwasm_std::{
    entry_point, to_json_binary, Binary, Deps, DepsMut, Env, MessageInfo, Response, StdError,
    StdResult,
};

#[cw_serde]
pub struct InstantiateMsg {}

#[cw_serde]
pub enum ExecuteMsg {
    Ragu { envelope: Binary },
    Ligerito { zkid: u64, proof: Binary, instances: Binary },
}

#[cw_serde]
pub enum QueryMsg {
    Meter {},
}

#[repr(C)]
struct Region {
    offset: u32,
    capacity: u32,
    length: u32,
}

impl Region {
    fn of(bytes: &[u8]) -> Self {
        Self {
            offset: bytes.as_ptr() as usize as u32,
            capacity: bytes.len() as u32,
            length: bytes.len() as u32,
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
extern "C" {
    fn ragu_verify(envelope_ptr: u32) -> u32;
    fn proof_instance_verify(
        zkid: u32,
        proof_ptr: u32,
        proof_len: u32,
        i_ptr: u32,
        i_len: u32,
    ) -> u32;
}

/// Tells the chain this wasm needs the `ragu` capability.
#[no_mangle]
extern "C" fn requires_ragu() {}

fn host_bool(code: u32, what: &str) -> StdResult<bool> {
    match code {
        0 => Ok(true),
        1 => Err(StdError::generic_err(format!("{what} rejected the proof"))),
        e => Err(StdError::generic_err(format!("{what} host error {e}"))),
    }
}

fn call_ragu(envelope: &[u8]) -> StdResult<bool> {
    let region = Region::of(envelope);
    #[cfg(target_arch = "wasm32")]
    let code = unsafe { ragu_verify(&region as *const Region as usize as u32) };
    #[cfg(not(target_arch = "wasm32"))]
    let code: u32 = {
        let _ = region;
        return Err(StdError::generic_err("ragu_verify is wasm32-only"));
    };
    host_bool(code, "ragu_verify")
}

fn call_ligerito(zkid: u64, proof: &[u8], instances: &[u8]) -> StdResult<bool> {
    let zkid32 = u32::try_from(zkid).map_err(|_| StdError::generic_err("zkid exceeds u32"))?;
    let proof_region = Region::of(proof);
    let instance_region = Region::of(instances);
    #[cfg(target_arch = "wasm32")]
    let code = unsafe {
        proof_instance_verify(
            zkid32,
            &proof_region as *const Region as usize as u32,
            proof.len() as u32,
            &instance_region as *const Region as usize as u32,
            instances.len() as u32,
        )
    };
    #[cfg(not(target_arch = "wasm32"))]
    let code: u32 = {
        let _ = (zkid32, proof_region, instance_region);
        return Err(StdError::generic_err(
            "proof_instance_verify is wasm32-only",
        ));
    };
    host_bool(code, "proof_instance_verify")
}

#[entry_point]
pub fn instantiate(
    _deps: DepsMut,
    _env: Env,
    _info: MessageInfo,
    _msg: InstantiateMsg,
) -> StdResult<Response> {
    Ok(Response::new().add_attribute("action", "instantiate"))
}

#[entry_point]
pub fn execute(
    _deps: DepsMut,
    _env: Env,
    _info: MessageInfo,
    msg: ExecuteMsg,
) -> StdResult<Response> {
    match msg {
        ExecuteMsg::Ragu { envelope } => {
            call_ragu(envelope.as_slice())?;
            Ok(Response::new()
                .add_attribute("action", "ragu")
                .add_attribute("valid", "true"))
        }
        ExecuteMsg::Ligerito {
            zkid,
            proof,
            instances,
        } => {
            call_ligerito(zkid, proof.as_slice(), instances.as_slice())?;
            Ok(Response::new()
                .add_attribute("action", "ligerito")
                .add_attribute("zkid", zkid.to_string())
                .add_attribute("valid", "true"))
        }
    }
}

#[entry_point]
pub fn query(_deps: Deps, _env: Env, _msg: QueryMsg) -> StdResult<Binary> {
    to_json_binary(&"pq-host-meter")
}
