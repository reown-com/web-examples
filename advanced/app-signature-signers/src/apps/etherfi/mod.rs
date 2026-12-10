//! ether.fi: liquid staking (eETH, weETH), withdrawals, instant redemptions and Liquid vaults.
//!
//! What app.ether.fi asks a wallet for on Ethereum mainnet, and how each is checked:
//!
//! | Request | Rules |
//! |---|---|
//! | LiquidityPool `deposit()` / `deposit(referral)` (stake ETH for eETH) | sends ETH; referral is zero, you, or `ETHERFI_REFERRALS`; you must receive eETH |
//! | DepositAdapter `depositETHForWeETH`, `depositWETHForWeETH`, `depositStETHForWeETHWithPermit`, `depositWstETHForWeETHWithPermit` (stake for weETH) | amount capped by the calldata; referral as above; you must receive weETH |
//! | weETH `wrap`, `wrapWithPermit`, `unwrap` | amount capped; you must receive weETH / eETH |
//! | LiquidityPool `requestWithdraw`, `requestWithdrawWithPermit`; WeETHWithdrawAdapter `requestWithdraw`, `requestWithdrawWithPermit` (queued withdrawal) | the request NFT's owner is you; amount capped; you must receive the NFT |
//! | WithdrawRequestNFT `claimWithdraw`, `batchClaimWithdraw` | you give up only the NFTs named; the ETH must reach you (the contract pays the NFT's owner, so a request that isn't yours pays a stranger and is refused) |
//! | EtherFiRedemptionManager `redeemEEth`, `redeemWeEth` (+ `WithPermit`) (instant redemption) | receiver is you; output is ETH or stETH; amount capped; the treasury's fee is at most the contract's 5% cap |
//! | Liquid vault Teller `deposit`, `depositWithPermit` | vault listed; asset one the vault takes; amount capped; you must receive vault shares |
//! | Liquid vault BoringOnChainQueue `requestOnChainWithdraw(WithPermit)`, `cancelOnChainWithdraw`, `replaceOnChainWithdraw` | output asset one the queue pays; discount and deadline bounded; the request is yours |
//! | ERC-20 `approve` / `increaseAllowance` | only to the ether.fi contract that token is used with ([`addresses::spenders_for`]) |
//! | EIP-2612 `Permit` (eETH, weETH, stETH, wstETH, vault shares, vault deposit tokens) | same spenders; owner is you; deadline ≤ 3 days + 1 hour |
//!
//! Everything else is refused: other chains (weETH on L2s, OFT bridging, Liquid on Optimism),
//! `Teller.depositAndBridge`, the PriorityWithdrawalQueue (whitelisted institutions), the
//! Liquifier called directly, membership (ether.fan) NFTs, ETHFI staking, eBTC / beHYPE products,
//! rewards claims, and `personal_sign`. See `guarantees/etherfi.md`.
//!
//! Configuration: `ETHERFI_REFERRALS`, comma-separated referral addresses the frontend may tag
//! deposits with besides zero and the user's own address (a referral is a label in an event; it
//! never receives funds).

pub mod addresses;

use {
    crate::{
        filters::{self, flows, tokens, typed_data},
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::{Asset, SimulationResult},
    },
    addresses::*,
    alloy::{
        primitives::{Address, I256, U256},
        sol,
        sol_types::SolCall,
    },
    serde::{Deserialize, Serialize},
    std::{collections::BTreeSet, str::FromStr, sync::Arc},
};

/// Longest an EIP-2612 permit may stay valid. The Liquid withdraw flow signs share permits that
/// last 3 days (the queue's own deadline); the DepositAdapter guide uses 30 minutes.
pub const MAX_PERMIT_DEADLINE: u64 = 3 * 24 * 3600 + 3600;
/// Largest Liquid queue discount, in basis points. The frontend sends 0; the queues allow up to
/// 10 today.
pub const MAX_DISCOUNT_BPS: u16 = 100;
/// Longest a Liquid withdraw request may wait for a solver. The frontend sends 3 days (the
/// queues' minimum); a request past its deadline can be cancelled for the shares back.
pub const MAX_QUEUE_DEADLINE: u32 = 30 * 24 * 3600;
/// `EtherFiRedemptionManager.maxExitFeeInBps`: the exit fee is capped at 5% in the contract.
pub const MAX_EXIT_FEE_BPS: u32 = 500;

