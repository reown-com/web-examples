//! Lido deployments, per chain. Every address is copied from Lido's own sources and was checked
//! on-chain (each contract's view functions return its siblings below):
//!
//! - Ethereum core contracts and L2 tokens: https://docs.lido.fi/deployed-contracts/
//! - The contracts stake.lido.fi itself calls, including the wstETH referral staker and the L2
//!   fast-stake receivers: the widget's network files,
//!   https://github.com/lidofinance/ethereum-staking-widget/tree/main/networks
//!   (`mainnet.json`, `l2/optimism.json`, `l2/unichain.json`, `l2/base.json`,
//!   `l2/arbitrum.json`, `l2/linea.json`; read at commit 96025043).
//!
//! A contract missing here is refused (fail closed).

use {
    crate::chains::{ARBITRUM, BASE, ETHEREUM, OPTIMISM, UNICHAIN},
    alloy::primitives::{Address, address},
};

/// Linea mainnet (not in the shared chain list).
pub const LINEA: u64 = 59144;

/// Chains the policy signs on.
pub const CHAINS: &[u64] = &[ETHEREUM, OPTIMISM, UNICHAIN, BASE, ARBITRUM, LINEA];

/// Lido on Ethereum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct L1 {
    /// Lido / stETH proxy: `submit(referral)`, the stETH token. Its EIP-712 domain (for permits)
    /// names stETH itself as `verifyingContract` (`eip712Domain()`, served by the
    /// EIP712StETH helper 0x8F73e4C2A6D852bb4ab2A45E6a9CF5715b3228B7).
    pub steth: Address,
    /// wstETH: `wrap`, `unwrap`, and `receive()` (stake ETH straight into wstETH).
    pub wsteth: Address,
    /// WithdrawalQueueERC721 proxy: withdrawal requests (unstETH NFTs) and claims.
    pub withdrawal_queue: Address,
    /// WstETHReferralStaker: `stakeETH(referral)`, the widget's ETH → wstETH wrap.
    pub referral_staker: Address,
    /// WETH, unwrapped by the widget before a WETH stake.
    pub weth: Address,
}

/// Lido's contracts on an L2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct L2 {
    /// Bridged wstETH.
    pub wsteth: Address,
    /// Rebasable stETH on the L2 (Optimism, Unichain): `wrap(wstETH)` / `unwrap(stETH)`.
    pub steth: Option<Address>,
    /// Fast-stake receiver: `fastStakeReferral(token, amount, minAmountOut, referral)` pays
    /// wstETH from Lido's liquidity pool (Optimism, Base, Arbitrum, Linea).
    pub staking_receiver: Option<Address>,
    /// The pool the receiver pays wstETH from (`getOraclePool()`).
    pub oracle_pool: Option<Address>,
    /// The receiver's `WNATIVE` (also its `TOKEN`): WETH on the chain.
    pub weth: Option<Address>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deployment {
    L1(L1),
    L2(L2),
}

/// `getOraclePool()` of every fast-stake receiver.
const ORACLE_POOL: Address = address!("ac143bF41BBA4a8014b4Ef5a5F46b39a36AE40A8");
/// The fast-stake receiver on Optimism, Base and Linea (same CREATE2 address).
const RECEIVER: Address = address!("328de900860816d29D1367F6903a24D8ed40C997");

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    Some(match chain_id {
        ETHEREUM => Deployment::L1(L1 {
            steth: address!("ae7ab96520DE3A18E5e111B5EaAb095312D7fE84"),
            wsteth: address!("7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0"),
            withdrawal_queue: address!("889edC2eDab5f40e902b864aD4d7AdE8E412F9B1"),
            referral_staker: address!("a88f0329C2c4ce51ba3fc619BBf44efE7120Dd0d"),
            weth: address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"),
        }),
        OPTIMISM => Deployment::L2(L2 {
            wsteth: address!("1F32b1c2345538c0c6f582fCB022739c4A194Ebb"),
            steth: Some(address!("76A50b8c7349cCDDb7578c6627e79b5d99D24138")),
            staking_receiver: Some(RECEIVER),
            oracle_pool: Some(ORACLE_POOL),
            weth: Some(address!("4200000000000000000000000000000000000006")),
        }),
        UNICHAIN => Deployment::L2(L2 {
            wsteth: address!("c02fE7317D4eb8753a02c35fe019786854A92001"),
            steth: Some(address!("81f2508AAC59757EF7425DDc9717AB5c2AA0A84F")),
            staking_receiver: None,
            oracle_pool: None,
            weth: None,
        }),
        BASE => Deployment::L2(L2 {
            wsteth: address!("c1CBa3fCea344f92D9239c08C0568f6F2F0ee452"),
            steth: None,
            staking_receiver: Some(RECEIVER),
            oracle_pool: Some(ORACLE_POOL),
            weth: Some(address!("4200000000000000000000000000000000000006")),
        }),
        ARBITRUM => Deployment::L2(L2 {
            wsteth: address!("5979D7b546E38E414F7E9822514be443A4800529"),
            steth: None,
            staking_receiver: Some(address!("72229141D4B016682d3618ECe47c046f30Da4AD1")),
            oracle_pool: Some(ORACLE_POOL),
            weth: Some(address!("82aF49447D8a07e3bd95BD0d56f35241523fBab1")),
        }),
        LINEA => Deployment::L2(L2 {
            wsteth: address!("B5beDd42000b71FddE22D3eE8a79Bd49A568fC8F"),
            steth: None,
            staking_receiver: Some(RECEIVER),
            oracle_pool: Some(ORACLE_POOL),
            weth: Some(address!("e5D7C2a44FfDDf6b295A15c148167daaAf5Cf34f")),
        }),
        _ => return None,
    })
}

/// stake.lido.fi's own referral when the link carries none (`LIDO_ADDRESS` in the widget's
/// `config/groups/stake.ts`), and the one its IPFS build uses (`config/groups/ipfs.ts`).
pub const DEFAULT_REFERRALS: &[Address] = &[
    Address::ZERO,
    address!("11d00000000000000000000000000000000011d0"),
    address!("74d6e4Fd83A0b5623BDE3B2dF9a9A7F31fE02325"),
];
