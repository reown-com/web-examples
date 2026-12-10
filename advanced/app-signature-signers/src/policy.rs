//! The per-app policy: what an app's backend agrees to sign.
//!
//! Each app implements [`AppPolicy`] in `src/apps/<app>/`. The engine (`src/engine.rs`) calls:
//! 1. [`AppPolicy::inspect`] on every wallet request: decode it statically (alloy `sol!`
//!    bindings), apply the shared filters in `src/filters/`, and say what the simulation must
//!    show ([`Expectations`]). Off-chain signatures (EIP-712) are decided here alone.
//! 2. the simulator, for transactions, when the inspection asks for it;
//! 3. [`AppPolicy::evaluate`] with the simulation. The default applies the shared flow checks
//!    ([`crate::filters::flows::check`]): only the sender and expected counterparties gain or lose
//!    value, within caps, and approvals go only to expected spenders.
//!
//! Anything a policy doesn't recognize is refused: signing is opt-in per contract, selector and
//! typed-data type.

use {
    crate::{
        request::Request,
        simulate::{Asset, SimulationResult},
    },
    alloy::primitives::{Address, U256},
    serde::Serialize,
    serde_json::Value,
    std::collections::{BTreeMap, BTreeSet},
};

/// Why a request isn't signed. `code` is stable and machine-readable; `reason` is for logs and
/// for the frontend to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, thiserror::Error)]
#[error("{code}: {reason}")]
pub struct Rejection {
    pub code: &'static str,
    pub reason: String,
}

impl Rejection {
    pub fn new(code: &'static str, reason: impl Into<String>) -> Self {
        Self {
            code,
            reason: reason.into(),
        }
    }
}

/// Stable rejection codes. Apps may add their own, prefixed with the app name.
pub mod codes {
    pub const MALFORMED: &str = "malformed";
    pub const UNSUPPORTED: &str = "unsupported";
    pub const CHAIN: &str = "chain_not_allowed";
    pub const CONTRACT: &str = "contract_not_allowed";
    pub const SELECTOR: &str = "selector_not_allowed";
    pub const RECIPIENT: &str = "recipient_not_allowed";
    pub const APPROVAL: &str = "approval_not_allowed";
    pub const TYPED_DATA: &str = "typed_data_not_allowed";
    pub const VALUE: &str = "value_not_allowed";
    pub const DEADLINE: &str = "deadline_not_allowed";
    pub const BLOCKLISTED: &str = "blocklisted";
    pub const SIMULATION_FAILED: &str = "simulation_failed";
    pub const SIMULATION_UNAVAILABLE: &str = "simulation_unavailable";
    pub const UNEXPECTED_FLOW: &str = "unexpected_flow";
    pub const CROSS_CHAIN: &str = "cross_chain_not_allowed";
    pub const CONNECTION: &str = "connection_not_allowed";
}

pub type Verdict = Result<(), Rejection>;

/// What the static inspection concluded, and what the simulation must confirm.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Inspection {
    /// Human-readable lines: what the request does, for logs.
    pub summary: Vec<String>,
    /// Whether the transactions must be simulated before signing. Always true for
    /// transactions unless the policy can prove the outcome statically (rare; say why).
    pub simulate: bool,
    pub expect: Expectations,
    /// Value that leaves this chain: checked statically (simulation can't see the destination).
    pub cross_chain: Vec<CrossChainLeg>,
    /// Anything the app's `inspect` wants to hand its own `evaluate` (facts only the
    /// simulation can complete, e.g. which pool a position id belongs to).
    #[serde(skip_serializing_if = "Value::is_null")]
    pub app_data: Value,
}

impl Inspection {
    pub fn note(&mut self, line: impl Into<String>) {
        self.summary.push(line.into());
    }
}