sol! {
    /// EIP-2612 permit arguments the ether.fi contracts take inline (`IeETH.PermitInput`,
    /// `IWeETH.PermitInput`, `ILiquifier.PermitInput`; all the same shape).
    struct PermitInput {
        uint256 value;
        uint256 deadline;
        uint8 v;
        bytes32 r;
        bytes32 s;
    }

    /// https://github.com/etherfi-protocol/smart-contracts/blob/master/src/core/LiquidityPool.sol
    interface ILiquidityPool {
        function deposit() external payable returns (uint256);
        function deposit(address _referral) external payable returns (uint256);
        function requestWithdraw(address recipient, uint256 amount) external returns (uint256);
        function requestWithdrawWithPermit(address _owner, uint256 _amount, PermitInput _permit) external returns (uint256);
    }

    /// https://github.com/etherfi-protocol/smart-contracts/blob/master/src/core/WeETH.sol
    interface IWeETH {
        function wrap(uint256 _eETHAmount) external returns (uint256);
        function wrapWithPermit(uint256 _eETHAmount, PermitInput _permit) external returns (uint256);
        function unwrap(uint256 _weETHAmount) external returns (uint256);
    }

    /// https://github.com/etherfi-protocol/smart-contracts/blob/master/src/deposits/DepositAdapter.sol
    interface IDepositAdapter {
        function depositETHForWeETH(address _referral) external payable returns (uint256);
        function depositWETHForWeETH(uint256 _amount, address _referral) external returns (uint256);
        function depositStETHForWeETHWithPermit(uint256 _amount, uint256 _minOutAmount, address _referral, PermitInput _permit) external returns (uint256);
        function depositWstETHForWeETHWithPermit(uint256 _amount, uint256 _minOutAmount, address _referral, PermitInput _permit) external returns (uint256);
    }

    /// https://github.com/etherfi-protocol/smart-contracts/blob/master/src/withdrawals/WithdrawRequestNFT.sol
    interface IWithdrawRequestNFT {
        function claimWithdraw(uint256 tokenId) external;
        function batchClaimWithdraw(uint256[] tokenIds) external;
    }

    /// https://github.com/etherfi-protocol/smart-contracts/blob/master/src/withdrawals/WeETHWithdrawAdapter.sol
    interface IWeETHWithdrawAdapter {
        function requestWithdraw(uint256 weETHAmount, address recipient) external returns (uint256);
        function requestWithdrawWithPermit(uint256 weETHAmount, address recipient, PermitInput permit) external returns (uint256);
    }

    /// https://github.com/etherfi-protocol/smart-contracts/blob/master/src/withdrawals/EtherFiRedemptionManager.sol
    interface IRedemptionManager {
        function redeemEEth(uint256 eEthAmount, address receiver, address outputToken) external;
        function redeemWeEth(uint256 weEthAmount, address receiver, address outputToken) external;
        function redeemEEthWithPermit(uint256 eEthAmount, address receiver, PermitInput permit, address outputToken) external;
        function redeemWeEthWithPermit(uint256 weEthAmount, address receiver, PermitInput permit, address outputToken) external;
    }

    /// https://github.com/Se7en-Seas/boring-vault/blob/main/src/base/Roles/TellerWithMultiAssetSupport.sol
    interface ITeller {
        function deposit(address depositAsset, uint256 depositAmount, uint256 minimumMint) external payable returns (uint256 shares);
        function depositWithPermit(address depositAsset, uint256 depositAmount, uint256 minimumMint, uint256 deadline, uint8 v, bytes32 r, bytes32 s) external returns (uint256 shares);
    }

    struct OnChainWithdraw {
        uint96 nonce;
        address user;
        address assetOut;
        uint128 amountOfShares;
        uint128 amountOfAssets;
        uint40 creationTime;
        uint24 secondsToMaturity;
        uint24 secondsToDeadline;
    }

    /// https://github.com/Se7en-Seas/boring-vault/blob/main/src/base/Roles/BoringQueue/BoringOnChainQueue.sol
    interface IBoringOnChainQueue {
        function requestOnChainWithdraw(address assetOut, uint128 amountOfShares, uint16 discount, uint24 secondsToDeadline) external returns (bytes32);
        function requestOnChainWithdrawWithPermit(address assetOut, uint128 amountOfShares, uint16 discount, uint24 secondsToDeadline, uint256 permitDeadline, uint8 v, bytes32 r, bytes32 s) external returns (bytes32);
        function cancelOnChainWithdraw(OnChainWithdraw request) external returns (bytes32);
        function replaceOnChainWithdraw(OnChainWithdraw oldRequest, uint16 discount, uint24 secondsToDeadline) external returns (bytes32, bytes32);
    }
}

