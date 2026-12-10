//! Aave (app.aave.com): Aave v3 markets, the Safety Module, Umbrella and savings GHO.
//!
//! What the interface asks a wallet for, and how each is checked:
//!
//! | Request | Decoder | Rules |
//! |---|---|---|
//! | Pool `supply` / `deposit` / `supplyWithPermit`, `withdraw`, `borrow`, `repay` / `repayWithPermit` / `repayWithATokens`, `setUserUseReserveAsCollateral`, `setUserEMode` | [`pool`] | the market's Pool; every reserve is one of the market's; `onBehalfOf` / `to` are you; variable rate only; referral code 0; position managers can only be revoked |
//! | WETH gateway `depositETH`, `withdrawETH` / `withdrawETHWithPermit`, `repayETH`, `borrowETH` | [`pool`] | the market's gateway; recipients and beneficiaries are you |
//! | ParaSwap adapters: `swapAndDeposit`, `withdrawAndSwap`, `swapAndRepay`, `swapDebt`, and `Pool.flashLoanSimple` into the collateral swap or repay adapter | [`pool`] | the market's adapters; reserves known; caps from the amounts; the swap output is at least the promised minimum |
//! | Debt token `approveDelegation` | [`pool`] | only to the gateway or the debt swap adapter |
//! | ERC-20 `approve` | shared [`crate::filters::tokens`] | spender is a Pool, gateway, adapter, staking contract or the Umbrella helper |
//! | Safety Module (`stkAAVE`, `stkGHO`) `stake`, `stakeWithPermit`, `redeem`, `cooldown`, `claimRewards`, `claimRewardsAndStake`, `claimRewardsAndRedeem` | here | recipients are you |
//! | Umbrella stake tokens, savings GHO (ERC-4626) `deposit`, `depositWithPermit`, `withdraw`, `redeem`, `cooldown`; Umbrella batch helper `deposit`, `redeem`, `permit`, `cooldownPermit`, `claimRewardsPermit`, `multicall` | here | receivers and owners are you; the edge token is the stake token's own asset, underlying or aToken |
//! | Rewards `claimAllRewards`, `claimRewards`, `…ToSelf` (incentives); `claimAllRewards`, `claimSelectedRewards` (Umbrella) | here | rewards go to you |
//! | Governance `delegate` / `delegateByType` on AAVE, aAAVE, stkAAVE | here | voting power only, any delegate |
//! | EIP-712 `Permit` (ERC-2612, DAI) | shared [`crate::filters::typed_data`] | token is a reserve, aToken, debt token or staking token; owner is you; spender is an Aave contract; deadline ≤ 1 day |
//! | EIP-712 `DelegationWithSig` | [`pool`] | debt token of a market; delegatee is the gateway or debt swap adapter |
//! | EIP-712 Umbrella `CooldownWithPermit`, `ClaimAllRewards`, `ClaimSelectedRewards` | here | user and receiver are you; caller is the Umbrella batch helper |
//!
//! Every transaction is simulated. `AAVE_REFERRAL_CODES` (default `0`) lists the referral codes
//! accepted in `supply` / `borrow`.

pub mod addresses;
pub mod pool;

