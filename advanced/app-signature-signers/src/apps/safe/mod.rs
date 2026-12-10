//! Safe{Wallet} (app.safe.global) as a dApp: what it asks an owner's wallet for, on behalf of a
//! Safe smart account, and how each is checked.
//!
//! Safe is a generic wallet. Whatever a Safe does with its own funds (pay someone, swap on a
//! dApp, sign a dApp's message) is the owners' decision, made in Safe{Wallet} or in a dApp
//! connected to the Safe, and Safe{Wallet}'s backend can't judge it. So the policy guarantees the
//! Safe-level envelope, not the inner intent: see [`envelope`] and `guarantees/safe.md`.
//!
//! | Request | Decoder | Rules |
//! |---|---|---|
//! | Create a Safe: `SafeProxyFactory.createProxyWithNonce` (+ chain-specific, callback-less) | [`creation`] | official factory and singleton; owners and threshold sane; setup delegatecall only to SafeToL2Setup / the 4337 module setup; official fallback handler; no deployment payment |
//! | Execute: `Safe.execTransaction` from an owner, or a batch of them through MultiSendCallOnly | [`envelope`] | no gas refund; delegatecall only to Safe libraries; MultiSend entries decoded one by one; Safe administration decoded (modules, guards and fallback handlers allowlisted); simulated: the proxy runs an official singleton, delegates nowhere else, the owner loses nothing, and decoded transfers bound what the Safe loses |
//! | Confirm off-chain: `SafeTx` (EIP-712, domain = the Safe) | [`typed`], [`envelope`] | the same envelope rules, statically |
//! | Sign a message: `SafeMessage` (EIP-712) and SignMessageLib (on-chain) | [`typed`], [`envelope`] | Safe domain on this chain; `SAFE_SIGN_MESSAGES` |
//! | 4337: `SafeOp` (EIP-712, domain = Safe4337Module) | [`typed`] | official module and its EntryPoint; `executeUserOp` decoded through the envelope; `initCode` checked as a creation; paymaster configured |
//! | Spending limits: AllowanceModule `executeAllowanceTransfer` from the beneficiary | here | the beneficiary is you; no payment; simulated |
//! | Proposers: `Delegate` (EIP-712, Safe Transaction / Queue Service) | [`typed`] | this chain, current hour, delegate not zero |
//! | Sign-in: SIWE `personal_sign` | here | domain, URI and chain are Safe{Wallet}'s |
//!
//! Refused on purpose: `approveHash` (the hash can't be decoded), `eth_sign` (refused by the
//! request parser), modules / guards / fallback handlers that aren't Safe's or configured,
//! delegatecalls anywhere else, gas refunds, and every other contract.
//!
//! Configuration:
//! - `SAFE_DOMAIN`: the host SIWE messages name, default `app.safe.global`.
//! - `SAFE_SIGN_MESSAGES`: sign `SafeMessage` and SignMessageLib requests, default `true`.
//! - `SAFE_OWNER_CHANGES`: sign owner and threshold changes, default `true`.
//! - `SAFE_MODULES`, `SAFE_GUARDS`, `SAFE_FALLBACK_HANDLERS`: extra modules, guards and fallback
//!   handlers a Safe may enable (e.g. a Zodiac Delay modifier for recovery). Empty by default.
//! - `SAFE_PAYMASTERS`: paymasters a `SafeOp` may use. Empty by default.

pub mod abi;
pub mod addresses;
pub mod creation;
pub mod envelope;
pub mod typed;

use {
    abi::{IAllowanceModule, IMultiSend, ISafe},
    addresses::Contracts,
    alloy::{
        primitives::{Address, U256},
        sol_types::SolCall,
    },
    envelope::{Envelope, Payload},
    crate::{
        filters::{self, flows},
        policy::{AppPolicy, Expectations, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request},
        simulate::{Asset, SimulationResult},
    },
    std::{collections::BTreeSet, str::FromStr, sync::Arc},
};

pub const SAFE_UNKNOWN_SINGLETON: &str = "safe_unknown_singleton";
pub const SAFE_OWNER_LOSES: &str = "safe_owner_loses_funds";

