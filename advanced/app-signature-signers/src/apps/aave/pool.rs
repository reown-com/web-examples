//! An Aave v3 market: the Pool, the WETH gateway, the ParaSwap adapters and credit delegation.
//! SparkLend is an Aave v3 fork with the same interfaces, and reuses this module.
//!
//! Every reserve a call names must be one of the market's (`addresses.rs`), so the aToken and
//! debt token a request touches are known statically: the aToken is the only contract that may
//! gain the underlying, and the user's own aToken and debt-token changes are capped by the
//! calldata.

#![allow(missing_docs)]

use {
    super::addresses::{Market, Reserve},
    crate::{
        filters,
        policy::{Inspection, Rejection, Verdict, codes},
        request::Call,
        simulate::{Asset, SimulationResult},
    },
    alloy::{
        primitives::{Address, U256},
        sol,
        sol_types::SolCall,
    },
    serde_json::json,
    std::{collections::BTreeSet, str::FromStr},
};

sol! {
    /// Aave v3 `IPool` (https://github.com/aave-dao/aave-v3-origin/blob/main/src/contracts/interfaces/IPool.sol).
    interface IPool {
        function supply(address asset, uint256 amount, address onBehalfOf, uint16 referralCode) external;
        function deposit(address asset, uint256 amount, address onBehalfOf, uint16 referralCode) external;
        function supplyWithPermit(address asset, uint256 amount, address onBehalfOf, uint16 referralCode, uint256 deadline, uint8 permitV, bytes32 permitR, bytes32 permitS) external;
        function withdraw(address asset, uint256 amount, address to) external returns (uint256);
        function borrow(address asset, uint256 amount, uint256 interestRateMode, uint16 referralCode, address onBehalfOf) external;
        function repay(address asset, uint256 amount, uint256 interestRateMode, address onBehalfOf) external returns (uint256);
        function repayWithPermit(address asset, uint256 amount, uint256 interestRateMode, address onBehalfOf, uint256 deadline, uint8 permitV, bytes32 permitR, bytes32 permitS) external returns (uint256);
        function repayWithATokens(address asset, uint256 amount, uint256 interestRateMode) external returns (uint256);
        function setUserUseReserveAsCollateral(address asset, bool useAsCollateral) external;
        function setUserEMode(uint8 categoryId) external;
        function approvePositionManager(address positionManager, bool approve) external;
        function flashLoanSimple(address receiverAddress, address asset, uint256 amount, bytes params, uint16 referralCode) external;
    }

    /// `WrappedTokenGatewayV3` (https://github.com/aave-dao/aave-v3-origin/blob/main/src/contracts/helpers/WrappedTokenGatewayV3.sol).
    /// The first argument is ignored by the contract (it uses its own Pool).
    interface IWrappedTokenGateway {
        function depositETH(address pool, address onBehalfOf, uint16 referralCode) external payable;
        function withdrawETH(address pool, uint256 amount, address to) external;
        function repayETH(address pool, uint256 amount, address onBehalfOf) external payable;
        function borrowETH(address pool, uint256 amount, uint16 referralCode) external;
        function withdrawETHWithPermit(address pool, uint256 amount, address to, uint256 deadline, uint8 permitV, bytes32 permitR, bytes32 permitS) external;
    }

    /// Variable debt token credit delegation.
    interface ICreditDelegationToken {
        function approveDelegation(address delegatee, uint256 amount) external;
    }

    struct PermitSignature { uint256 amount; uint256 deadline; uint8 v; bytes32 r; bytes32 s; }

    /// ParaSwap adapters (verified sources on Sourcify for the addresses in `addresses.rs`;
    /// https://github.com/aave/aave-v3-periphery/tree/master/contracts/adapters/paraswap and
    /// https://github.com/bgd-labs/aave-debt-swap).
    interface IParaSwapLiquiditySwapAdapter {
        function swapAndDeposit(address assetToSwapFrom, address assetToSwapTo, uint256 amountToSwap, uint256 minAmountToReceive, uint256 swapAllBalanceOffset, bytes swapCalldata, address augustus, PermitSignature permitParams) external;
    }
    interface IParaSwapWithdrawSwapAdapter {
        function withdrawAndSwap(address assetToSwapFrom, address assetToSwapTo, uint256 amountToSwap, uint256 minAmountToReceive, uint256 swapAllBalanceOffset, bytes swapCalldata, address augustus, PermitSignature permitParams) external;
    }
    interface IParaSwapRepayAdapter {
        function swapAndRepay(address collateralAsset, address debtAsset, uint256 collateralAmount, uint256 debtRepayAmount, uint256 debtRateMode, uint256 buyAllBalanceOffset, bytes paraswapData, PermitSignature permitSignature) external;
    }
    struct DebtSwapParams { address debtAsset; uint256 debtRepayAmount; uint256 debtRateMode; address newDebtAsset; uint256 maxNewDebtAmount; address extraCollateralAsset; uint256 extraCollateralAmount; uint256 offset; bytes paraswapData; }
    struct CreditDelegationInput { address debtToken; uint256 value; uint256 deadline; uint8 v; bytes32 r; bytes32 s; }
    struct ATokenPermitInput { address aToken; uint256 value; uint256 deadline; uint8 v; bytes32 r; bytes32 s; }
    interface IParaSwapDebtSwapAdapter {
        function swapDebt(DebtSwapParams debtSwapParams, CreditDelegationInput creditDelegationPermit, ATokenPermitInput collateralATokenPermit) external;
    }
}