pub struct EtherFi {
    /// Referral addresses deposits may carry besides zero and the user's own address.
    pub referrals: BTreeSet<Address>,
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let referrals = std::env::var("ETHERFI_REFERRALS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Address::from_str(s).map_err(|e| anyhow::anyhow!("ETHERFI_REFERRALS: {s}: {e}")))
        .collect::<anyhow::Result<_>>()?;
    Ok(Arc::new(EtherFi { referrals }))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

fn decode<C: SolCall>(call: &Call) -> Result<C, Rejection> {
    C::abi_decode(&call.data).map_err(|e| {
        reject(
            codes::MALFORMED,
            format!("{} calldata doesn't decode: {e}", C::SIGNATURE),
        )
    })
}

/// What the user must end up with, checked in `evaluate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "token", rename_all = "snake_case")]
pub enum Gain {
    Native,
    Erc20(Address),
    /// Any token id of this ERC-721 collection.
    Nft(Address),
    /// An instant redemption to ETH or to stETH.
    NativeOrStEth,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppData {
    pub gains: Vec<Gain>,
    /// An instant redemption: the treasury may take its share of the exit fee.
    pub redemption: bool,
}

/// What the decoder accumulates over one request.
struct Plan<'a> {
    account: Address,
    referrals: &'a BTreeSet<Address>,
    insp: Inspection,
    data: AppData,
}

impl Plan<'_> {
    /// Allow the user to lose up to `cap` of `asset`. A gain an earlier call promised of that
    /// asset is consumed here (stake then wrap: the eETH goes into weETH).
    fn spend(&mut self, asset: Asset, cap: U256) {
        self.data.gains.retain(|g| match (g, asset) {
            (Gain::Native, Asset::Native) => false,
            (Gain::Erc20(t), Asset::Erc20 { token }) => *t != token,
            (Gain::Nft(c), Asset::Erc721 { token, .. }) => *c != token,
            _ => true,
        });
        self.insp.expect.allow_outflow(asset, cap);
    }

    fn spend_erc20(&mut self, token: Address, cap: U256) {
        self.spend(Asset::Erc20 { token }, cap);
    }

    fn gain(&mut self, g: Gain) {
        if !self.data.gains.contains(&g) {
            self.data.gains.push(g);
        }
    }

    fn note(&mut self, s: impl Into<String>) {
        self.insp.note(s);
    }

    fn referral(&self, r: Address) -> Verdict {
        if r == Address::ZERO || r == self.account || self.referrals.contains(&r) {
            Ok(())
        } else {
            Err(reject(
                "etherfi_unknown_referral",
                format!("referral {r} is neither zero, you, nor one of the app's"),
            ))
        }
    }

    fn recipient(&self, r: Address, what: &str) -> Verdict {
        filters::recipient(self.account, r, &[], what)
    }
}

fn positive(call: &Call) -> Verdict {
    if call.value.is_zero() {
        Err(reject(codes::VALUE, "a deposit without ETH"))
    } else {
        Ok(())
    }
}

fn nonzero(amount: U256, what: &str) -> Verdict {
    if amount.is_zero() {
        Err(reject(codes::MALFORMED, format!("{what} is zero")))
    } else {
        Ok(())
    }
}

impl EtherFi {
    fn inspect_call(&self, plan: &mut Plan<'_>, call: &Call) -> Verdict {
        // Token approvals first: weETH is both an approval target and an app contract.
        if tokens::decode_approval(call).is_some() {
            let spenders: BTreeSet<Address> = spenders_for(call.to).into_iter().collect();
            if spenders.is_empty() {
                return Err(reject(
                    codes::CONTRACT,
                    format!("{} isn't a token ether.fi uses", call.to),
                ));
            }
            let a = tokens::check_approval(call, &spenders)?.expect("decoded above");
            plan.note(format!("approve {} on {}", a.spender(), call.to));
            return Ok(());
        }
        let Some(sel) = call.selector() else {
            return Err(reject(codes::SELECTOR, "a call without a selector"));
        };
        match call.to {
            LIQUIDITY_POOL => self.liquidity_pool(plan, call, sel),
            WEETH => weeth(plan, call, sel),
            DEPOSIT_ADAPTER => deposit_adapter(plan, call, sel),
            WITHDRAW_REQUEST_NFT => withdraw_nft(plan, call, sel),
            WEETH_WITHDRAW_ADAPTER => weeth_withdraw_adapter(plan, call, sel),
            REDEMPTION_MANAGER => redemption(plan, call, sel),
            to => {
                if let Some(v) = vault_by_teller(to) {
                    return teller(plan, call, sel, v);
                }
                if let Some(v) = vault_by_queue(to) {
                    return queue(plan, call, sel, v);
                }
                Err(reject(
                    codes::CONTRACT,
                    format!("{to} isn't an ether.fi contract, and the call isn't an approval"),
                ))
            }
        }
    }

