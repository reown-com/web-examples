//! Morpho (app.morpho.org): Morpho Blue markets, MetaMorpho (V1) and V2 vaults, and the
//! Morpho Bundles contracts the interface sends its transactions to.
//!
//! | Request | Rules |
//! |---|---|
//! | `BlueBundlesV1` supply, supply collateral and borrow, repay and withdraw collateral, withdraw, migrate | a listed market; no referral fee; reallocations only from listed vaults into this market, penalties ≤ 1%; ETH only for a wrapped-native leg, equal to its amount |
//! | `VaultBundlesV1` deposit, withdraw, migrate | listed vaults; no referral fee; ETH only for a wrapped-native vault, equal to the deposit |
//! | `VaultExitBundlesV1` in-kind redemption (V1, V2), force withdraw (V2) | a listed vault; listed markets; no referral fee |
//! | `ZeroExLeverageBundlesV1` lever, delever, close | a listed market; the wrapped native is the chain's; DEX pools may gain only the sold token |
//! | Morpho Blue `supply`, `withdraw`, `borrow`, `repay`, `supplyCollateral`, `withdrawCollateral` | a listed market; `onBehalf` and `receiver` are you; no callback data |
//! | Morpho Blue `setAuthorization` | only a Bundles contract may be authorized; revoking always passes |
//! | Vault `deposit`, `mint`, `withdraw`, `redeem` (ERC-4626) | a listed vault; `receiver` and `owner` are you |
//! | ERC-20 `approve` | to Morpho Blue, a Bundles contract, a listed vault or Permit2 |
//! | EIP-712 `Authorization` (Morpho Blue) | authorizer is you; authorized is a Bundles contract; deadline ≤ 1 day |
//! | EIP-712 `Permit` (ERC-2612), Permit2 `PermitTransferFrom` | spender is a Bundles contract; deadline ≤ 1 day |
//!
//! Vault share mints to third parties (the curator's performance fee, a V2 vault's adapters
//! holding V1 shares) are set aside in the simulation check; everything else goes through the
//! shared flow checks.

pub mod addresses;

use {
    crate::{
        chains::PERMIT2,
        filters::{
            self,
            tokens::{self, Wrap},
            typed_data,
        },
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::{Asset, SimulationResult},
    },
    addresses::{Deployment, Vault},
    alloy::{
        primitives::{Address, B256, U256, keccak256},
        sol,
        sol_types::{SolCall, SolValue},
    },
    serde_json::json,
    std::{collections::BTreeSet, str::FromStr, sync::Arc},
};