/// What the simulation may show. Everything not allowed here is refused by the default
/// [`AppPolicy::evaluate`].
#[derive(Debug, Clone, Default, Serialize)]
pub struct Expectations {
    /// Contracts that may gain value from the bundle: the app's contracts, pools, vaults,
    /// staking contracts, bridges (for the source-chain leg).
    pub counterparties: BTreeSet<Address>,
    /// Contracts value only passes through (routers): they must not end with more than they
    /// started with, or the user's funds would be left where anyone can sweep them.
    pub transit: BTreeSet<Address>,
    /// Who the sender may grant approvals to (ERC-20, ERC-721, for-all, Permit2).
    pub spenders: BTreeSet<Address>,
    /// The most the sender may lose of each asset. An asset not listed may not decrease at all.
    /// `U256::MAX` means "any amount of this asset" (say why where you use it).
    pub max_outflow: BTreeMap<Asset, U256>,
    /// Fee recipients and the largest share, in basis points, of an asset the sender receives
    /// that they may take (`fee / (fee + sender's gain) <= bps / 10_000`).
    pub fee_recipients: BTreeMap<Address, u32>,
}

impl Expectations {
    /// Allow the sender to lose up to `cap` of `asset` (caps add up across calls).
    pub fn allow_outflow(&mut self, asset: Asset, cap: U256) {
        let e = self.max_outflow.entry(asset).or_insert(U256::ZERO);
        *e = e.saturating_add(cap);
    }

    pub fn merge(&mut self, other: Expectations) {
        self.counterparties.extend(other.counterparties);
        self.transit.extend(other.transit);
        self.spenders.extend(other.spenders);
        for (a, cap) in other.max_outflow {
            self.allow_outflow(a, cap);
        }
        for (r, bps) in other.fee_recipients {
            let e = self.fee_recipients.entry(r).or_insert(0);
            *e = (*e).max(bps);
        }
    }
}

/// A transfer whose destination is another chain: a bridge deposit or a cross-chain intent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CrossChainLeg {
    /// Destination chain, as the protocol encodes it, mapped to an EVM chain id where possible.
    pub destination_chain: u64,
    /// The recipient on the destination chain, as 32 bytes (EVM addresses left-padded), since
    /// bridges encode non-EVM recipients too.
    pub recipient: alloy::primitives::B256,
    /// What arrives (token on the destination chain, if the protocol says).
    pub output_token: Option<alloy::primitives::B256>,
    /// The least that must arrive, if the protocol commits to one.
    pub min_output: Option<U256>,
}

/// A connection request (`wc_sessionPropose`, `wc_sessionCreate`, `wc_sessionAuthenticate`).
pub struct ConnectRequest<'a> {
    pub method: &'a str,
    pub params: &'a Value,
    /// The domain the signature is for (`iss`).
    pub domain: &'a str,
}

pub trait AppPolicy: Send + Sync + 'static {
    /// The app's id, as in `APP=<id>`.
    fn id(&self) -> &'static str;

    /// EVM chains the app operates on. Requests on other chains are refused before `inspect`.
    fn chains(&self) -> Vec<u64>;

    /// Connection requests. The engine has already checked `wc_sessionAuthenticate`'s domain.
    /// Default: sign (the engine's `SIGN_CONNECTIONS` switch can turn connections off).
    fn connect(&self, _req: &ConnectRequest<'_>) -> Verdict {
        Ok(())
    }

    /// `personal_sign`. Default: refused. Apps that sign in users (SIWE) check the message's
    /// domain, URI and chain here.
    fn personal_sign(&self, _req: &Request, _message: &[u8]) -> Verdict {
        Err(Rejection::new(
            codes::UNSUPPORTED,
            "this app never asks for personal_sign",
        ))
    }

    /// Static decoding and filtering of a transaction bundle or EIP-712 typed data.
    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection>;

    /// The decision after simulation. Default: the shared flow checks.
    fn evaluate(&self, req: &Request, inspection: &Inspection, sim: &SimulationResult) -> Verdict {
        crate::filters::flows::check(req.account, &inspection.expect, sim)
    }
}
