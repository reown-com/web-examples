//! Curve's core contracts, per chain. Every address is copied from Curve's own sources:
//!
//! - Router NG and the deposit-and-stake zap: `curve-js` `src/constants/network_constants.ts`
//!   (`ALIASES_<CHAIN>.router` / `.deposit_and_stake`, what curve.finance calls), at
//!   https://github.com/curvefi/curve-js/blob/master/src/constants/network_constants.ts, and the
//!   router list in https://github.com/curvefi/curve-router-ng/blob/master/README.md.
//! - Meta zap NG, CRV, veCRV, Minter, GaugeController, fee distributors, crvUSD, scrvUSD:
//!   https://docs.curve.finance/user/deployments ("Contract Deployments"), cross-checked with
//!   `ALIASES_ETHEREUM` in `curve-js` and `curve-llamalend.js` `src/constants/aliases.ts`.
//! - crvUSD mint markets (controller, LLAMMA, collateral): `curve-llamalend.js`
//!   `src/constants/llammas.ts`, at
//!   https://github.com/curvefi/curve-llamalend.js/blob/main/src/constants/llammas.ts
//! - Router NG's special-swap tokens (`swap_type` 8: stETH, wstETH, frxETH, sfrxETH, wBETH): the
//!   router's own constants, https://github.com/curvefi/curve-router-ng/tree/master/contracts
//!
//! Pools, gauges and LlamaLend markets are permissionless and number in the thousands: they
//! come from Curve's API at startup (see [`super::registry`]), not from this file.

use {
    crate::chains::{ARBITRUM, BASE, ETHEREUM, OPTIMISM, POLYGON},
    alloy::primitives::{Address, address},
};

/// Chains the policy signs on.
pub const CHAINS: &[u64] = &[ETHEREUM, OPTIMISM, POLYGON, BASE, ARBITRUM];

/// The address Curve uses for the chain's native coin in pool `coins` and router routes.
pub const NATIVE: Address = address!("EeeeeEeeeEeEeeEeEeEeeEEEeeeeEeeeeeeeEEeE");

/// The `blockchainId` Curve's API uses for a chain.
pub fn api_chain(chain_id: u64) -> Option<&'static str> {
    Some(match chain_id {
        ETHEREUM => "ethereum",
        OPTIMISM => "optimism",
        POLYGON => "polygon",
        BASE => "base",
        ARBITRUM => "arbitrum",
        _ => return None,
    })
}

pub fn chain_of_api(name: &str) -> Option<u64> {
    CHAINS.iter().copied().find(|c| api_chain(*c) == Some(name))
}

/// A crvUSD mint market (or a LlamaLend market): the controller users call, the LLAMMA that
/// holds the collateral, and the two tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Market {
    pub controller: Address,
    pub amm: Address,
    /// The collateral token. [`NATIVE`] for the ETH market, which takes ETH and holds WETH.
    pub collateral: Address,
    /// What is borrowed: crvUSD for mint markets, the vault's asset for LlamaLend.
    pub borrowed: Address,
    /// The LlamaLend vault lenders deposit into (`None` for mint markets).
    pub vault: Option<Address>,
}

/// Contracts the policy knows on one chain.
#[derive(Debug, Clone)]
pub struct Core {
    /// Router NG (the one curve.finance calls).
    pub router: Address,
    /// `DepositAndStakeZap`: add liquidity and stake the LP in the gauge in one call.
    pub deposit_and_stake: Address,
    /// `MetaZapNG`: deposits of underlying coins into stableswap-ng metapools.
    pub meta_zap: Address,
    pub wrapped_native: Address,
    /// Tokens Router NG's `swap_type` 8 calls directly (wrap / stake / unstake).
    pub router_wrappers: Vec<Address>,
    /// Ethereum-only: the DAO and crvUSD.
    pub dao: Option<Dao>,
    /// crvUSD mint markets (Ethereum).
    pub mint_markets: Vec<Market>,
}

#[derive(Debug, Clone, Copy)]
pub struct Dao {
    pub crv: Address,
    pub voting_escrow: Address,
    pub minter: Address,
    pub gauge_controller: Address,
    /// Fee distributors veCRV holders claim from: 3CRV (old) and crvUSD.
    pub fee_distributors: [Address; 2],
    pub crvusd: Address,
    /// Savings crvUSD, an ERC-4626 vault of crvUSD.
    pub scrvusd: Address,
}

const CRVUSD: Address = address!("f939E0A03FB07F59A73314E73794Be0E57ac1b4E");

fn mint_market(controller: Address, amm: Address, collateral: Address) -> Market {
    Market {
        controller,
        amm,
        collateral,
        borrowed: CRVUSD,
        vault: None,
    }
}

