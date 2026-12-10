//! Stargate V2: bridging through Stargate's liquidity pools over LayerZero.
//!
//! What stargate.finance asks a wallet for, and how each is checked:
//!
//! | Request | Rules |
//! |---|---|
//! | pool `send` / `sendToken(SendParam, MessagingFee, refundAddress)` (bridge, taxi or bus) | pool listed for this chain; `dstEid` a Stargate chain other than this one; `to` is you; `minAmountLD` within the fee cap of `amountLD`; no `composeMsg`; no LZ-token fee; refunds to you; `extraOptions` only gas for `lzReceive` and a native drop to you; `value` exactly the fee (plus the amount for the native pool) |
//! | pool `deposit(receiver, amount)` (add liquidity) | receiver is you; value only for the native pool, equal to the amount |
//! | pool `redeem(amount, receiver)` (remove liquidity) | receiver is you |
//! | pool `redeemSend` (remove liquidity to another chain) | as `send`, taxi only |
//! | StargateStaking `deposit` / `withdraw` / `emergencyWithdraw` / `claim` (farm) | a listed pool's LP token |
//! | ERC-20 `approve` | spender is a listed pool or StargateStaking |
//!
//! Refused: Stargate V1 (`Router`, `RouterETH`), Hydra OFTs and the `OFTWrapper` (not listed),
//! compose messages (destination calls), `depositTo` / `withdrawToAndCall`, typed data and
//! `personal_sign` (Stargate asks for none).
//!
//! Configuration: `STARGATE_MAX_FEE_BPS`, the most `minAmountLD` may be below `amountLD`
//! (Stargate's fee plus the slippage the user accepts). Default 100 (1%).

pub mod addresses;

use {
    crate::{
        filters::{self, tokens},
        policy::{AppPolicy, CrossChainLeg, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request},
        simulate::{Asset, SimulationResult},
    },
    addresses::{Deployment, Pool},
    alloy::{
        primitives::{Address, B256, U256},
        sol,
        sol_types::SolCall,
    },
    std::{collections::BTreeSet, sync::Arc},
};

sol! {
    #[derive(Debug)]
    struct SendParam {
        uint32 dstEid;
        bytes32 to;
        uint256 amountLD;
        uint256 minAmountLD;
        bytes extraOptions;
        bytes composeMsg;
        bytes oftCmd;
    }

    #[derive(Debug)]
    struct MessagingFee {
        uint256 nativeFee;
        uint256 lzTokenFee;
    }

    interface IStargate {
        function send(SendParam sendParam, MessagingFee fee, address refundAddress) external payable;
        function sendToken(SendParam sendParam, MessagingFee fee, address refundAddress) external payable;
        function deposit(address receiver, uint256 amountLD) external payable returns (uint256);
        function redeem(uint256 amountLD, address receiver) external returns (uint256);
        function redeemSend(SendParam sendParam, MessagingFee fee, address refundAddress) external payable;
    }

    interface IStargateStaking {
        function deposit(address token, uint256 amount) external;
        function withdraw(address token, uint256 amount) external;
        function emergencyWithdraw(address token) external;
        function claim(address[] lpTokens) external;
    }
}

pub struct Stargate {
    pub max_fee_bps: u32,
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let max_fee_bps = std::env::var("STARGATE_MAX_FEE_BPS")
        .ok()
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(100);
    anyhow::ensure!(max_fee_bps <= 5000, "STARGATE_MAX_FEE_BPS above 50% is refused");
    Ok(Arc::new(Stargate { max_fee_bps }))
}

fn reject(code: &'static str, reason: impl Into<String>) -> Rejection {
    Rejection::new(code, reason)
}

/// Decodes `C` and requires the calldata to be exactly its encoding (no trailing bytes).
fn decode<C: SolCall>(data: &[u8]) -> Result<C, Rejection> {
    let c = C::abi_decode(data).map_err(|e| reject(codes::MALFORMED, format!("calldata: {e}")))?;
    if c.abi_encode() != data {
        return Err(reject(codes::MALFORMED, "calldata isn't in canonical form"));
    }
    Ok(c)
}

