//! Spark (app.spark.fi) deployments. Every address is from Spark's own registry,
//! https://github.com/sparkdotfi/spark-address-registry (`src/Ethereum.sol`, `src/SparkLend.sol`,
//! `src/<Chain>.sol`), names in comments. SparkLend reserve underlyings are each spToken's
//! `UNDERLYING_ASSET_ADDRESS()`.

use {
    crate::{
        apps::{
            aave::addresses::{Market, Reserve},
            sky::addresses::{Farm, Psm3, Savings, SavingsKind},
        },
        chains::{ARBITRUM, BASE, ETHEREUM, OPTIMISM, UNICHAIN},
    },
    alloy::primitives::{Address, address},
};

const fn r(symbol: &'static str, underlying: Address, a_token: Address, v_token: Address, stata: Option<Address>) -> Reserve {
    Reserve { symbol, underlying, a_token, v_token, stata }
}

const fn sv(vault: Address, asset: Address, kind: SavingsKind, name: &'static str) -> Savings {
    Savings { vault, asset, kind, name }
}

#[derive(Debug, Clone)]
pub struct Deployment {
    pub chain_id: u64,
    /// SparkLend (an Aave v3 fork): `POOL`, `WETH_GATEWAY`, `*_SPTOKEN`, `*_DEBT_TOKEN`.
    pub lend: Option<Market>,
    pub savings: &'static [Savings],
    pub farms: &'static [Farm],
    /// `USER_ACTIONS_PSM_VARIANT1`, with the PSM wrapper, its pocket and sUSDS it uses.
    pub psm_actions: Option<PsmActions>,
    /// `SPARK_REWARDS`, `POINTS_REWARDS`.
    pub rewards: &'static [Address],
    /// `STSPK` (Symbiotic vault) and `SPK`.
    pub stspk: Option<(Address, Address)>,
    pub psm3: Option<Psm3>,
}

#[derive(Debug, Clone, Copy)]
pub struct PsmActions {
    pub actions: Address,
    pub usdc: Address,
    pub susds: Address,
    pub psm_wrapper: Address,
    pub pocket: Address,
    pub lite_psm: Address,
}

impl Deployment {
    pub fn savings(&self, a: Address) -> Option<&Savings> {
        self.savings.iter().find(|s| s.vault == a)
    }

    pub fn spenders(&self) -> Vec<Address> {
        let mut s: Vec<Address> = self.savings.iter().map(|v| v.vault).chain(self.farms.iter().map(|f| f.farm)).collect();
        if let Some(m) = &self.lend {
            s.extend(m.spenders());
        }
        s.extend(self.psm_actions.map(|p| p.actions));
        s.extend(self.stspk.map(|s| s.0));
        s.extend(self.psm3.as_ref().map(|p| p.psm));
        s
    }
}

pub const CHAINS: &[u64] = &[ETHEREUM, OPTIMISM, UNICHAIN, BASE, ARBITRUM];

const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const USDS: Address = address!("dC035D45d973E3EC169d2276DDab16f1e407384F");
const SUSDS: Address = address!("a3931d71877C0E7a3148CB7Eb4463524FEc27fbD");

const ETHEREUM_SAVINGS: &[Savings] = &[
    // SDAI, SUSDS, SUSDC, SPARK_VAULT_V2_SPUSDC / SPUSDT / SPETH / SPPYUSD
    sv(address!("83F20F44975D03b1b09e64809B757c47f942BEeA"), address!("6B175474E89094C44Da98b954EedeAC495271d0F"), SavingsKind::Erc4626, "sDAI"),
    sv(SUSDS, USDS, SavingsKind::Referral, "sUSDS"),
    sv(address!("Bc65ad17c5C0a2A4D159fa5a503f4992c7B545FE"), USDC, SavingsKind::Usdc, "sUSDC"),
    sv(address!("28B3a8fb53B741A8Fd78c0fb9A6B2393d896a43d"), USDC, SavingsKind::Referral, "spUSDC"),
    sv(address!("e2e7a17dFf93280dec073C995595155283e3C372"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), SavingsKind::Referral, "spUSDT"),
    sv(address!("fE6eb3b609a7C8352A241f7F3A21CEA4e9209B8f"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), SavingsKind::Referral, "spETH"),
    sv(address!("80128DbB9f07b93DDE62A6daeadb69ED14a7D354"), address!("6c3ea9036406852006290770BEdFcAbA0e23A0e8"), SavingsKind::Referral, "spPYUSD"),
];

// SPARK_REWARDS, POINTS_REWARDS
const ETHEREUM_REWARDS: &[Address] = &[address!("baf21A27622Db71041Bd336a573DDEdC8eB65122"), address!("e9eaE48Ed66C63fD4D12e315BC7d31Aacd89a909")];

// USDS_SPK_FARM
const ETHEREUM_FARMS: &[Farm] = &[Farm { farm: address!("173e314C7635B45322cd8Cb14f44b312e079F3af"), staking: USDS, name: "USDS → SPK" }];