/// `flashLoanSimple` params the liquidity swap adapter decodes:
/// `(assetToSwapTo, minAmountToReceive, swapAllBalanceOffset, swapCalldata, augustus, permit)`.
type LiquiditySwapParams = (Address, U256, U256, alloy::primitives::Bytes, Address, PermitSignature);
/// `flashLoanSimple` params the repay adapter decodes:
/// `(debtAsset, debtRepayAmount, buyAllBalanceOffset, rateMode, paraswapData, permit)`.
type RepayParams = (Address, U256, U256, U256, alloy::primitives::Bytes, PermitSignature);

/// The only interest rate mode left in Aave v3.2+: variable.
pub const VARIABLE: u64 = 2;

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// What the decoders accumulate over one request.
pub struct Plan {
    pub account: Address,
    pub now: u64,
    pub wrapped_native: Address,
    pub insp: Inspection,
    /// Underlying tokens a ParaSwap swap sells: the DEX pools on the route (unknown in advance)
    /// may gain them. Every other gain is checked as usual.
    pub sold: BTreeSet<Address>,
    /// The least the user must gain, per token (swap outputs).
    pub min_gains: Vec<(Address, U256)>,
    /// Referral codes the frontend sends (the Aave interface: 0).
    pub referral_codes: &'static [u16],
}

impl Plan {
    pub fn new(account: Address, now: u64, wrapped_native: Address, referral_codes: &'static [u16]) -> Self {
        Self {
            account,
            now,
            wrapped_native,
            insp: Inspection { simulate: true, ..Default::default() },
            sold: BTreeSet::new(),
            min_gains: Vec::new(),
            referral_codes,
        }
    }

    pub fn note(&mut self, s: impl Into<String>) {
        self.insp.note(s);
    }

    pub fn spend(&mut self, token: Address, cap: U256) {
        self.insp.expect.allow_outflow(Asset::Erc20 { token }, cap);
    }

    pub fn spend_native(&mut self, cap: U256) {
        self.insp.expect.allow_outflow(Asset::Native, cap);
    }

    pub fn counterparty(&mut self, a: Address) {
        self.insp.expect.counterparties.insert(a);
    }

    pub fn transit(&mut self, a: Address) {
        self.insp.expect.transit.insert(a);
    }

    fn me(&self, who: Address, what: &str) -> Verdict {
        filters::recipient(self.account, who, &[], what)
    }

    fn referral(&self, code: u16) -> Verdict {
        if self.referral_codes.contains(&code) {
            Ok(())
        } else {
            Err(reject(codes::UNEXPECTED_FLOW, format!("referral code {code} isn't one the interface sends")))
        }
    }