    fn liquidity_pool(&self, plan: &mut Plan<'_>, call: &Call, sel: [u8; 4]) -> Verdict {
        use ILiquidityPool::*;
        match sel {
            deposit_0Call::SELECTOR | deposit_1Call::SELECTOR => {
                positive(call)?;
                if sel == deposit_1Call::SELECTOR {
                    plan.referral(decode::<deposit_1Call>(call)?._referral)?;
                } else if call.data.len() != 4 {
                    return Err(reject(codes::MALFORMED, "deposit() with arguments"));
                }
                plan.spend(Asset::Native, call.value);
                plan.gain(Gain::Erc20(EETH));
                plan.note(format!("stake {} wei for eETH", call.value));
            }
            requestWithdrawCall::SELECTOR => {
                filters::no_value(call)?;
                let c = decode::<requestWithdrawCall>(call)?;
                self.request_withdraw(plan, c.recipient, c.amount)?;
            }
            requestWithdrawWithPermitCall::SELECTOR => {
                filters::no_value(call)?;
                let c = decode::<requestWithdrawWithPermitCall>(call)?;
                self.request_withdraw(plan, c._owner, c._amount)?;
            }
            _ => {
                return filters::selector(
                    call,
                    &[
                        deposit_0Call::SELECTOR,
                        deposit_1Call::SELECTOR,
                        requestWithdrawCall::SELECTOR,
                        requestWithdrawWithPermitCall::SELECTOR,
                    ],
                );
            }
        }
        Ok(())
    }

