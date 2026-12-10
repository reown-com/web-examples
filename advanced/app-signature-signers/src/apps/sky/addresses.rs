//! Sky (app.sky.money) deployments.
//!
//! - Ethereum: Sky's chainlog, https://chainlog.sky.money/api/mainnet/active.json (keys in
//!   comments: `DAI_USDS`, `MKR_SKY`, `SUSDS`, `STUSDS`, `WRAPPER_USDS_LITE_PSM_USDC_A`,
//!   `MCD_LITE_PSM_USDC_A`, `MCD_LITE_PSM_USDC_A_POCKET`, `MCD_ADM`, `REWARDS_*`, `LOCKSTAKE_*`).
//! - Layer 2 PSM3 and token addresses: Spark's address registry (`src/<Chain>.sol`) in
//!   https://github.com/sparkdotfi/spark-address-registry (`PSM3`, `USDC`, `USDS`, `SUSDS`).

use {
    crate::chains::{ARBITRUM, BASE, ETHEREUM, OPTIMISM, UNICHAIN},
    alloy::primitives::{Address, address},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavingsKind {
    /// Plain ERC-4626 (sDAI).
    Erc4626,
    /// ERC-4626 with `deposit` / `mint` overloads taking a `uint16 referral` (sUSDS, stUSDS,
    /// Spark Vaults V2).
    Referral,
    /// Spark's sUSDC: ERC-4626 with slippage-bounded overloads and `exit`.
    Usdc,
}

/// A savings vault: its share token, underlying asset and interface.
#[derive(Debug, Clone, Copy)]
pub struct Savings {
    pub vault: Address,
    pub asset: Address,
    pub kind: SavingsKind,
    pub name: &'static str,
}

/// A `StakingRewards` farm: staking token in, reward token out.
#[derive(Debug, Clone, Copy)]
pub struct Farm {
    pub farm: Address,
    pub staking: Address,
    pub name: &'static str,
}

#[derive(Debug, Clone)]
pub struct Lockstake {
    pub engine: Address,
    pub sky: Address,
    /// lsSKY: minted to your urn (or staked in its farm) for the SKY you lock.
    pub lssky: Address,
    pub usds: Address,
    pub farms: &'static [Address],
    /// `MCD_ADM` (Chief): vote delegates lock the SKY delegated to them there.
    pub chief: Address,
}

#[derive(Debug, Clone)]
pub struct Psm3 {
    pub psm: Address,
    pub assets: [Address; 3],
}

#[derive(Debug, Clone)]
pub struct Deployment {
    pub chain_id: u64,
    pub dai: Address,
    pub usds: Address,
    pub mkr: Address,
    pub sky: Address,
    pub dai_usds: Option<Address>,
    pub mkr_sky: Option<Address>,
    /// USDS wrapper of the USDC Lite PSM, its gem (USDC), the pocket holding the USDC and the
    /// Lite PSM (which takes the DAI the wrapper converts).
    pub psm_wrapper: Option<(Address, Address, Address, Address)>,
    pub savings: &'static [Savings],
    pub farms: &'static [Farm],
    pub lockstake: Option<Lockstake>,
    pub psm3: Option<Psm3>,
}

impl Deployment {
    pub fn savings(&self, a: Address) -> Option<&Savings> {
        self.savings.iter().find(|s| s.vault == a)
    }

    pub fn farm(&self, a: Address) -> Option<&Farm> {
        self.farms.iter().find(|f| f.farm == a)
    }

    /// Every contract the user may approve.
    pub fn spenders(&self) -> Vec<Address> {
        let mut s: Vec<Address> = self.savings.iter().map(|v| v.vault).chain(self.farms.iter().map(|f| f.farm)).collect();
        s.extend(self.dai_usds);
        s.extend(self.mkr_sky);
        s.extend(self.psm_wrapper.map(|p| p.0));
        s.extend(self.lockstake.as_ref().map(|l| l.engine));
        s.extend(self.psm3.as_ref().map(|p| p.psm));
        s
    }
}

pub const CHAINS: &[u64] = &[ETHEREUM, OPTIMISM, UNICHAIN, BASE, ARBITRUM];

pub const ETHEREUM_USDS: Address = address!("dC035D45d973E3EC169d2276DDab16f1e407384F");
const ETHEREUM_SKY: Address = address!("56072C95FAA701256059aa122697B133aDEd9279");

const ETHEREUM_SAVINGS: &[Savings] = &[
    // SUSDS, STUSDS
    Savings { vault: address!("a3931d71877C0E7a3148CB7Eb4463524FEc27fbD"), asset: ETHEREUM_USDS, kind: SavingsKind::Referral, name: "sUSDS" },
    Savings { vault: address!("99CD4Ec3f88A45940936F469E4bB72A2A701EEB9"), asset: ETHEREUM_USDS, kind: SavingsKind::Referral, name: "stUSDS" },
];

const ETHEREUM_FARMS: &[Farm] = &[
    // REWARDS_USDS_SKY, REWARDS_USDS_SPK, REWARDS_USDS_01 (Chronicle points), REWARDS_USDS_GROVE
    Farm { farm: address!("0650CAF159C5A49f711e8169D4336ECB9b950275"), staking: ETHEREUM_USDS, name: "USDS → SKY" },
    Farm { farm: address!("173e314C7635B45322cd8Cb14f44b312e079F3af"), staking: ETHEREUM_USDS, name: "USDS → SPK" },
    Farm { farm: address!("10ab606B067C9C461d8893c47C7512472E19e2Ce"), staking: ETHEREUM_USDS, name: "USDS → Chronicle points" },
    Farm { farm: address!("4E41488C19cD35EB4de3083Fc3e204854c75c86a"), staking: ETHEREUM_USDS, name: "USDS → GROVE" },
];

// REWARDS_LSSKY_SKY, REWARDS_LSSKY_SPK, REWARDS_LSSKY_USDS
const ETHEREUM_LOCKSTAKE_FARMS: &[Address] = &[
    address!("B44C2Fb4181D7Cb06bdFf34A46FdFe4a259B40Fc"),
    address!("99cBC0e4E6427F6939536eD24d1275B95ff77404"),
    address!("38E4254bD82ED5Ee97CD1C4278FAae748d998865"),
];

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    let l2 = |psm, usdc, usds, susds| Deployment {
        chain_id,
        dai: Address::ZERO,
        usds,
        mkr: Address::ZERO,
        sky: Address::ZERO,
        dai_usds: None,
        mkr_sky: None,
        psm_wrapper: None,
        savings: &[],
        farms: &[],
        lockstake: None,
        psm3: Some(Psm3 { psm, assets: [usdc, usds, susds] }),
    };
    Some(match chain_id {
        ETHEREUM => Deployment {
            chain_id,
            dai: address!("6B175474E89094C44Da98b954EedeAC495271d0F"),
            usds: ETHEREUM_USDS,
            mkr: address!("9f8F72aA9304c8B593d555F12eF6589cC3A579A2"),
            sky: ETHEREUM_SKY,
            dai_usds: Some(address!("3225737a9Bbb6473CB4a45b7244ACa2BeFdB276A")),
            mkr_sky: Some(address!("A1Ea1bA18E88C381C724a75F23a130420C403f9a")),
            psm_wrapper: Some((
                address!("A188EEC8F81263234dA3622A406892F3D630f98c"),
                address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"),
                address!("37305B1cD40574E4C5Ce33f8e8306Be057fD7341"),
                // MCD_LITE_PSM_USDC_A
                address!("f6e72Db5454dd049d0788e411b06CfAF16853042"),
            )),
            savings: ETHEREUM_SAVINGS,
            farms: ETHEREUM_FARMS,
            lockstake: Some(Lockstake {
                engine: address!("Ce01C90dE7FD1bcFa39e237FE6D8D9F569e8A6a3"),
                sky: ETHEREUM_SKY,
                lssky: address!("f9A9cfD3229E985B91F99Bc866d42938044FFa1C"),
                usds: ETHEREUM_USDS,
                farms: ETHEREUM_LOCKSTAKE_FARMS,
                chief: address!("929d9A1435662357F54AdcF64DcEE4d6b867a6f9"),
            }),
            psm3: None,
        },
        BASE => l2(
            address!("1601843c5E9bC251A3272907010AFa41Fa18347E"),
            address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"),
            address!("820C137fa70C8691f0e44Dc420a5e53c168921Dc"),
            address!("5875eEE11Cf8398102FdAd704C9E96607675467a"),
        ),
        ARBITRUM => l2(
            address!("2B05F8e1cACC6974fD79A673a341Fe1f58d27266"),
            address!("af88d065e77c8cC2239327C5EDb3A432268e5831"),
            address!("6491c05A82219b8D1479057361ff1654749b876b"),
            address!("dDb46999F8891663a8F2828d25298f70416d7610"),
        ),
        OPTIMISM => l2(
            address!("e0F9978b907853F354d79188A3dEfbD41978af62"),
            address!("0b2C639c533813f4Aa9D7837CAf62653d097Ff85"),
            address!("4F13a96EC5C4Cf34e442b46Bbd98a0791F20edC3"),
            address!("b5B2dc7fd34C249F4be7fB1fCea07950784229e0"),
        ),
        UNICHAIN => l2(
            address!("7b42Ed932f26509465F7cE3FAF76FfCe1275312f"),
            address!("078D782b760474a361dDA0AF3839290b0EF57AD6"),
            address!("7E10036Acc4B56d4dFCa3b77810356CE52313F9C"),
            address!("A06b10Db9F390990364A3984C04FaDf1c13691b5"),
        ),
        _ => return None,
    })
}
