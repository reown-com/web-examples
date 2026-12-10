//! Uniswap deployments, per chain. Every address here is copied from Uniswap's own sources:
//!
//! - Universal Router: https://github.com/Uniswap/universal-router/tree/main/deploy-addresses
//!   (`<chain>.json`: `UniversalRouterV1_2_V2Support`, `UniversalRouterV2`, `UniversalRouterV2_1_1`,
//!   `UniversalRouterV2_1_2`), and https://docs.uniswap.org/contracts/v4/deployments
//! - v4 PoolManager, PositionManager: https://docs.uniswap.org/contracts/v4/deployments
//! - v3 UniswapV3Factory, NonfungiblePositionManager:
//!   https://docs.uniswap.org/contracts/v3/reference/deployments/ (per-chain pages)
//! - v2 Factory: https://docs.uniswap.org/contracts/v2/reference/smart-contracts/v2-deployments
//! - UniswapX reactors: https://docs.uniswap.org/contracts/uniswapx/deployments
//! - Pool init code hashes: `@uniswap/v2-sdk` `INIT_CODE_HASH` and `@uniswap/v3-sdk`
//!   `POOL_INIT_CODE_HASH` (https://github.com/Uniswap/sdks)
//!
//! Re-check these when Uniswap deploys a new router: a router missing here is refused (fail
//! closed), never signed blind.

use {
    crate::chains::{self, ARBITRUM, BASE, ETHEREUM, OPTIMISM, POLYGON, UNICHAIN},
    alloy::primitives::{Address, B256, address, b256},
};

/// `@uniswap/v2-sdk` `INIT_CODE_HASH`: the same UniswapV2Pair bytecode on every chain listed.
pub const V2_INIT_CODE_HASH: B256 = b256!("96e8ac4277198ff8b6f785478aa9a39f403cb768dd02cbee326c3e7da348845f");
/// `@uniswap/v3-sdk` `POOL_INIT_CODE_HASH` (every chain here; zkSync differs and isn't listed).
pub const V3_POOL_INIT_CODE_HASH: B256 = b256!("e34f199b19b2b4f47f68442619d555527d244f78a3297ea89325f843f87b8b54");
/// v3 fee tiers (`@uniswap/v3-sdk` `FeeAmount`).
pub const V3_FEE_TIERS: &[u32] = &[100, 200, 300, 400, 500, 3000, 10000];

/// The Universal Router's input encoding changed between versions; the policy decodes each
/// router with its own layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RouterVersion {
    /// v1.2: v2 and v3 swaps, no v4.
    V1_2,
    /// v2.0: adds v4 (`V4_SWAP`, position manager calls). v4 swap params without per-hop prices.
    V2_0,
    /// v2.1.x: v4 swap params carry `minHopPriceX36`.
    V2_1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReactorKind {
    /// `ExclusiveDutchOrder` (v1).
    ExclusiveDutch,
    /// `V2DutchOrder`.
    DutchV2,
    /// `V3DutchOrder`.
    DutchV3,
    /// `PriorityOrder`.
    Priority,
}