// Layer 2 `SUSDC` (UsdcVaultL2) and `USDC`.
const BASE_SUSDC: &[Savings] = &[sv(address!("3128a0F7f0ea68E7B7c9B00AFa7E41045828e858"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), SavingsKind::Usdc, "sUSDC")];
const ARBITRUM_SUSDC: &[Savings] = &[sv(address!("940098b108fB7D0a7E374f6eDED7760787464609"), address!("af88d065e77c8cC2239327C5EDb3A432268e5831"), SavingsKind::Usdc, "sUSDC")];
const OPTIMISM_SUSDC: &[Savings] = &[sv(address!("CF9326e24EBfFBEF22ce1050007A43A3c0B6DB55"), address!("0b2C639c533813f4Aa9D7837CAf62653d097Ff85"), SavingsKind::Usdc, "sUSDC")];
const UNICHAIN_SUSDC: &[Savings] = &[sv(address!("14d9143BEcC348920b68D123687045db49a016C6"), address!("078D782b760474a361dDA0AF3839290b0EF57AD6"), SavingsKind::Usdc, "sUSDC")];

const SPARKLEND: Market = Market {
    name: "SparkLend",
    pool: address!("C13e21B648A5Ee794902342038FF3aDAB66BE987"),
    gateway: Some(address!("BD7D6a9ad7865463DE44B05F04559f65e3B11704")),
    swap_collateral_adapter: None,
    repay_with_collateral_adapter: None,
    debt_swap_adapter: None,
    withdraw_swap_adapter: None,
    incentives: None,
    reserves: SPARKLEND_RESERVES,
};

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    let l2 = |psm, usdc, usds, susds, susdc| Deployment {
        chain_id,
        lend: None,
        savings: susdc,
        farms: &[],
        psm_actions: None,
        rewards: &[],
        stspk: None,
        psm3: Some(Psm3 { psm, assets: [usdc, usds, susds] }),
    };
    Some(match chain_id {
        ETHEREUM => Deployment {
            chain_id,
            lend: Some(SPARKLEND),
            savings: ETHEREUM_SAVINGS,
            farms: ETHEREUM_FARMS,
            psm_actions: Some(PsmActions {
                actions: address!("d0A61F2963622e992e6534bde4D52fd0a89F39E0"),
                usdc: USDC,
                susds: SUSDS,
                // The actions' `psm()` (Sky's WRAPPER_USDS_LITE_PSM_USDC_A), its pocket and Lite PSM.
                psm_wrapper: address!("A188EEC8F81263234dA3622A406892F3D630f98c"),
                pocket: address!("37305B1cD40574E4C5Ce33f8e8306Be057fD7341"),
                lite_psm: address!("f6e72Db5454dd049d0788e411b06CfAF16853042"),
            }),
            rewards: ETHEREUM_REWARDS,
            stspk: Some((address!("c6132FAF04627c8d05d6E759FAbB331Ef2D8F8fD"), address!("c20059e0317DE91738d13af027DfC4a50781b066"))),
            psm3: None,
        },
        BASE => l2(
            address!("1601843c5E9bC251A3272907010AFa41Fa18347E"),
            address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"),
            address!("820C137fa70C8691f0e44Dc420a5e53c168921Dc"),
            address!("5875eEE11Cf8398102FdAd704C9E96607675467a"),
            BASE_SUSDC,
        ),
        ARBITRUM => l2(
            address!("2B05F8e1cACC6974fD79A673a341Fe1f58d27266"),
            address!("af88d065e77c8cC2239327C5EDb3A432268e5831"),
            address!("6491c05A82219b8D1479057361ff1654749b876b"),
            address!("dDb46999F8891663a8F2828d25298f70416d7610"),
            ARBITRUM_SUSDC,
        ),
        OPTIMISM => l2(
            address!("e0F9978b907853F354d79188A3dEfbD41978af62"),
            address!("0b2C639c533813f4Aa9D7837CAf62653d097Ff85"),
            address!("4F13a96EC5C4Cf34e442b46Bbd98a0791F20edC3"),
            address!("b5B2dc7fd34C249F4be7fB1fCea07950784229e0"),
            OPTIMISM_SUSDC,
        ),
        UNICHAIN => l2(
            address!("7b42Ed932f26509465F7cE3FAF76FfCe1275312f"),
            address!("078D782b760474a361dDA0AF3839290b0EF57AD6"),
            address!("7E10036Acc4B56d4dFCa3b77810356CE52313F9C"),
            address!("A06b10Db9F390990364A3984C04FaDf1c13691b5"),
            UNICHAIN_SUSDC,
        ),
        _ => return None,
    })
}

