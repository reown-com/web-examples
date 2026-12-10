//! Universal Router `execute(bytes commands, bytes[] inputs, uint256 deadline)`.
//!
//! The command stream is decoded in full, command by command, exactly as the router's
//! `Dispatcher` reads it (https://github.com/Uniswap/universal-router/blob/main/contracts/base/Dispatcher.sol,
//! command ids in `contracts/libraries/Commands.sol`). Inputs are read by word position, as the
//! router's assembly does, so the decoder covers every router version: later versions only
//! append fields.
//!
//! Recipient sentinels: `address(1)` is the user (`msgSender`), `address(2)` the router.

#![allow(missing_docs)]

use {
    super::{
        MAX_TX_DEADLINE, Plan,
        addresses::RouterVersion,
        pools::{decode_v3_path, is_contract_balance, v2_pair, v3_pool},
        positions,
        v4::{self, ADDRESS_THIS, Executor, MSG_SENDER},
    },
    crate::{
        abi::{PermitBatch, PermitSingle},
        filters,
        policy::{Rejection, Verdict, codes},
        request::Call,
    },
    alloy::{
        primitives::{Address, Bytes, U256},
        sol,
        sol_types::{SolCall, SolValue},
    },
    std::collections::BTreeSet,
};

sol! {
    interface IUniversalRouter {
        function execute(bytes commands, bytes[] inputs, uint256 deadline) external payable;
        function execute(bytes commands, bytes[] inputs) external payable;
    }

    struct AllowanceTransferDetails {
        address from;
        address to;
        uint160 amount;
        address token;
    }
}

pub const V3_SWAP_EXACT_IN: u8 = 0x00;
pub const V3_SWAP_EXACT_OUT: u8 = 0x01;
pub const PERMIT2_TRANSFER_FROM: u8 = 0x02;
pub const PERMIT2_PERMIT_BATCH: u8 = 0x03;
pub const SWEEP: u8 = 0x04;
pub const TRANSFER: u8 = 0x05;
pub const PAY_PORTION: u8 = 0x06;
pub const PAY_PORTION_FULL_PRECISION: u8 = 0x07;
pub const V2_SWAP_EXACT_IN: u8 = 0x08;
pub const V2_SWAP_EXACT_OUT: u8 = 0x09;
pub const PERMIT2_PERMIT: u8 = 0x0a;
pub const WRAP_ETH: u8 = 0x0b;
pub const UNWRAP_WETH: u8 = 0x0c;
pub const PERMIT2_TRANSFER_FROM_BATCH: u8 = 0x0d;
pub const BALANCE_CHECK_ERC20: u8 = 0x0e;
pub const V4_SWAP: u8 = 0x10;
pub const V3_POSITION_MANAGER_PERMIT: u8 = 0x11;
pub const V3_POSITION_MANAGER_CALL: u8 = 0x12;
pub const V4_INITIALIZE_POOL: u8 = 0x13;
pub const V4_POSITION_MANAGER_CALL: u8 = 0x14;
pub const EXECUTE_SUB_PLAN: u8 = 0x21;
pub const ACROSS_V4_DEPOSIT_V3: u8 = 0x40;

pub const FLAG_ALLOW_REVERT: u8 = 0x80;
pub const COMMAND_TYPE_MASK: u8 = 0x7f;

const MAX_SUB_PLAN_DEPTH: usize = 3;

fn bad(msg: impl Into<String>) -> Rejection {
    Rejection::new(codes::MALFORMED, msg)
}

/// Reads command inputs the way the router's assembly does: 32-byte words by index, with
/// dynamic values (`bytes`, `address[]`) behind an offset word.
struct Words<'a>(&'a [u8]);

impl<'a> Words<'a> {
    fn word(&self, i: usize) -> Result<U256, Rejection> {
        self.0
            .get(i * 32..i * 32 + 32)
            .map(U256::from_be_slice)
            .ok_or_else(|| bad("command input too short"))
    }

