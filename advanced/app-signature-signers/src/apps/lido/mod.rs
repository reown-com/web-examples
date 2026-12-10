//! Lido: liquid staking (stETH, wstETH), withdrawals, and the L2 wstETH flows of stake.lido.fi.
//!
//! What stake.lido.fi (https://github.com/lidofinance/ethereum-staking-widget, through
//! `@lidofinance/lido-ethereum-sdk`) asks a wallet for, and how each is checked:
//!
//! | Request | Rules |
//! |---|---|
//! | Stake: stETH `submit(referral)` with ETH | referral is Lido's default or configured; you receive stETH |
//! | Stake WETH: WETH `withdraw(amount)`, then `submit` | the chain's WETH only |
//! | Wrap ETH: WstETHReferralStaker `stakeETH(referral)`, or ETH sent to wstETH | referral as above; you receive wstETH |
//! | Wrap stETH: stETH `approve(wstETH)`, wstETH `wrap(amount)` | you pay at most `amount` stETH, receive wstETH |
//! | Unwrap: wstETH `unwrap(amount)` | you pay at most `amount` wstETH, receive stETH |
//! | Withdrawal request: stETH / wstETH `approve(queue)` or EIP-2612 `Permit`, then WithdrawalQueue `requestWithdrawals[WstETH][WithPermit]` | owner is you; the permit is for the queue, for the requested amount, for at most 2 days; you receive the unstETH NFTs |
//! | Claim: WithdrawalQueue `claimWithdrawals`, `claimWithdrawal`, `claimWithdrawalsTo` | ETH goes to you; only the claimed NFTs are burnt |
//! | L2 wrap / unwrap (Optimism, Unichain): wstETH `approve(stETH)`, stETH `wrap` / `unwrap` | as on Ethereum |
//! | L2 fast stake (Optimism, Base, Arbitrum, Linea): WETH `approve(receiver)`, receiver `fastStakeReferral(token, amount, minAmountOut, referral)` | token is ETH or the receiver's WETH; `minAmountOut` > 0 and received |
//!
//! Everything else is refused, including `personal_sign`, the widget's third-party integrations
//! (CoW swaps, DEX withdrawals, Earn vaults) and unstETH NFT transfers. See `guarantees/lido.md`.
//!
//! Configuration:
//! - `LIDO_REFERRALS`: referral addresses allowed on top of stake.lido.fi's defaults (zero,
//!   `0x11d0…11d0`, the IPFS build's), e.g. partners' `?ref=` links.
//! - `LIDO_ANY_REFERRAL=true`: allow any referral. A referral only tags the deposit for Lido's
//!   accounting; it moves no value.

pub mod addresses;
pub mod withdrawals;

use {
    crate::{
        filters::{self, flows, tokens, typed_data},
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::{Asset, SimulationResult},
    },
    addresses::{Deployment, L1, L2},
    alloy::{
        primitives::{Address, U256},
        sol,
        sol_types::SolCall,
    },
    serde::{Deserialize, Serialize},
    std::{collections::BTreeSet, str::FromStr, sync::Arc},
};

sol! {
    /// Lido / stETH (https://github.com/lidofinance/core/blob/master/contracts/0.4.24/Lido.sol).
    interface ILido {
        function submit(address _referral) external payable returns (uint256);
    }

    /// wstETH (Ethereum) and rebasable stETH on L2 share these selectors: Ethereum's
    /// `wrap(stETH)` / `unwrap(wstETH)`, and the L2 stETH's `wrap(wstETH)` / `unwrap(stETH)`.
    interface IWrapper {
        function wrap(uint256 amount) external returns (uint256);
        function unwrap(uint256 amount) external returns (uint256);
    }

    /// WstETHReferralStaker: stakes ETH with a referral and wraps it into wstETH for the sender.
    interface IReferralStaker {
        function stakeETH(address _referral) external payable returns (uint256);
    }

    /// The L2 fast-stake receiver (the widget's `modules/l2-staking/l2-staking-abi.ts`).
    /// `token` is the zero address for ETH, or the receiver's `WNATIVE`.
    interface IL2StakingReceiver {
        function fastStakeReferral(address token, uint256 amount, uint256 minAmountOut, address referral) external payable returns (uint256);
    }
}

/// stETH balances are shares converted at the current rate: transfers may come out 1-2 wei off.
pub const STETH_ROUNDING: u64 = 2;
/// The widget signs withdrawal permits for one day (rounded up); allow two.
pub const MAX_PERMIT_DEADLINE: u64 = 2 * 24 * 3600;