    fn request_withdraw(&self, plan: &mut Plan<'_>, owner: Address, amount: U256) -> Verdict {
        plan.recipient(owner, "withdraw request owner")?;
        nonzero(amount, "withdraw amount")?;
        plan.spend_erc20(EETH, amount);
        plan.gain(Gain::Nft(WITHDRAW_REQUEST_NFT));
        plan.note(format!("queue a withdrawal of {amount} eETH"));
        Ok(())
    }
}

fn weeth(plan: &mut Plan<'_>, call: &Call, sel: [u8; 4]) -> Verdict {
    use IWeETH::*;
    filters::no_value(call)?;
    match sel {
        wrapCall::SELECTOR | wrapWithPermitCall::SELECTOR => {
            let amount = if sel == wrapCall::SELECTOR {
                decode::<wrapCall>(call)?._eETHAmount
            } else {
                decode::<wrapWithPermitCall>(call)?._eETHAmount
            };
            nonzero(amount, "wrap amount")?;
            plan.spend_erc20(EETH, amount);
            plan.gain(Gain::Erc20(WEETH));
            plan.note(format!("wrap {amount} eETH"));
        }
        unwrapCall::SELECTOR => {
            let amount = decode::<unwrapCall>(call)?._weETHAmount;
            nonzero(amount, "unwrap amount")?;
            plan.spend_erc20(WEETH, amount);
            plan.gain(Gain::Erc20(EETH));
            plan.note(format!("unwrap {amount} weETH"));
        }
        _ => {
            return filters::selector(
                call,
                &[
                    wrapCall::SELECTOR,
                    wrapWithPermitCall::SELECTOR,
                    unwrapCall::SELECTOR,
                ],
            );
        }
    }
    Ok(())
}

fn deposit_adapter(plan: &mut Plan<'_>, call: &Call, sel: [u8; 4]) -> Verdict {
    use IDepositAdapter::*;
    let (asset, amount, referral) = match sel {
        depositETHForWeETHCall::SELECTOR => {
            positive(call)?;
            let c = decode::<depositETHForWeETHCall>(call)?;
            (Asset::Native, call.value, c._referral)
        }
        depositWETHForWeETHCall::SELECTOR => {
            filters::no_value(call)?;
            let c = decode::<depositWETHForWeETHCall>(call)?;
            (Asset::Erc20 { token: WETH }, c._amount, c._referral)
        }
        depositStETHForWeETHWithPermitCall::SELECTOR => {
            filters::no_value(call)?;
            let c = decode::<depositStETHForWeETHWithPermitCall>(call)?;
            (Asset::Erc20 { token: STETH }, c._amount, c._referral)
        }
        depositWstETHForWeETHWithPermitCall::SELECTOR => {
            filters::no_value(call)?;
            let c = decode::<depositWstETHForWeETHWithPermitCall>(call)?;
            (Asset::Erc20 { token: WSTETH }, c._amount, c._referral)
        }
        _ => {
            return filters::selector(
                call,
                &[
                    depositETHForWeETHCall::SELECTOR,
                    depositWETHForWeETHCall::SELECTOR,
                    depositStETHForWeETHWithPermitCall::SELECTOR,
                    depositWstETHForWeETHWithPermitCall::SELECTOR,
                ],
            );
        }
    };
    nonzero(amount, "deposit amount")?;
    plan.referral(referral)?;
    plan.spend(asset, amount);
    plan.gain(Gain::Erc20(WEETH));
    plan.note(format!("stake {amount} of {asset:?} for weETH"));
    Ok(())
}

fn withdraw_nft(plan: &mut Plan<'_>, call: &Call, sel: [u8; 4]) -> Verdict {
    use IWithdrawRequestNFT::*;
    filters::no_value(call)?;
    let ids = match sel {
        claimWithdrawCall::SELECTOR => vec![decode::<claimWithdrawCall>(call)?.tokenId],
        batchClaimWithdrawCall::SELECTOR => decode::<batchClaimWithdrawCall>(call)?.tokenIds,
        _ => {
            return filters::selector(
                call,
                &[claimWithdrawCall::SELECTOR, batchClaimWithdrawCall::SELECTOR],
            );
        }
    };
    if ids.is_empty() {
        return Err(reject(codes::MALFORMED, "a claim of no withdraw requests"));
    }
    for id in &ids {
        // The claim burns the request NFT. The contract pays its owner, whoever calls: the flow
        // check refuses ETH reaching anyone but you.
        plan.spend(
            Asset::Erc721 {
                token: WITHDRAW_REQUEST_NFT,
                id: *id,
            },
            U256::from(1),
        );
    }
    plan.gain(Gain::Native);
    plan.note(format!("claim withdraw requests {ids:?}"));
    Ok(())
}

fn weeth_withdraw_adapter(plan: &mut Plan<'_>, call: &Call, sel: [u8; 4]) -> Verdict {
    use IWeETHWithdrawAdapter::*;
    filters::no_value(call)?;
    let (amount, recipient) = match sel {
        requestWithdrawCall::SELECTOR => {
            let c = decode::<requestWithdrawCall>(call)?;
            (c.weETHAmount, c.recipient)
        }
        requestWithdrawWithPermitCall::SELECTOR => {
            let c = decode::<requestWithdrawWithPermitCall>(call)?;
            (c.weETHAmount, c.recipient)
        }
        _ => {
            return filters::selector(
                call,
                &[
                    requestWithdrawCall::SELECTOR,
                    requestWithdrawWithPermitCall::SELECTOR,
                ],
            );
        }
    };
    plan.recipient(recipient, "withdraw request owner")?;
    nonzero(amount, "withdraw amount")?;
    plan.spend_erc20(WEETH, amount);
    plan.gain(Gain::Nft(WITHDRAW_REQUEST_NFT));
    plan.note(format!("queue a withdrawal of {amount} weETH"));
    Ok(())
}

fn redemption(plan: &mut Plan<'_>, call: &Call, sel: [u8; 4]) -> Verdict {
    use IRedemptionManager::*;
    filters::no_value(call)?;
    let (token, amount, receiver, output) = match sel {
        redeemEEthCall::SELECTOR => {
            let c = decode::<redeemEEthCall>(call)?;
            (EETH, c.eEthAmount, c.receiver, c.outputToken)
        }
        redeemWeEthCall::SELECTOR => {
            let c = decode::<redeemWeEthCall>(call)?;
            (WEETH, c.weEthAmount, c.receiver, c.outputToken)
        }
        redeemEEthWithPermitCall::SELECTOR => {
            let c = decode::<redeemEEthWithPermitCall>(call)?;
            (EETH, c.eEthAmount, c.receiver, c.outputToken)
        }
        redeemWeEthWithPermitCall::SELECTOR => {
            let c = decode::<redeemWeEthWithPermitCall>(call)?;
            (WEETH, c.weEthAmount, c.receiver, c.outputToken)
        }
        _ => {
            return filters::selector(
                call,
                &[
                    redeemEEthCall::SELECTOR,
                    redeemWeEthCall::SELECTOR,
                    redeemEEthWithPermitCall::SELECTOR,
                    redeemWeEthWithPermitCall::SELECTOR,
                ],
            );
        }
    };
    plan.recipient(receiver, "redemption receiver")?;
    if output != NATIVE && output != STETH {
        return Err(reject(
            "etherfi_unknown_output",
            format!("redemption output {output} is neither ETH nor stETH"),
        ));
    }
    nonzero(amount, "redemption amount")?;
    plan.spend_erc20(token, amount);
    plan.gain(Gain::NativeOrStEth);
    plan.data.redemption = true;
    plan.note(format!("redeem {amount} of {token} instantly"));
    Ok(())
}

fn teller(plan: &mut Plan<'_>, call: &Call, sel: [u8; 4], v: &LiquidVault) -> Verdict {
    use ITeller::*;
    let (asset, amount) = match sel {
        depositCall::SELECTOR => {
            let c = decode::<depositCall>(call)?;
            (c.depositAsset, c.depositAmount)
        }
        depositWithPermitCall::SELECTOR => {
            let c = decode::<depositWithPermitCall>(call)?;
            if c.depositAsset == NATIVE {
                return Err(reject(codes::MALFORMED, "a permit deposit of native ETH"));
            }
            (c.depositAsset, c.depositAmount)
        }
        _ => {
            return filters::selector(
                call,
                &[depositCall::SELECTOR, depositWithPermitCall::SELECTOR],
            );
        }
    };
    if !v.deposit_assets.contains(&asset) {
        return Err(reject(
            "etherfi_unknown_asset",
            format!("{} doesn't take {asset}", v.name),
        ));
    }
    if asset == NATIVE {
        // The Teller ignores `depositAmount` for ETH and uses the call's value.
        positive(call)?;
        plan.spend(Asset::Native, call.value);
    } else {
        filters::no_value(call)?;
        nonzero(amount, "deposit amount")?;
        plan.spend_erc20(asset, amount);
    }
    // ETH passes through the Teller (wrapped into WETH for the vault): it must keep nothing.
    plan.insp.expect.transit.insert(v.teller);
    plan.insp.expect.counterparties.insert(WETH);
    plan.gain(Gain::Erc20(v.vault));
    plan.note(format!("deposit {asset} into {}", v.name));
    Ok(())
}

fn queue_bounds(discount: u16, seconds_to_deadline: u32) -> Verdict {
    if discount > MAX_DISCOUNT_BPS {
        return Err(reject(
            "etherfi_discount",
            format!("a withdraw discount of {discount} bps is above {MAX_DISCOUNT_BPS}"),
        ));
    }
    if seconds_to_deadline > MAX_QUEUE_DEADLINE {
        return Err(reject(
            codes::DEADLINE,
            format!("a withdraw request open for {seconds_to_deadline}s"),
        ));
    }
    Ok(())
}

fn queue(plan: &mut Plan<'_>, call: &Call, sel: [u8; 4], v: &LiquidVault) -> Verdict {
    use IBoringOnChainQueue::*;
    filters::no_value(call)?;
    let (asset_out, shares, discount, secs) = match sel {
        requestOnChainWithdrawCall::SELECTOR => {
            let c = decode::<requestOnChainWithdrawCall>(call)?;
            (c.assetOut, c.amountOfShares, c.discount, c.secondsToDeadline)
        }
        requestOnChainWithdrawWithPermitCall::SELECTOR => {
            let c = decode::<requestOnChainWithdrawWithPermitCall>(call)?;
            (c.assetOut, c.amountOfShares, c.discount, c.secondsToDeadline)
        }
        cancelOnChainWithdrawCall::SELECTOR => {
            let r = decode::<cancelOnChainWithdrawCall>(call)?.request;
            plan.recipient(r.user, "withdraw request user")?;
            plan.note(format!("cancel a {} withdraw request", v.name));
            return Ok(());
        }
        replaceOnChainWithdrawCall::SELECTOR => {
            let c = decode::<replaceOnChainWithdrawCall>(call)?;
            plan.recipient(c.oldRequest.user, "withdraw request user")?;
            queue_bounds(c.discount, c.secondsToDeadline.to::<u32>())?;
            plan.note(format!("replace a {} withdraw request", v.name));
            return Ok(());
        }
        _ => {
            return filters::selector(
                call,
                &[
                    requestOnChainWithdrawCall::SELECTOR,
                    requestOnChainWithdrawWithPermitCall::SELECTOR,
                    cancelOnChainWithdrawCall::SELECTOR,
                    replaceOnChainWithdrawCall::SELECTOR,
                ],
            );
        }
    };
    if !v.withdraw_assets.contains(&asset_out) {
        return Err(reject(
            "etherfi_unknown_asset",
            format!("{} doesn't pay out {asset_out}", v.name),
        ));
    }
    queue_bounds(discount, secs.to::<u32>())?;
    let shares = U256::from(shares);
    nonzero(shares, "withdraw shares")?;
    // The queue records `msg.sender` as the request's user: the solver pays you later.
    plan.spend_erc20(v.vault, shares);
    plan.note(format!(
        "request a {} withdrawal of {shares} shares to {asset_out}",
        v.name
    ));
    Ok(())
}

impl EtherFi {
    fn inspect_typed_data(&self, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
        let Some(p) = typed_data::erc20_permit(td)? else {
            return Err(reject(
                codes::TYPED_DATA,
                format!("ether.fi never asks to sign {}", td.primary_type()),
            ));
        };
        let spenders = spenders_for(p.token);
        if spenders.is_empty() {
            return Err(reject(
                codes::TYPED_DATA,
                format!("a permit for {}, which isn't a token ether.fi uses", p.token),
            ));
        }
        typed_data::check_domain(td, req.chain_id, &[p.token])?;
        typed_data::check_erc20_permit(&p, req.account, req.now, &spenders, MAX_PERMIT_DEADLINE)?;
        let mut insp = Inspection::default();
        insp.note(format!("permit {} on {} for {}", p.value, p.token, p.spender));
        Ok(insp)
    }
}

impl AppPolicy for EtherFi {
    fn id(&self) -> &'static str {
        "etherfi"
    }

