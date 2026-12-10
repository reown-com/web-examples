//! EIP-712 messages Safe{Wallet} asks an owner to sign:
//!
//! - `SafeTx` (domain: the Safe): an off-chain confirmation, stored by the Safe Transaction
//!   Service and executed later by whoever collects the threshold.
//! - `SafeMessage` (domain: the Safe): an off-chain EIP-1271 message signature for the Safe.
//! - `SafeOp` (domain: Safe4337Module): a 4337 user operation of a Safe.
//! - `Delegate` (domain: the Safe Transaction or Queue Service): registers a proposer, who can
//!   queue transactions but never sign them.
//!
//! None of these is simulated: they're decided from their contents alone.

use {
    super::{
        Options,
        abi::ISafe4337Module,
        addresses::Contracts,
        creation,
        envelope::{self, Envelope, Payload, SAFE_MESSAGES},
        reject,
    },
    crate::{
        filters::typed_data::{field, field_address, field_u256},
        policy::{Inspection, Rejection, Verdict, codes},
        request::{Request, TypedDataRequest},
    },
    alloy::{
        primitives::{Address, Bytes, U256},
        sol_types::SolCall,
    },
    serde_json::Value,
};

pub const SAFE_PAYMASTER: &str = "safe_paymaster_not_allowed";

const SAFE_DOMAIN: &[(&str, &str)] = &[("chainId", "uint256"), ("verifyingContract", "address")];

const SAFE_TX: &[(&str, &str)] = &[
    ("to", "address"),
    ("value", "uint256"),
    ("data", "bytes"),
    ("operation", "uint8"),
    ("safeTxGas", "uint256"),
    ("baseGas", "uint256"),
    ("gasPrice", "uint256"),
    ("gasToken", "address"),
    ("refundReceiver", "address"),
    ("nonce", "uint256"),
];

const SAFE_MESSAGE: &[(&str, &str)] = &[("message", "bytes")];

/// Safe4337Module v0.3.0 (EntryPoint v0.7) `SafeOp`.
const SAFE_OP_V3: &[(&str, &str)] = &[
    ("safe", "address"),
    ("nonce", "uint256"),
    ("initCode", "bytes"),
    ("callData", "bytes"),
    ("verificationGasLimit", "uint128"),
    ("callGasLimit", "uint128"),
    ("preVerificationGas", "uint256"),
    ("maxPriorityFeePerGas", "uint128"),
    ("maxFeePerGas", "uint128"),
    ("paymasterAndData", "bytes"),
    ("validAfter", "uint48"),
    ("validUntil", "uint48"),
    ("entryPoint", "address"),
];

/// Safe4337Module v0.2.0 (EntryPoint v0.6) `SafeOp`.
const SAFE_OP_V2: &[(&str, &str)] = &[
    ("safe", "address"),
    ("nonce", "uint256"),
    ("initCode", "bytes"),
    ("callData", "bytes"),
    ("callGasLimit", "uint256"),
    ("verificationGasLimit", "uint256"),
    ("preVerificationGas", "uint256"),
    ("maxFeePerGas", "uint256"),
    ("maxPriorityFeePerGas", "uint256"),
    ("paymasterAndData", "bytes"),
    ("validAfter", "uint48"),
    ("validUntil", "uint48"),
    ("entryPoint", "address"),
];

const DELEGATE_TX_SERVICE: &[(&str, &str)] = &[("delegateAddress", "address"), ("totp", "uint256")];
const DELEGATE_QUEUE_SERVICE: &[(&str, &str)] =
    &[("delegateAddress", "address"), ("totp", "uint256"), ("action", "string")];

fn bad(m: impl Into<String>) -> Rejection {
    reject(codes::TYPED_DATA, m)
}

/// `types[name]` must be exactly `expected`, in order. A missing `EIP712Domain` is fine: it is
/// then derived from the domain's fields, which are checked separately.
fn exact_type(td: &TypedDataRequest, name: &str, expected: &[(&str, &str)]) -> Verdict {
    let Some(fields) = td.raw["types"].get(name) else {
        return if name == "EIP712Domain" { Ok(()) } else { Err(bad(format!("typed data without the {name} type"))) };
    };
    let ok = fields.as_array().is_some_and(|f| {
        f.len() == expected.len()
            && f.iter().zip(expected).all(|(f, (n, t))| f["name"] == *n && f["type"] == *t)
    });
    if ok { Ok(()) } else { Err(bad(format!("the {name} type isn't Safe's"))) }
}

