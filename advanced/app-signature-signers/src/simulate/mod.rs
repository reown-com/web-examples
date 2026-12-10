//! Transaction simulation: what the request would do if it ran now.
//!
//! Two backends share one output, [`SimulationResult`]:
//! - [`anvil::AnvilSimulator`]: a local anvil fork per chain. Each request runs in a snapshot,
//!   as the user (impersonated, zero gas price), and is traced with geth's `callTracer`.
//! - [`tenderly::TenderlySimulator`]: Tenderly's simulate-bundle API.
//!
//! Both produce a call tree ([`Frame`]) from which [`extract`] derives asset changes, approvals
//! and called contracts. Policies only ever read the derived result.
//!
//! Simulation covers the source chain only. A cross-chain message (a bridge deposit, an intent)
//! is checked by the app's policy from its decoded parameters, see CONTRIBUTING-APP.md.

pub mod anvil;
pub mod extract;
pub mod tenderly;

use {
    crate::request::Call,
    alloy::primitives::{Address, Bytes, I256, U256},
    async_trait::async_trait,
    serde::{Deserialize, Serialize},
    std::collections::BTreeMap,
};

#[async_trait]
pub trait Simulator: Send + Sync {
    /// Runs `calls` in order from `from` on `chain_id`, on current state. A call that reverts
    /// ends the bundle; the result says which.
    async fn simulate(
        &self,
        chain_id: u64,
        from: Address,
        calls: &[Call],
    ) -> anyhow::Result<SimulationResult>;
}

/// An asset whose balance can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Asset {
    Native,
    Erc20 { token: Address },
    Erc721 { token: Address, id: U256 },
    Erc1155 { token: Address, id: U256 },
}

impl Asset {
    pub fn token(&self) -> Option<Address> {
        match self {
            Asset::Native => None,
            Asset::Erc20 { token } | Asset::Erc721 { token, .. } | Asset::Erc1155 { token, .. } => {
                Some(*token)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    /// ERC-20 `Approval(owner, spender, amount)`.
    Erc20,
    /// ERC-721 `Approval(owner, approved, tokenId)`.
    Erc721,
    /// ERC-721 / ERC-1155 `ApprovalForAll(owner, operator, approved)`: `amount` is 1 or 0.
    ForAll,
    /// Permit2 `Approval` / `Permit`: an allowance inside Permit2.
    Permit2,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalChange {
    pub kind: ApprovalKind,
    /// The contract that emitted it (the token, or Permit2).
    pub contract: Address,
    /// For Permit2: the token the allowance is for.
    pub token: Option<Address>,
    pub owner: Address,
    pub spender: Address,
    /// Amount, token id (ERC-721), or 1/0 (for-all).
    pub amount: U256,
}

impl ApprovalChange {
    /// Whether this grants anything (revocations and zero allowances don't).
    pub fn grants(&self) -> bool {
        match self.kind {
            ApprovalKind::Erc721 => self.spender != Address::ZERO,
            _ => !self.amount.is_zero(),
        }
    }
}

/// One call frame that ran (reverted frames are dropped with their subtrees).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalledContract {
    pub depth: usize,
    /// `CALL`, `DELEGATECALL`, `STATICCALL`, `CREATE`, ...
    pub kind: String,
    pub from: Address,
    pub to: Address,
    pub selector: Option<[u8; 4]>,
    pub value: U256,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SimulationResult {
    /// Whether every call succeeded.
    pub success: bool,
    /// The revert reason of the first failing call, if any.
    pub revert_reason: Option<String>,
    /// Net balance change per address and asset. Zero entries are removed. Serialized as a
    /// list of `{ account, asset, delta }` (JSON map keys must be strings).
    #[serde(serialize_with = "serialize_deltas", skip_deserializing)]
    pub deltas: BTreeMap<Address, BTreeMap<Asset, I256>>,
    pub approvals: Vec<ApprovalChange>,
    pub calls: Vec<CalledContract>,
    /// Contracts created by the bundle.
    pub created: Vec<Address>,
}

fn serialize_deltas<S: serde::Serializer>(
    deltas: &BTreeMap<Address, BTreeMap<Asset, I256>>,
    s: S,
) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Change<'a> {
        account: &'a Address,
        asset: &'a Asset,
        delta: String,
    }
    s.collect_seq(deltas.iter().flat_map(|(account, m)| {
        m.iter().map(move |(asset, d)| Change {
            account,
            asset,
            delta: d.to_string(),
        })
    }))
}

impl SimulationResult {
    pub fn delta(&self, who: Address, asset: Asset) -> I256 {
        self.deltas
            .get(&who)
            .and_then(|m| m.get(&asset))
            .copied()
            .unwrap_or(I256::ZERO)
    }

    /// Addresses whose balance of something went up, with what.
    pub fn gainers(&self) -> impl Iterator<Item = (Address, Asset, I256)> + '_ {
        self.deltas.iter().flat_map(|(who, m)| {
            m.iter()
                .filter(|(_, d)| d.is_positive())
                .map(move |(a, d)| (*who, *a, *d))
        })
    }

    /// Every token contract any asset change involved.
    pub fn tokens(&self) -> std::collections::BTreeSet<Address> {
        self.deltas
            .values()
            .flat_map(|m| m.keys().filter_map(Asset::token))
            .collect()
    }

    pub fn delegatecalls(&self) -> impl Iterator<Item = &CalledContract> {
        self.calls
            .iter()
            .filter(|c| c.kind.eq_ignore_ascii_case("DELEGATECALL"))
    }
}

/// A call-tree node in the shape of geth's `callTracer` with `withLog: true`. Both backends are
/// converted into this before extraction.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Frame {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub from: Address,
    #[serde(default)]
    pub to: Option<Address>,
    #[serde(default)]
    pub value: Option<U256>,
    #[serde(default)]
    pub input: Bytes,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default, rename = "revertReason")]
    pub revert_reason: Option<String>,
    #[serde(default)]
    pub logs: Vec<FrameLog>,
    #[serde(default)]
    pub calls: Vec<Frame>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct FrameLog {
    pub address: Address,
    #[serde(default)]
    pub topics: Vec<alloy::primitives::B256>,
    #[serde(default)]
    pub data: Bytes,
}