impl ReactorKind {
    /// The Permit2 witness type the reactor's orders use.
    pub fn witness_type(self) -> &'static str {
        match self {
            Self::ExclusiveDutch => "ExclusiveDutchOrder",
            Self::DutchV2 => "V2DutchOrder",
            Self::DutchV3 => "V3DutchOrder",
            Self::Priority => "PriorityOrder",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Deployment {
    pub chain_id: u64,
    pub universal_routers: &'static [(Address, RouterVersion)],
    pub v2_factory: Option<Address>,
    pub v3_factory: Address,
    pub v3_position_manager: Address,
    pub v4_pool_manager: Address,
    pub v4_position_manager: Address,
    pub reactors: &'static [(Address, ReactorKind)],
    pub wrapped_native: Address,
}

impl Deployment {
    pub fn router_version(&self, a: Address) -> Option<RouterVersion> {
        self.universal_routers.iter().find(|(r, _)| *r == a).map(|(_, v)| *v)
    }

    pub fn routers(&self) -> impl Iterator<Item = Address> + '_ {
        self.universal_routers.iter().map(|(a, _)| *a)
    }

    pub fn reactor(&self, a: Address) -> Option<ReactorKind> {
        self.reactors.iter().find(|(r, _)| *r == a).map(|(_, k)| *k)
    }

    /// Every Uniswap contract on the chain that a user may approve or interact with.
    pub fn app_contracts(&self) -> Vec<Address> {
        let mut v: Vec<Address> = self.routers().collect();
        v.extend([chains::PERMIT2, self.v3_position_manager, self.v4_position_manager, self.v4_pool_manager]);
        v.extend(self.reactors.iter().map(|(a, _)| *a));
        v
    }
}

use RouterVersion::*;

const ETHEREUM_ROUTERS: &[(Address, RouterVersion)] = &[
    (address!("3fC91A3afd70395Cd496C647d5a6CC9D4B2b7FAD"), V1_2),
    (address!("66a9893cc07d91d95644aedd05d03f95e1dba8af"), V2_0),
    (address!("4C82D1fBFe28C977cBB58D8C7FF8FCF9F70a2cCA"), V2_1),
    (address!("23617e59A5925b2A4Bf75d73ff6711cD0b29De85"), V2_1),
];
const OPTIMISM_ROUTERS: &[(Address, RouterVersion)] = &[
    (address!("CB1355ff08Ab38bBCE60111F1bb2B784bE25D7e8"), V1_2),
    (address!("851116d9223fabed8e56c0e6b8ad0c31d98b3507"), V2_0),
    (address!("8B844f885672f333Bc0042cB669255f93a4C1E6b"), V2_1),
    (address!("C09255D86DB563cBc11C2fCf4a0C512e160111B4"), V2_1),
];
const POLYGON_ROUTERS: &[(Address, RouterVersion)] = &[
    (address!("ec7BE89e9d109e7e3Fec59c222CF297125FEFda2"), V1_2),
    (address!("1095692a6237d83c6a72f3f5efedb9a670c49223"), V2_0),
    (address!("8B844f885672f333Bc0042cB669255f93a4C1E6b"), V2_1),
    (address!("Dc264714F68d84CF29BC605589405E78bDBE7C9f"), V2_1),
];
const BASE_ROUTERS: &[(Address, RouterVersion)] = &[
    (address!("3fC91A3afd70395Cd496C647d5a6CC9D4B2b7FAD"), V1_2),
    (address!("6ff5693b99212da76ad316178a184ab56d299b43"), V2_0),
    (address!("FdF682F51FE81Aa4898F0AE2163d8A55c127fbC7"), V2_1),
    (address!("d6145b2D3F379919E8CdEda7B97e37c4b2Ca9c40"), V2_1),
];
const ARBITRUM_ROUTERS: &[(Address, RouterVersion)] = &[
    (address!("5E325eDA8064b456f4781070C0738d849c824258"), V1_2),
    (address!("a51afafe0263b40edaef0df8781ea9aa03e381a3"), V2_0),
    (address!("8B844f885672f333Bc0042cB669255f93a4C1E6b"), V2_1),
    (address!("2d01411773c8C24805306E89A41F7855C3c4Fe65"), V2_1),
];
const UNICHAIN_ROUTERS: &[(Address, RouterVersion)] = &[
    (address!("ef740bf23acae26f6492b10de645d6b98dc8eaf3"), V2_0),
    (address!("FdF682F51FE81Aa4898F0AE2163d8A55c127fbC7"), V2_1),
    (address!("D1b797D92d87B688193A2B976eFc8D577D204343"), V2_1),
];

use ReactorKind::*;

const ETHEREUM_REACTORS: &[(Address, ReactorKind)] = &[
    (address!("6000da47483062A0D734Ba3dc7576Ce6A0B645C4"), ExclusiveDutch),
    (address!("00000011F84B9aa48e5f8aA8B9897600006289Be"), DutchV2),
];
const ARBITRUM_REACTORS: &[(Address, ReactorKind)] = &[(address!("B274d5F4b833b61B340b654d600A864fB604a87c"), DutchV3)];
const BASE_REACTORS: &[(Address, ReactorKind)] = &[
    (address!("000000001Ec5656dcdB24D90DFa42742738De729"), Priority),
    (address!("000000008a8330B5d1F43A62Bf4C673A49f27ba0"), DutchV3),
];
const UNICHAIN_REACTORS: &[(Address, ReactorKind)] = &[(address!("000000005aF66799D1a6317714D66800f9CA1406"), DutchV3)];

/// The chains this example supports.
pub const CHAINS: &[u64] = &[ETHEREUM, OPTIMISM, POLYGON, UNICHAIN, BASE, ARBITRUM];

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    let wrapped_native = chains::wrapped_native(chain_id)?;
    Some(match chain_id {
        ETHEREUM => Deployment {
            chain_id,
            universal_routers: ETHEREUM_ROUTERS,
            v2_factory: Some(address!("5C69bEe701ef814a2B6a3EDD4B1652CB9cc5aA6f")),
            v3_factory: address!("1F98431c8aD98523631AE4a59f267346ea31F984"),
            v3_position_manager: address!("C36442b4a4522E871399CD717aBDD847Ab11FE88"),
            v4_pool_manager: address!("000000000004444c5dc75cB358380D2e3dE08A90"),
            v4_position_manager: address!("bd216513d74c8cf14cf4747e6aaa6420ff64ee9e"),
            reactors: ETHEREUM_REACTORS,
            wrapped_native,
        },
        OPTIMISM => Deployment {
            chain_id,
            universal_routers: OPTIMISM_ROUTERS,
            v2_factory: Some(address!("0c3c1c532F1e39EdF36BE9Fe0bE1410313E074Bf")),
            v3_factory: address!("1F98431c8aD98523631AE4a59f267346ea31F984"),
            v3_position_manager: address!("C36442b4a4522E871399CD717aBDD847Ab11FE88"),
            v4_pool_manager: address!("9a13f98cb987694c9f086b1f5eb990eea8264ec3"),
            v4_position_manager: address!("3c3ea4b57a46241e54610e5f022e5c45859a1017"),
            reactors: &[],
            wrapped_native,
        },
        POLYGON => Deployment {
            chain_id,
            universal_routers: POLYGON_ROUTERS,
            v2_factory: Some(address!("9e5A52f57b3038F1B8EeE45F28b3C1967e22799C")),
            v3_factory: address!("1F98431c8aD98523631AE4a59f267346ea31F984"),
            v3_position_manager: address!("C36442b4a4522E871399CD717aBDD847Ab11FE88"),
            v4_pool_manager: address!("67366782805870060151383f4bbff9dab53e5cd6"),
            v4_position_manager: address!("1ec2ebf4f37e7363fdfe3551602425af0b3ceef9"),
            reactors: &[],
            wrapped_native,
        },
        UNICHAIN => Deployment {
            chain_id,
            universal_routers: UNICHAIN_ROUTERS,
            v2_factory: Some(address!("1f98400000000000000000000000000000000002")),
            v3_factory: address!("1f98400000000000000000000000000000000003"),
            v3_position_manager: address!("943e6e07a7e8e791dafc44083e54041d743c46e9"),
            v4_pool_manager: address!("1f98400000000000000000000000000000000004"),
            v4_position_manager: address!("4529a01c7a0410167c5740c487a8de60232617bf"),
            reactors: UNICHAIN_REACTORS,
            wrapped_native,
        },
        BASE => Deployment {
            chain_id,
            universal_routers: BASE_ROUTERS,
            v2_factory: Some(address!("8909Dc15e40173Ff4699343b6eB8132c65e18eC6")),
            v3_factory: address!("33128a8fC17869897dcE68Ed026d694621f6FDfD"),
            v3_position_manager: address!("03a520b32C04BF3bEEf7BEb72E919cf822Ed34f1"),
            v4_pool_manager: address!("498581ff718922c3f8e6a244956af099b2652b2b"),
            v4_position_manager: address!("7c5f5a4bbd8fd63184577525326123b519429bdc"),
            reactors: BASE_REACTORS,
            wrapped_native,
        },
        ARBITRUM => Deployment {
            chain_id,
            universal_routers: ARBITRUM_ROUTERS,
            v2_factory: Some(address!("f1D7CC64Fb4452F05c498126312eBE29f30Fbcf9")),
            v3_factory: address!("1F98431c8aD98523631AE4a59f267346ea31F984"),
            v3_position_manager: address!("C36442b4a4522E871399CD717aBDD847Ab11FE88"),
            v4_pool_manager: address!("360e68faccca8ca495c1b759fd9eee466db9fb32"),
            v4_position_manager: address!("d88f38f930b7952f2db2432cb002e7abbf3dd869"),
            reactors: ARBITRUM_REACTORS,
            wrapped_native,
        },
        _ => return None,
    })
}