pub struct Lido {
    /// Referrals allowed besides `addresses::DEFAULT_REFERRALS`.
    pub referrals: BTreeSet<Address>,
    pub any_referral: bool,
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let referrals = std::env::var("LIDO_REFERRALS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Address::from_str(s).map_err(|e| anyhow::anyhow!("LIDO_REFERRALS: {s}: {e}")))
        .collect::<anyhow::Result<_>>()?;
    let any_referral = std::env::var("LIDO_ANY_REFERRAL").is_ok_and(|v| v == "true");
    Ok(Arc::new(Lido {
        referrals,
        any_referral,
    }))
}

pub(crate) fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// What the user must end up with, checked in `evaluate` (passed through `Inspection.app_data`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Gains {
    /// Assets the user's balance must grow by at least this much.
    pub at_least: Vec<(Asset, U256)>,
    /// NFT collections the user must receive at least one token of (unstETH requests).
    pub nft_from: Vec<Address>,
}

/// What the decoders accumulate over one request.
pub struct Plan {
    pub account: Address,
    pub now: u64,
    pub insp: Inspection,
    pub gains: Gains,
}

impl Plan {
    fn new(req: &Request) -> Self {
        Self {
            account: req.account,
            now: req.now,
            insp: Inspection {
                simulate: true,
                ..Default::default()
            },
            gains: Gains::default(),
        }
    }

    pub fn spend(&mut self, asset: Asset, cap: U256) {
        self.insp.expect.allow_outflow(asset, cap);
    }

    pub fn receive(&mut self, asset: Asset, min: U256) {
        self.gains.at_least.push((asset, min));
    }

    pub fn note(&mut self, s: impl Into<String>) {
        self.insp.note(s);
    }

    fn finish(mut self) -> Result<Inspection, Rejection> {
        self.insp.app_data = serde_json::to_value(&self.gains)
            .map_err(|e| reject(codes::MALFORMED, e.to_string()))?;
        Ok(self.insp)
    }
}

fn erc20(token: Address) -> Asset {
    Asset::Erc20 { token }
}

fn decode<C: SolCall>(call: &Call) -> Result<C, Rejection> {
    C::abi_decode(&call.data).map_err(|e| {
        reject(
            codes::MALFORMED,
            format!("bad {} calldata: {e}", C::SIGNATURE),
        )
    })
}

fn positive_value(call: &Call) -> Verdict {
    if call.value.is_zero() {
        return Err(reject(codes::VALUE, "staking sends no ETH"));
    }
    Ok(())
}

impl Lido {
    fn check_referral(&self, referral: Address) -> Verdict {
        if self.any_referral
            || addresses::DEFAULT_REFERRALS.contains(&referral)
            || self.referrals.contains(&referral)
        {
            Ok(())
        } else {
            Err(reject(
                "lido_unknown_referral",
                format!("referral {referral} isn't Lido's default or a configured referral"),
            ))
        }
    }

    fn approval(plan: &mut Plan, call: &Call, spenders: &[Address]) -> Verdict {
        let spenders: BTreeSet<Address> = spenders.iter().copied().collect();
        match tokens::check_approval(call, &spenders)? {
            Some(a) => {
                plan.note(format!("approve {} on {}", a.spender(), call.to));
                Ok(())
            }
            None => Err(reject(
                codes::SELECTOR,
                format!("{} on {} isn't a call stake.lido.fi makes", hex_sel(call), call.to),
            )),
        }
    }

    /// Staking ETH for stETH (`into_wsteth`: and wrapping it).
    fn stake(&self, plan: &mut Plan, d: &L1, call: &Call, referral: Address, into_wsteth: bool) -> Verdict {
        positive_value(call)?;
        self.check_referral(referral)?;
        plan.spend(Asset::Native, call.value);
        plan.insp.expect.counterparties.insert(d.steth);
        if into_wsteth {
            plan.insp.expect.counterparties.insert(d.wsteth);
            plan.receive(erc20(d.wsteth), U256::from(1));
            plan.note(format!("stake {} wei into wstETH, referral {referral}", call.value));
        } else {
            plan.receive(erc20(d.steth), U256::from(1));
            plan.note(format!("stake {} wei, referral {referral}", call.value));
        }
        Ok(())
    }