    /// Hands what `evaluate` needs to it (`sold`, `min_gains`).
    pub fn finish(mut self) -> Inspection {
        if !self.sold.is_empty() || !self.min_gains.is_empty() {
            self.insp.app_data = json!({
                "sold": self.sold.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
                "min_gains": self.min_gains.iter().map(|(t, a)| [t.to_string(), a.to_string()]).collect::<Vec<_>>(),
            });
        }
        self.insp
    }
}

/// The simulation checks for a plan: the shared flow checks, with third-party gains of sold
/// tokens set aside (DEX pools on a ParaSwap route), and the swap outputs' minimums.
pub fn evaluate(account: Address, insp: &Inspection, sim: &SimulationResult) -> Verdict {
    let sold: BTreeSet<Address> = insp.app_data["sold"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().and_then(|s| Address::from_str(s).ok()))
        .collect();
    let mut sim = sim.clone();
    if !sold.is_empty() {
        for (who, m) in sim.deltas.iter_mut() {
            if *who == account || insp.expect.transit.contains(who) {
                continue;
            }
            m.retain(|asset, d| !(d.is_positive() && asset.token().is_some_and(|t| sold.contains(&t))));
        }
    }
    filters::flows::check(account, &insp.expect, &sim)?;
    for pair in insp.app_data["min_gains"].as_array().into_iter().flatten() {
        let (Some(t), Some(min)) = (pair[0].as_str(), pair[1].as_str()) else { continue };
        let (Ok(token), Ok(min)) = (Address::from_str(t), U256::from_str(min)) else { continue };
        let got = sim.delta(account, Asset::Erc20 { token });
        if !got.is_positive() || got.unsigned_abs() < min {
            return Err(reject(codes::UNEXPECTED_FLOW, format!("you'd receive {got} of {token}, less than the {min} the swap promises")));
        }
    }
    Ok(())
}

fn reserve(m: &Market, asset: Address) -> Result<&Reserve, Rejection> {
    m.reserve(asset)
        .ok_or_else(|| reject("aave_unknown_reserve", format!("{asset} isn't a reserve of {}", m.name)))
}

/// A flash loan's amount plus its premium (0.05% on Aave v3; capped with slack at 0.1%).
fn with_premium(amount: U256) -> U256 {
    amount.saturating_add(amount / U256::from(1000)).saturating_add(U256::from(1))
}