sol! {
    /// Morpho Blue (https://github.com/morpho-org/morpho-blue/blob/main/src/interfaces/IMorpho.sol).
    #[derive(Debug, Default)]
    struct MarketParams {
        address loanToken;
        address collateralToken;
        address oracle;
        address irm;
        uint256 lltv;
    }

    #[derive(Debug, Default)]
    struct Signature {
        uint8 v;
        bytes32 r;
        bytes32 s;
    }

    /// Morpho Bundles (https://github.com/morpho-org/bundles, `src/libraries/TokenLib.sol`).
    #[derive(Debug, Default)]
    struct TokenPermit {
        uint8 kind;
        bytes data;
    }

    #[derive(Debug, Default)]
    struct Permit {
        uint256 value;
        uint256 nonce;
        uint256 deadline;
        uint8 v;
        bytes32 r;
        bytes32 s;
    }

    #[derive(Debug, Default)]
    struct SignedAuthorization {
        Signature signature;
        uint256 nonce;
        uint256 deadline;
    }

    #[derive(Debug, Default)]
    struct PublicAllocations {
        address vault;
        address adapter;
        MarketParams marketParams;
        bool fromIdle;
        address sourceAdapter;
        MarketParams sourceMarketParams;
        uint128 assets;
        uint64 penalty;
    }

    interface IMorpho {
        function supply(MarketParams marketParams, uint256 assets, uint256 shares, address onBehalf, bytes data) external returns (uint256, uint256);
        function withdraw(MarketParams marketParams, uint256 assets, uint256 shares, address onBehalf, address receiver) external returns (uint256, uint256);
        function borrow(MarketParams marketParams, uint256 assets, uint256 shares, address onBehalf, address receiver) external returns (uint256, uint256);
        function repay(MarketParams marketParams, uint256 assets, uint256 shares, address onBehalf, bytes data) external returns (uint256, uint256);
        function supplyCollateral(MarketParams marketParams, uint256 assets, address onBehalf, bytes data) external;
        function withdrawCollateral(MarketParams marketParams, uint256 assets, address onBehalf, address receiver) external;
        function setAuthorization(address authorized, bool newIsAuthorized) external;
    }

    /// `src/blue/interfaces/IBlueBundlesV1.sol`.
    interface IBlueBundlesV1 {
        function blueBundlesV1SupplyCollateralAndBorrow(MarketParams marketParams, uint256 collateralAssets, uint256 borrowAssets, uint256 maxLtv, TokenPermit collateralPermit, SignedAuthorization signedAuthorization, PublicAllocations[] reallocations, uint256 referralFeePct, address referralFeeRecipient, uint256 deadline) external payable;
        function blueBundlesV1RepayAndWithdrawCollateral(MarketParams marketParams, uint256 repayAssets, uint256 repayShares, uint256 maxRepayAssets, uint256 collateralAssets, uint256 maxLtv, TokenPermit loanTokenPermit, SignedAuthorization signedAuthorization, uint256 referralFeePct, address referralFeeRecipient, uint256 deadline) external payable;
        function blueBundlesV1Supply(MarketParams marketParams, uint256 assets, TokenPermit loanTokenPermit, uint256 referralFeePct, address referralFeeRecipient, uint256 deadline) external payable;
        function blueBundlesV1Withdraw(MarketParams marketParams, uint256 withdrawAssets, uint256 withdrawShares, SignedAuthorization signedAuthorization, PublicAllocations[] reallocations, uint256 referralFeePct, address referralFeeRecipient, uint256 deadline) external;
        function blueBundlesV1MigrateBorrowPosition(MarketParams sourceMarketParams, MarketParams destMarketParams, uint256 maxLtv, SignedAuthorization signedAuthorization, PublicAllocations[] reallocations, uint256 referralFeePct, address referralFeeRecipient, uint256 deadline) external;
    }

    /// `src/vault/interfaces/IVaultBundlesV1.sol`.
    interface IVaultBundlesV1 {
        function vaultBundlesV1Deposit(address vault, uint256 assets, uint256 maxSharePriceE27, TokenPermit assetPermit, uint256 referralFeePct, address referralFeeRecipient, uint256 deadline) external payable;
        function vaultBundlesV1Withdraw(address vault, uint256 assets, uint256 shares, Permit sharesPermit, uint256 referralFeePct, address referralFeeRecipient, uint256 deadline) external;
        function vaultBundlesV1Migrate(address sourceVault, address destVault, uint256 assetsWithdrawn, uint256 sharesRedeemed, uint256 destMaxSharePriceE27, Permit sharesPermit, uint256 referralFeePct, address referralFeeRecipient, uint256 deadline) external;
    }

    /// `src/vault/interfaces/IVaultExitBundlesV1.sol`.
    interface IVaultExitBundlesV1 {
        function vaultExitBundlesV1InKindRedemptionVaultV1(address vault, MarketParams[] marketParamsList, uint256 exitAssets, Permit sharesPermit, uint256 deadline) external;
        function vaultExitBundlesV1InKindRedemptionVaultV2(address vault, address adapter, MarketParams[] marketParamsList, uint256 exitAssets, Permit sharesPermit, uint256 deadline) external;
        function vaultExitBundlesV1ForceWithdrawVaultV2(address vault, address adapter, uint256 exitAssets, uint256 minSharePriceE27, Permit sharesPermit, uint256 referralFeePct, address referralFeeRecipient, uint256 deadline) external;
    }

    /// `src/leverage/interfaces/IZeroExLeverageBundlesV1.sol`.
    interface IZeroExLeverageBundlesV1 {
        function zeroExLeverageBundlesV1Lever(MarketParams marketParams, uint256 collateralAssets, uint256 loanAssets, uint256 minReceived, uint256 maxBorrowAssets, bytes swapData, uint256 maxLtv, PublicAllocations[] reallocations, uint256 penaltyAssets, uint256 deadline, address wrappedNative) external payable;
        function zeroExLeverageBundlesV1Delever(MarketParams marketParams, uint256 maxSpent, uint256 minReceived, bytes swapData, uint256 maxLtv, uint256 deadline) external;
        function zeroExLeverageBundlesV1Close(MarketParams marketParams, uint256 maxSpent, uint256 minReceived, bytes swapData, uint256 deadline) external;
    }

    /// ERC-4626, as MetaMorpho and Vault V2 implement it.
    interface IERC4626 {
        function deposit(uint256 assets, address receiver) external returns (uint256);
        function mint(uint256 shares, address receiver) external returns (uint256);
        function withdraw(uint256 assets, address receiver, address owner) external returns (uint256);
        function redeem(uint256 shares, address receiver, address owner) external returns (uint256);
    }
}