    fn address(&self, i: usize) -> Result<Address, Rejection> {
        let w = self.word(i)?;
        if w >> 160 != U256::ZERO {
            return Err(bad("an address with dirty high bits"));
        }
        Ok(Address::from_word(w.into()))
    }

    fn bool(&self, i: usize) -> Result<bool, Rejection> {
        match self.word(i)? {
            w if w.is_zero() => Ok(false),
            w if w == U256::from(1) => Ok(true),
            _ => Err(bad("a bool that isn't 0 or 1")),
        }
    }

    fn offset(&self, i: usize) -> Result<usize, Rejection> {
        let o: usize = self.word(i)?.try_into().map_err(|_| bad("offset out of range"))?;
        if !o.is_multiple_of(32) || o >= self.0.len() {
            return Err(bad("offset out of range"));
        }
        Ok(o)
    }

    fn bytes(&self, i: usize) -> Result<&'a [u8], Rejection> {
        let o = self.offset(i)?;
        let len: usize = U256::from_be_slice(&self.0[o..o + 32]).try_into().map_err(|_| bad("length out of range"))?;
        self.0.get(o + 32..o + 32 + len).ok_or_else(|| bad("bytes out of range"))
    }

    fn address_array(&self, i: usize) -> Result<Vec<Address>, Rejection> {
        let o = self.offset(i)?;
        let len: usize = U256::from_be_slice(&self.0[o..o + 32]).try_into().map_err(|_| bad("length out of range"))?;
        if len > 16 {
            return Err(bad("path too long"));
        }
        let inner = Words(&self.0[o + 32..]);
        (0..len).map(|k| inner.address(k)).collect()
    }
}

/// Decodes and checks a call to an allowlisted Universal Router.
pub fn inspect(plan: &mut Plan<'_>, call: &Call, version: RouterVersion) -> Verdict {
    let sel = call.selector().ok_or_else(|| bad("router call without selector"))?;
    let (commands, inputs) = if sel == IUniversalRouter::execute_0Call::SELECTOR {
        let c = IUniversalRouter::execute_0Call::abi_decode(&call.data).map_err(|e| bad(format!("execute: {e}")))?;
        filters::deadline(plan.now, c.deadline, MAX_TX_DEADLINE, "router deadline")?;
        (c.commands, c.inputs)
    } else {
        return Err(Rejection::new(
            codes::SELECTOR,
            "only execute(commands, inputs, deadline) is signed: a router call without a deadline can be held and executed at any later price",
        ));
    };
    if !call.value.is_zero() {
        plan.spend(Address::ZERO, call.value);
    }
    let router = call.to;
    plan.expect().transit.insert(router);
    let mut native_used = false;
    run(plan, router, version, &commands, &inputs, 0, &mut native_used)?;
    if !call.value.is_zero() && !native_used {
        return Err(Rejection::new(codes::VALUE, "the router call sends ETH but no command uses it"));
    }
    Ok(())
}

