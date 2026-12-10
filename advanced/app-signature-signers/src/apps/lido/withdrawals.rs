//! The WithdrawalQueueERC721 (https://github.com/lidofinance/core/blob/master/contracts/0.8.9/WithdrawalQueue.sol):
//! withdrawal requests, which take stETH / wstETH and mint unstETH NFTs to `_owner`, and claims,
//! which burn the NFTs and pay ETH.
//!
//! stake.lido.fi sends `requestWithdrawals` / `requestWithdrawalsWstETH` after an approval, or
//! `requestWithdrawalsWithPermit` / `requestWithdrawalsWstETHWithPermit` with a permit for the
//! summed amounts, deadline one day out. It claims with `claimWithdrawals(ids, hints)`.

#![allow(missing_docs)]

use {
    super::{MAX_PERMIT_DEADLINE, Plan, STETH_ROUNDING, decode, reject},
    crate::{
        filters,
        policy::{Verdict, codes},
        request::Call,
        simulate::Asset,
    },
    alloy::{
        primitives::{Address, U256},
        sol,
        sol_types::SolCall,
    },
};

use super::addresses::L1;

sol! {
    struct PermitInput {
        uint256 value;
        uint256 deadline;
        uint8 v;
        bytes32 r;
        bytes32 s;
    }

    interface IWithdrawalQueue {
        function requestWithdrawals(uint256[] _amounts, address _owner) external returns (uint256[]);
        function requestWithdrawalsWstETH(uint256[] _amounts, address _owner) external returns (uint256[]);
        function requestWithdrawalsWithPermit(uint256[] _amounts, address _owner, PermitInput _permit) external returns (uint256[]);
        function requestWithdrawalsWstETHWithPermit(uint256[] _amounts, address _owner, PermitInput _permit) external returns (uint256[]);
        function claimWithdrawals(uint256[] _requestIds, uint256[] _hints) external;
        function claimWithdrawalsTo(uint256[] _requestIds, uint256[] _hints, address _recipient) external;
        function claimWithdrawal(uint256 _requestId) external;
    }
}

use IWithdrawalQueue as Q;

pub fn inspect(plan: &mut Plan, d: &L1, call: &Call) -> Verdict {
    filters::no_value(call)?;
    filters::selector(
        call,
        &[
            Q::requestWithdrawalsCall::SELECTOR,
            Q::requestWithdrawalsWstETHCall::SELECTOR,
            Q::requestWithdrawalsWithPermitCall::SELECTOR,
            Q::requestWithdrawalsWstETHWithPermitCall::SELECTOR,
            Q::claimWithdrawalsCall::SELECTOR,
            Q::claimWithdrawalsToCall::SELECTOR,
            Q::claimWithdrawalCall::SELECTOR,
        ],
    )?;
    let sel = call.selector().expect("checked");
    match sel {
        s if s == Q::requestWithdrawalsCall::SELECTOR => {
            let c = decode::<Q::requestWithdrawalsCall>(call)?;
            request(plan, d, d.steth, &c._amounts, c._owner, None)
        }
        s if s == Q::requestWithdrawalsWstETHCall::SELECTOR => {
            let c = decode::<Q::requestWithdrawalsWstETHCall>(call)?;
            request(plan, d, d.wsteth, &c._amounts, c._owner, None)
        }
        s if s == Q::requestWithdrawalsWithPermitCall::SELECTOR => {
            let c = decode::<Q::requestWithdrawalsWithPermitCall>(call)?;
            request(plan, d, d.steth, &c._amounts, c._owner, Some(&c._permit))
        }
        s if s == Q::requestWithdrawalsWstETHWithPermitCall::SELECTOR => {
            let c = decode::<Q::requestWithdrawalsWstETHWithPermitCall>(call)?;
            request(plan, d, d.wsteth, &c._amounts, c._owner, Some(&c._permit))
        }
        s if s == Q::claimWithdrawalsCall::SELECTOR => {
            let c = decode::<Q::claimWithdrawalsCall>(call)?;
            claim(plan, d, &c._requestIds, Some(c._hints.len()))
        }
        s if s == Q::claimWithdrawalsToCall::SELECTOR => {
            let c = decode::<Q::claimWithdrawalsToCall>(call)?;
            filters::recipient(plan.account, c._recipient, &[], "claim recipient")?;
            claim(plan, d, &c._requestIds, Some(c._hints.len()))
        }
        _ => {
            let c = decode::<Q::claimWithdrawalCall>(call)?;
            claim(plan, d, &[c._requestId], None)
        }
    }
}

fn request(
    plan: &mut Plan,
    d: &L1,
    token: Address,
    amounts: &[U256],
    owner: Address,
    permit: Option<&PermitInput>,
) -> Verdict {
    // `_owner == 0` makes the sender the owner.
    if owner != Address::ZERO {
        filters::recipient(plan.account, owner, &[], "withdrawal NFT owner")?;
    }
    if amounts.is_empty() || amounts.iter().any(|a| a.is_zero()) {
        return Err(reject(codes::VALUE, "a withdrawal request without amounts"));
    }
    let total = amounts.iter().fold(U256::ZERO, |a, b| a.saturating_add(*b));
    if let Some(p) = permit {
        // The queue calls `permit(sender, queue, value, deadline, v, r, s)`: the spender is the
        // queue by construction. The widget signs exactly the requested total.
        if p.value != total {
            return Err(reject(
                codes::APPROVAL,
                format!("the permit is for {}, the requests total {total}", p.value),
            ));
        }
        filters::deadline(plan.now, p.deadline, MAX_PERMIT_DEADLINE, "permit deadline")?;
    }
    let cap = if token == d.steth {
        total + U256::from(STETH_ROUNDING)
    } else {
        total
    };
    plan.spend(Asset::Erc20 { token }, cap);
    plan.insp.expect.counterparties.insert(d.withdrawal_queue);
    plan.gains.nft_from.push(d.withdrawal_queue);
    plan.note(format!("request withdrawal of {total} of {token} in {} request(s)", amounts.len()));
    Ok(())
}

fn claim(plan: &mut Plan, d: &L1, ids: &[U256], hints: Option<usize>) -> Verdict {
    if ids.is_empty() {
        return Err(reject(codes::VALUE, "a claim without request ids"));
    }
    if hints.is_some_and(|h| h != ids.len()) {
        return Err(reject(codes::MALFORMED, "one hint per request id"));
    }
    // Claiming burns each claimed NFT and nothing else.
    for id in ids {
        plan.spend(Asset::Erc721 { token: d.withdrawal_queue, id: *id }, U256::from(1));
    }
    plan.receive(Asset::Native, U256::from(1));
    plan.note(format!("claim {} withdrawal(s)", ids.len()));
    Ok(())
}