/// Longest a bundle deadline or a signature may stay valid.
pub const MAX_DEADLINE: u64 = 24 * 3600;
/// Most a borrow or withdrawal may pay in public reallocation penalties, in basis points of its
/// amount.
pub const MAX_PENALTY_BPS: u64 = 100;

pub fn market_id(mp: &MarketParams) -> B256 {
    keccak256(mp.abi_encode())
}

pub struct Morpho;

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    Ok(Arc::new(Morpho))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

fn bad(e: alloy::sol_types::Error) -> Rejection {
    reject(codes::MALFORMED, e.to_string())
}

fn erc20(token: Address) -> Asset {
    Asset::Erc20 { token }
}

struct Plan<'a> {
    d: &'a Deployment,
    account: Address,
    now: u64,
    insp: Inspection,
    /// Tokens DEX pools on a 0x route may gain.
    sold: BTreeSet<Address>,
}

impl Plan<'_> {
    fn me(&self, who: Address, what: &str) -> Verdict {
        filters::recipient(self.account, who, &[], what)
    }

    fn market(&mut self, mp: &MarketParams) -> Verdict {
        let id = market_id(mp);
        if !self.d.markets.contains(&id) {
            return Err(reject("morpho_unlisted_market", format!("market {id} isn't listed by Morpho")));
        }
        self.insp.expect.counterparties.insert(self.d.blue);
        Ok(())
    }

    fn vault(&mut self, a: Address) -> Result<Vault, Rejection> {
        let v = *self
            .d
            .vaults
            .iter()
            .find(|v| v.address == a)
            .ok_or_else(|| reject("morpho_unlisted_vault", format!("vault {a} isn't listed by Morpho")))?;
        self.insp.expect.counterparties.extend([a, self.d.blue]);
        Ok(v)
    }

    fn bundle(&mut self, to: Address) {
        self.insp.expect.transit.insert(to);
    }

    fn no_fee(&self, pct: U256, recipient: Address) -> Verdict {
        if !pct.is_zero() {
            return Err(reject("morpho_referral_fee", format!("a referral fee of {pct} (WAD) to {recipient}; app.morpho.org charges none")));
        }
        Ok(())
    }

    fn deadline(&self, deadline: U256) -> Verdict {
        filters::deadline(self.now, deadline, MAX_DEADLINE, "bundle deadline")
    }

    fn spend(&mut self, asset: Asset, cap: U256) {
        self.insp.expect.allow_outflow(asset, cap);
    }

    /// A pulled amount: ETH if the call sends value (wrapped into `token`, which must be the
    /// wrapped native token, for exactly `amount`), else `token`.
    fn pull(&mut self, call: &Call, token: Address, amount: U256) -> Verdict {
        if call.value.is_zero() {
            self.spend(erc20(token), amount);
            return Ok(());
        }
        if token != self.d.wrapped_native || call.value != amount {
            return Err(reject(codes::VALUE, format!("the call sends {} wei for {amount} of {token}", call.value)));
        }
        self.spend(Asset::Native, amount);
        self.insp.expect.counterparties.insert(self.d.wrapped_native);
        Ok(())
    }

    /// Public reallocations: from listed vaults, into `mp`, with penalties ≤ `MAX_PENALTY_BPS`
    /// of `amount`.
    fn reallocations(&mut self, mp: &MarketParams, list: &[PublicAllocations], amount: U256) -> Verdict {
        let id = market_id(mp);
        let mut penalty = U256::ZERO;
        for r in list {
            self.vault(r.vault)?;
            if market_id(&r.marketParams) != id {
                return Err(reject(codes::UNEXPECTED_FLOW, "a reallocation into another market"));
            }
            penalty = penalty.saturating_add(U256::from(r.penalty));
        }
        if !list.is_empty() {
            if penalty.saturating_mul(U256::from(10_000)) > amount.saturating_mul(U256::from(MAX_PENALTY_BPS)) {
                return Err(reject(codes::UNEXPECTED_FLOW, format!("reallocation penalties of {penalty} on {amount}")));
            }
            self.insp.expect.counterparties.insert(self.d.public_allocator);
            self.insp.note(format!("{} public reallocations, penalty {penalty}", list.len()));
        }
        Ok(())
    }

    fn finish(mut self) -> Inspection {
        if !self.sold.is_empty() {
            self.insp.app_data = json!({ "sold": self.sold.iter().map(|a| a.to_string()).collect::<Vec<_>>() });
        }
        self.insp
    }
}