/// Exactly the types Safe uses: the primary type, and `EIP712Domain` if given. Nested or extra
/// types would change the hash in ways the policy doesn't read.
fn only_types(td: &TypedDataRequest, allowed: &[&str]) -> Verdict {
    let extra = td.raw["types"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys())
        .find(|k| k.as_str() != "EIP712Domain" && !allowed.contains(&k.as_str()));
    match extra {
        Some(k) => Err(bad(format!("an extra type {k} Safe never signs"))),
        None => Ok(()),
    }
}

/// A Safe's own domain: `{ chainId, verifyingContract }` with the request's chain. Returns the
/// Safe. Pre-v1.3.0 Safes sign without `chainId` (replayable on every chain) and are refused.
fn safe_domain(td: &TypedDataRequest, chain_id: u64) -> Result<Address, Rejection> {
    exact_type(td, "EIP712Domain", SAFE_DOMAIN)?;
    let d = &td.typed.domain;
    if d.name.is_some() || d.version.is_some() || d.salt.is_some() {
        return Err(bad("a Safe domain has only chainId and verifyingContract"));
    }
    match td.domain_chain_id() {
        Some(c) if c == chain_id => {}
        Some(c) => return Err(bad(format!("typed data is for chain {c}, the request for {chain_id}"))),
        None => return Err(bad("a Safe domain without chainId (pre-v1.3.0 Safe) is replayable on any chain")),
    }
    td.verifying_contract().ok_or_else(|| bad("a Safe domain without verifyingContract"))
}

fn field_bytes(v: &Value, path: &str) -> Result<Bytes, Rejection> {
    let s = field(v, path).and_then(Value::as_str).ok_or_else(|| bad(format!("{path} isn't a hex string")))?;
    let hex = s.strip_prefix("0x").ok_or_else(|| bad(format!("{path} isn't 0x-prefixed")))?;
    alloy::hex::decode(hex).map(Bytes::from).map_err(|_| bad(format!("{path} isn't hex")))
}

fn field_u8(v: &Value, path: &str) -> Result<u8, Rejection> {
    let n = field_u256(v, path)?;
    u8::try_from(n).map_err(|_| bad(format!("{path} {n} is out of range")))
}

/// Decides a Safe typed-data request.
pub fn inspect(c: &Contracts, opts: &Options, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
    let mut insp = Inspection::default();
    match td.primary_type() {
        "SafeTx" => {
            only_types(td, &["SafeTx"])?;
            exact_type(td, "SafeTx", SAFE_TX)?;
            let safe = safe_domain(td, req.chain_id)?;
            let m = td.message();
            envelope::check_refund(
                field_u256(m, "baseGas")?,
                field_u256(m, "gasPrice")?,
                field_address(m, "gasToken")?,
                field_address(m, "refundReceiver")?,
            )?;
            let mut p = Payload::default();
            Envelope { c, opts, safe }.check(
                field_address(m, "to")?,
                field_u256(m, "value")?,
                &field_bytes(m, "data")?,
                field_u8(m, "operation")?,
                &mut p,
            )?;
            insp.note(format!("confirm Safe transaction #{} of {safe}", field_u256(m, "nonce")?));
            insp.summary.extend(p.notes);
        }
        "SafeMessage" => {
            only_types(td, &["SafeMessage"])?;
            exact_type(td, "SafeMessage", SAFE_MESSAGE)?;
            let safe = safe_domain(td, req.chain_id)?;
            if !opts.sign_messages {
                return Err(reject(SAFE_MESSAGES, "this service doesn't sign Safe messages"));
            }
            let msg = field_bytes(td.message(), "message")?;
            insp.note(format!(
                "Safe message for {safe} ({} bytes): the message the Safe signs isn't decoded",
                msg.len()
            ));
        }
        "SafeOp" => {
            only_types(td, &["SafeOp"])?;
            let module = td.verifying_contract().ok_or_else(|| bad("SafeOp without verifyingContract"))?;
            let entry_point = c
                .module_4337(module)
                .ok_or_else(|| bad(format!("SafeOp for {module}, which isn't an official Safe 4337 module")))?;
            exact_type(td, "SafeOp", if entry_point == super::addresses::ENTRY_POINT_V07 { SAFE_OP_V3 } else { SAFE_OP_V2 })?;
            crate::filters::typed_data::check_domain(td, req.chain_id, &[module])?;
            if td.typed.domain.name.is_some() || td.typed.domain.version.is_some() {
                return Err(bad("the 4337 module's domain has only chainId and verifyingContract"));
            }
            safe_op(c, opts, req, td, entry_point, &mut insp)?;
        }
        "Delegate" => delegate(req, td, &mut insp)?,
        other => {
            return Err(bad(format!("Safe{{Wallet}} never asks to sign {other}")));
        }
    }
    Ok(insp)
}

