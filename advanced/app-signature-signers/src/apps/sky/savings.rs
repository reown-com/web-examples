//! Savings vaults (sUSDS, stUSDS, sDAI, Spark's sUSDC and Vaults V2), Spark PSM3 swaps and
//! `StakingRewards` farms. Shared with the Spark policy, whose interface offers the same
//! savings and swaps.

use {
    super::addresses::{Farm, Psm3, Savings, SavingsKind},
    crate::{
        filters,
        policy::{Inspection, Rejection, Verdict, codes},
        request::Call,
        simulate::Asset,
    },
    alloy::{
        primitives::{Address, U256},
        sol,
        sol_types::SolCall,
    },
};

sol! {
    /// ERC-4626, and the `referral` overloads of sUSDS / stUSDS / Spark Vaults V2
    /// (https://github.com/sky-ecosystem/sdai, `src/SUsds.sol`; spark-vaults-v2 `SparkVault.sol`).
    interface ISavings {
        function deposit(uint256 assets, address receiver) external returns (uint256);
        function mint(uint256 shares, address receiver) external returns (uint256);
        function withdraw(uint256 assets, address receiver, address owner) external returns (uint256);
        function redeem(uint256 shares, address receiver, address owner) external returns (uint256);
    }

    interface ISavingsReferral {
        function deposit(uint256 assets, address receiver, uint16 referral) external returns (uint256);
        function mint(uint256 shares, address receiver, uint16 referral) external returns (uint256);
    }

    /// Spark sUSDC (`spark-vaults/UsdcVault.sol`).
    interface IUsdcVault {
        function deposit(uint256 assets, address receiver, uint256 minShares, uint16 referral) external returns (uint256);
        function mint(uint256 shares, address receiver, uint256 maxAssets, uint16 referral) external returns (uint256);
        function withdraw(uint256 assets, address receiver, address owner, uint256 maxShares) external returns (uint256);
        function redeem(uint256 shares, address receiver, address owner, uint256 minAssets) external returns (uint256);
        function exit(uint256 shares, address receiver, address owner) external returns (uint256);
    }

    /// Spark PSM3 on layer 2s (`spark-psm/src/PSM3.sol`).
    interface IPSM3 {
        function swapExactIn(address assetIn, address assetOut, uint256 amountIn, uint256 minAmountOut, address receiver, uint256 referralCode) external returns (uint256);
        function swapExactOut(address assetIn, address assetOut, uint256 amountOut, uint256 maxAmountIn, address receiver, uint256 referralCode) external returns (uint256);
    }

    /// Synthetix-style `StakingRewards` (https://github.com/sky-ecosystem/endgame-toolkit).
    interface IStakingRewards {
        function stake(uint256 amount) external;
        function stake(uint256 amount, uint16 referral) external;
        function withdraw(uint256 amount) external;
        function getReward() external;
        function exit() external;
    }
}

fn bad(e: alloy::sol_types::Error) -> Rejection {
    Rejection::new(codes::MALFORMED, e.to_string())
}

fn me(account: Address, who: Address, what: &str) -> Verdict {
    filters::recipient(account, who, &[], what)
}