fn inspect_blue_bundles(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    plan.bundle(call.to);
    let data = &call.data;
    match call.selector().unwrap_or_default() {
        s if s == IBlueBundlesV1::blueBundlesV1SupplyCall::SELECTOR => {
            let c = IBlueBundlesV1::blueBundlesV1SupplyCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.no_fee(c.referralFeePct, c.referralFeeRecipient)?;
            plan.deadline(c.deadline)?;
            plan.pull(call, c.marketParams.loanToken, c.assets)?;
            plan.insp.note(format!("supply {} of {}", c.assets, c.marketParams.loanToken));
        }
        s if s == IBlueBundlesV1::blueBundlesV1SupplyCollateralAndBorrowCall::SELECTOR => {
            let c = IBlueBundlesV1::blueBundlesV1SupplyCollateralAndBorrowCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.no_fee(c.referralFeePct, c.referralFeeRecipient)?;
            plan.deadline(c.deadline)?;
            plan.reallocations(&c.marketParams, &c.reallocations, c.borrowAssets)?;
            plan.pull(call, c.marketParams.collateralToken, c.collateralAssets)?;
            plan.insp.note(format!(
                "supply {} of {} as collateral, borrow {} of {}",
                c.collateralAssets, c.marketParams.collateralToken, c.borrowAssets, c.marketParams.loanToken
            ));
        }
        s if s == IBlueBundlesV1::blueBundlesV1RepayAndWithdrawCollateralCall::SELECTOR => {
            let c = IBlueBundlesV1::blueBundlesV1RepayAndWithdrawCollateralCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.no_fee(c.referralFeePct, c.referralFeeRecipient)?;
            plan.deadline(c.deadline)?;
            plan.pull(call, c.marketParams.loanToken, c.maxRepayAssets)?;
            plan.insp.note(format!(
                "repay up to {} of {}, withdraw {} of {}",
                c.maxRepayAssets, c.marketParams.loanToken, c.collateralAssets, c.marketParams.collateralToken
            ));
        }
        s if s == IBlueBundlesV1::blueBundlesV1WithdrawCall::SELECTOR => {
            filters::no_value(call)?;
            let c = IBlueBundlesV1::blueBundlesV1WithdrawCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.no_fee(c.referralFeePct, c.referralFeeRecipient)?;
            plan.deadline(c.deadline)?;
            // Withdrawing by shares: the penalty cap can't be known statically; refuse
            // reallocations then.
            let amount = if c.withdrawShares.is_zero() { c.withdrawAssets } else { U256::ZERO };
            plan.reallocations(&c.marketParams, &c.reallocations, amount)?;
            plan.insp.note(format!("withdraw from the {} market", c.marketParams.loanToken));
        }
        s if s == IBlueBundlesV1::blueBundlesV1MigrateBorrowPositionCall::SELECTOR => {
            filters::no_value(call)?;
            let c = IBlueBundlesV1::blueBundlesV1MigrateBorrowPositionCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.sourceMarketParams)?;
            plan.market(&c.destMarketParams)?;
            plan.no_fee(c.referralFeePct, c.referralFeeRecipient)?;
            plan.deadline(c.deadline)?;
            if !c.reallocations.is_empty() {
                return Err(reject(codes::UNSUPPORTED, "reallocations in a migration (their penalty is borrowed on top of the debt)"));
            }
            plan.insp.note("migrate a borrow position");
        }
        _ => return filters::selector(call, &[]),
    }
    Ok(())
}

