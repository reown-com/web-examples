//! Compound III (Comet) deployments, per chain. Every address is copied from Compound's own
//! deployment manifests, `roots.json` in each market's folder:
//! https://github.com/compound-finance/comet/tree/main/deployments/<network>/<market>/roots.json
//! (`comet`, `rewards`, `bulker`).
//!
//! A market missing here is refused (fail closed) until it's added.

use {
    crate::chains::{self, ARBITRUM, BASE, ETHEREUM, OPTIMISM, POLYGON, UNICHAIN},
    alloy::primitives::{Address, address},
};

#[derive(Debug, Clone)]
pub struct Deployment {
    pub chain_id: u64,
    /// Comet proxies and the market's name (`deployments/<network>/<market>`).
    pub comets: &'static [(Address, &'static str)],
    /// `CometRewards`.
    pub rewards: Address,
    /// Bulkers (`BaseBulker`, `MainnetBulker` on Ethereum, with stETH actions).
    pub bulkers: &'static [Address],
    pub wrapped_native: Address,
    /// stETH and wstETH, for the mainnet bulker's stETH actions.
    pub steth: Option<(Address, Address)>,
}

impl Deployment {
    pub fn is_comet(&self, a: Address) -> bool {
        self.comets.iter().any(|(c, _)| *c == a)
    }

    pub fn is_bulker(&self, a: Address) -> bool {
        self.bulkers.contains(&a)
    }
}

pub const CHAINS: &[u64] = &[ETHEREUM, OPTIMISM, UNICHAIN, POLYGON, BASE, ARBITRUM];

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    let wrapped_native = chains::wrapped_native(chain_id)?;
    let (comets, rewards, bulkers, steth) = match chain_id {
        ETHEREUM => (ETHEREUM_COMETS, address!("1B0e765F6224C21223AeA2af16c1C46E38885a40"), ETHEREUM_BULKERS, Some(ETHEREUM_STETH)),
        BASE => (BASE_COMETS, address!("123964802e6ABabBE1Bc9547D72Ef1B69B00A6b1"), BASE_BULKERS, None),
        ARBITRUM => (ARBITRUM_COMETS, address!("88730d254A2f7e6AC8388c3198aFd694bA9f7fae"), ARBITRUM_BULKERS, None),
        OPTIMISM => (OPTIMISM_COMETS, address!("443EA0340cb75a160F31A440722dec7b5bc3C2E9"), OPTIMISM_BULKERS, None),
        POLYGON => (POLYGON_COMETS, address!("45939657d1CA34A8FA39A924B71D28Fe8431e581"), POLYGON_BULKERS, None),
        UNICHAIN => (UNICHAIN_COMETS, address!("6f7D514bbD4aFf3BcD1140B7344b32f063dEe486"), UNICHAIN_BULKERS, None),
        _ => return None,
    };
    Some(Deployment { chain_id, comets, rewards, bulkers, wrapped_native, steth })
}

// Per chain: `roots.json` `comet` of each market, and the `bulker`. `rewards` is above.

const ETHEREUM_COMETS: &[(Address, &str)] = &[
    (address!("c3d688B66703497DAA19211EEdff47f25384cdc3"), "usdc"),
    (address!("A17581A9E3356d9A858b789D68B4d866e593aE94"), "weth"),
    (address!("3Afdc9BCA9213A35503b077a6072f3D0d5AB0840"), "usdt"),
    (address!("3D0bb1ccaB520A66e607822fC55BC921738fAFE3"), "wsteth"),
    (address!("5D409e56D886231aDAf00c8775665AD0f9897b56"), "usds"),
    (address!("e85Dc543813B8c2CFEaAc371517b925a166a9293"), "wbtc"),
];
/// mainnet/usdc (and weth, usdt, usds, wbtc) `bulker`; mainnet/wsteth `bulker`. Both are
/// `MainnetBulker`.
const ETHEREUM_BULKERS: &[Address] = &[address!("a397a8C2086C554B531c02E29f3291c9704B00c7"), address!("2c776041CCFe903071AF44aa147368a9c8EEA518")];
/// stETH (Lido) and wstETH, as wired into `MainnetBulker` (`steth()`, `wsteth()`).
const ETHEREUM_STETH: (Address, Address) = (address!("ae7ab96520DE3A18E5e111B5EaAb095312D7fE84"), address!("7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0"));

const BASE_COMETS: &[(Address, &str)] = &[
    (address!("b125E6687d4313864e53df431d5425969c15Eb2F"), "usdc"),
    (address!("9c4ec768c28520B50860ea7a15bd7213a9fF58bf"), "usdbc"),
    (address!("46e6b214b524310239732D51387075E0e70970bf"), "weth"),
    (address!("784efeB622244d2348d4F2522f8860B96fbEcE89"), "aero"),
    (address!("2c776041CCFe903071AF44aa147368a9c8EEA518"), "usds"),
];
const BASE_BULKERS: &[Address] = &[address!("78D0677032A35c63D142a48A2037048871212a8C")];

const ARBITRUM_COMETS: &[(Address, &str)] = &[
    (address!("9c4ec768c28520B50860ea7a15bd7213a9fF58bf"), "usdc"),
    (address!("A5EDBDD9646f8dFF606d7448e414884C7d905dCA"), "usdc.e"),
    (address!("d98Be00b5D27fc98112BdE293e487f8D4cA57d07"), "usdt"),
    (address!("6f7D514bbD4aFf3BcD1140B7344b32f063dEe486"), "weth"),
];
const ARBITRUM_BULKERS: &[Address] = &[address!("bdE8F31D2DdDA895264e27DD990faB3DC87b372d")];

const OPTIMISM_COMETS: &[(Address, &str)] = &[
    (address!("2e44e174f7D53F0212823acC11C01A11d58c5bCB"), "usdc"),
    (address!("995E394b8B2437aC8Ce61Ee0bC610D617962B214"), "usdt"),
    (address!("E36A30D249f7761327fd973001A32010b521b6Fd"), "weth"),
];
const OPTIMISM_BULKERS: &[Address] = &[address!("cb3643CC8294B23171272845473dEc49739d4Ba3")];

const POLYGON_COMETS: &[(Address, &str)] = &[
    (address!("F25212E676D1F7F89Cd72fFEe66158f541246445"), "usdc"),
    (address!("aeB318360f27748Acb200CE616E389A6C9409a07"), "usdt"),
];
const POLYGON_BULKERS: &[Address] = &[address!("59e242D352ae13166B4987aE5c990C232f7f7CD6")];

const UNICHAIN_COMETS: &[(Address, &str)] = &[
    (address!("2c7118c4C88B9841FCF839074c26Ae8f035f2921"), "usdc"),
    (address!("6C987dDE50dB1dcDd32Cd4175778C2a291978E2a"), "weth"),
];
const UNICHAIN_BULKERS: &[Address] = &[address!("58EbB8Db8b4FdF2dCbbB16E04c2F5b952963B514")];