#[derive(Debug, Clone)]
pub struct Options {
    pub domain: String,
    pub sign_messages: bool,
    pub owner_changes: bool,
    pub modules: BTreeSet<Address>,
    pub guards: BTreeSet<Address>,
    pub fallback_handlers: BTreeSet<Address>,
    pub paymasters: BTreeSet<Address>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            domain: "app.safe.global".into(),
            sign_messages: true,
            owner_changes: true,
            modules: BTreeSet::new(),
            guards: BTreeSet::new(),
            fallback_handlers: BTreeSet::new(),
            paymasters: BTreeSet::new(),
        }
    }
}

pub struct Safe {
    pub opts: Options,
}

fn env_addresses(k: &str) -> anyhow::Result<BTreeSet<Address>> {
    std::env::var(k)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Address::from_str(s).map_err(|e| anyhow::anyhow!("{k}: {s}: {e}")))
        .collect()
}

fn env_bool(k: &str, default: bool) -> anyhow::Result<bool> {
    match std::env::var(k) {
        Err(_) => Ok(default),
        Ok(v) => match v.trim() {
            "" => Ok(default),
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            other => anyhow::bail!("{k}: {other} isn't true or false"),
        },
    }
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let d = Options::default();
    Ok(Arc::new(Safe {
        opts: Options {
            domain: std::env::var("SAFE_DOMAIN").ok().filter(|s| !s.is_empty()).unwrap_or(d.domain).to_ascii_lowercase(),
            sign_messages: env_bool("SAFE_SIGN_MESSAGES", d.sign_messages)?,
            owner_changes: env_bool("SAFE_OWNER_CHANGES", d.owner_changes)?,
            modules: env_addresses("SAFE_MODULES")?,
            guards: env_addresses("SAFE_GUARDS")?,
            fallback_handlers: env_addresses("SAFE_FALLBACK_HANDLERS")?,
            paymasters: env_addresses("SAFE_PAYMASTERS")?,
        },
    }))
}

pub(crate) fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// What a transaction bundle does, decoded. Rebuilt in `evaluate` (decoding is deterministic),
/// so nothing has to round-trip through `Inspection.app_data`.
#[derive(Debug, Default)]
struct Plan {
    summary: Vec<String>,
    /// Safes that execute a transaction, with what its calldata does.
    execs: Vec<(Address, Payload)>,
    /// Safes created.
    creations: usize,
    /// Spending-limit transfers: the Safe, what it pays, and to whom.
    allowance_transfers: Vec<(Address, Asset, U256, Address)>,
}

impl Safe {
    fn contracts(&self, chain_id: u64) -> Result<Contracts, Rejection> {
        addresses::contracts(chain_id).ok_or_else(|| reject(codes::CHAIN, "Safe{Wallet} isn't on this chain"))
    }

    fn plan(&self, c: &Contracts, req: &Request, calls: &[Call]) -> Result<Plan, Rejection> {
        let mut plan = Plan::default();
        for call in calls {
            filters::no_value(call)?;
            self.plan_call(c, req, call, &mut plan)?;
        }
        Ok(plan)
    }