pub fn core(chain_id: u64) -> Option<Core> {
    let wrapped_native = crate::chains::wrapped_native(chain_id)?;
    let (router, deposit_and_stake, meta_zap) = match chain_id {
        ETHEREUM => (
            // curve-js: `"router": "0x45312ea0…", // v1.2.0` (v1.1.0 is commented out).
            address!("45312ea0eFf7E09C83CBE249fa1d7598c4C8cd4e"),
            address!("56C526b0159a258887e0d79ec3a80dfb940d0cD7"),
            address!("DfeF1725Ab767f165171709C6d1E1A6247425fE0"),
        ),
        OPTIMISM => (
            address!("0DCDED3545D565bA3B19E683431381007245d983"),
            address!("37c5ab57AF7100Bdc9B668d766e193CCbF6614FD"),
            address!("07920E98a66e462C2Aa4c8fa6200bc68CA161ea0"),
        ),
        POLYGON => (
            address!("0DCDED3545D565bA3B19E683431381007245d983"),
            address!("37c5ab57AF7100Bdc9B668d766e193CCbF6614FD"),
            address!("4c7a5a5d57f98d362f1c00d7135f0da5b6f82227"),
        ),
        BASE => (
            address!("4f37A9d177470499A2dD084621020b023fcffc1F"),
            address!("69522fb5337663d3B4dFB0030b881c1A750Adb4f"),
            address!("3f445D38E820c010a7A6E33c5F80cBEBE6930f61"),
        ),
        ARBITRUM => (
            address!("2191718CD32d02B8E60BAdFFeA33E4B5DD9A0A0D"),
            address!("37c5ab57AF7100Bdc9B668d766e193CCbF6614FD"),
            address!("59AfCD3e931018dc493AA1d833B11bb5A0744906"),
        ),
        _ => return None,
    };
    let mut core = Core {
        router,
        deposit_and_stake,
        meta_zap,
        wrapped_native,
        router_wrappers: vec![wrapped_native],
        dao: None,
        mint_markets: Vec::new(),
    };
    if chain_id == ETHEREUM {
        core.router_wrappers.extend([
            // STETH_ADDRESS, WSTETH_ADDRESS, FRXETH_ADDRESS, SFRXETH_ADDRESS, WBETH_ADDRESS.
            address!("ae7ab96520DE3A18E5e111B5EaAb095312D7fE84"),
            address!("7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0"),
            address!("5E8422345238F34275888049021821E8E08CAa1f"),
            address!("ac3E018457B222d93114458476f3E3416Abbe38F"),
            address!("a2E3356610840701BDf5611a53974510Ae27E2e1"),
        ]);
        core.dao = Some(Dao {
            crv: address!("D533a949740bb3306d119CC777fa900bA034cd52"),
            voting_escrow: address!("5f3b5DfEb7B28CDbD7FAba78963EE202a494e2A2"),
            minter: address!("d061D61a4d941c39E5453435B6345Dc261C2fcE0"),
            gauge_controller: address!("2F50D538606Fa9EDD2B11E2446BEb18C9D5846bB"),
            fee_distributors: [
                address!("A464e6DCda8AC41e03616F95f4BC98a13b8922Dc"),
                address!("D16d5eC345Dd86Fb63C6a9C43c517210F1027914"),
            ],
            crvusd: CRVUSD,
            scrvusd: address!("0655977FEb2f289A4aB78af67BAB0d17aAb84367"),
        });
        // llammas.ts: sfrxeth, wsteth, wbtc, eth, sfrxeth2, tbtc.
        core.mint_markets = vec![
            mint_market(
                address!("8472A9A7632b173c8Cf3a86D3afec50c35548e76"),
                address!("136e783846ef68C8Bd00a3369F787dF8d683a696"),
                address!("ac3E018457B222d93114458476f3E3416Abbe38F"),
            ),
            mint_market(
                address!("100daa78fc509db39ef7d04de0c1abd299f4c6ce"),
                address!("37417b2238aa52d0dd2d6252d989e728e8f706e4"),
                address!("7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0"),
            ),
            mint_market(
                address!("4e59541306910ad6dc1dac0ac9dfb29bd9f15c67"),
                address!("e0438eb3703bf871e31ce639bd351109c88666ea"),
                address!("2260fac5e5542a773aa44fbcfedf7c193bc2c599"),
            ),
            mint_market(
                address!("a920de414ea4ab66b97da1bfe9e6eca7d4219635"),
                address!("1681195c176239ac5e72d9aebacf5b2492e0c4ee"),
                NATIVE,
            ),
            mint_market(
                address!("ec0820efafc41d8943ee8de495fc9ba8495b15cf"),
                address!("fa96ad0a9e64261db86950e2da362f5572c5c6fd"),
                address!("ac3e018457b222d93114458476f3e3416abbe38f"),
            ),
            mint_market(
                address!("1c91da0223c763d2e0173243eadaa0a2ea47e704"),
                address!("f9bd9da2427a50908c4c6d1599d8e62837c2bcb0"),
                address!("18084fba666a33d37592fa2633fd49a74dd93a88"),
            ),
        ];
    }
    Some(core)
}