fn inspect_vault_bundles(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    plan.bundle(call.to);
    let data = &call.data;
    match call.selector().unwrap_or_default() {
        s if s == IVaultBundlesV1::vaultBundlesV1DepositCall::SELECTOR => {
            let c = IVaultBundlesV1::vaultBundlesV1DepositCall::abi_decode(data).map_err(bad)?;
            let v = plan.vault(c.vault)?;
            plan.no_fee(c.referralFeePct, c.referralFeeRecipient)?;
            plan.deadline(c.deadline)?;
            plan.pull(call, v.asset, c.assets)?;
            plan.insp.note(format!("deposit {} into {} ({})", c.assets, v.name, v.address));
        }
        s if s == IVaultBundlesV1::vaultBundlesV1WithdrawCall::SELECTOR => {
            filters::no_value(call)?;
            let c = IVaultBundlesV1::vaultBundlesV1WithdrawCall::abi_decode(data).map_err(bad)?;
            let v = plan.vault(c.vault)?;
            plan.no_fee(c.referralFeePct, c.referralFeeRecipient)?;
            plan.deadline(c.deadline)?;
            // By assets, the shares burned follow the share price: any amount of your own
            // shares, which only the vault can burn.
            plan.spend(erc20(v.address), if c.shares.is_zero() { U256::MAX } else { c.shares });
            plan.insp.note(format!("withdraw from {} ({})", v.name, v.address));
        }
        s if s == IVaultBundlesV1::vaultBundlesV1MigrateCall::SELECTOR => {
            filters::no_value(call)?;
            let c = IVaultBundlesV1::vaultBundlesV1MigrateCall::abi_decode(data).map_err(bad)?;
            let from = plan.vault(c.sourceVault)?;
            let to = plan.vault(c.destVault)?;
            plan.no_fee(c.referralFeePct, c.referralFeeRecipient)?;
            plan.deadline(c.deadline)?;
            plan.spend(erc20(from.address), if c.sharesRedeemed.is_zero() { U256::MAX } else { c.sharesRedeemed });
            plan.insp.note(format!("move from {} to {}", from.name, to.name));
        }
        _ => return filters::selector(call, &[]),
    }
    Ok(())
}

fn inspect_vault_exit_bundles(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    filters::no_value(call)?;
    plan.bundle(call.to);
    let data = &call.data;
    let (vault, markets, deadline) = match call.selector().unwrap_or_default() {
        s if s == IVaultExitBundlesV1::vaultExitBundlesV1InKindRedemptionVaultV1Call::SELECTOR => {
            let c = IVaultExitBundlesV1::vaultExitBundlesV1InKindRedemptionVaultV1Call::abi_decode(data).map_err(bad)?;
            (c.vault, c.marketParamsList, c.deadline)
        }
        s if s == IVaultExitBundlesV1::vaultExitBundlesV1InKindRedemptionVaultV2Call::SELECTOR => {
            let c = IVaultExitBundlesV1::vaultExitBundlesV1InKindRedemptionVaultV2Call::abi_decode(data).map_err(bad)?;
            (c.vault, c.marketParamsList, c.deadline)
        }
        s if s == IVaultExitBundlesV1::vaultExitBundlesV1ForceWithdrawVaultV2Call::SELECTOR => {
            let c = IVaultExitBundlesV1::vaultExitBundlesV1ForceWithdrawVaultV2Call::abi_decode(data).map_err(bad)?;
            plan.no_fee(c.referralFeePct, c.referralFeeRecipient)?;
            (c.vault, vec![], c.deadline)
        }
        _ => return filters::selector(call, &[]),
    };
    let v = plan.vault(vault)?;
    for mp in &markets {
        plan.market(mp)?;
    }
    plan.deadline(deadline)?;
    plan.spend(erc20(v.address), U256::MAX);
    plan.insp.note(format!("exit {} ({})", v.name, v.address));
    Ok(())
}