    fn chains(&self) -> Vec<u64> {
        CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        filters::chain(req.chain_id, CHAINS)?;
        match &req.action {
            Action::Transactions { calls } => {
                let mut plan = Plan {
                    account: req.account,
                    referrals: &self.referrals,
                    insp: Inspection {
                        simulate: true,
                        ..Default::default()
                    },
                    data: AppData::default(),
                };
                plan.insp.expect.counterparties.extend(counterparties());
                // Some tokens emit `Approval` when a contract pulls them.
                plan.insp.expect.spenders.extend(all_spenders());
                for call in calls {
                    self.inspect_call(&mut plan, call)?;
                }
                let mut insp = plan.insp;
                insp.app_data = serde_json::to_value(&plan.data).expect("serializable");
                Ok(insp)
            }
            Action::TypedData(td) => self.inspect_typed_data(req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        if !sim.success {
            return flows::check(req.account, &insp.expect, sim);
        }
        let data: AppData = serde_json::from_value(insp.app_data.clone()).unwrap_or_default();
        let me = req.account;
        let gained = |a: Asset| sim.delta(me, a).is_positive();
        for g in &data.gains {
            let ok = match *g {
                Gain::Native => gained(Asset::Native),
                Gain::Erc20(token) => gained(Asset::Erc20 { token }),
                Gain::Nft(c) => sim.deltas.get(&me).is_some_and(|m| {
                    m.iter().any(|(a, d)| {
                        matches!(a, Asset::Erc721 { token, .. } if *token == c) && d.is_positive()
                    })
                }),
                Gain::NativeOrStEth => {
                    gained(Asset::Native) || gained(Asset::Erc20 { token: STETH })
                }
            };
            if !ok {
                return Err(reject(
                    codes::UNEXPECTED_FLOW,
                    format!("you wouldn't receive the {g:?} this request is for"),
                ));
            }
        }
        let mut expect = insp.expect.clone();
        if data.redemption {
            // The exit fee's treasury share, in eETH, against what you receive (ETH or stETH,
            // both 1:1 with eETH in the redemption).
            let fee = sim.delta(TREASURY, Asset::Erc20 { token: EETH });
            if fee.is_positive() {
                let out = [Asset::Native, Asset::Erc20 { token: STETH }]
                    .into_iter()
                    .map(|a| sim.delta(me, a))
                    .filter(|d| d.is_positive())
                    .fold(I256::ZERO, |a, b| a + b)
                    .unsigned_abs();
                let fee = fee.unsigned_abs();
                if fee * U256::from(10_000)
                    > (fee + out) * U256::from(MAX_EXIT_FEE_BPS) + U256::from(10_000)
                {
                    return Err(reject(
                        codes::UNEXPECTED_FLOW,
                        format!("the treasury takes {fee} of {out}, more than the 5% exit fee cap"),
                    ));
                }
                expect.counterparties.insert(TREASURY);
            }
        }
        flows::check(me, &expect, sim)
    }
}

#[cfg(test)]
mod tests;