fn run(
    plan: &mut Plan<'_>,
    router: Address,
    version: RouterVersion,
    commands: &[u8],
    inputs: &[Bytes],
    depth: usize,
    native_used: &mut bool,
) -> Verdict {
    if commands.len() != inputs.len() {
        return Err(bad("commands and inputs differ in length"));
    }
    let account = plan.account;
    let map = |r: Address| match r {
        MSG_SENDER => account,
        ADDRESS_THIS => router,
        r => r,
    };
    let d = plan.d;
    for (raw, input) in commands.iter().zip(inputs) {
        let command = raw & COMMAND_TYPE_MASK;
        let w = Words(input);
        match command {
            V3_SWAP_EXACT_IN | V3_SWAP_EXACT_OUT => {
                let recipient = map(w.address(0)?);
                let amount = w.word(2 - usize::from(command == V3_SWAP_EXACT_IN))?;
                let payer_is_user = w.bool(4)?;
                let (tokens, fees) = decode_v3_path(w.bytes(3)?).ok_or_else(|| bad("invalid v3 path"))?;
                for (pair, fee) in tokens.windows(2).zip(&fees) {
                    plan.pool(v3_pool(d.v3_factory, pair[0], pair[1], *fee));
                }
                // Exact output paths are encoded output first.
                let input_token = if command == V3_SWAP_EXACT_IN { tokens[0] } else { *tokens.last().expect("path") };
                swap_payment(plan, payer_is_user, input_token, amount)?;
                swap_recipient(plan, router, recipient)?;
                plan.note(format!("v3 swap {} -> {}", tokens[0], tokens[tokens.len() - 1]));
            }
            V2_SWAP_EXACT_IN | V2_SWAP_EXACT_OUT => {
                let factory = d.v2_factory.ok_or_else(|| Rejection::new(codes::CONTRACT, "no Uniswap v2 on this chain"))?;
                let recipient = map(w.address(0)?);
                let amount = w.word(2 - usize::from(command == V2_SWAP_EXACT_IN))?;
                let payer_is_user = w.bool(4)?;
                let path = w.address_array(3)?;
                if path.len() < 2 {
                    return Err(bad("v2 path shorter than 2"));
                }
                for pair in path.windows(2) {
                    plan.pool(v2_pair(factory, pair[0], pair[1]));
                }
                swap_payment(plan, payer_is_user, path[0], amount)?;
                swap_recipient(plan, router, recipient)?;
                plan.note(format!("v2 swap {} -> {}", path[0], path[path.len() - 1]));
            }
            PERMIT2_TRANSFER_FROM => {
                let token = w.address(0)?;
                let recipient = map(w.address(1)?);
                let amount = w.word(2)?;
                plan.spend(token, amount);
                transfer_recipient(plan, router, recipient, "PERMIT2_TRANSFER_FROM recipient")?;
            }
            PERMIT2_TRANSFER_FROM_BATCH => {
                let details = <Vec<AllowanceTransferDetails>>::abi_decode(input).map_err(|e| bad(format!("PERMIT2_TRANSFER_FROM_BATCH: {e}")))?;
                for t in details {
                    if t.from != account {
                        return Err(Rejection::new(codes::UNEXPECTED_FLOW, format!("a Permit2 transfer from {}, not you", t.from)));
                    }
                    plan.spend(t.token, U256::from(t.amount));
                    transfer_recipient(plan, router, map(t.to), "PERMIT2_TRANSFER_FROM_BATCH recipient")?;
                }
            }
            PERMIT2_PERMIT => {
                // PermitSingle in the first 6 words, then the signature.
                let (permit, _sig) = <(PermitSingle, Bytes)>::abi_decode_params(input).map_err(|e| bad(format!("PERMIT2_PERMIT: {e}")))?;
                if permit.spender != router {
                    return Err(Rejection::new(codes::APPROVAL, format!("a Permit2 permit for {}, not this router", permit.spender)));
                }
                plan.note(format!("Permit2 permit for {} to the router", permit.details.token));
            }
            PERMIT2_PERMIT_BATCH => {
                let (permit, _sig) = <(PermitBatch, Bytes)>::abi_decode_params(input).map_err(|e| bad(format!("PERMIT2_PERMIT_BATCH: {e}")))?;
                if permit.spender != router {
                    return Err(Rejection::new(codes::APPROVAL, format!("a Permit2 batch permit for {}, not this router", permit.spender)));
                }
            }
            SWEEP => {
                let recipient = map(w.address(1)?);
                filters::recipient(account, recipient, &[router], "SWEEP recipient")?;
            }
            TRANSFER => {
                let recipient = map(w.address(1)?);
                if recipient != account && recipient != router {
                    if plan.fees.recipients.contains(&recipient) {
                        // A flat fee; the simulation caps its share.
                        plan.fee(recipient, U256::ZERO)?;
                    } else {
                        transfer_recipient(plan, router, recipient, "TRANSFER recipient")?;
                    }
                }
            }
            PAY_PORTION | PAY_PORTION_FULL_PRECISION => {
                let recipient = map(w.address(1)?);
                let portion = w.word(2)?;
                let bps = if command == PAY_PORTION { portion } else { portion * U256::from(10_000) / U256::from(10u64.pow(18)) };
                if recipient != account && recipient != router {
                    plan.fee(recipient, bps)?;
                }
            }
            WRAP_ETH => {
                let recipient = map(w.address(0)?);
                filters::recipient(account, recipient, &[router], "WRAP_ETH recipient")?;
                *native_used = true;
            }
            UNWRAP_WETH => {
                let recipient = map(w.address(0)?);
                filters::recipient(account, recipient, &[router], "UNWRAP_WETH recipient")?;
            }
            BALANCE_CHECK_ERC20 => {}
            V4_SWAP if version >= RouterVersion::V2_0 => {
                let exec = Executor::Router { address: router, per_hop: version >= RouterVersion::V2_1 };
                // The router pays native settles from the ETH sent with the call.
                *native_used = true;
                v4::inspect_plan(plan, exec, input, &BTreeSet::new())?;
            }
            V4_INITIALIZE_POOL if version >= RouterVersion::V2_0 => {
                plan.note("initialize a v4 pool");
            }
            V3_POSITION_MANAGER_PERMIT if version >= RouterVersion::V2_0 => {
                positions::check_v3_router_permit(plan, router, input)?;
            }
            V3_POSITION_MANAGER_CALL if version >= RouterVersion::V2_0 => {
                positions::check_v3_router_call(plan, router, input)?;
            }
            V4_POSITION_MANAGER_CALL if version >= RouterVersion::V2_0 => {
                *native_used = true;
                let call = Call { to: d.v4_position_manager, data: input.clone(), value: U256::ZERO };
                positions::inspect_v4(plan, &call, &BTreeSet::new())?;
            }
            EXECUTE_SUB_PLAN if version >= RouterVersion::V2_0 => {
                if depth >= MAX_SUB_PLAN_DEPTH {
                    return Err(bad("sub-plans nested too deep"));
                }
                let (c, i) = <(Bytes, Vec<Bytes>)>::abi_decode_params(input).map_err(|e| bad(format!("EXECUTE_SUB_PLAN: {e}")))?;
                run(plan, router, version, &c, &i, depth + 1, native_used)?;
            }
            ACROSS_V4_DEPOSIT_V3 => {
                return Err(Rejection::new(
                    codes::CROSS_CHAIN,
                    "bridging through the router (ACROSS_V4_DEPOSIT_V3) isn't covered by this policy",
                ));
            }
            other => {
                return Err(Rejection::new(codes::SELECTOR, format!("router command 0x{other:02x} isn't one this policy decodes")));
            }
        }
    }
    Ok(())
}