fn inspect_zero_ex(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    plan.bundle(call.to);
    let data = &call.data;
    match call.selector().unwrap_or_default() {
        s if s == IZeroExLeverageBundlesV1::zeroExLeverageBundlesV1LeverCall::SELECTOR => {
            let c = IZeroExLeverageBundlesV1::zeroExLeverageBundlesV1LeverCall::abi_decode(data).map_err(bad)?;
            let mp = &c.marketParams;
            plan.market(mp)?;
            plan.deadline(c.deadline)?;
            if c.wrappedNative != plan.d.wrapped_native {
                return Err(reject(codes::CONTRACT, format!("{} isn't the chain's wrapped native token", c.wrappedNative)));
            }
            plan.reallocations(mp, &c.reallocations, c.maxBorrowAssets)?;
            plan.pull(call, mp.collateralToken, c.collateralAssets)?;
            plan.spend(erc20(mp.loanToken), c.loanAssets);
            plan.sold.insert(mp.loanToken);
            plan.insp.note(format!("lever: borrow up to {} of {}, buy at least {} of {}", c.maxBorrowAssets, mp.loanToken, c.minReceived, mp.collateralToken));
        }
        s if s == IZeroExLeverageBundlesV1::zeroExLeverageBundlesV1DeleverCall::SELECTOR => {
            filters::no_value(call)?;
            let c = IZeroExLeverageBundlesV1::zeroExLeverageBundlesV1DeleverCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.deadline(c.deadline)?;
            plan.sold.insert(c.marketParams.collateralToken);
            plan.insp.note(format!("delever: sell up to {} of {}", c.maxSpent, c.marketParams.collateralToken));
        }
        s if s == IZeroExLeverageBundlesV1::zeroExLeverageBundlesV1CloseCall::SELECTOR => {
            filters::no_value(call)?;
            let c = IZeroExLeverageBundlesV1::zeroExLeverageBundlesV1CloseCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.deadline(c.deadline)?;
            plan.sold.insert(c.marketParams.collateralToken);
            plan.insp.note(format!("close: sell up to {} of {}", c.maxSpent, c.marketParams.collateralToken));
        }
        _ => return filters::selector(call, &[]),
    }
    Ok(())
}

fn inspect_blue(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    filters::no_value(call)?;
    let data = &call.data;
    let no_callback = |d: &[u8]| -> Verdict {
        if d.is_empty() { Ok(()) } else { Err(reject(codes::UNSUPPORTED, "Morpho Blue callback data")) }
    };
    match call.selector().unwrap_or_default() {
        s if s == IMorpho::supplyCall::SELECTOR => {
            let c = IMorpho::supplyCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.me(c.onBehalf, "supply position")?;
            no_callback(&c.data)?;
            // By shares, the assets follow the share price; they only go to Morpho Blue.
            plan.spend(erc20(c.marketParams.loanToken), if c.shares.is_zero() { c.assets } else { U256::MAX });
        }
        s if s == IMorpho::repayCall::SELECTOR => {
            let c = IMorpho::repayCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.me(c.onBehalf, "repaid position")?;
            no_callback(&c.data)?;
            plan.spend(erc20(c.marketParams.loanToken), if c.shares.is_zero() { c.assets } else { U256::MAX });
        }
        s if s == IMorpho::supplyCollateralCall::SELECTOR => {
            let c = IMorpho::supplyCollateralCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.me(c.onBehalf, "collateral position")?;
            no_callback(&c.data)?;
            plan.spend(erc20(c.marketParams.collateralToken), c.assets);
        }
        s if s == IMorpho::withdrawCall::SELECTOR => {
            let c = IMorpho::withdrawCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.me(c.onBehalf, "withdrawn position")?;
            plan.me(c.receiver, "withdraw receiver")?;
        }
        s if s == IMorpho::borrowCall::SELECTOR => {
            let c = IMorpho::borrowCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.me(c.onBehalf, "borrowing position")?;
            plan.me(c.receiver, "borrow receiver")?;
        }
        s if s == IMorpho::withdrawCollateralCall::SELECTOR => {
            let c = IMorpho::withdrawCollateralCall::abi_decode(data).map_err(bad)?;
            plan.market(&c.marketParams)?;
            plan.me(c.onBehalf, "collateral position")?;
            plan.me(c.receiver, "collateral receiver")?;
        }
        s if s == IMorpho::setAuthorizationCall::SELECTOR => {
            let c = IMorpho::setAuthorizationCall::abi_decode(data).map_err(bad)?;
            if c.newIsAuthorized && !plan.d.bundles().contains(&c.authorized) {
                return Err(reject(codes::APPROVAL, format!("authorizing {} to manage your Morpho positions", c.authorized)));
            }
            plan.insp.note(format!("authorize {}: {}", c.authorized, c.newIsAuthorized));
        }
        _ => return filters::selector(call, &[]),
    }
    Ok(())
}

