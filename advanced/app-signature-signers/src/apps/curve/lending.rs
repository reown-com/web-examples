//! crvUSD mint markets and LlamaLend: controllers (loans) and vaults (lending), plus scrvUSD.
//!
//! Controller calls signed: `create_loan`, `borrow_more`, `add_collateral`, `remove_collateral`,
//! `repay` and self-`liquidate`, each for the user's own position. Refused on purpose:
//! - `create_loan_extended`, `borrow_more_extended`, `repay_extended`, `liquidate_extended`:
//!   leverage through a callback contract that swaps with arbitrary aggregator calldata (1inch,
//!   Odos), which the policy can't decode;
//! - `approve(_spender, _allow)`: lets another address manage the position;
//! - liquidating someone else (a liquidator's action, not a curve.finance user flow).
//!
//! Vault calls signed: `deposit`, `withdraw` and `redeem` (ERC-4626, and scrvUSD's Yearn V3
//! variants with `max_loss`), with receiver and owner the user. `mint` is refused: curve.finance
//! supplies with `deposit`, and `mint`'s cost in assets isn't in the calldata.

#![allow(missing_docs)]

use {
    super::{Plan, addresses::{Market, NATIVE}, reject},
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

/// Band counts the LLAMMA accepts (`MIN_TICKS` / `MAX_TICKS` in Controller.vy).
pub const MIN_BANDS: u64 = 4;
pub const MAX_BANDS: u64 = 50;

sol! {
    interface IController {
        function create_loan(uint256 collateral, uint256 debt, uint256 N) external payable;
        function borrow_more(uint256 collateral, uint256 debt) external payable;
        function add_collateral(uint256 collateral) external payable;
        function add_collateral(uint256 collateral, address _for) external payable;
        function remove_collateral(uint256 collateral) external;
        function remove_collateral(uint256 collateral, bool use_eth) external;
        function repay(uint256 _d_debt) external payable;
        function repay(uint256 _d_debt, address _for) external payable;
        function repay(uint256 _d_debt, address _for, int256 max_active_band) external payable;
        function repay(uint256 _d_debt, address _for, int256 max_active_band, bool use_eth) external payable;
        function liquidate(address user, uint256 min_x) external;
        function liquidate(address user, uint256 min_x, bool use_eth) external;
    }

    interface IVault {
        function deposit(uint256 assets) external returns (uint256);
        function deposit(uint256 assets, address receiver) external returns (uint256);
        function withdraw(uint256 assets) external returns (uint256);
        function withdraw(uint256 assets, address receiver) external returns (uint256);
        function withdraw(uint256 assets, address receiver, address owner) external returns (uint256);
        function withdraw(uint256 assets, address receiver, address owner, uint256 max_loss) external returns (uint256);
        function redeem(uint256 shares) external returns (uint256);
        function redeem(uint256 shares, address receiver) external returns (uint256);
        function redeem(uint256 shares, address receiver, address owner) external returns (uint256);
        function redeem(uint256 shares, address receiver, address owner, uint256 max_loss) external returns (uint256);
    }
}

fn decode<C: SolCall>(call: &Call) -> Option<C> {
    (call.selector() == Some(C::SELECTOR))
        .then(|| C::abi_decode_validate(&call.data).ok())
        .flatten()
}

/// Collateral the user puts in: the token, or ETH for the ETH market (which holds WETH).
fn collateral(plan: &mut Plan<'_>, m: &Market, call: &Call, amount: U256) -> Verdict {
    if m.collateral == NATIVE {
        plan.native(call, amount)?;
        let weth = plan.core.wrapped_native;
        plan.spend(weth, amount);
    } else {
        filters::no_value(call)?;
        plan.spend(m.collateral, amount);
    }
    Ok(())
}

pub fn controller(plan: &mut Plan<'_>, call: &Call, m: &Market) -> Verdict {
    use IController::*;
    plan.counterparty(m.controller);
    plan.counterparty(m.amm);
    if let Some(v) = m.vault {
        plan.counterparty(v);
    }
    let me = plan.account;
    if let Some(c) = decode::<create_loanCall>(call) {
        if c.N < U256::from(MIN_BANDS) || c.N > U256::from(MAX_BANDS) {
            return Err(reject(codes::MALFORMED, format!("{} bands is out of range", c.N)));
        }
        collateral(plan, m, call, c.collateral)?;
        plan.note(format!("create a loan of {} on {}", c.debt, m.controller));
    } else if let Some(c) = decode::<borrow_moreCall>(call) {
        collateral(plan, m, call, c.collateral)?;
        plan.note(format!("borrow {} more", c.debt));
    } else if let Some(c) = decode::<add_collateral_0Call>(call) {
        collateral(plan, m, call, c.collateral)?;
    } else if let Some(c) = decode::<add_collateral_1Call>(call) {
        plan.recipient(c._for, "position owner")?;
        collateral(plan, m, call, c.collateral)?;
    } else if decode::<remove_collateral_0Call>(call).is_some()
        || decode::<remove_collateral_1Call>(call).is_some()
    {
        filters::no_value(call)?;
    } else if let Some((debt, owner)) = decode::<repay_0Call>(call)
        .map(|c| (c._d_debt, me))
        .or_else(|| decode::<repay_1Call>(call).map(|c| (c._d_debt, c._for)))
        .or_else(|| decode::<repay_2Call>(call).map(|c| (c._d_debt, c._for)))
        .or_else(|| decode::<repay_3Call>(call).map(|c| (c._d_debt, c._for)))
    {
        filters::no_value(call)?;
        plan.recipient(owner, "position repaid")?;
        // The controller takes at most the debt owed, so a larger amount (curve.finance passes
        // the full debt, or more for interest accrued meanwhile) is bounded on-chain.
        plan.spend(m.borrowed, debt);
        plan.note(format!("repay {debt}"));
    } else if let Some(user) = decode::<liquidate_0Call>(call)
        .map(|c| c.user)
        .or_else(|| decode::<liquidate_1Call>(call).map(|c| c.user))
    {
        filters::no_value(call)?;
        plan.recipient(user, "liquidated position")?;
        // Self-liquidation pays the part of the debt the position's crvUSD doesn't cover: at
        // most the debt, which isn't in the calldata.
        plan.spend(m.borrowed, U256::MAX);
        plan.note("self-liquidate");
    } else {
        return Err(reject(
            "curve_unsupported_loan_action",
            format!(
                "call to controller {} curve.finance makes only with leverage or delegation, or never",
                m.controller
            ),
        ));
    }
    Ok(())
}

/// An ERC-4626 vault of `asset` (LlamaLend vaults, scrvUSD). `others` may receive the asset (a
/// LlamaLend vault forwards deposits to its controller).
pub fn vault(plan: &mut Plan<'_>, call: &Call, asset: Address, others: &[Address]) -> Verdict {
    use IVault::*;
    filters::no_value(call)?;
    let v = call.to;
    plan.counterparty(v);
    for o in others {
        plan.counterparty(*o);
    }
    let me = plan.account;
    if let Some((assets, receiver)) = decode::<deposit_0Call>(call)
        .map(|c| (c.assets, me))
        .or_else(|| decode::<deposit_1Call>(call).map(|c| (c.assets, c.receiver)))
    {
        plan.recipient(receiver, "vault shares receiver")?;
        plan.spend(asset, assets);
        plan.note(format!("supply {assets} to {v}"));
        return Ok(());
    }
    let withdraw = decode::<withdraw_0Call>(call)
        .map(|_| (me, me))
        .or_else(|| decode::<withdraw_1Call>(call).map(|c| (c.receiver, me)))
        .or_else(|| decode::<withdraw_2Call>(call).map(|c| (c.receiver, c.owner)))
        .or_else(|| decode::<withdraw_3Call>(call).map(|c| (c.receiver, c.owner)));
    if let Some((receiver, owner)) = withdraw {
        plan.recipient(receiver, "withdrawal receiver")?;
        plan.recipient(owner, "shares owner")?;
        // The shares burned for the assets asked for aren't in the calldata; they are the user's
        // own, and the assets come back to the user.
        plan.spend(v, U256::MAX);
        plan.note(format!("withdraw from {v}"));
        return Ok(());
    }
    let redeem = decode::<redeem_0Call>(call)
        .map(|c| (c.shares, me, me))
        .or_else(|| decode::<redeem_1Call>(call).map(|c| (c.shares, c.receiver, me)))
        .or_else(|| decode::<redeem_2Call>(call).map(|c| (c.shares, c.receiver, c.owner)))
        .or_else(|| decode::<redeem_3Call>(call).map(|c| (c.shares, c.receiver, c.owner)));
    if let Some((shares, receiver, owner)) = redeem {
        plan.recipient(receiver, "withdrawal receiver")?;
        plan.recipient(owner, "shares owner")?;
        plan.spend(v, shares);
        plan.note(format!("redeem {shares} shares of {v}"));
        return Ok(());
    }
    Err(reject(
        codes::SELECTOR,
        format!("vault call to {v} curve.finance doesn't make"),
    ))
}