/// A call to a savings vault. Deposits pay at most their `assets` (`U256::MAX` for `mint`, whose
/// assets follow the share price); withdrawals burn at most their `shares` (any amount of your
/// own shares for `withdraw`). Receivers and owners are you. Referral codes are only tags in an
/// event, so any is accepted.
pub fn inspect_savings(insp: &mut Inspection, account: Address, v: &Savings, call: &Call) -> Verdict {
    filters::no_value(call)?;
    let assets = Asset::Erc20 { token: v.asset };
    let shares = Asset::Erc20 { token: v.vault };
    let d = &call.data;
    let sel = call.selector().unwrap_or_default();
    let (receiver, owner, outflow): (Address, Option<Address>, (Asset, U256)) = match sel {
        s if s == ISavings::depositCall::SELECTOR => {
            let c = ISavings::depositCall::abi_decode(d).map_err(bad)?;
            (c.receiver, None, (assets, c.assets))
        }
        s if s == ISavings::mintCall::SELECTOR => {
            let c = ISavings::mintCall::abi_decode(d).map_err(bad)?;
            (c.receiver, None, (assets, U256::MAX))
        }
        s if s == ISavings::withdrawCall::SELECTOR => {
            let c = ISavings::withdrawCall::abi_decode(d).map_err(bad)?;
            (c.receiver, Some(c.owner), (shares, U256::MAX))
        }
        s if s == ISavings::redeemCall::SELECTOR => {
            let c = ISavings::redeemCall::abi_decode(d).map_err(bad)?;
            (c.receiver, Some(c.owner), (shares, c.shares))
        }
        s if v.kind == SavingsKind::Referral && s == ISavingsReferral::depositCall::SELECTOR => {
            let c = ISavingsReferral::depositCall::abi_decode(d).map_err(bad)?;
            (c.receiver, None, (assets, c.assets))
        }
        s if v.kind == SavingsKind::Referral && s == ISavingsReferral::mintCall::SELECTOR => {
            let c = ISavingsReferral::mintCall::abi_decode(d).map_err(bad)?;
            (c.receiver, None, (assets, U256::MAX))
        }
        s if v.kind == SavingsKind::Usdc && s == IUsdcVault::depositCall::SELECTOR => {
            let c = IUsdcVault::depositCall::abi_decode(d).map_err(bad)?;
            (c.receiver, None, (assets, c.assets))
        }
        s if v.kind == SavingsKind::Usdc && s == IUsdcVault::mintCall::SELECTOR => {
            let c = IUsdcVault::mintCall::abi_decode(d).map_err(bad)?;
            (c.receiver, None, (assets, c.maxAssets))
        }
        s if v.kind == SavingsKind::Usdc && s == IUsdcVault::withdrawCall::SELECTOR => {
            let c = IUsdcVault::withdrawCall::abi_decode(d).map_err(bad)?;
            (c.receiver, Some(c.owner), (shares, c.maxShares))
        }
        s if v.kind == SavingsKind::Usdc && s == IUsdcVault::redeemCall::SELECTOR => {
            let c = IUsdcVault::redeemCall::abi_decode(d).map_err(bad)?;
            (c.receiver, Some(c.owner), (shares, c.shares))
        }
        s if v.kind == SavingsKind::Usdc && s == IUsdcVault::exitCall::SELECTOR => {
            let c = IUsdcVault::exitCall::abi_decode(d).map_err(bad)?;
            (c.receiver, Some(c.owner), (shares, c.shares))
        }
        _ => return filters::selector(call, &[]),
    };
    me(account, receiver, "savings receiver")?;
    if let Some(o) = owner {
        me(account, o, "savings owner")?;
    }
    insp.expect.allow_outflow(outflow.0, outflow.1);
    insp.expect.counterparties.insert(v.vault);
    insp.note(format!("{} ({})", v.name, v.vault));
    Ok(())
}

/// A PSM3 swap between its assets (USDC, USDS, sUSDS), to you, paying at most `amountIn` /
/// `maxAmountIn`. PSM3 enforces the minimum output.
pub fn inspect_psm3(insp: &mut Inspection, account: Address, p: &Psm3, call: &Call) -> Verdict {
    filters::no_value(call)?;
    let d = &call.data;
    let (asset_in, asset_out, cap, receiver) = match call.selector().unwrap_or_default() {
        s if s == IPSM3::swapExactInCall::SELECTOR => {
            let c = IPSM3::swapExactInCall::abi_decode(d).map_err(bad)?;
            (c.assetIn, c.assetOut, c.amountIn, c.receiver)
        }
        s if s == IPSM3::swapExactOutCall::SELECTOR => {
            let c = IPSM3::swapExactOutCall::abi_decode(d).map_err(bad)?;
            (c.assetIn, c.assetOut, c.maxAmountIn, c.receiver)
        }
        // deposit / withdraw are for liquidity providers, not the interface.
        _ => return filters::selector(call, &[]),
    };
    for a in [asset_in, asset_out] {
        if !p.assets.contains(&a) {
            return Err(Rejection::new(codes::CONTRACT, format!("{a} isn't a PSM3 asset")));
        }
    }
    me(account, receiver, "swap receiver")?;
    insp.expect.allow_outflow(Asset::Erc20 { token: asset_in }, cap);
    insp.expect.counterparties.insert(p.psm);
    insp.note(format!("PSM3 swap of up to {cap} {asset_in} for {asset_out}"));
    Ok(())
}

/// A `StakingRewards` farm: staking pays at most `amount` of the staking token; the rest only
/// pays out to `msg.sender`.
pub fn inspect_farm(insp: &mut Inspection, f: &Farm, call: &Call) -> Verdict {
    filters::no_value(call)?;
    let d = &call.data;
    match call.selector().unwrap_or_default() {
        s if s == IStakingRewards::stake_0Call::SELECTOR => {
            let c = IStakingRewards::stake_0Call::abi_decode(d).map_err(bad)?;
            insp.expect.allow_outflow(Asset::Erc20 { token: f.staking }, c.amount);
        }
        s if s == IStakingRewards::stake_1Call::SELECTOR => {
            let c = IStakingRewards::stake_1Call::abi_decode(d).map_err(bad)?;
            insp.expect.allow_outflow(Asset::Erc20 { token: f.staking }, c.amount);
        }
        s if [IStakingRewards::withdrawCall::SELECTOR, IStakingRewards::getRewardCall::SELECTOR, IStakingRewards::exitCall::SELECTOR].contains(&s) => {}
        _ => return filters::selector(call, &[]),
    }
    insp.expect.counterparties.insert(f.farm);
    insp.note(format!("farm {} ({})", f.name, f.farm));
    Ok(())
}