fn inspect_vault(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    filters::no_value(call)?;
    let v = plan.vault(call.to)?;
    let shares = erc20(v.address);
    let data = &call.data;
    match call.selector().unwrap_or_default() {
        s if s == IERC4626::depositCall::SELECTOR => {
            let c = IERC4626::depositCall::abi_decode(data).map_err(bad)?;
            plan.me(c.receiver, "share receiver")?;
            plan.spend(erc20(v.asset), c.assets);
        }
        s if s == IERC4626::mintCall::SELECTOR => {
            let c = IERC4626::mintCall::abi_decode(data).map_err(bad)?;
            plan.me(c.receiver, "share receiver")?;
            // The assets follow the share price; they only go to the vault.
            plan.spend(erc20(v.asset), U256::MAX);
        }
        s if s == IERC4626::withdrawCall::SELECTOR => {
            let c = IERC4626::withdrawCall::abi_decode(data).map_err(bad)?;
            plan.me(c.receiver, "asset receiver")?;
            plan.me(c.owner, "share owner")?;
            plan.spend(shares, U256::MAX);
        }
        s if s == IERC4626::redeemCall::SELECTOR => {
            let c = IERC4626::redeemCall::abi_decode(data).map_err(bad)?;
            plan.me(c.receiver, "asset receiver")?;
            plan.me(c.owner, "share owner")?;
            plan.spend(shares, c.shares);
        }
        _ => return filters::selector(call, &[]),
    }
    plan.insp.note(format!("{} ({})", v.name, v.address));
    Ok(())
}

fn spenders(d: &Deployment) -> BTreeSet<Address> {
    d.bundles().into_iter().chain([d.blue, PERMIT2]).chain(d.vaults.iter().map(|v| v.address)).collect()
}

fn inspect_call(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    let d = plan.d;
    if call.to == d.blue_bundles {
        return inspect_blue_bundles(plan, call);
    }
    if call.to == d.vault_bundles {
        return inspect_vault_bundles(plan, call);
    }
    if call.to == d.vault_exit_bundles {
        return inspect_vault_exit_bundles(plan, call);
    }
    if call.to == d.zero_ex_bundles {
        return inspect_zero_ex(plan, call);
    }
    if call.to == d.blue {
        return inspect_blue(plan, call);
    }
    // Vault shares are ERC-20s too: an `approve` on a vault is an approval.
    if d.vaults.iter().any(|v| v.address == call.to) && tokens::decode_approval(call).is_none() {
        return inspect_vault(plan, call);
    }
    if let Some(w) = tokens::decode_wrap(call, d.wrapped_native) {
        match w {
            Wrap::Deposit(v) => plan.spend(Asset::Native, v),
            Wrap::Withdraw(v) => plan.spend(erc20(d.wrapped_native), v),
        }
        plan.insp.expect.counterparties.insert(d.wrapped_native);
        return Ok(());
    }
    match tokens::check_approval(call, &spenders(d))? {
        Some(a) => {
            plan.insp.note(format!("approve {} on {}", a.spender(), call.to));
            Ok(())
        }
        None => Err(reject(codes::CONTRACT, format!("{} isn't a Morpho contract or listed vault, and the call isn't an approval", call.to))),
    }
}