/// LayerZero executor options (type 3): `0x0003` then `[worker u8][size u16][type u8][params]`.
const OPTIONS_TYPE_3: u16 = 3;
const WORKER_EXECUTOR: u8 = 1;
const OPTION_LZRECEIVE: u8 = 1;
const OPTION_NATIVE_DROP: u8 = 2;

/// Checks taxi `extraOptions`: only gas for `lzReceive` (no value) and native drops to `account`.
/// Returns the native drops' total (paid for by the messaging fee).
pub fn check_options(options: &[u8], account: Address) -> Result<U256, Rejection> {
    let bad = |why: &str| reject("stargate_options", format!("extraOptions: {why}"));
    if options.is_empty() {
        return Ok(U256::ZERO);
    }
    if options.len() < 2 || u16::from_be_bytes([options[0], options[1]]) != OPTIONS_TYPE_3 {
        return Err(bad("not type-3 options"));
    }
    let mut dropped = U256::ZERO;
    let mut rest = &options[2..];
    while !rest.is_empty() {
        if rest.len() < 4 {
            return Err(bad("truncated"));
        }
        let worker = rest[0];
        let size = u16::from_be_bytes([rest[1], rest[2]]) as usize;
        if size == 0 || rest.len() < 3 + size {
            return Err(bad("truncated"));
        }
        let (kind, params) = (rest[3], &rest[4..3 + size]);
        rest = &rest[3 + size..];
        if worker != WORKER_EXECUTOR {
            return Err(bad(&format!("an option for worker {worker}, not the executor")));
        }
        match kind {
            // `uint128 gas` (a `uint128 value` too would be sent to the destination pool).
            OPTION_LZRECEIVE if params.len() == 16 => {}
            OPTION_LZRECEIVE => return Err(bad("lzReceive with value")),
            // `uint128 amount, bytes32 receiver`.
            OPTION_NATIVE_DROP if params.len() == 48 => {
                if B256::from_slice(&params[16..]) != account.into_word() {
                    return Err(reject(codes::RECIPIENT, "a native drop to someone other than you"));
                }
                dropped += U256::from_be_slice(&params[..16]);
            }
            OPTION_NATIVE_DROP => return Err(bad("malformed native drop")),
            other => {
                return Err(bad(&format!(
                    "option type {other} (3 is a compose call, 4 ordered delivery)"
                )));
            }
        }
    }
    Ok(dropped)
}

struct Plan<'a> {
    d: &'a Deployment,
    account: Address,
    insp: Inspection,
}

impl Plan<'_> {
    fn spend(&mut self, asset: Asset, cap: U256) {
        self.insp.expect.allow_outflow(asset, cap);
    }
}

impl Stargate {
    /// Checks a `SendParam` and its fee: the user's side of a bridge leg.
    fn check_send(
        &self,
        plan: &mut Plan<'_>,
        p: &SendParam,
        fee: &MessagingFee,
        refund: Address,
        taxi_only: bool,
    ) -> Verdict {
        let account = plan.account;
        let dest = addresses::chain_of_eid(p.dstEid).ok_or_else(|| {
            reject(codes::CROSS_CHAIN, format!("endpoint {} isn't a Stargate chain", p.dstEid))
        })?;
        if dest == plan.d.chain_id {
            return Err(reject(codes::CROSS_CHAIN, "a send to the same chain"));
        }
        let leg = CrossChainLeg {
            destination_chain: dest,
            recipient: p.to,
            output_token: None,
            min_output: Some(p.minAmountLD),
        };
        let destinations: Vec<u64> = addresses::EIDS.iter().map(|(_, c)| *c).collect();
        filters::cross_chain::check_leg(account, &leg, &destinations)?;
        if refund != account {
            return Err(reject(codes::RECIPIENT, "fee refunds go to someone other than you"));
        }
        if !p.composeMsg.is_empty() {
            return Err(reject(
                "stargate_compose",
                "a compose message runs a call on the destination chain, which can't be checked from here",
            ));
        }
        if !fee.lzTokenFee.is_zero() {
            return Err(reject(codes::VALUE, "Stargate's interface never pays in the LZ token"));
        }
        if p.amountLD.is_zero() || p.minAmountLD.is_zero() || p.minAmountLD > p.amountLD {
            return Err(reject(codes::MALFORMED, "send amounts"));
        }
        if (p.amountLD - p.minAmountLD) * U256::from(10_000) > p.amountLD * U256::from(self.max_fee_bps) {
            return Err(reject(
                "stargate_fee_too_high",
                format!(
                    "at least {} of {} arrives: more than {} bps may be lost",
                    p.minAmountLD, p.amountLD, self.max_fee_bps
                ),
            ));
        }
        let taxi = p.oftCmd.is_empty();
        match (taxi, p.oftCmd.as_ref()) {
            (true, _) => {
                check_options(&p.extraOptions, account)?;
            }
            // Bus: `oftCmd` is one byte; any `extraOptions` asks for the bus's fixed native drop
            // to `to`, which is you.
            (false, [_]) if !taxi_only => {}
            (false, _) if taxi_only => return Err(reject(codes::UNEXPECTED_FLOW, "redeemSend is taxi only")),
            (false, _) => return Err(reject(codes::MALFORMED, "an unknown oftCmd")),
        }
        plan.insp.note(format!(
            "Stargate {} of {} (at least {} arriving) to chain {dest}, fee {}",
            if taxi { "taxi" } else { "bus" },
            p.amountLD,
            p.minAmountLD,
            fee.nativeFee
        ));
        plan.insp.cross_chain.push(leg);
        Ok(())
    }