    fn plan_call(&self, c: &Contracts, req: &Request, call: &Call, plan: &mut Plan) -> Verdict {
        let sel = call.selector();
        if c.factories.contains(&call.to) {
            let created = creation::check(c, &self.opts, &call.data)?;
            plan.summary.extend(created.notes);
            plan.creations += 1;
            return Ok(());
        }
        if c.multi_send_call_only.contains(&call.to) && sel == Some(IMultiSend::multiSendCall::SELECTOR) {
            // Safe{Wallet}'s "execute batch": the owner calls MultiSendCallOnly, which calls
            // execTransaction on each Safe.
            let batch = IMultiSend::multiSendCall::abi_decode(&call.data)
                .map_err(|e| reject(codes::MALFORMED, format!("multiSend: {e}")))?;
            let entries = envelope::decode_batch(&batch.transactions)?;
            plan.summary.push(format!("execute {} Safe transactions in one batch", entries.len()));
            for e in entries {
                if e.operation != 0 || e.data.get(..4) != Some(&ISafe::execTransactionCall::SELECTOR[..]) {
                    return Err(reject(codes::SELECTOR, "a batch the owner sends may only execute Safe transactions"));
                }
                let inner = Call { to: e.to, data: e.data, value: e.value };
                filters::no_value(&inner)?;
                self.plan_call(c, req, &inner, plan)?;
            }
            return Ok(());
        }
        if c.allowance_modules.contains(&call.to) {
            if sel != Some(IAllowanceModule::executeAllowanceTransferCall::SELECTOR) {
                return Err(reject(codes::SELECTOR, "the owner calls the AllowanceModule with a function Safe{Wallet} doesn't use"));
            }
            let t = IAllowanceModule::executeAllowanceTransferCall::abi_decode(&call.data)
                .map_err(|e| reject(codes::MALFORMED, format!("executeAllowanceTransfer: {e}")))?;
            filters::recipient(req.account, t.delegate, &[], "spending-limit beneficiary")?;
            if !t.payment.is_zero() {
                return Err(reject(envelope::SAFE_REFUND, "a spending-limit transfer that pays a gas refund"));
            }
            let asset = if t.token == Address::ZERO { Asset::Native } else { Asset::Erc20 { token: t.token } };
            let amount = U256::from(t.amount);
            plan.summary.push(format!("spending-limit transfer of {amount} {asset:?} from {} to {}", t.safe, t.to));
            plan.allowance_transfers.push((t.safe, asset, amount, t.to));
            return Ok(());
        }
        if sel == Some(ISafe::execTransactionCall::SELECTOR) {
            // `call.to` is whatever contract the request names; the simulation proves it is a
            // Safe proxy running an official singleton (see `evaluate`).
            let t = ISafe::execTransactionCall::abi_decode(&call.data)
                .map_err(|e| reject(codes::MALFORMED, format!("execTransaction: {e}")))?;
            envelope::check_refund(t.baseGas, t.gasPrice, t.gasToken, t.refundReceiver)?;
            let mut p = Payload::default();
            Envelope { c, opts: &self.opts, safe: call.to }.check(t.to, t.value, &t.data, t.operation, &mut p)?;
            plan.summary.push(format!("execute a transaction of Safe {}", call.to));
            plan.summary.extend(p.notes.iter().cloned());
            plan.execs.push((call.to, p));
            return Ok(());
        }
        if sel == Some(ISafe::approveHashCall::SELECTOR) {
            return Err(reject(envelope::SAFE_OPAQUE_HASH, "approveHash: the hash it approves can't be decoded; sign the transaction off-chain instead"));
        }
        Err(reject(
            codes::CONTRACT,
            format!("{} isn't a call Safe{{Wallet}} makes from an owner's wallet", call.to),
        ))
    }

    /// Sign-In with Ethereum, as Safe{Wallet} builds it (`services/siwe`): its own domain and
    /// origin, the signer's address, one of the chains.
    fn check_siwe(&self, req: &Request, message: &[u8]) -> Verdict {
        let refuse = |m: String| reject(codes::UNSUPPORTED, m);
        let text = std::str::from_utf8(message).map_err(|_| refuse("personal_sign of non-text: Safe{Wallet} only signs in with SIWE".into()))?;
        let mut lines = text.lines();
        let header = format!("{} wants you to sign in with your Ethereum account:", self.opts.domain);
        if lines.next() != Some(header.as_str()) {
            return Err(refuse(format!("personal_sign that isn't a sign-in to {}", self.opts.domain)));
        }
        let address = lines.next().and_then(|a| Address::from_str(a.trim()).ok());
        if address != Some(req.account) {
            return Err(refuse("the sign-in names another account".into()));
        }
        let value = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
        let uri_host = value("URI: ").and_then(|u| url::Url::parse(u).ok()).and_then(|u| u.host_str().map(str::to_ascii_lowercase));
        if uri_host.as_deref() != Some(self.opts.domain.as_str()) {
            return Err(refuse(format!("the sign-in URI isn't on {}", self.opts.domain)));
        }
        let chain = value("Chain ID: ").and_then(|c| c.parse::<u64>().ok());
        if !chain.is_some_and(|c| addresses::CHAINS.contains(&c)) {
            return Err(refuse("the sign-in is for a chain Safe{Wallet} isn't on".into()));
        }
        if value("Nonce: ").is_none_or(str::is_empty) {
            return Err(refuse("a sign-in without a nonce".into()));
        }
        Ok(())
    }
}

