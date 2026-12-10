//! Spark (app.spark.fi): SparkLend (an Aave v3 fork), Savings (sDAI, sUSDS, sUSDC, Spark Vaults
//! V2), the USDC ↔ sUSDS PSM actions, the USDS → SPK farm, SPK staking (stSPK), Spark rewards,
//! and PSM3 swaps and sUSDC on layer 2s.
//!
//! SparkLend calls go through the Aave policy's Pool and gateway checks (`aave::pool`), with
//! SparkLend's own addresses; savings, farm and PSM3 calls through the Sky policy's
//! (`sky::savings`).
//!
//! | Request | Rules |
//! |---|---|
//! | SparkLend Pool and WETH gateway | as for Aave: listed reserves, positions yours, variable rate, referral code in `SPARK_REFERRAL_CODES` (default `0,128`: none, and the code the interface sends on direct Pool and gateway calls) |
//! | Savings vault `deposit` / `mint` / `withdraw` / `redeem` (and referral / sUSDC overloads, `exit`) | receiver and owner are you |
//! | PSM actions `swapAndDeposit`, `withdrawAndSwap`, `redeemAndSwap` | receiver is you; you pay at most the input |
//! | USDS → SPK farm `stake`, `withdraw`, `getReward`, `exit` | you pay at most `amount` |
//! | stSPK `deposit`, `withdraw`, `redeem`, `claim`, `claimBatch` | `onBehalfOf`, `claimer`, `recipient` are you |
//! | Spark rewards `claim` | `account` is you |
//! | PSM3 `swapExactIn` / `swapExactOut` (layer 2s) | USDC, USDS, sUSDS; receiver is you |
//! | ERC-20 `approve`, debt token `approveDelegation`, EIP-712 `Permit`, `DelegationWithSig` | to the contracts above |

pub mod addresses;

use {
    crate::{
        apps::{aave::pool, sky::savings},
        filters::{self, typed_data},
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::SimulationResult,
    },
    addresses::Deployment,
    alloy::{
        primitives::{Address, U256},
        sol,
        sol_types::SolCall,
    },
    std::sync::Arc,
};

sol! {
    /// `PSMVariant1Actions` (https://github.com/sparkdotfi/spark-user-actions).
    interface IPSMActions {
        function swapAndDeposit(address receiver, uint256 amountIn, uint256 minAmountOut) external returns (uint256);
        function withdrawAndSwap(address receiver, uint256 amountOut, uint256 maxAmountIn) external returns (uint256);
        function redeemAndSwap(address receiver, uint256 shares, uint256 minAmountOut) external returns (uint256);
    }

    /// `SparkRewards` (https://github.com/sparkdotfi/spark-rewards).
    interface ISparkRewards {
        function claim(uint256 epoch, address account, address token, uint256 cumulativeAmount, bytes32 expectedMerkleRoot, bytes32[] merkleProof) external returns (uint256);
    }

    /// stSPK, a Symbiotic `VaultTokenized`.
    interface IStSpk {
        function deposit(address onBehalfOf, uint256 amount) external returns (uint256, uint256);
        function withdraw(address claimer, uint256 amount) external returns (uint256, uint256);
        function redeem(address claimer, uint256 shares) external returns (uint256, uint256);
        function claim(address recipient, uint256 epoch) external returns (uint256);
        function claimBatch(address recipient, uint256[] epochs) external returns (uint256);
    }
}

/// Longest a permit or delegation signature may stay valid.
pub const MAX_PERMIT_DEADLINE: u64 = 24 * 3600;

pub struct Spark {
    referral_codes: &'static [u16],
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let codes: Vec<u16> = std::env::var("SPARK_REFERRAL_CODES")
        .unwrap_or_else(|_| "0,128".into())
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().map_err(|e| anyhow::anyhow!("SPARK_REFERRAL_CODES: {s}: {e}")))
        .collect::<anyhow::Result<_>>()?;
    Ok(Arc::new(Spark { referral_codes: Vec::leak(codes) }))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

fn bad(e: alloy::sol_types::Error) -> Rejection {
    reject(codes::MALFORMED, e.to_string())
}