    fn inspect_l1(&self, plan: &mut Plan, d: &L1, call: &Call) -> Verdict {
        let sel = call.selector();
        if call.to == d.steth {
            if sel == Some(ILido::submitCall::SELECTOR) {
                let c = decode::<ILido::submitCall>(call)?;
                return self.stake(plan, d, call, c._referral, false);
            }
            return Self::approval(plan, call, &[d.wsteth, d.withdrawal_queue]);
        }
        if call.to == d.wsteth {
            // wstETH's `receive()` stakes the ETH (no referral) and wraps it for the sender.
            if call.data.is_empty() {
                return self.stake(plan, d, call, Address::ZERO, true);
            }
            if sel == Some(IWrapper::wrapCall::SELECTOR) {
                filters::no_value(call)?;
                let c = decode::<IWrapper::wrapCall>(call)?;
                plan.spend(erc20(d.steth), c.amount + U256::from(STETH_ROUNDING));
                plan.insp.expect.counterparties.insert(d.wsteth);
                plan.receive(erc20(d.wsteth), U256::from(1));
                plan.note(format!("wrap {} stETH", c.amount));
                return Ok(());
            }
            if sel == Some(IWrapper::unwrapCall::SELECTOR) {
                filters::no_value(call)?;
                let c = decode::<IWrapper::unwrapCall>(call)?;
                plan.spend(erc20(d.wsteth), c.amount);
                plan.receive(erc20(d.steth), U256::from(1));
                plan.note(format!("unwrap {} wstETH", c.amount));
                return Ok(());
            }
            return Self::approval(plan, call, &[d.withdrawal_queue]);
        }
        if call.to == d.referral_staker {
            filters::selector(call, &[IReferralStaker::stakeETHCall::SELECTOR])?;
            let c = decode::<IReferralStaker::stakeETHCall>(call)?;
            return self.stake(plan, d, call, c._referral, true);
        }
        if call.to == d.withdrawal_queue {
            return withdrawals::inspect(plan, d, call);
        }
        if call.to == d.weth {
            // A WETH stake unwraps first; the widget never wraps.
            return match tokens::decode_wrap(call, d.weth) {
                Some(tokens::Wrap::Withdraw(v)) => {
                    plan.spend(erc20(d.weth), v);
                    plan.insp.expect.counterparties.insert(d.weth);
                    plan.note(format!("unwrap {v} WETH"));
                    Ok(())
                }
                _ => Err(reject(codes::SELECTOR, "stake.lido.fi only unwraps WETH")),
            };
        }
        Err(reject(
            codes::CONTRACT,
            format!("{} isn't a Lido contract on Ethereum", call.to),
        ))
    }

    fn inspect_l2(&self, plan: &mut Plan, d: &L2, call: &Call) -> Verdict {
        let sel = call.selector();
        if Some(call.to) == d.steth {
            filters::no_value(call)?;
            if sel == Some(IWrapper::wrapCall::SELECTOR) {
                // wstETH → stETH.
                let c = decode::<IWrapper::wrapCall>(call)?;
                plan.spend(erc20(d.wsteth), c.amount);
                plan.insp.expect.counterparties.insert(call.to);
                plan.receive(erc20(call.to), U256::from(1));
                plan.note(format!("wrap {} wstETH into L2 stETH", c.amount));
                return Ok(());
            }
            if sel == Some(IWrapper::unwrapCall::SELECTOR) {
                // stETH → wstETH.
                let c = decode::<IWrapper::unwrapCall>(call)?;
                plan.spend(erc20(call.to), c.amount + U256::from(STETH_ROUNDING));
                plan.receive(erc20(d.wsteth), U256::from(1));
                plan.note(format!("unwrap {} L2 stETH", c.amount));
                return Ok(());
            }
            return Err(reject(codes::SELECTOR, "only wrap / unwrap on L2 stETH"));
        }
        if call.to == d.wsteth {
            let spenders: Vec<Address> = d.steth.into_iter().collect();
            return Self::approval(plan, call, &spenders);
        }
        if let (Some(receiver), Some(weth)) = (d.staking_receiver, d.weth) {
            if call.to == weth {
                return Self::approval(plan, call, &[receiver]);
            }
            if call.to == receiver {
                filters::selector(call, &[IL2StakingReceiver::fastStakeReferralCall::SELECTOR])?;
                let c = decode::<IL2StakingReceiver::fastStakeReferralCall>(call)?;
                self.check_referral(c.referral)?;
                if c.amount.is_zero() {
                    return Err(reject(codes::VALUE, "fast stake of nothing"));
                }
                if c.token == Address::ZERO {
                    if call.value != c.amount {
                        return Err(reject(
                            codes::VALUE,
                            format!("fast stake of {} ETH sends {} wei", c.amount, call.value),
                        ));
                    }
                    plan.spend(Asset::Native, c.amount);
                } else if c.token == weth {
                    filters::no_value(call)?;
                    plan.spend(erc20(weth), c.amount);
                } else {
                    return Err(reject(
                        codes::UNSUPPORTED,
                        format!("fast stake of {}, which is neither ETH nor WETH", c.token),
                    ));
                }
                if c.minAmountOut.is_zero() {
                    return Err(reject(
                        "lido_no_min_out",
                        "a fast stake without a minimum output can be paid nothing",
                    ));
                }
                plan.insp.expect.counterparties.extend([receiver, weth]);
                plan.insp.expect.counterparties.extend(d.oracle_pool);
                plan.receive(erc20(d.wsteth), c.minAmountOut);
                plan.note(format!(
                    "fast stake {} of {} for at least {} wstETH, referral {}",
                    c.amount, c.token, c.minAmountOut, c.referral
                ));
                return Ok(());
            }
        }
        Err(reject(
            codes::CONTRACT,
            format!("{} isn't a Lido contract on this chain", call.to),
        ))
    }