/// A call to `m.pool`.
pub fn inspect_pool(plan: &mut Plan, m: &Market, call: &Call) -> Verdict {
    filters::no_value(call)?;
    let sel = call.selector().unwrap_or_default();
    let d = &call.data;
    let bad = |e: alloy::sol_types::Error| reject(codes::MALFORMED, format!("Pool call: {e}"));
    match sel {
        s if s == IPool::supplyCall::SELECTOR || s == IPool::depositCall::SELECTOR => {
            let (asset, amount, on_behalf, referral) = if s == IPool::supplyCall::SELECTOR {
                let c = IPool::supplyCall::abi_decode(d).map_err(bad)?;
                (c.asset, c.amount, c.onBehalfOf, c.referralCode)
            } else {
                let c = IPool::depositCall::abi_decode(d).map_err(bad)?;
                (c.asset, c.amount, c.onBehalfOf, c.referralCode)
            };
            supply(plan, m, asset, amount, on_behalf, referral)
        }
        s if s == IPool::supplyWithPermitCall::SELECTOR => {
            let c = IPool::supplyWithPermitCall::abi_decode(d).map_err(bad)?;
            supply(plan, m, c.asset, c.amount, c.onBehalfOf, c.referralCode)
        }
        s if s == IPool::withdrawCall::SELECTOR => {
            let c = IPool::withdrawCall::abi_decode(d).map_err(bad)?;
            let r = reserve(m, c.asset)?;
            plan.me(c.to, "withdraw recipient")?;
            plan.spend(r.a_token, c.amount);
            plan.note(format!("{}: withdraw {} {}", m.name, c.amount, r.symbol));
            Ok(())
        }
        s if s == IPool::borrowCall::SELECTOR => {
            let c = IPool::borrowCall::abi_decode(d).map_err(bad)?;
            let r = reserve(m, c.asset)?;
            plan.me(c.onBehalfOf, "borrower")?;
            plan.referral(c.referralCode)?;
            rate_mode(c.interestRateMode)?;
            plan.note(format!("{}: borrow {} {}", m.name, c.amount, r.symbol));
            Ok(())
        }
        s if s == IPool::repayCall::SELECTOR || s == IPool::repayWithPermitCall::SELECTOR => {
            let (asset, amount, mode, on_behalf) = if s == IPool::repayCall::SELECTOR {
                let c = IPool::repayCall::abi_decode(d).map_err(bad)?;
                (c.asset, c.amount, c.interestRateMode, c.onBehalfOf)
            } else {
                let c = IPool::repayWithPermitCall::abi_decode(d).map_err(bad)?;
                (c.asset, c.amount, c.interestRateMode, c.onBehalfOf)
            };
            let r = *reserve(m, asset)?;
            // Repaying someone else's debt gives your tokens away: the interface never does it.
            plan.me(on_behalf, "repaid account")?;
            rate_mode(mode)?;
            plan.spend(r.underlying, amount);
            repaid(plan, &r);
            plan.note(format!("{}: repay {} {}", m.name, amount, r.symbol));
            Ok(())
        }
        s if s == IPool::repayWithATokensCall::SELECTOR => {
            let c = IPool::repayWithATokensCall::abi_decode(d).map_err(bad)?;
            let r = *reserve(m, c.asset)?;
            rate_mode(c.interestRateMode)?;
            plan.spend(r.a_token, c.amount);
            repaid(plan, &r);
            plan.note(format!("{}: repay {} {} with aTokens", m.name, c.amount, r.symbol));
            Ok(())
        }
        s if s == IPool::setUserUseReserveAsCollateralCall::SELECTOR => {
            let c = IPool::setUserUseReserveAsCollateralCall::abi_decode(d).map_err(bad)?;
            let r = reserve(m, c.asset)?;
            plan.note(format!("{}: use {} as collateral: {}", m.name, r.symbol, c.useAsCollateral));
            Ok(())
        }
        s if s == IPool::setUserEModeCall::SELECTOR => {
            let c = IPool::setUserEModeCall::abi_decode(d).map_err(bad)?;
            plan.note(format!("{}: E-mode category {}", m.name, c.categoryId));
            Ok(())
        }
        s if s == IPool::approvePositionManagerCall::SELECTOR => {
            let c = IPool::approvePositionManagerCall::abi_decode(d).map_err(bad)?;
            // A position manager can borrow against your collateral and withdraw it: the
            // interface only ever revokes one.
            if c.approve {
                return Err(reject(codes::APPROVAL, format!("approving {} as a position manager", c.positionManager)));
            }
            plan.note(format!("{}: revoke position manager {}", m.name, c.positionManager));
            Ok(())
        }
        s if s == IPool::flashLoanSimpleCall::SELECTOR => {
            let c = IPool::flashLoanSimpleCall::abi_decode(d).map_err(bad)?;
            plan.referral(c.referralCode)?;
            flash_swap(plan, m, c.receiverAddress, c.asset, c.amount, &c.params)
        }
        _ => filters::selector(call, &[]),
    }
}

fn rate_mode(mode: U256) -> Verdict {
    if mode == U256::from(VARIABLE) {
        Ok(())
    } else {
        Err(reject(codes::UNEXPECTED_FLOW, format!("interest rate mode {mode} (only variable, 2, exists)")))
    }
}

fn supply(plan: &mut Plan, m: &Market, asset: Address, amount: U256, on_behalf: Address, referral: u16) -> Verdict {
    let r = *reserve(m, asset)?;
    plan.me(on_behalf, "supply beneficiary")?;
    plan.referral(referral)?;
    plan.spend(r.underlying, amount);
    plan.counterparty(r.a_token);
    plan.note(format!("{}: supply {} {}", m.name, amount, r.symbol));
    Ok(())
}