fn inspect_call(d: &Deployment, plan: &mut pool::Plan, call: &Call) -> Verdict {
    let account = plan.account;
    let me = |who: Address, what: &str| filters::recipient(account, who, &[], what);
    let data = &call.data;
    if let Some(m) = &d.lend {
        if call.to == m.pool {
            return pool::inspect_pool(plan, m, call);
        }
        if Some(call.to) == m.gateway {
            return pool::inspect_gateway(plan, m, call);
        }
        if pool::inspect_delegation(plan, m, call)? {
            return Ok(());
        }
    }
    // Vault shares are ERC-20s too: an `approve` on a vault is an approval (checked below).
    if let Some(v) = d.savings(call.to).filter(|_| filters::tokens::decode_approval(call).is_none()) {
        return savings::inspect_savings(&mut plan.insp, account, v, call);
    }
    if let Some(f) = d.farms.iter().find(|f| f.farm == call.to) {
        return savings::inspect_farm(&mut plan.insp, f, call);
    }
    if let Some(p) = d.psm3.as_ref().filter(|p| p.psm == call.to) {
        return savings::inspect_psm3(&mut plan.insp, account, p, call);
    }
    if let Some(a) = d.psm_actions.filter(|a| a.actions == call.to) {
        filters::no_value(call)?;
        let (receiver, token, cap) = match call.selector().unwrap_or_default() {
            s if s == IPSMActions::swapAndDepositCall::SELECTOR => {
                let c = IPSMActions::swapAndDepositCall::abi_decode(data).map_err(bad)?;
                (c.receiver, a.usdc, c.amountIn)
            }
            s if s == IPSMActions::withdrawAndSwapCall::SELECTOR => {
                let c = IPSMActions::withdrawAndSwapCall::abi_decode(data).map_err(bad)?;
                (c.receiver, a.susds, c.maxAmountIn)
            }
            s if s == IPSMActions::redeemAndSwapCall::SELECTOR => {
                let c = IPSMActions::redeemAndSwapCall::abi_decode(data).map_err(bad)?;
                (c.receiver, a.susds, c.shares)
            }
            _ => return filters::selector(call, &[]),
        };
        me(receiver, "swap receiver")?;
        plan.spend(token, cap);
        plan.transit(a.actions);
        for c in [a.susds, a.psm_wrapper, a.pocket, a.lite_psm] {
            plan.counterparty(c);
        }
        plan.note(format!("PSM action: up to {cap} of {token}"));
        return Ok(());
    }
    if let Some((stspk, spk)) = d.stspk.filter(|s| s.0 == call.to) {
        filters::no_value(call)?;
        match call.selector().unwrap_or_default() {
            s if s == IStSpk::depositCall::SELECTOR => {
                let c = IStSpk::depositCall::abi_decode(data).map_err(bad)?;
                me(c.onBehalfOf, "stSPK receiver")?;
                plan.spend(spk, c.amount);
            }
            s if s == IStSpk::withdrawCall::SELECTOR => {
                let c = IStSpk::withdrawCall::abi_decode(data).map_err(bad)?;
                me(c.claimer, "withdrawal claimer")?;
                // The shares burned follow the vault's rate; only the vault burns them.
                plan.spend(stspk, U256::MAX);
            }
            s if s == IStSpk::redeemCall::SELECTOR => {
                let c = IStSpk::redeemCall::abi_decode(data).map_err(bad)?;
                me(c.claimer, "withdrawal claimer")?;
                plan.spend(stspk, c.shares);
            }
            s if s == IStSpk::claimCall::SELECTOR => {
                let c = IStSpk::claimCall::abi_decode(data).map_err(bad)?;
                me(c.recipient, "SPK recipient")?;
            }
            s if s == IStSpk::claimBatchCall::SELECTOR => {
                let c = IStSpk::claimBatchCall::abi_decode(data).map_err(bad)?;
                me(c.recipient, "SPK recipient")?;
            }
            _ => return filters::selector(call, &[]),
        }
        plan.counterparty(stspk);
        plan.note("SPK staking");
        return Ok(());
    }
    if d.rewards.contains(&call.to) {
        filters::no_value(call)?;
        filters::selector(call, &[ISparkRewards::claimCall::SELECTOR])?;
        let c = ISparkRewards::claimCall::abi_decode(data).map_err(bad)?;
        me(c.account, "rewards account")?;
        plan.note(format!("claim {} rewards", c.token));
        return Ok(());
    }
    match filters::tokens::check_approval(call, &d.spenders().into_iter().collect())? {
        Some(a) => {
            plan.note(format!("approve {} on {}", a.spender(), call.to));
            Ok(())
        }
        None => Err(reject(codes::CONTRACT, format!("{} isn't a Spark contract, and the call isn't an approval", call.to))),
    }
}

fn inspect_typed_data(d: &Deployment, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
    let mut insp = Inspection::default();
    if let Some(m) = &d.lend
        && pool::check_delegation_with_sig(m, td, req.now, MAX_PERMIT_DEADLINE)?
    {
        insp.note("credit delegation signature");
        return Ok(insp);
    }
    if let Some(p) = typed_data::erc20_permit(td)? {
        typed_data::check_domain(td, req.chain_id, &[p.token])?;
        typed_data::check_erc20_permit(&p, req.account, req.now, &d.spenders(), MAX_PERMIT_DEADLINE)?;
        insp.note(format!("permit {} of {} to {}", p.value, p.token, p.spender));
        return Ok(insp);
    }
    Err(reject(codes::TYPED_DATA, format!("Spark never asks to sign {}", td.primary_type())))
}

impl AppPolicy for Spark {
    fn id(&self) -> &'static str {
        "spark"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no Spark deployment"))?;
        match &req.action {
            Action::Transactions { calls } => {
                let wrapped = crate::chains::wrapped_native(req.chain_id).unwrap_or_default();
                let mut plan = pool::Plan::new(req.account, req.now, wrapped, self.referral_codes);
                plan.insp.expect.spenders.extend(d.spenders());
                for call in calls {
                    inspect_call(&d, &mut plan, call)?;
                }
                Ok(plan.finish())
            }
            Action::TypedData(td) => inspect_typed_data(&d, req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        pool::evaluate(req.account, insp, sim)
    }
}

#[cfg(test)]
mod tests;
