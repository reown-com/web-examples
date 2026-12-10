//! The Safe-level envelope: the rules every Safe transaction must follow, whether it arrives as
//! an `execTransaction` the owner sends, a `SafeTx` the owner signs off-chain, or a 4337 `SafeOp`.
//!
//! A Safe is a generic wallet: what it does with its own funds (pay someone, swap on a dApp,
//! vote) is the owners' business and isn't something Safe{Wallet}'s backend can judge. What the
//! backend can judge is whether the request is a Safe transaction shaped the way Safe{Wallet}
//! shapes them, and whether it touches the parts of the Safe that decide who controls it:
//!
//! - `operation = 1` (delegatecall) runs foreign code with the Safe's storage. It is allowed only
//!   into Safe's own libraries: MultiSend / MultiSendCallOnly (each entry decoded and checked
//!   again), SignMessageLib, SafeMigration and SafeToL2Migration.
//! - Calls to the Safe itself (owner, threshold, module, guard, fallback handler and singleton
//!   changes) are decoded one by one. Modules and guards can take over or brick the Safe, and the
//!   fallback handler answers EIP-1271 for it, so each must be an official Safe contract or one
//!   the operator configured. Anything else on the Safe itself is refused.
//! - Calls elsewhere are the Safe's own business. Native and ERC-20 transfers and approvals are
//!   decoded, so the simulation can be held to them; any other call is an opaque contract
//!   interaction, allowed but marked as such.

use {
    super::{
        Options,
        abi::{
            IAllowanceModule, IMultiSend, ISafe, ISafeMigration, ISafeToL2Migration,
            ISignMessageLib,
        },
        addresses::Contracts,
        reject,
    },
    crate::{
        abi::IERC20,
        filters::tokens,
        policy::{Rejection, Verdict, codes},
        request::Call,
        simulate::Asset,
    },
    alloy::{
        primitives::{Address, Bytes, U256, address},
        sol_types::SolCall,
    },
    std::collections::{BTreeMap, BTreeSet},
};

/// The Safe's linked-list sentinel: never an owner or a module.
pub const SENTINEL: Address = address!("0000000000000000000000000000000000000001");
/// The most entries a MultiSend batch may have.
pub const MAX_BATCH: usize = 64;

pub const SAFE_DELEGATECALL: &str = "safe_delegatecall_not_allowed";
pub const SAFE_MODULE: &str = "safe_module_not_allowed";
pub const SAFE_GUARD: &str = "safe_guard_not_allowed";
pub const SAFE_FALLBACK_HANDLER: &str = "safe_fallback_handler_not_allowed";
pub const SAFE_OWNERS: &str = "safe_owner_change_not_allowed";
pub const SAFE_REFUND: &str = "safe_refund_not_allowed";
pub const SAFE_OPAQUE_HASH: &str = "safe_opaque_hash";
pub const SAFE_MESSAGES: &str = "safe_messages_not_allowed";
pub const SAFE_INFRASTRUCTURE: &str = "safe_infrastructure_call";

/// What one Safe transaction does, as far as calldata tells.
#[derive(Debug, Clone)]
pub struct Payload {
    /// Whether every call was decoded (transfers, approvals, Safe administration). An opaque
    /// call (any other contract interaction) can move any of the Safe's assets, so its value
    /// flows can't be bounded from calldata.
    pub transparent: bool,
    /// The most the Safe may lose of each asset, from decoded transfers and call values.
    pub outflow: BTreeMap<Asset, U256>,
    /// Who the decoded transfers pay.
    pub recipients: BTreeSet<Address>,
    /// Who the decoded approvals grant to.
    pub spenders: BTreeSet<Address>,
    pub notes: Vec<String>,
}

impl Default for Payload {
    fn default() -> Self {
        Self {
            transparent: true,
            outflow: BTreeMap::new(),
            recipients: BTreeSet::new(),
            spenders: BTreeSet::new(),
            notes: Vec::new(),
        }
    }
}

impl Payload {
    fn spend(&mut self, asset: Asset, amount: U256) {
        let e = self.outflow.entry(asset).or_insert(U256::ZERO);
        *e = e.saturating_add(amount);
    }
}

