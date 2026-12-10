//! Gauges (staking LP tokens for CRV and rewards) and the DAO on Ethereum: the Minter, veCRV
//! (`VotingEscrow`), the fee distributors and gauge-weight votes.

#![allow(missing_docs)]

use {
    super::{Plan, addresses::Dao, reject},
    crate::{
        filters,
        policy::{Verdict, codes},
        request::Call,
    },
    alloy::{
        primitives::{Address, U256},
        sol,
        sol_types::SolCall,
    },
};

/// veCRV's longest lock (`MAXTIME` in VotingEscrow.vy).
pub const MAX_LOCK: u64 = 4 * 365 * 86400;

sol! {
    interface IGauge {
        function deposit(uint256 _value) external;
        function deposit(uint256 _value, address _addr) external;
        function deposit(uint256 _value, address _addr, bool _claim_rewards) external;
        function withdraw(uint256 _value) external;
        function withdraw(uint256 _value, bool _claim_rewards) external;
        function claim_rewards() external;
        function claim_rewards(address _addr) external;
        function claim_rewards(address _addr, address _receiver) external;
        function set_rewards_receiver(address _receiver) external;
    }

    interface IMinter {
        function mint(address gauge_addr) external;
        function mint_many(address[8] gauge_addrs) external;
    }

    interface IVotingEscrow {
        function create_lock(uint256 _value, uint256 _unlock_time) external;
        function increase_amount(uint256 _value) external;
        function increase_unlock_time(uint256 _unlock_time) external;
        function withdraw() external;
    }

    interface IFeeDistributor {
        function claim() external returns (uint256);
        function claim(address _addr) external returns (uint256);
        function claim_many(address[20] _receivers) external returns (bool);
    }

    interface IGaugeController {
        function vote_for_gauge_weights(address _gauge_addr, uint256 _user_weight) external;
    }
}

fn decode<C: SolCall>(call: &Call) -> Option<C> {
    (call.selector() == Some(C::SELECTOR))
        .then(|| C::abi_decode_validate(&call.data).ok())
        .flatten()
}

/// A gauge from Curve's API.
pub fn gauge(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    use IGauge::*;
    filters::no_value(call)?;
    let g = call.to;
    let staked = plan.reg.gauges[&g];
    plan.counterparty(g);
    if let Some(c) = decode::<deposit_0Call>(call) {
        plan.spend(staked, c._value);
    } else if let Some(c) = decode::<deposit_1Call>(call) {
        plan.recipient(c._addr, "gauge deposit for")?;
        plan.spend(staked, c._value);
    } else if let Some(c) = decode::<deposit_2Call>(call) {
        plan.recipient(c._addr, "gauge deposit for")?;
        plan.spend(staked, c._value);
    } else if let Some(c) = decode::<withdraw_0Call>(call) {
        // Gauges from v2 on are ERC-20s themselves: the user's gauge tokens are burned.
        plan.spend(g, c._value);
    } else if let Some(c) = decode::<withdraw_1Call>(call) {
        plan.spend(g, c._value);
    } else if decode::<claim_rewards_0Call>(call).is_some() {
    } else if let Some(c) = decode::<claim_rewards_1Call>(call) {
        plan.recipient(c._addr, "rewards for")?;
    } else if let Some(c) = decode::<claim_rewards_2Call>(call) {
        plan.recipient(c._addr, "rewards for")?;
        plan.recipient(c._receiver, "rewards receiver")?;
    } else if let Some(c) = decode::<set_rewards_receiverCall>(call) {
        filters::recipient(plan.account, c._receiver, &[Address::ZERO], "rewards receiver")?;
    } else {
        return Err(reject(
            codes::SELECTOR,
            format!("gauge call to {g} curve.finance doesn't make"),
        ));
    }
    plan.note(format!("gauge {g}"));
    Ok(())
}

/// The Minter, veCRV, the fee distributors and the GaugeController.
pub fn inspect(plan: &mut Plan<'_>, d: &Dao, call: &Call) -> Verdict {
    filters::no_value(call)?;
    let to = call.to;
    if to == d.minter {
        // The Minter only mints for gauges the GaugeController lists (it reverts otherwise), and
        // only to the caller.
        if decode::<IMinter::mintCall>(call).is_some()
            || decode::<IMinter::mint_manyCall>(call).is_some()
        {
            plan.note("claim CRV emissions");
            return Ok(());
        }
    } else if to == d.voting_escrow {
        use IVotingEscrow::*;
        plan.counterparty(to);
        if let Some(c) = decode::<create_lockCall>(call) {
            filters::deadline(plan.now, c._unlock_time, MAX_LOCK, "veCRV unlock time")?;
            plan.spend(d.crv, c._value);
            plan.note(format!("lock {} CRV", c._value));
            return Ok(());
        }
        if let Some(c) = decode::<increase_amountCall>(call) {
            plan.spend(d.crv, c._value);
            plan.note(format!("add {} CRV to the lock", c._value));
            return Ok(());
        }
        if let Some(c) = decode::<increase_unlock_timeCall>(call) {
            filters::deadline(plan.now, c._unlock_time, MAX_LOCK, "veCRV unlock time")?;
            plan.note("extend the lock");
            return Ok(());
        }
        if decode::<withdrawCall>(call).is_some() {
            plan.note("withdraw expired CRV lock");
            return Ok(());
        }
    } else if d.fee_distributors.contains(&to) {
        use IFeeDistributor::*;
        if decode::<claim_0Call>(call).is_some() {
            plan.note("claim veCRV fees");
            return Ok(());
        }
        if let Some(c) = decode::<claim_1Call>(call) {
            plan.recipient(c._addr, "fee claim for")?;
            plan.note("claim veCRV fees");
            return Ok(());
        }
        if let Some(c) = decode::<claim_manyCall>(call) {
            for r in c._receivers.iter().filter(|r| !r.is_zero()) {
                plan.recipient(*r, "fee claim for")?;
            }
            plan.note("claim veCRV fees");
            return Ok(());
        }
    } else if to == d.gauge_controller
        && let Some(c) = decode::<IGaugeController::vote_for_gauge_weightsCall>(call)
    {
        if c._user_weight > U256::from(10_000) {
            return Err(reject(codes::MALFORMED, "a vote weight above 100%"));
        }
        plan.note(format!("vote {} bps for gauge {}", c._user_weight, c._gauge_addr));
        return Ok(());
    }
    Err(reject(
        codes::SELECTOR,
        format!("call to {to} curve.finance doesn't make"),
    ))
}