use {
    crate::{
        filters::{
            self,
            tokens::{self, Wrap},
            typed_data,
        },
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
    pool::Plan,
    std::{collections::BTreeSet, sync::Arc},
};

sol! {
    /// Safety Module `StakedTokenV3` (stkAAVE, stkGHO).
    interface IStakedToken {
        function stake(address to, uint256 amount) external;
        function stakeWithPermit(uint256 amount, uint256 deadline, uint8 v, bytes32 r, bytes32 s) external;
        function redeem(address to, uint256 amount) external;
        function cooldown() external;
        function claimRewards(address to, uint256 amount) external;
        function claimRewardsAndStake(address to, uint256 amount) external;
        function claimRewardsAndRedeem(address to, uint256 claimAmount, uint256 redeemAmount) external;
    }

    /// Governance power delegation (AAVE, aAAVE, stkAAVE).
    interface IGovernancePowerDelegation {
        function delegate(address delegatee) external;
        function delegateByType(address delegatee, uint8 delegationType) external;
    }

    struct SignatureParams { uint8 v; bytes32 r; bytes32 s; }

    /// ERC-4626 vaults with Aave's permit variant: Umbrella stake tokens and savings GHO.
    interface IStakeVault {
        function deposit(uint256 assets, address receiver) external returns (uint256);
        function depositWithPermit(uint256 assets, address receiver, uint256 deadline, SignatureParams sig) external returns (uint256);
        function withdraw(uint256 assets, address receiver, address owner) external returns (uint256);
        function redeem(uint256 shares, address receiver, address owner) external returns (uint256);
        function cooldown() external;
    }

    struct IOData { address stakeToken; address edgeToken; uint256 value; }
    struct Permit { address token; uint256 value; uint256 deadline; uint8 v; bytes32 r; bytes32 s; }
    struct CooldownPermit { address stakeToken; uint256 deadline; uint8 v; bytes32 r; bytes32 s; }
    struct ClaimPermit { address stakeToken; address[] rewards; uint256 deadline; uint8 v; bytes32 r; bytes32 s; bool restake; }

    /// `UmbrellaBatchHelper` (UmbrellaEthereum.sol `UMBRELLA_BATCH_HELPER`, verified on Sourcify).
    interface IUmbrellaBatchHelper {
        function deposit(IOData io) external;
        function redeem(IOData io) external;
        function permit(Permit p) external;
        function cooldownPermit(CooldownPermit p) external;
        function claimRewardsPermit(ClaimPermit p) external;
        function multicall(bytes[] data) external;
    }

    /// Aave v3 `RewardsController` (incentives).
    interface IRewardsController {
        function claimAllRewards(address[] assets, address to) external;
        function claimRewards(address[] assets, uint256 amount, address to, address reward) external;
        function claimAllRewardsToSelf(address[] assets) external;
        function claimRewardsToSelf(address[] assets, uint256 amount, address reward) external;
    }

    /// Umbrella `RewardsController`.
    interface IUmbrellaRewards {
        function claimAllRewards(address asset, address receiver) external;
        function claimSelectedRewards(address asset, address[] rewards, address receiver) external;
        function claimSelectedRewards(address[] assets, address[][] rewards, address receiver) external;
    }
}

/// Longest an ERC-2612 permit, delegation or Umbrella signature may stay valid. The interface
/// signs them for one hour.
pub const MAX_PERMIT_DEADLINE: u64 = 24 * 3600;

pub struct Aave {
    pub referral_codes: &'static [u16],
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let codes: Vec<u16> = std::env::var("AAVE_REFERRAL_CODES")
        .unwrap_or_else(|_| "0".into())
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().map_err(|e| anyhow::anyhow!("AAVE_REFERRAL_CODES: {s}: {e}")))
        .collect::<anyhow::Result<_>>()?;
    Ok(Arc::new(Aave { referral_codes: Vec::leak(codes) }))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

fn bad(e: alloy::sol_types::Error) -> Rejection {
    reject(codes::MALFORMED, e.to_string())
}

impl Aave {
    fn inspect_call(&self, d: &Deployment, plan: &mut Plan, call: &Call) -> Verdict {
        if let Some(m) = d.market_of_pool(call.to) {
            return pool::inspect_pool(plan, m, call);
        }
        if let Some(m) = d.market_of_gateway(call.to) {
            return pool::inspect_gateway(plan, m, call);
        }
        if let Some(m) = d.market_of_adapter(call.to) {
            return pool::inspect_adapter(plan, m, call);
        }
        for m in d.markets {
            if pool::inspect_delegation(plan, m, call)? {
                return Ok(());
            }
        }
        if d.is_incentives(call.to) {
            return inspect_incentives(plan, call);
        }
        if let Some(s) = &d.staking
            && inspect_staking(d, s, plan, call)?
        {
            return Ok(());
        }
        if is_governance_token(d, call.to) && inspect_governance_delegation(plan, call)? {
            return Ok(());
        }
        if let Some(w) = tokens::decode_wrap(call, d.wrapped_native) {
            match w {
                Wrap::Deposit(v) => plan.spend_native(v),
                Wrap::Withdraw(v) => plan.spend(d.wrapped_native, v),
            }
            plan.counterparty(d.wrapped_native);
            return Ok(());
        }
        match tokens::check_approval(call, &spenders(d))? {
            Some(a) => {
                plan.note(format!("approve {} on {}", a.spender(), call.to));
                Ok(())
            }
            None => Err(reject(codes::CONTRACT, format!("{} isn't an Aave contract, and the call isn't an approval", call.to))),
        }
    }

    fn inspect_typed_data(&self, d: &Deployment, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
        let mut insp = Inspection::default();
        for m in d.markets {
            if pool::check_delegation_with_sig(m, td, req.now, MAX_PERMIT_DEADLINE)? {
                typed_data::check_domain(td, req.chain_id, &[td.verifying_contract().unwrap_or_default()])?;
                insp.note("credit delegation signature");
                return Ok(insp);
            }
        }
        if let Some(s) = &d.staking
            && check_umbrella_signature(s, req, td)?
        {
            insp.note(format!("Umbrella {}", td.primary_type()));
            return Ok(insp);
        }
        if let Some(p) = typed_data::erc20_permit(td)? {
            let tokens = permit_tokens(d);
            typed_data::check_domain(td, req.chain_id, &tokens)?;
            let sp: Vec<Address> = spenders(d).into_iter().collect();
            typed_data::check_erc20_permit(&p, req.account, req.now, &sp, MAX_PERMIT_DEADLINE)?;
            insp.note(format!("permit {} of {} to {}", p.value, p.token, p.spender));
            return Ok(insp);
        }
        Err(reject(codes::TYPED_DATA, format!("Aave never asks to sign {} for {:?}", td.primary_type(), td.verifying_contract())))
    }
}

/// Who a user may approve: every market's Pool, gateway and adapters, the staking contracts
/// (they pull what you stake) and the Umbrella batch helper.
fn spenders(d: &Deployment) -> BTreeSet<Address> {
    let mut s: BTreeSet<Address> = d.markets.iter().flat_map(|m| m.spenders()).collect();
    if let Some(st) = &d.staking {
        s.extend(st.safety_module.iter().map(|(t, _)| *t));
        s.extend(st.umbrella_stake_tokens.iter().map(|(t, _)| *t));
        s.insert(st.umbrella_batch_helper);
        s.insert(st.sgho.0);
    }
    s
}

/// Tokens whose ERC-2612 permits the interface asks for.
fn permit_tokens(d: &Deployment) -> Vec<Address> {
    let mut v: Vec<Address> = d.markets.iter().flat_map(pool::permit_tokens).collect();
    if let Some(st) = &d.staking {
        v.extend(st.safety_module.iter().flat_map(|(t, a)| [*t, *a]));
        v.extend(st.umbrella_stake_tokens.iter().flat_map(|(t, a)| [*t, *a]));
        v.extend([st.sgho.0, st.sgho.1]);
        v.extend(d.markets.iter().flat_map(|m| m.reserves.iter().filter_map(|r| r.stata)));
    }
    v
}

/// AAVE, its aToken and stkAAVE carry governance power.
fn is_governance_token(d: &Deployment, a: Address) -> bool {
    let Some(st) = &d.staking else { return false };
    let Some((stk_aave, aave)) = st.safety_module.first() else { return false };
    a == *stk_aave || a == *aave || d.markets.iter().any(|m| m.reserve(*aave).is_some_and(|r| r.a_token == a))
}

fn inspect_governance_delegation(plan: &mut Plan, call: &Call) -> Result<bool, Rejection> {
    let sel = call.selector().unwrap_or_default();
    let delegatee = if sel == IGovernancePowerDelegation::delegateCall::SELECTOR {
        IGovernancePowerDelegation::delegateCall::abi_decode(&call.data).map_err(bad)?.delegatee
    } else if sel == IGovernancePowerDelegation::delegateByTypeCall::SELECTOR {
        IGovernancePowerDelegation::delegateByTypeCall::abi_decode(&call.data).map_err(bad)?.delegatee
    } else {
        return Ok(false);
    };
    filters::no_value(call)?;
    // Voting power moves; tokens don't. The interface lets you delegate to anyone.
    plan.note(format!("delegate voting power of {} to {delegatee}", call.to));
    Ok(true)
}

fn inspect_incentives(plan: &mut Plan, call: &Call) -> Verdict {
    filters::no_value(call)?;
    let sel = call.selector().unwrap_or_default();
    let to = if sel == IRewardsController::claimAllRewardsCall::SELECTOR {
        IRewardsController::claimAllRewardsCall::abi_decode(&call.data).map_err(bad)?.to
    } else if sel == IRewardsController::claimRewardsCall::SELECTOR {
        IRewardsController::claimRewardsCall::abi_decode(&call.data).map_err(bad)?.to
    } else if sel == IRewardsController::claimAllRewardsToSelfCall::SELECTOR || sel == IRewardsController::claimRewardsToSelfCall::SELECTOR {
        plan.account
    } else {
        return filters::selector(call, &[]);
    };
    filters::recipient(plan.account, to, &[], "rewards recipient")?;
    plan.note("claim incentives");
    Ok(())
}

/// Safety Module, Umbrella, savings GHO and Umbrella rewards. `false` if `call.to` isn't one.
fn inspect_staking(d: &Deployment, s: &addresses::Staking, plan: &mut Plan, call: &Call) -> Result<bool, Rejection> {
    let me = plan.account;
    let sel = call.selector().unwrap_or_default();
    let data = &call.data;
    if let Some((stk, asset)) = s.safety_module.iter().find(|(t, _)| *t == call.to).copied() {
        filters::no_value(call)?;
        match sel {
            x if x == IStakedToken::stakeCall::SELECTOR => {
                let c = IStakedToken::stakeCall::abi_decode(data).map_err(bad)?;
                filters::recipient(me, c.to, &[], "stake beneficiary")?;
                plan.spend(asset, c.amount);
            }
            x if x == IStakedToken::stakeWithPermitCall::SELECTOR => {
                let c = IStakedToken::stakeWithPermitCall::abi_decode(data).map_err(bad)?;
                plan.spend(asset, c.amount);
            }
            x if x == IStakedToken::redeemCall::SELECTOR => {
                let c = IStakedToken::redeemCall::abi_decode(data).map_err(bad)?;
                filters::recipient(me, c.to, &[], "redeem recipient")?;
                plan.spend(stk, c.amount);
            }
            x if x == IStakedToken::cooldownCall::SELECTOR => {}
            x if x == IStakedToken::claimRewardsCall::SELECTOR => {
                let c = IStakedToken::claimRewardsCall::abi_decode(data).map_err(bad)?;
                filters::recipient(me, c.to, &[], "rewards recipient")?;
            }
            x if x == IStakedToken::claimRewardsAndStakeCall::SELECTOR => {
                let c = IStakedToken::claimRewardsAndStakeCall::abi_decode(data).map_err(bad)?;
                filters::recipient(me, c.to, &[], "stake beneficiary")?;
            }
            x if x == IStakedToken::claimRewardsAndRedeemCall::SELECTOR => {
                let c = IStakedToken::claimRewardsAndRedeemCall::abi_decode(data).map_err(bad)?;
                filters::recipient(me, c.to, &[], "redeem recipient")?;
                plan.spend(stk, c.redeemAmount);
            }
            x if x == IGovernancePowerDelegation::delegateCall::SELECTOR || x == IGovernancePowerDelegation::delegateByTypeCall::SELECTOR => {
                inspect_governance_delegation(plan, call)?;
            }
            _ => return filters::selector(call, &[]).map(|_| true),
        }
        plan.counterparty(stk);
        plan.note(format!("Safety Module {stk}"));
        return Ok(true);
    }
    let vaults = s.umbrella_stake_tokens.iter().copied().chain([s.sgho]);
    if let Some((vault, asset)) = vaults.clone().find(|(t, _)| *t == call.to) {
        filters::no_value(call)?;
        inspect_vault(plan, vault, asset, call)?;
        return Ok(true);
    }
    if call.to == s.umbrella_batch_helper {
        filters::no_value(call)?;
        if sel == IUmbrellaBatchHelper::multicallCall::SELECTOR {
            let c = IUmbrellaBatchHelper::multicallCall::abi_decode(data).map_err(bad)?;
            for inner in c.data {
                if inner.get(..4) == Some(&IUmbrellaBatchHelper::multicallCall::SELECTOR[..]) {
                    return Err(reject(codes::UNSUPPORTED, "nested Umbrella multicall"));
                }
                inspect_umbrella_helper(d, s, plan, &Call { to: call.to, data: inner, value: U256::ZERO })?;
            }
            return Ok(true);
        }
        inspect_umbrella_helper(d, s, plan, call)?;
        return Ok(true);
    }
    if call.to == s.umbrella_rewards_controller {
        filters::no_value(call)?;
        let receiver = if sel == IUmbrellaRewards::claimAllRewardsCall::SELECTOR {
            IUmbrellaRewards::claimAllRewardsCall::abi_decode(data).map_err(bad)?.receiver
        } else if sel == IUmbrellaRewards::claimSelectedRewards_0Call::SELECTOR {
            IUmbrellaRewards::claimSelectedRewards_0Call::abi_decode(data).map_err(bad)?.receiver
        } else if sel == IUmbrellaRewards::claimSelectedRewards_1Call::SELECTOR {
            IUmbrellaRewards::claimSelectedRewards_1Call::abi_decode(data).map_err(bad)?.receiver
        } else if sel == IRewardsController::claimAllRewardsCall::SELECTOR {
            // `claimAllRewards(address[] assets, address receiver)`: same layout as incentives.
            IRewardsController::claimAllRewardsCall::abi_decode(data).map_err(bad)?.to
        } else {
            return filters::selector(call, &[]).map(|_| true);
        };
        filters::recipient(me, receiver, &[], "rewards receiver")?;
        plan.note("claim Umbrella rewards");
        return Ok(true);
    }
    Ok(false)
}

/// ERC-4626 stake vaults (Umbrella stake tokens, savings GHO): receivers and owners are you.
fn inspect_vault(plan: &mut Plan, vault: Address, asset: Address, call: &Call) -> Verdict {
    let me = plan.account;
    let sel = call.selector().unwrap_or_default();
    let data = &call.data;
    match sel {
        x if x == IStakeVault::depositCall::SELECTOR => {
            let c = IStakeVault::depositCall::abi_decode(data).map_err(bad)?;
            filters::recipient(me, c.receiver, &[], "deposit receiver")?;
            plan.spend(asset, c.assets);
        }
        x if x == IStakeVault::depositWithPermitCall::SELECTOR => {
            let c = IStakeVault::depositWithPermitCall::abi_decode(data).map_err(bad)?;
            filters::recipient(me, c.receiver, &[], "deposit receiver")?;
            plan.spend(asset, c.assets);
        }
        x if x == IStakeVault::withdrawCall::SELECTOR => {
            let c = IStakeVault::withdrawCall::abi_decode(data).map_err(bad)?;
            filters::recipient(me, c.receiver, &[], "withdraw receiver")?;
            filters::recipient(me, c.owner, &[], "withdraw owner")?;
            // Shares burnt for `assets` are only known at execution; you receive the assets.
            plan.spend(vault, U256::MAX);
        }
        x if x == IStakeVault::redeemCall::SELECTOR => {
            let c = IStakeVault::redeemCall::abi_decode(data).map_err(bad)?;
            filters::recipient(me, c.receiver, &[], "redeem receiver")?;
            filters::recipient(me, c.owner, &[], "redeem owner")?;
            plan.spend(vault, c.shares);
        }
        x if x == IStakeVault::cooldownCall::SELECTOR => {}
        _ => return filters::selector(call, &[]),
    }
    plan.counterparty(vault);
    plan.note(format!("stake vault {vault}"));
    Ok(())
}

fn inspect_umbrella_helper(d: &Deployment, s: &addresses::Staking, plan: &mut Plan, call: &Call) -> Verdict {
    let sel = call.selector().unwrap_or_default();
    let data = &call.data;
    let stake_token = |t: Address| {
        s.umbrella_stake_tokens
            .iter()
            .find(|(x, _)| *x == t)
            .copied()
            .ok_or_else(|| reject(codes::CONTRACT, format!("{t} isn't an Umbrella stake token")))
    };
    plan.transit(call.to);
    match sel {
        x if x == IUmbrellaBatchHelper::depositCall::SELECTOR || x == IUmbrellaBatchHelper::redeemCall::SELECTOR => {
            let deposit = x == IUmbrellaBatchHelper::depositCall::SELECTOR;
            let io = if deposit {
                IUmbrellaBatchHelper::depositCall::abi_decode(data).map_err(bad)?.io
            } else {
                IUmbrellaBatchHelper::redeemCall::abi_decode(data).map_err(bad)?.io
            };
            let (stk, asset) = stake_token(io.stakeToken)?;
            // The edge token: the stake token's asset (a stata token or GHO), or the stata
            // token's underlying or aToken.
            let reserve = d.markets.iter().flat_map(|m| m.reserves).find(|r| r.stata == Some(asset));
            let edges: Vec<Address> = [asset].into_iter().chain(reserve.into_iter().flat_map(|r| [r.underlying, r.a_token])).collect();
            if !edges.contains(&io.edgeToken) {
                return Err(reject(codes::UNEXPECTED_FLOW, format!("{} isn't a token Umbrella stakes into {stk}", io.edgeToken)));
            }
            if deposit {
                plan.spend(io.edgeToken, io.value);
            } else {
                plan.spend(stk, io.value);
            }
            plan.counterparty(stk);
            plan.counterparty(asset);
            if let Some(r) = reserve {
                plan.counterparty(r.a_token);
            }
            plan.note(format!("Umbrella {} {} via {}", if deposit { "deposit" } else { "redeem" }, io.value, io.edgeToken));
            Ok(())
        }
        x if x == IUmbrellaBatchHelper::permitCall::SELECTOR => {
            // The helper calls `token.permit(msg.sender, helper, …)`: only your own allowance,
            // to the helper.
            IUmbrellaBatchHelper::permitCall::abi_decode(data).map_err(bad)?;
            Ok(())
        }
        x if x == IUmbrellaBatchHelper::cooldownPermitCall::SELECTOR => {
            let c = IUmbrellaBatchHelper::cooldownPermitCall::abi_decode(data).map_err(bad)?;
            stake_token(c.p.stakeToken)?;
            Ok(())
        }
        x if x == IUmbrellaBatchHelper::claimRewardsPermitCall::SELECTOR => {
            let c = IUmbrellaBatchHelper::claimRewardsPermitCall::abi_decode(data).map_err(bad)?;
            let (stk, _) = stake_token(c.p.stakeToken)?;
            if c.p.restake {
                plan.counterparty(stk);
            }
            plan.note("claim Umbrella rewards");
            Ok(())
        }
        _ => filters::selector(call, &[]),
    }
}

/// Umbrella's own EIP-712 messages: a cooldown or a rewards claim the batch helper submits for
/// you. `false` if `td` isn't one.
fn check_umbrella_signature(s: &addresses::Staking, req: &Request, td: &TypedDataRequest) -> Result<bool, Rejection> {
    let m = td.message();
    let allowed: Vec<Address> = match td.primary_type() {
        "CooldownWithPermit" => s.umbrella_stake_tokens.iter().map(|(t, _)| *t).collect(),
        "ClaimAllRewards" | "ClaimSelectedRewards" => {
            filters::recipient(req.account, typed_data::field_address(m, "receiver")?, &[], "rewards receiver")?;
            vec![s.umbrella_rewards_controller]
        }
        _ => return Ok(false),
    };
    typed_data::check_domain(td, req.chain_id, &allowed)?;
    filters::recipient(req.account, typed_data::field_address(m, "user")?, &[], "signing user")?;
    let caller = typed_data::field_address(m, "caller")?;
    if caller != s.umbrella_batch_helper {
        return Err(reject(codes::APPROVAL, format!("Umbrella signature for caller {caller}, not the batch helper")));
    }
    filters::deadline(req.now, typed_data::field_u256(m, "deadline")?, MAX_PERMIT_DEADLINE, "signature deadline")?;
    Ok(true)
}

impl AppPolicy for Aave {
    fn id(&self) -> &'static str {
        "aave"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no Aave deployment"))?;
        match &req.action {
            Action::Transactions { calls } => {
                let mut plan = Plan::new(req.account, req.now, d.wrapped_native, self.referral_codes);
                // Some tokens emit `Approval` when a Pool or gateway pulls them.
                plan.insp.expect.spenders.extend(spenders(&d));
                for call in calls {
                    self.inspect_call(&d, &mut plan, call)?;
                }
                Ok(plan.finish())
            }
            Action::TypedData(td) => self.inspect_typed_data(&d, req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        pool::evaluate(req.account, insp, sim)
    }
}

#[cfg(test)]
mod tests;