/// The context of one Safe transaction.
pub struct Envelope<'a> {
    pub c: &'a Contracts,
    pub opts: &'a Options,
    /// The Safe that executes it.
    pub safe: Address,
}

/// One entry of a MultiSend batch: `operation (1) | to (20) | value (32) | len (32) | data`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchEntry {
    pub operation: u8,
    pub to: Address,
    pub value: U256,
    pub data: Bytes,
}

/// Decodes MultiSend's packed `transactions`. Refuses a truncated or oversized batch.
pub fn decode_batch(b: &[u8]) -> Result<Vec<BatchEntry>, Rejection> {
    let bad = |m: &str| reject(codes::MALFORMED, format!("MultiSend batch: {m}"));
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let head = b.get(i..i + 85).ok_or_else(|| bad("truncated entry"))?;
        let len = U256::from_be_slice(&head[53..85]);
        let len: usize = len.try_into().map_err(|_| bad("entry length overflows"))?;
        let end = (i + 85)
            .checked_add(len)
            .filter(|e| *e <= b.len())
            .ok_or_else(|| bad("entry data runs past the end"))?;
        out.push(BatchEntry {
            operation: head[0],
            to: Address::from_slice(&head[1..21]),
            value: U256::from_be_slice(&head[21..53]),
            data: Bytes::copy_from_slice(&b[i + 85..end]),
        });
        i = end;
        if out.len() > MAX_BATCH {
            return Err(bad(&format!("more than {MAX_BATCH} entries")));
        }
    }
    if out.is_empty() {
        return Err(bad("empty"));
    }
    Ok(out)
}

/// Encodes a MultiSend batch (the inverse of [`decode_batch`]), for tests and fixtures.
pub fn encode_batch(entries: &[BatchEntry]) -> Vec<u8> {
    let mut b = Vec::new();
    for e in entries {
        b.push(e.operation);
        b.extend_from_slice(e.to.as_slice());
        b.extend_from_slice(&e.value.to_be_bytes::<32>());
        b.extend_from_slice(&U256::from(e.data.len()).to_be_bytes::<32>());
        b.extend_from_slice(&e.data);
    }
    b
}

/// Safe{Wallet} never uses the Safe's gas refund: `baseGas`, `gasPrice`, `gasToken` and
/// `refundReceiver` are zero. A refund pays whoever executes (or `refundReceiver`) from the
/// Safe's funds, a known way to drain a Safe through a signature that looks harmless.
pub fn check_refund(
    base_gas: U256,
    gas_price: U256,
    gas_token: Address,
    refund_receiver: Address,
) -> Verdict {
    if base_gas.is_zero()
        && gas_price.is_zero()
        && gas_token == Address::ZERO
        && refund_receiver == Address::ZERO
    {
        Ok(())
    } else {
        Err(reject(
            SAFE_REFUND,
            format!(
                "the Safe transaction pays a gas refund (baseGas {base_gas}, gasPrice {gas_price}, gasToken {gas_token}, refundReceiver {refund_receiver}), which Safe{{Wallet}} never sets"
            ),
        ))
    }
}

fn selector(data: &[u8]) -> Option<[u8; 4]> {
    data.get(..4).map(|s| s.try_into().expect("4 bytes"))
}

fn decode<C: SolCall>(data: &[u8]) -> Result<C, Rejection> {
    C::abi_decode(data).map_err(|e| {
        reject(
            codes::MALFORMED,
            format!("{} doesn't decode: {e}", C::SIGNATURE),
        )
    })
}