/// A repayment: the underlying goes to the aToken, and the user's debt tokens are burnt (any
/// amount: losing debt is a gain).
fn repaid(plan: &mut Plan, r: &Reserve) {
    plan.counterparty(r.a_token);
    plan.spend(r.v_token, U256::MAX);
}

/// A call to `m.gateway`.
pub fn inspect_gateway(plan: &mut Plan, m: &Market, call: &Call) -> Verdict {
    let gw = call.to;
    let weth = *reserve(m, plan.wrapped_native)?;
    let sel = call.selector().unwrap_or_default();
    let d = &call.data;
    let bad = |e: alloy::sol_types::Error| reject(codes::MALFORMED, format!("gateway call: {e}"));
    let pool_arg = |p: Address| filters::recipient(m.pool, p, &[], "gateway pool argument");
    plan.transit(gw);
    match sel {
        s if s == IWrappedTokenGateway::depositETHCall::SELECTOR => {
            let c = IWrappedTokenGateway::depositETHCall::abi_decode(d).map_err(bad)?;
            pool_arg(c.pool)?;
            plan.me(c.onBehalfOf, "supply beneficiary")?;
            plan.referral(c.referralCode)?;
            plan.spend_native(call.value);
            plan.counterparty(plan.wrapped_native);
            plan.counterparty(weth.a_token);
            plan.note(format!("{}: supply {} wei of ETH", m.name, call.value));
            Ok(())
        }
        s if s == IWrappedTokenGateway::withdrawETHCall::SELECTOR || s == IWrappedTokenGateway::withdrawETHWithPermitCall::SELECTOR => {
            filters::no_value(call)?;
            let (pool, amount, to) = if s == IWrappedTokenGateway::withdrawETHCall::SELECTOR {
                let c = IWrappedTokenGateway::withdrawETHCall::abi_decode(d).map_err(bad)?;
                (c.pool, c.amount, c.to)
            } else {
                let c = IWrappedTokenGateway::withdrawETHWithPermitCall::abi_decode(d).map_err(bad)?;
                (c.pool, c.amount, c.to)
            };
            pool_arg(pool)?;
            plan.me(to, "withdraw recipient")?;
            plan.spend(weth.a_token, amount);
            plan.note(format!("{}: withdraw {amount} ETH", m.name));
            Ok(())
        }
        s if s == IWrappedTokenGateway::repayETHCall::SELECTOR => {
            let c = IWrappedTokenGateway::repayETHCall::abi_decode(d).map_err(bad)?;
            pool_arg(c.pool)?;
            plan.me(c.onBehalfOf, "repaid account")?;
            plan.spend_native(call.value);
            plan.counterparty(plan.wrapped_native);
            repaid(plan, &weth);
            plan.note(format!("{}: repay {} ETH", m.name, c.amount));
            Ok(())
        }
        s if s == IWrappedTokenGateway::borrowETHCall::SELECTOR => {
            filters::no_value(call)?;
            let c = IWrappedTokenGateway::borrowETHCall::abi_decode(d).map_err(bad)?;
            pool_arg(c.pool)?;
            plan.referral(c.referralCode)?;
            plan.note(format!("{}: borrow {} ETH", m.name, c.amount));
            Ok(())
        }
        _ => filters::selector(call, &[]),
    }
}