/// Who pays a v2/v3 swap: the user (through Permit2, capped by `amountIn` / `amountInMax`) or
/// the router (from what earlier commands put there).
fn swap_payment(plan: &mut Plan<'_>, payer_is_user: bool, token: Address, amount: U256) -> Verdict {
    if payer_is_user {
        if is_contract_balance(amount) {
            return Err(bad("a user-paid swap of the router's whole balance"));
        }
        plan.spend(token, amount);
    }
    Ok(())
}

/// A swap's output goes to the user, the router (for later commands), or straight into the
/// next pool of a mixed route.
fn swap_recipient(plan: &mut Plan<'_>, router: Address, recipient: Address) -> Verdict {
    if recipient != plan.account && recipient != router {
        plan.pool_recipients.push((recipient, "swap recipient"));
    }
    Ok(())
}

fn transfer_recipient(plan: &mut Plan<'_>, router: Address, recipient: Address, what: &'static str) -> Verdict {
    if recipient != plan.account && recipient != router {
        plan.pool_recipients.push((recipient, what));
    }
    Ok(())
}

/// Encodes an `execute` call (tests and examples).
pub fn encode_execute(commands: &[u8], inputs: Vec<Vec<u8>>, deadline: u64) -> Vec<u8> {
    IUniversalRouter::execute_0Call {
        commands: Bytes::from(commands.to_vec()),
        inputs: inputs.into_iter().map(Bytes::from).collect(),
        deadline: U256::from(deadline),
    }
    .abi_encode()
}