impl Envelope<'_> {
    /// Checks one Safe operation (`to`, `value`, `data`, `operation`).
    pub fn check(&self, to: Address, value: U256, data: &[u8], operation: u8, out: &mut Payload) -> Verdict {
        match operation {
            0 => self.call(to, value, data, out),
            1 => self.delegatecall(to, value, data, out, false),
            n => Err(reject(
                codes::MALFORMED,
                format!("Safe operation {n} is neither call (0) nor delegatecall (1)"),
            )),
        }
    }

    fn delegatecall(&self, to: Address, value: U256, data: &[u8], out: &mut Payload, in_batch: bool) -> Verdict {
        let c = self.c;
        // The Safe ignores `value` on a delegatecall (`execute` passes it only to a call), and some
        // SDKs fill in the batch's total there: it moves nothing, so it isn't counted or refused.
        let _ = value;
        let sel = selector(data);
        if c.is_multi_send(to) && sel == Some(IMultiSend::multiSendCall::SELECTOR) {
            if in_batch {
                return Err(reject(SAFE_DELEGATECALL, "a MultiSend nested in a MultiSend"));
            }
            let call_only = c.multi_send_call_only.contains(&to);
            let batch = decode_batch(&decode::<IMultiSend::multiSendCall>(data)?.transactions)?;
            out.notes.push(format!("batch of {} via MultiSend{}", batch.len(), if call_only { "CallOnly" } else { "" }));
            for e in &batch {
                match e.operation {
                    0 => self.call(e.to, e.value, &e.data, out)?,
                    1 if !call_only => self.delegatecall(e.to, e.value, &e.data, out, true)?,
                    n => {
                        return Err(reject(
                            SAFE_DELEGATECALL,
                            format!("batch entry with operation {n} to {}", e.to),
                        ));
                    }
                }
            }
            return Ok(());
        }
        if c.sign_message_libs.contains(&to) && sel == Some(ISignMessageLib::signMessageCall::SELECTOR) {
            let m = decode::<ISignMessageLib::signMessageCall>(data)?;
            if !self.opts.sign_messages {
                return Err(reject(SAFE_MESSAGES, "this service doesn't sign Safe messages"));
            }
            out.notes.push(format!(
                "on-chain Safe message signature over {} bytes (the message itself isn't decoded)",
                m._data.len()
            ));
            return Ok(());
        }
        if c.migrations.contains(&to) {
            let known = [
                ISafeMigration::migrateSingletonCall::SELECTOR,
                ISafeMigration::migrateWithFallbackHandlerCall::SELECTOR,
                ISafeMigration::migrateL2SingletonCall::SELECTOR,
                ISafeMigration::migrateL2WithFallbackHandlerCall::SELECTOR,
            ];
            if sel.is_some_and(|s| known.contains(&s)) && data.len() == 4 {
                out.notes.push(format!("upgrade the Safe through SafeMigration {to}"));
                return Ok(());
            }
        }
        if c.to_l2_migrations.contains(&to) {
            if sel == Some(ISafeToL2Migration::migrateToL2Call::SELECTOR) {
                let m = decode::<ISafeToL2Migration::migrateToL2Call>(data)?;
                self.l2_singleton(m.l2Singleton)?;
                out.notes.push(format!("migrate the Safe to the L2 singleton {}", m.l2Singleton));
                return Ok(());
            }
            if sel == Some(ISafeToL2Migration::migrateFromV111Call::SELECTOR) {
                let m = decode::<ISafeToL2Migration::migrateFromV111Call>(data)?;
                self.l2_singleton(m.l2Singleton)?;
                self.fallback_handler(m.fallbackHandler)?;
                out.notes.push(format!("migrate the v1.1.1 Safe to the L2 singleton {}", m.l2Singleton));
                return Ok(());
            }
        }
        Err(reject(
            SAFE_DELEGATECALL,
            format!(
                "delegatecall to {to} (selector {}): only Safe's own MultiSend, SignMessageLib and migration contracts may run with the Safe's storage",
                sel.map(alloy::hex::encode).unwrap_or_default()
            ),
        ))
    }

    fn l2_singleton(&self, s: Address) -> Verdict {
        match self.c.singleton(s) {
            Some(v) if v.ends_with("+L2") => Ok(()),
            _ => Err(reject(SAFE_DELEGATECALL, format!("{s} isn't an official L2 Safe singleton"))),
        }
    }

    fn fallback_handler(&self, h: Address) -> Verdict {
        super::creation::check_fallback_handler(self.c, self.opts, h)
    }

    fn call(&self, to: Address, value: U256, data: &[u8], out: &mut Payload) -> Verdict {
        if to == self.safe {
            return self.self_call(value, data, out);
        }
        if self.c.allowance_modules.contains(&to) {
            return self.allowance_admin(value, data, out);
        }
        if self.c.infrastructure().contains(&to) {
            return Err(reject(
                SAFE_INFRASTRUCTURE,
                format!("a plain call from the Safe to the Safe contract {to}, which Safe{{Wallet}} never makes"),
            ));
        }
        if data.is_empty() {
            out.spend(Asset::Native, value);
            out.recipients.insert(to);
            out.notes.push(format!("send {value} wei to {to}"));
            return Ok(());
        }
        if !value.is_zero() {
            out.spend(Asset::Native, value);
        }
        let call = Call { to, data: Bytes::copy_from_slice(data), value };
        if value.is_zero() {
            if let Some(a) = tokens::decode_approval(&call) {
                if a.grants() {
                    out.spenders.insert(a.spender());
                }
                out.notes.push(format!("approval on {to}: {a:?}"));
                return Ok(());
            }
            if selector(data) == Some(IERC20::transferCall::SELECTOR)
                && let Ok(t) = IERC20::transferCall::abi_decode(data)
            {
                out.spend(Asset::Erc20 { token: to }, t.amount);
                out.recipients.insert(t.to);
                out.notes.push(format!("transfer {} of token {to} to {}", t.amount, t.to));
                return Ok(());
            }
        }
        out.transparent = false;
        out.notes.push(format!(
            "call 0x{} on {to} with {value} wei: a contract interaction the policy doesn't decode",
            selector(data).map(alloy::hex::encode).unwrap_or_default()
        ));
        Ok(())
    }

    fn owner_changes(&self) -> Verdict {
        if self.opts.owner_changes {
            Ok(())
        } else {
            Err(reject(SAFE_OWNERS, "this service doesn't sign owner or threshold changes"))
        }
    }

    fn new_owner(&self, o: Address) -> Verdict {
        if o == Address::ZERO || o == SENTINEL || o == self.safe {
            return Err(reject(SAFE_OWNERS, format!("{o} can't be an owner of the Safe")));
        }
        Ok(())
    }

    fn threshold(t: U256) -> Verdict {
        if t.is_zero() {
            Err(reject(SAFE_OWNERS, "a threshold of zero"))
        } else {
            Ok(())
        }
    }

    /// A call from the Safe to itself: its own administration.
    fn self_call(&self, value: U256, data: &[u8], out: &mut Payload) -> Verdict {
        use ISafe::*;
        if !value.is_zero() {
            return Err(reject(codes::VALUE, "the Safe sending value to itself"));
        }
        let Some(sel) = selector(data) else {
            return Err(reject(codes::SELECTOR, "a call from the Safe to itself without a function"));
        };
        let note = |out: &mut Payload, s: String| out.notes.push(s);
        match sel {
            addOwnerWithThresholdCall::SELECTOR => {
                self.owner_changes()?;
                let c = decode::<addOwnerWithThresholdCall>(data)?;
                self.new_owner(c.owner)?;
                Self::threshold(c._threshold)?;
                note(out, format!("add owner {}, threshold {}", c.owner, c._threshold));
            }
            removeOwnerCall::SELECTOR => {
                self.owner_changes()?;
                let c = decode::<removeOwnerCall>(data)?;
                Self::threshold(c._threshold)?;
                note(out, format!("remove owner {}, threshold {}", c.owner, c._threshold));
            }
            swapOwnerCall::SELECTOR => {
                self.owner_changes()?;
                let c = decode::<swapOwnerCall>(data)?;
                self.new_owner(c.newOwner)?;
                note(out, format!("replace owner {} with {}", c.oldOwner, c.newOwner));
            }
            changeThresholdCall::SELECTOR => {
                self.owner_changes()?;
                let c = decode::<changeThresholdCall>(data)?;
                Self::threshold(c._threshold)?;
                note(out, format!("change threshold to {}", c._threshold));
            }
            enableModuleCall::SELECTOR => {
                let m = decode::<enableModuleCall>(data)?.module;
                let known = self.c.allowance_modules.contains(&m)
                    || self.c.module_4337(m).is_some()
                    || self.opts.modules.contains(&m);
                if !known {
                    return Err(reject(
                        SAFE_MODULE,
                        format!("enable module {m}: a module can move all of the Safe's funds without the owners, and this one isn't an official Safe module"),
                    ));
                }
                note(out, format!("enable module {m}"));
            }
            disableModuleCall::SELECTOR => {
                let c = decode::<disableModuleCall>(data)?;
                note(out, format!("disable module {}", c.module));
            }
            setGuardCall::SELECTOR | setModuleGuardCall::SELECTOR => {
                let g = if sel == setGuardCall::SELECTOR {
                    decode::<setGuardCall>(data)?.guard
                } else {
                    decode::<setModuleGuardCall>(data)?.moduleGuard
                };
                if g != Address::ZERO && !self.opts.guards.contains(&g) {
                    return Err(reject(
                        SAFE_GUARD,
                        format!("set guard {g}: a guard can block every transaction of the Safe, and this one isn't configured"),
                    ));
                }
                note(out, if g == Address::ZERO { "remove the guard".into() } else { format!("set guard {g}") });
            }
            setFallbackHandlerCall::SELECTOR => {
                let h = decode::<setFallbackHandlerCall>(data)?.handler;
                self.fallback_handler(h)?;
                note(out, format!("set fallback handler {h}"));
            }
            changeMasterCopyCall::SELECTOR => {
                let s = decode::<changeMasterCopyCall>(data)?._masterCopy;
                if self.c.singleton(s).is_none() {
                    return Err(reject(SAFE_DELEGATECALL, format!("change the singleton to {s}, which isn't an official Safe singleton")));
                }
                note(out, format!("change the singleton to {s}"));
            }
            approveHashCall::SELECTOR => {
                return Err(reject(SAFE_OPAQUE_HASH, "approveHash: the hash it approves can't be decoded"));
            }
            other => {
                return Err(reject(
                    codes::SELECTOR,
                    format!("selector 0x{} on the Safe itself isn't one Safe{{Wallet}} uses", alloy::hex::encode(other)),
                ));
            }
        }
        Ok(())
    }

    /// Spending-limit administration on the AllowanceModule (keyed by the calling Safe).
    fn allowance_admin(&self, value: U256, data: &[u8], out: &mut Payload) -> Verdict {
        use IAllowanceModule::*;
        if !value.is_zero() {
            return Err(reject(codes::VALUE, "a call to the AllowanceModule with value"));
        }
        match selector(data) {
            Some(addDelegateCall::SELECTOR) => {
                let d = decode::<addDelegateCall>(data)?.delegate;
                out.notes.push(format!("add spending-limit beneficiary {d}"));
            }
            Some(setAllowanceCall::SELECTOR) => {
                let c = decode::<setAllowanceCall>(data)?;
                out.notes.push(format!(
                    "spending limit of {} of token {} for {} (reset every {} min)",
                    c.allowanceAmount, c.token, c.delegate, c.resetTimeMin
                ));
            }
            Some(removeDelegateCall::SELECTOR) => {
                let c = decode::<removeDelegateCall>(data)?;
                out.notes.push(format!("remove spending-limit beneficiary {}", c.delegate));
            }
            Some(resetAllowanceCall::SELECTOR) => {
                let c = decode::<resetAllowanceCall>(data)?;
                out.notes.push(format!("reset the spending limit of {} for token {}", c.delegate, c.token));
            }
            Some(deleteAllowanceCall::SELECTOR) => {
                let c = decode::<deleteAllowanceCall>(data)?;
                out.notes.push(format!("delete the spending limit of {} for token {}", c.delegate, c.token));
            }
            _ => {
                return Err(reject(codes::SELECTOR, "the Safe calls the AllowanceModule with a function Safe{Wallet} doesn't use"));
            }
        }
        Ok(())
    }
}