/// A call to one of `m`'s ParaSwap adapters.
pub fn inspect_adapter(plan: &mut Plan, m: &Market, call: &Call) -> Verdict {
    filters::no_value(call)?;
    let adapter = call.to;
    let sel = call.selector().unwrap_or_default();
    let d = &call.data;
    let bad = |e: alloy::sol_types::Error| reject(codes::MALFORMED, format!("adapter call: {e}"));
    plan.transit(adapter);
    if Some(adapter) == m.swap_collateral_adapter && sel == IParaSwapLiquiditySwapAdapter::swapAndDepositCall::SELECTOR {
        let c = IParaSwapLiquiditySwapAdapter::swapAndDepositCall::abi_decode(d).map_err(bad)?;
        let (from, to) = (*reserve(m, c.assetToSwapFrom)?, *reserve(m, c.assetToSwapTo)?);
        let amount = if c.swapAllBalanceOffset.is_zero() { c.amountToSwap } else { U256::MAX };
        plan.spend(from.a_token, amount);
        plan.counterparty(to.a_token);
        plan.sold.insert(from.underlying);
        plan.min_gains.push((to.a_token, c.minAmountToReceive));
        plan.note(format!("{}: swap collateral {} -> {}", m.name, from.symbol, to.symbol));
        return Ok(());
    }
    if Some(adapter) == m.withdraw_swap_adapter && sel == IParaSwapWithdrawSwapAdapter::withdrawAndSwapCall::SELECTOR {
        let c = IParaSwapWithdrawSwapAdapter::withdrawAndSwapCall::abi_decode(d).map_err(bad)?;
        let from = *reserve(m, c.assetToSwapFrom)?;
        let amount = if c.swapAllBalanceOffset.is_zero() { c.amountToSwap } else { U256::MAX };
        plan.spend(from.a_token, amount);
        plan.sold.insert(from.underlying);
        plan.min_gains.push((c.assetToSwapTo, c.minAmountToReceive));
        plan.note(format!("{}: withdraw {} and swap to {}", m.name, from.symbol, c.assetToSwapTo));
        return Ok(());
    }
    if Some(adapter) == m.repay_with_collateral_adapter && sel == IParaSwapRepayAdapter::swapAndRepayCall::SELECTOR {
        let c = IParaSwapRepayAdapter::swapAndRepayCall::abi_decode(d).map_err(bad)?;
        let (coll, debt) = (*reserve(m, c.collateralAsset)?, *reserve(m, c.debtAsset)?);
        rate_mode(c.debtRateMode)?;
        plan.spend(coll.a_token, c.collateralAmount);
        plan.sold.insert(coll.underlying);
        repaid(plan, &debt);
        plan.note(format!("{}: repay {} with {} collateral", m.name, debt.symbol, coll.symbol));
        return Ok(());
    }
    if Some(adapter) == m.debt_swap_adapter && sel == IParaSwapDebtSwapAdapter::swapDebtCall::SELECTOR {
        let c = IParaSwapDebtSwapAdapter::swapDebtCall::abi_decode(d).map_err(bad)?;
        let p = &c.debtSwapParams;
        let (old, new) = (*reserve(m, p.debtAsset)?, *reserve(m, p.newDebtAsset)?);
        rate_mode(p.debtRateMode)?;
        let dp = &c.creditDelegationPermit;
        if dp.debtToken != Address::ZERO && dp.debtToken != new.v_token {
            return Err(reject(codes::APPROVAL, format!("credit delegation permit for {}, not the new debt's token", dp.debtToken)));
        }
        repaid(plan, &old);
        plan.counterparty(new.a_token);
        plan.sold.insert(new.underlying);
        if p.extraCollateralAsset != Address::ZERO {
            let extra = *reserve(m, p.extraCollateralAsset)?;
            plan.spend(extra.a_token, with_premium(p.extraCollateralAmount));
            plan.counterparty(extra.a_token);
            let ap = &c.collateralATokenPermit;
            if ap.aToken != Address::ZERO && ap.aToken != extra.a_token {
                return Err(reject(codes::APPROVAL, format!("aToken permit for {}, not the extra collateral's", ap.aToken)));
            }
        } else if c.collateralATokenPermit.aToken != Address::ZERO {
            return Err(reject(codes::APPROVAL, "an aToken permit without extra collateral"));
        }
        plan.note(format!("{}: swap debt {} -> {} (at most {})", m.name, old.symbol, new.symbol, p.maxNewDebtAmount));
        return Ok(());
    }
    filters::selector(call, &[])
}