    fn pool_call(&self, plan: &mut Plan<'_>, pool: Pool, call: &Call) -> Verdict {
        let sel = call.selector();
        let account = plan.account;
        let token = pool.token.map(|token| Asset::Erc20 { token });
        let lp = Asset::Erc20 { token: pool.lp_token() };
        if sel == Some(IStargate::sendCall::SELECTOR) || sel == Some(IStargate::sendTokenCall::SELECTOR) {
            let (p, fee, refund) = if sel == Some(IStargate::sendCall::SELECTOR) {
                let c: IStargate::sendCall = decode(&call.data)?;
                (c.sendParam, c.fee, c.refundAddress)
            } else {
                let c: IStargate::sendTokenCall = decode(&call.data)?;
                (c.sendParam, c.fee, c.refundAddress)
            };
            self.check_send(plan, &p, &fee, refund, false)?;
            let expected = match token {
                Some(t) => {
                    plan.spend(t, p.amountLD);
                    fee.nativeFee
                }
                None => p.amountLD.saturating_add(fee.nativeFee),
            };
            if call.value != expected {
                return Err(reject(codes::VALUE, format!("value {} isn't the amount and fee, {expected}", call.value)));
            }
            plan.spend(Asset::Native, call.value);
            return Ok(());
        }
        if sel == Some(IStargate::depositCall::SELECTOR) {
            let c: IStargate::depositCall = decode(&call.data)?;
            filters::recipient(account, c.receiver, &[], "the receiver")?;
            match token {
                Some(t) => {
                    filters::no_value(call)?;
                    plan.spend(t, c.amountLD);
                }
                None => {
                    if call.value != c.amountLD {
                        return Err(reject(codes::VALUE, "a native deposit's value must equal its amount"));
                    }
                    plan.spend(Asset::Native, call.value);
                }
            }
            plan.insp.note(format!("add {} liquidity to Stargate pool {}", c.amountLD, pool.address));
            return Ok(());
        }
        if sel == Some(IStargate::redeemCall::SELECTOR) {
            let c: IStargate::redeemCall = decode(&call.data)?;
            filters::no_value(call)?;
            filters::recipient(account, c.receiver, &[], "the receiver")?;
            plan.spend(lp, c.amountLD);
            plan.insp.note(format!("remove {} liquidity from Stargate pool {}", c.amountLD, pool.address));
            return Ok(());
        }
        if sel == Some(IStargate::redeemSendCall::SELECTOR) {
            let c: IStargate::redeemSendCall = decode(&call.data)?;
            self.check_send(plan, &c.sendParam, &c.fee, c.refundAddress, true)?;
            if call.value != c.fee.nativeFee {
                return Err(reject(codes::VALUE, "value isn't the messaging fee"));
            }
            plan.spend(lp, c.sendParam.amountLD);
            plan.spend(Asset::Native, call.value);
            return Ok(());
        }
        Err(reject(codes::SELECTOR, "not a Stargate pool call the interface makes"))
    }