fn safe_op(
    c: &Contracts,
    opts: &Options,
    req: &Request,
    td: &TypedDataRequest,
    entry_point: Address,
    insp: &mut Inspection,
) -> Verdict {
    use ISafe4337Module::*;
    let m = td.message();
    if field_address(m, "entryPoint")? != entry_point {
        return Err(bad("SafeOp for another EntryPoint than its module's"));
    }
    let safe = field_address(m, "safe")?;
    // The Safe's deployment, if this operation creates it: factory (20 bytes) + factory call.
    let init_code = field_bytes(m, "initCode")?;
    if !init_code.is_empty() {
        let (factory, call) = init_code.split_at(init_code.len().min(20));
        let factory = Address::try_from(factory).map_err(|_| bad("initCode shorter than an address"))?;
        if !c.factories.contains(&factory) {
            return Err(bad(format!("initCode deploys through {factory}, which isn't a Safe factory")));
        }
        insp.summary.extend(creation::check(c, opts, call)?.notes);
    }
    // Who pays the gas: the Safe (no paymaster), or a configured paymaster.
    let pm = field_bytes(m, "paymasterAndData")?;
    if !pm.is_empty() {
        let paymaster = pm.get(..20).and_then(|p| Address::try_from(p).ok()).ok_or_else(|| bad("paymasterAndData shorter than an address"))?;
        if !opts.paymasters.contains(&paymaster) {
            return Err(reject(SAFE_PAYMASTER, format!("paymaster {paymaster} isn't configured: a paymaster may charge the Safe")));
        }
    }
    let valid_until = field_u256(m, "validUntil")?;
    if !valid_until.is_zero() && valid_until <= U256::from(req.now) {
        return Err(reject(codes::DEADLINE, format!("SafeOp validUntil {valid_until} has passed")));
    }
    // What it executes: executeUserOp(to, value, data, operation) on the module, from the Safe.
    let call = field_bytes(m, "callData")?;
    let (to, value, data, operation) = match call.get(..4) {
        Some(s) if s == executeUserOpCall::SELECTOR => {
            let c = executeUserOpCall::abi_decode(&call).map_err(|e| bad(format!("callData: {e}")))?;
            (c.to, c.value, c.data, c.operation)
        }
        Some(s) if s == executeUserOpWithErrorStringCall::SELECTOR => {
            let c = executeUserOpWithErrorStringCall::abi_decode(&call).map_err(|e| bad(format!("callData: {e}")))?;
            (c.to, c.value, c.data, c.operation)
        }
        _ => return Err(bad("SafeOp callData isn't executeUserOp")),
    };
    let mut p = Payload::default();
    Envelope { c, opts, safe }.check(to, value, &data, operation, &mut p)?;
    insp.note(format!("4337 operation #{} of {safe}", field_u256(m, "nonce")?));
    insp.summary.extend(p.notes);
    Ok(())
}

/// Proposer registration: the signer lets `delegateAddress` queue transactions for its Safes.
fn delegate(req: &Request, td: &TypedDataRequest, insp: &mut Inspection) -> Verdict {
    only_types(td, &["Delegate"])?;
    let d = &td.typed.domain;
    if d.verifying_contract.is_some() || d.salt.is_some() || d.version.as_deref() != Some("1.0") {
        return Err(bad("not a Safe service delegate domain"));
    }
    match td.domain_chain_id() {
        Some(c) if c == req.chain_id => {}
        _ => return Err(bad("delegate typed data for another chain")),
    }
    let m = td.message();
    match d.name.as_deref() {
        Some("Safe Transaction Service") => exact_type(td, "Delegate", DELEGATE_TX_SERVICE)?,
        Some("Safe Queue Service") => {
            exact_type(td, "Delegate", DELEGATE_QUEUE_SERVICE)?;
            let action = field(m, "action").and_then(Value::as_str).unwrap_or_default();
            if !["add", "delete", "edit"].contains(&action) {
                return Err(bad(format!("delegate action {action:?}")));
            }
        }
        _ => return Err(bad("not a Safe service delegate domain")),
    }
    let delegate = field_address(m, "delegateAddress")?;
    if delegate == Address::ZERO {
        return Err(bad("delegate is the zero address"));
    }
    // `totp` is the hour the signature was made in; the services accept the current and the
    // previous hour.
    let totp = field_u256(m, "totp")?;
    let hour = U256::from(req.now / 3600);
    if totp > hour || totp + U256::from(1) < hour {
        return Err(reject(codes::DEADLINE, format!("delegate totp {totp} isn't the current hour {hour}")));
    }
    insp.note(format!("register {delegate} as a proposer"));
    Ok(())
}