/// `SparkLend.sol` `*_SPTOKEN` / `*_DEBT_TOKEN`.
const SPARKLEND_RESERVES: &[Reserve] = &[
    r("CBBTC", address!("cbB7C0000aB88B473b1f5aFd9ef808440eed33Bf"), address!("b3973D459df38ae57797811F2A1fd061DA1BC123"), address!("661fE667D2103eb52d3632a3eB2cAbd123F27938"), None),
    r("DAI", address!("6B175474E89094C44Da98b954EedeAC495271d0F"), address!("4DEDf26112B3Ec8eC46e7E31EA5e123490B05B8B"), address!("f705d2B7e92B3F38e6ae7afaDAA2fEE110fE5914"), None),
    r("EZETH", address!("bf5495Efe5DB9ce00f80364C8B423567e58d2110"), address!("B131cD463d83782d4DE33e00e35EF034F0869bA1"), address!("B0B14Dd477E6159B4F3F210cF45F0954F57c0FAb"), None),
    r("GNO", address!("6810e776880C02933D47DB1b9fc05908e5386b96"), address!("7b481aCC9fDADDc9af2cBEA1Ff2342CB1733E50F"), address!("57a2957651DA467fCD4104D749f2F3684784c25a"), None),
    r("LBTC", address!("8236a87084f8B84306f72007F36F2618A5634494"), address!("a9d4EcEBd48C282a70CfD3c469d6C8F178a5738E"), address!("096bdDFEE63F44A97cC6D2945539Ee7C8f94637D"), None),
    r("PYUSD", address!("6c3ea9036406852006290770BEdFcAbA0e23A0e8"), address!("779224df1c756b4EDD899854F32a53E8c2B2ce5d"), address!("3357D2DB7763D6Cd3a99f0763EbF87e0096D95f9"), None),
    r("RETH", address!("ae78736Cd615f374D3085123A210448E74Fc6393"), address!("9985dF20D7e9103ECBCeb16a84956434B6f06ae8"), address!("Ba2C8F2eA5B56690bFb8b709438F049e5Dd76B96"), None),
    r("RLUSD", address!("8292Bb45bf1Ee4d140127049757C2E0fF06317eD"), address!("59275Fb72c8004F44BA44432e25082932Fd677f1"), address!("5cf1eaf763e8CE5F949bEa9a0Cd051e8db252D5B"), None),
    r("RSETH", address!("A1290d69c65A6Fe4DF752f95823fae25cB99e5A7"), address!("856f1Ea78361140834FDCd0dB0b08079e4A45062"), address!("c528F0C91CFAE4fd86A68F6Dfd4d7284707Bec68"), None),
    r("SDAI", address!("83F20F44975D03b1b09e64809B757c47f942BEeA"), address!("78f897F0fE2d3B5690EbAe7f19862DEacedF10a7"), address!("aBc57081C04D921388240393ec4088Aa47c6832B"), None),
    r("SUSDS", address!("a3931d71877C0E7a3148CB7Eb4463524FEc27fbD"), address!("6715bc100A183cc65502F05845b589c1919ca3d3"), address!("4e89b83f426fED3f2EF7Bb2d7eb5b53e288e1A13"), None),
    r("TBTC", address!("18084fbA666a33d37592fA2633fD49a74DD93a88"), address!("ce6Ca9cDce00a2b0c0d1dAC93894f4Bd2c960567"), address!("764591dC9ba21c1B92049331b80b6E2a2acF8B17"), None),
    r("USDC", address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), address!("377C3bd93f2a2984E1E7bE6A5C22c525eD4A4815"), address!("7B70D04099CB9cfb1Db7B6820baDAfB4C5C70A67"), None),
    r("USDG", address!("e343167631d89B6Ffc58B88d6b7fB0228795491D"), address!("6f335538257ef440F3c51e925a5C820f722a1F9F"), address!("4Eb8Bf7d764D6B243a41c167dcF0E2A08C88ff3F"), None),
    r("USDS", address!("dC035D45d973E3EC169d2276DDab16f1e407384F"), address!("C02aB1A5eaA8d1B114EF786D9bde108cD4364359"), address!("8c147debea24Fb98ade8dDa4bf142992928b449e"), None),
    r("USDT", address!("dAC17F958D2ee523a2206206994597C13D831ec7"), address!("e7dF13b8e3d6740fe17CBE928C7334243d86c92f"), address!("529b6158d1D2992E3129F7C69E81a7c677dc3B12"), None),
    r("WBTC", address!("2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599"), address!("4197ba364AE6698015AE5c1468f54087602715b2"), address!("f6fEe3A8aC8040C3d6d81d9A4a168516Ec9B51D2"), None),
    r("WEETH", address!("Cd5fE23C85820F7B72D0926FC9b05b43E359b7ee"), address!("3CFd5C0D4acAA8Faee335842e4f31159fc76B008"), address!("c2bD6d2fEe70A0A73a33795BdbeE0368AeF5c766"), None),
    r("WETH", address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), address!("59cD1C87501baa753d0B5B5Ab5D8416A45cD71DB"), address!("2e7576042566f8D6990e07A1B61Ad1efd86Ae70d"), None),
    r("WSTETH", address!("7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0"), address!("12B54025C112Aa61fAce2CDB7118740875A566E9"), address!("d5c3E3B566a42A6110513Ac7670C1a86D76E13E6"), None),
];