    fn staking_call(&self, plan: &mut Plan<'_>, call: &Call) -> Verdict {
        filters::no_value(call)?;
        let d = plan.d;
        let lp_pool = |lp: Address| {
            d.pool_by_lp(lp)
                .ok_or_else(|| reject(codes::CONTRACT, format!("{lp} isn't a Stargate LP token")))
        };
        let sel = call.selector();
        if sel == Some(IStargateStaking::depositCall::SELECTOR) {
            let c: IStargateStaking::depositCall = decode(&call.data)?;
            lp_pool(c.token)?;
            plan.spend(Asset::Erc20 { token: c.token }, c.amount);
            plan.insp.note(format!("stake {} of LP token {}", c.amount, c.token));
        } else if sel == Some(IStargateStaking::withdrawCall::SELECTOR) {
            let c: IStargateStaking::withdrawCall = decode(&call.data)?;
            lp_pool(c.token)?;
            plan.insp.note(format!("unstake {} of LP token {}", c.amount, c.token));
        } else if sel == Some(IStargateStaking::emergencyWithdrawCall::SELECTOR) {
            let c: IStargateStaking::emergencyWithdrawCall = decode(&call.data)?;
            lp_pool(c.token)?;
            plan.insp.note(format!("unstake all of LP token {}, forfeiting rewards", c.token));
        } else if sel == Some(IStargateStaking::claimCall::SELECTOR) {
            let c: IStargateStaking::claimCall = decode(&call.data)?;
            for t in &c.lpTokens {
                lp_pool(*t)?;
            }
            plan.insp.note("claim Stargate farming rewards");
        } else {
            return Err(reject(
                codes::SELECTOR,
                "only deposit, withdraw, emergencyWithdraw and claim are sent to StargateStaking from a wallet",
            ));
        }
        Ok(())
    }

    fn inspect_call(&self, plan: &mut Plan<'_>, call: &Call) -> Verdict {
        let d = plan.d;
        if let Some(pool) = d.pool(call.to) {
            return self.pool_call(plan, pool, call);
        }
        if Some(call.to) == d.staking {
            return self.staking_call(plan, call);
        }
        let spenders: BTreeSet<Address> = d.pools.iter().map(|p| p.address).chain(d.staking).collect();
        match tokens::check_approval(call, &spenders)? {
            Some(_) => {
                plan.insp.note(format!("approve {} for Stargate", call.to));
                Ok(())
            }
            None => Err(reject(
                codes::CONTRACT,
                format!("{} isn't a Stargate V2 contract on this chain, and the call isn't an approval", call.to),
            )),
        }
    }
}

impl AppPolicy for Stargate {
    fn id(&self) -> &'static str {
        "stargate"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id)
            .ok_or_else(|| reject(codes::CHAIN, "no Stargate V2 deployment"))?;
        let Action::Transactions { calls } = &req.action else {
            return Err(reject(codes::UNSUPPORTED, "Stargate never asks for a signature, only transactions"));
        };
        let mut insp = Inspection { simulate: true, ..Default::default() };
        let e = &mut insp.expect;
        e.counterparties.extend(d.pools.iter().map(|p| p.address));
        e.counterparties.extend([d.token_messaging, d.endpoint, d.send_library]);
        e.counterparties.extend(d.staking);
        e.spenders.extend(d.pools.iter().map(|p| p.address).chain(d.staking));
        let mut plan = Plan { d: &d, account: req.account, insp };
        for call in calls {
            self.inspect_call(&mut plan, call)?;
        }
        Ok(plan.insp)
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        filters::flows::check(req.account, &insp.expect, sim)
    }
}

/// Builds a `SendParam` (tests).
#[cfg(test)]
pub(crate) fn send_param(dst_eid: u32, to: Address, amount: U256, min: U256) -> SendParam {
    SendParam {
        dstEid: dst_eid,
        to: to.into_word(),
        amountLD: amount,
        minAmountLD: min,
        extraOptions: Default::default(),
        composeMsg: Default::default(),
        oftCmd: alloy::primitives::Bytes::new(),
    }
}

#[cfg(test)]
mod tests;