/// `Pool.flashLoanSimple` into a ParaSwap adapter: a collateral swap or a repay with
/// collateral. The adapter acts for the flash loan's initiator, the user.
fn flash_swap(plan: &mut Plan, m: &Market, receiver: Address, asset: Address, amount: U256, params: &[u8]) -> Verdict {
    use alloy::sol_types::SolValue;
    let from = *reserve(m, asset)?;
    let bad = |e: alloy::sol_types::Error| reject(codes::MALFORMED, format!("flash loan params: {e}"));
    plan.transit(receiver);
    plan.counterparty(from.a_token);
    plan.sold.insert(from.underlying);
    if Some(receiver) == m.swap_collateral_adapter {
        let (to, min, offset, _, _, _) = LiquiditySwapParams::abi_decode_params(params).map_err(bad)?;
        let to = *reserve(m, to)?;
        plan.spend(from.a_token, if offset.is_zero() { with_premium(amount) } else { U256::MAX });
        plan.counterparty(to.a_token);
        plan.min_gains.push((to.a_token, min));
        plan.note(format!("{}: swap collateral {} -> {} (flash loan)", m.name, from.symbol, to.symbol));
        return Ok(());
    }
    if Some(receiver) == m.repay_with_collateral_adapter {
        let (debt, _, _, mode, _, _) = RepayParams::abi_decode_params(params).map_err(bad)?;
        let debt = *reserve(m, debt)?;
        rate_mode(mode)?;
        plan.spend(from.a_token, with_premium(amount));
        repaid(plan, &debt);
        plan.note(format!("{}: repay {} with {} collateral (flash loan)", m.name, debt.symbol, from.symbol));
        return Ok(());
    }
    Err(reject(codes::CONTRACT, format!("a flash loan to {receiver}, which isn't one of the market's swap adapters")))
}

/// `approveDelegation` on one of `m`'s variable debt tokens: only to the gateway and the debt
/// swap adapter (both borrow for the caller only). Returns `false` if `call` isn't one.
pub fn inspect_delegation(plan: &mut Plan, m: &Market, call: &Call) -> Result<bool, Rejection> {
    if call.selector() != Some(ICreditDelegationToken::approveDelegationCall::SELECTOR) {
        return Ok(false);
    }
    let Some(r) = m.reserve_by_v_token(call.to) else { return Ok(false) };
    filters::no_value(call)?;
    let c = ICreditDelegationToken::approveDelegationCall::abi_decode(&call.data)
        .map_err(|e| reject(codes::MALFORMED, format!("approveDelegation: {e}")))?;
    if !c.amount.is_zero() && !m.delegatees().any(|d| d == c.delegatee) {
        return Err(reject(codes::APPROVAL, format!("credit delegation to {}, which isn't one of the market's contracts", c.delegatee)));
    }
    plan.note(format!("{}: delegate {} {} credit to {}", m.name, c.amount, r.symbol, c.delegatee));
    Ok(true)
}

/// Every token whose EIP-712 permit or delegation a market's frontend may ask for: underlying
/// tokens (supply / repay with permit), aTokens (to the gateway and adapters) and debt tokens
/// (credit delegation).
pub fn permit_tokens(m: &Market) -> impl Iterator<Item = Address> + '_ {
    m.reserves.iter().flat_map(|r| [r.underlying, r.a_token, r.v_token])
}

/// EIP-712 `DelegationWithSig(delegatee, value, nonce, deadline)` on a debt token.
pub fn check_delegation_with_sig(m: &Market, td: &crate::request::TypedDataRequest, now: u64, max_deadline: u64) -> Result<bool, Rejection> {
    use crate::filters::typed_data::{field_address, field_u256};
    if td.primary_type() != "DelegationWithSig" {
        return Ok(false);
    }
    let Some(vc) = td.verifying_contract() else { return Ok(false) };
    if m.reserve_by_v_token(vc).is_none() {
        return Ok(false);
    }
    let msg = td.message();
    let delegatee = field_address(msg, "delegatee")?;
    if !field_u256(msg, "value")?.is_zero() && !m.delegatees().any(|d| d == delegatee) {
        return Err(reject(codes::APPROVAL, format!("credit delegation to {delegatee}, which isn't one of the market's contracts")));
    }
    filters::deadline(now, field_u256(msg, "deadline")?, max_deadline, "delegation deadline")?;
    Ok(true)
}