fn inspect_typed_data(d: &Deployment, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
    let mut insp = Inspection::default();
    let bundles = d.bundles();
    if td.primary_type() == "Authorization" {
        typed_data::check_domain(td, req.chain_id, &[d.blue])?;
        let m = td.message();
        filters::recipient(req.account, typed_data::field_address(m, "authorizer")?, &[], "authorizer")?;
        let authorized = typed_data::field_address(m, "authorized")?;
        let on = m.get("isAuthorized").and_then(|v| v.as_bool()).ok_or_else(|| reject(codes::TYPED_DATA, "Authorization without isAuthorized"))?;
        if on && !bundles.contains(&authorized) {
            return Err(reject(codes::APPROVAL, format!("authorizing {authorized} to manage your Morpho positions")));
        }
        filters::deadline(req.now, typed_data::field_u256(m, "deadline")?, MAX_DEADLINE, "authorization deadline")?;
        insp.note(format!("authorize {authorized}: {on}"));
        return Ok(insp);
    }
    if let Some(p) = typed_data::permit2(td)? {
        let typed_data::Permit2Message::Transfer { spender, deadline, witness: None, .. } = &p else {
            return Err(reject(codes::TYPED_DATA, "the Bundles only use Permit2 PermitTransferFrom without a witness"));
        };
        if !bundles.contains(spender) {
            return Err(reject(codes::APPROVAL, format!("Permit2 transfer for {spender}, which isn't a Morpho Bundles contract")));
        }
        filters::deadline(req.now, *deadline, MAX_DEADLINE, "Permit2 deadline")?;
        insp.note(format!("Permit2 transfer to {spender}"));
        return Ok(insp);
    }
    if let Some(p) = typed_data::erc20_permit(td)? {
        typed_data::check_domain(td, req.chain_id, &[p.token])?;
        typed_data::check_erc20_permit(&p, req.account, req.now, &bundles, MAX_DEADLINE)?;
        insp.note(format!("permit {} of {} to {}", p.value, p.token, p.spender));
        return Ok(insp);
    }
    Err(reject(codes::TYPED_DATA, format!("Morpho never asks to sign {}", td.primary_type())))
}

impl AppPolicy for Morpho {
    fn id(&self) -> &'static str {
        "morpho"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no Morpho deployment"))?;
        match &req.action {
            Action::Transactions { calls } => {
                let mut plan = Plan {
                    d: &d,
                    account: req.account,
                    now: req.now,
                    insp: Inspection { simulate: true, ..Default::default() },
                    sold: BTreeSet::new(),
                };
                plan.insp.expect.spenders.extend(spenders(&d));
                for call in calls {
                    inspect_call(&mut plan, call)?;
                }
                Ok(plan.finish())
            }
            Action::TypedData(td) => inspect_typed_data(&d, req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }

    /// The shared flow checks, with two kinds of third-party gains set aside: listed vault
    /// shares (fee shares minted to the curator's fee recipient when interest accrues, and V1
    /// shares a V2 vault's adapter receives) and, on a 0x leverage route, the sold token.
    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        let Some(d) = addresses::deployment(req.chain_id) else {
            return Err(reject(codes::CHAIN, "no Morpho deployment"));
        };
        let mut free: BTreeSet<Address> = d.vaults.iter().map(|v| v.address).collect();
        free.extend(
            insp.app_data["sold"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().and_then(|s| Address::from_str(s).ok())),
        );
        let mut sim = sim.clone();
        for (who, m) in sim.deltas.iter_mut() {
            if *who == req.account || insp.expect.transit.contains(who) {
                continue;
            }
            m.retain(|asset, delta| !(delta.is_positive() && asset.token().is_some_and(|t| free.contains(&t))));
        }
        filters::flows::check(req.account, &insp.expect, &sim)
    }
}

#[cfg(test)]
mod tests;