    fn inspect_typed_data(&self, d: &Deployment, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
        // Only the withdrawal permit: stETH or wstETH, for the withdrawal queue.
        let Deployment::L1(d) = d else {
            return Err(reject(codes::TYPED_DATA, "stake.lido.fi signs no typed data on L2"));
        };
        let Some(p) = typed_data::erc20_permit(td)? else {
            return Err(reject(
                codes::TYPED_DATA,
                format!("stake.lido.fi never asks to sign {}", td.primary_type()),
            ));
        };
        typed_data::check_domain(td, req.chain_id, &[d.steth, d.wsteth])?;
        typed_data::check_erc20_permit(&p, req.account, req.now, &[d.withdrawal_queue], MAX_PERMIT_DEADLINE)?;
        let mut insp = Inspection::default();
        insp.note(format!("permit {} of {} for the withdrawal queue", p.value, p.token));
        Ok(insp)
    }
}

fn hex_sel(call: &Call) -> String {
    call.selector()
        .map(|s| format!("0x{}", alloy::hex::encode(s)))
        .unwrap_or_else(|| "a plain transfer".into())
}

impl AppPolicy for Lido {
    fn id(&self) -> &'static str {
        "lido"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no Lido deployment"))?;
        match &req.action {
            Action::Transactions { calls } => {
                let mut plan = Plan::new(req);
                // Lido's tokens re-emit `Approval` as they spend allowances.
                match &d {
                    Deployment::L1(l1) => {
                        plan.insp.expect.spenders.extend([l1.wsteth, l1.withdrawal_queue]);
                    }
                    Deployment::L2(l2) => {
                        plan.insp.expect.spenders.extend(l2.steth);
                        plan.insp.expect.spenders.extend(l2.staking_receiver);
                    }
                }
                for call in calls {
                    match &d {
                        Deployment::L1(l1) => self.inspect_l1(&mut plan, l1, call)?,
                        Deployment::L2(l2) => self.inspect_l2(&mut plan, l2, call)?,
                    }
                }
                plan.finish()
            }
            Action::TypedData(td) => self.inspect_typed_data(&d, req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        flows::check(req.account, &insp.expect, sim)?;
        let gains: Gains = serde_json::from_value(insp.app_data.clone())
            .map_err(|e| reject(codes::MALFORMED, format!("inspection data: {e}")))?;
        for (asset, min) in &gains.at_least {
            let got = sim.delta(req.account, *asset);
            if !got.is_positive() || got.unsigned_abs() < *min {
                return Err(reject(
                    codes::UNEXPECTED_FLOW,
                    format!("you'd receive {got} of {asset:?}, less than the {min} expected"),
                ));
            }
        }
        for nft in &gains.nft_from {
            let minted = sim.deltas.get(&req.account).is_some_and(|m| {
                m.iter()
                    .any(|(a, d)| matches!(a, Asset::Erc721 { token, .. } if token == nft) && d.is_positive())
            });
            if !minted {
                return Err(reject(
                    codes::UNEXPECTED_FLOW,
                    "the withdrawal request doesn't give you its unstETH NFT",
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