/// The owner's own wallet only pays gas: it loses nothing and approves nothing.
fn owner_untouched(account: Address, sim: &SimulationResult) -> Verdict {
    if let Some((asset, d)) = sim.deltas.get(&account).and_then(|m| m.iter().find(|(_, d)| d.is_negative())) {
        return Err(reject(SAFE_OWNER_LOSES, format!("your wallet would lose {} of {asset:?}", d.unsigned_abs())));
    }
    if let Some(a) = sim.approvals.iter().find(|a| a.owner == account && a.grants()) {
        return Err(reject(codes::APPROVAL, format!("your wallet would approve {} on {}", a.spender, a.contract)));
    }
    Ok(())
}

/// The contract at `proxy` ran an official Safe singleton, and delegated only to Safe's own
/// libraries. This is what tells a real Safe from a contract that merely has `execTransaction`.
fn runs_official_code(c: &Contracts, proxy: Address, sim: &SimulationResult) -> Verdict {
    let targets = c.delegate_targets();
    let mut singleton = false;
    for d in sim.delegatecalls().filter(|d| d.from == proxy) {
        if !targets.contains(&d.to) {
            return Err(reject(
                envelope::SAFE_DELEGATECALL,
                format!("{proxy} delegated to {}, which isn't a Safe contract", d.to),
            ));
        }
        singleton |= c.singleton(d.to).is_some();
    }
    if singleton {
        Ok(())
    } else {
        Err(reject(SAFE_UNKNOWN_SINGLETON, format!("{proxy} isn't a Safe running an official singleton")))
    }
}

impl AppPolicy for Safe {
    fn id(&self) -> &'static str {
        "safe"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn personal_sign(&self, req: &Request, message: &[u8]) -> Verdict {
        self.check_siwe(req, message)
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let c = self.contracts(req.chain_id)?;
        match &req.action {
            Action::Transactions { calls } => {
                let plan = self.plan(&c, req, calls)?;
                Ok(Inspection { summary: plan.summary, simulate: true, ..Default::default() })
            }
            Action::TypedData(td) => typed::inspect(&c, &self.opts, req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }

    fn evaluate(&self, req: &Request, _insp: &Inspection, sim: &SimulationResult) -> Verdict {
        let c = self.contracts(req.chain_id)?;
        let Action::Transactions { calls } = &req.action else {
            return Err(reject(codes::UNSUPPORTED, "only transactions are simulated"));
        };
        let plan = self.plan(&c, req, calls)?;
        if !sim.success {
            return Err(reject(
                codes::SIMULATION_FAILED,
                sim.revert_reason.clone().unwrap_or_else(|| "the transaction reverts".into()),
            ));
        }
        owner_untouched(req.account, sim)?;
        // Every Safe that acts is a real Safe.
        let safes: BTreeSet<Address> = plan
            .execs
            .iter()
            .map(|(s, _)| *s)
            .chain(plan.allowance_transfers.iter().map(|(s, ..)| *s))
            .collect();
        for s in &safes {
            runs_official_code(&c, *s, sim)?;
        }
        if plan.creations > 0 {
            if sim.created.len() < plan.creations {
                return Err(reject(SAFE_UNKNOWN_SINGLETON, "the factory created no Safe"));
            }
            for created in &sim.created {
                runs_official_code(&c, *created, sim)?;
            }
        }
        // Value flows: bounded only when every call was decoded. An opaque call (a dApp
        // interaction) may move any of the Safe's assets anywhere: that is the Safe's own
        // business, see guarantees/safe.md.
        if plan.execs.iter().any(|(_, p)| !p.transparent) {
            return Ok(());
        }
        let mut counterparties: BTreeSet<Address> = plan.execs.iter().flat_map(|(_, p)| p.recipients.iter().copied()).collect();
        counterparties.extend(plan.allowance_transfers.iter().map(|(.., to)| *to));
        let mut per_safe: std::collections::BTreeMap<Address, Expectations> = Default::default();
        for (safe, p) in &plan.execs {
            let e = per_safe.entry(*safe).or_default();
            for (a, cap) in &p.outflow {
                e.allow_outflow(*a, *cap);
            }
            e.spenders.extend(p.spenders.iter().copied());
        }
        for (safe, asset, amount, _) in &plan.allowance_transfers {
            per_safe.entry(*safe).or_default().allow_outflow(*asset, *amount);
        }
        if per_safe.is_empty() {
            // Only creations: nobody gains anything.
            return flows::check(req.account, &Expectations::default(), sim);
        }
        for (safe, mut e) in per_safe {
            e.counterparties.extend(counterparties.iter().copied());
            flows::check(safe, &e, sim)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
