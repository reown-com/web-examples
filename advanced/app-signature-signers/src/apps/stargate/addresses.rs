//! Stargate V2 deployments, per chain.
//!
//! Sources:
//! - Pools, TokenMessaging, StargateStaking: Stargate's deployment files,
//!   https://github.com/stargate-protocol/stargate-v2/tree/main/packages/stg-evm-v2/deployments
//!   (`<chain>-mainnet/StargatePool*.json`, `TokenMessaging.json`, `StargateStaking.json`; each
//!   pool's token is its constructor argument there), also listed at
//!   https://stargateprotocol.gitbook.io/stargate/v2-developer-docs/technical-reference/mainnet-contracts.
//!   A pool's LP token is the contract the pool creates in its constructor (its first `CREATE`).
//! - LayerZero EndpointV2, SendUln302 and endpoint ids (EIDs): LayerZero's deployment metadata,
//!   https://metadata.layerzero-api.com/v1/metadata/deployments, also listed at
//!   https://docs.layerzero.network/v2/deployments/deployed-contracts.
//!
//! A pool missing here is refused (fail closed). Stargate V1 (the `Router`, `RouterETH` and V1
//! pools) isn't listed: Stargate's interface bridges through V2 only.

use {
    crate::chains::{ARBITRUM, AVALANCHE, BASE, BNB, ETHEREUM, OPTIMISM, POLYGON, UNICHAIN},
    alloy::primitives::{Address, address},
};

pub const CHAINS: &[u64] = &[ETHEREUM, OPTIMISM, BNB, UNICHAIN, POLYGON, BASE, ARBITRUM, AVALANCHE];

/// A Stargate pool: its token, or `None` for the native pool (ETH).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pool {
    pub address: Address,
    pub token: Option<Address>,
}

impl Pool {
    /// The LP token, created by the pool's constructor (nonce 1).
    pub fn lp_token(&self) -> Address {
        self.address.create(1)
    }
}

#[derive(Debug, Clone)]
pub struct Deployment {
    pub chain_id: u64,
    /// This chain's LayerZero endpoint id.
    pub eid: u32,
    pub pools: &'static [Pool],
    /// Stargate's messaging contract: bus fares and LayerZero fees pass through it.
    pub token_messaging: Address,
    /// StargateStaking (LP farming), where deployed.
    pub staking: Option<Address>,
    /// LayerZero EndpointV2 and its default send library, which collect the messaging fee.
    pub endpoint: Address,
    pub send_library: Address,
}

impl Deployment {
    pub fn pool(&self, a: Address) -> Option<Pool> {
        self.pools.iter().copied().find(|p| p.address == a)
    }

    pub fn pool_by_lp(&self, lp: Address) -> Option<Pool> {
        self.pools.iter().copied().find(|p| p.lp_token() == lp)
    }
}

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    Some(match chain_id {
        ETHEREUM => Deployment {
            chain_id,
            eid: 30101,
            pools: {
                const P: &[Pool] = &[
            Pool { address: address!("783129E4d7bA0Af0C896c239E57C06DF379aAE8c"), token: Some(address!("1aBaEA1f7C830bD89Acc67eC4af516284b1bC33c")) }, // StargatePoolEURC
            Pool { address: address!("cDafB1b2dB43f366E48e6F614b8DCCBFeeFEEcD3"), token: Some(address!("9e32b13ce7f2e80a01932b42553652e053d6ed8e")) }, // StargatePoolMETIS
            Pool { address: address!("77b2043768d28E9C9aB44E1aBfC95944bcE57931"), token: None }, // StargatePoolNative
            Pool { address: address!("c026395860Db2d07ee33e05fE50ed7bD583189C7"), token: Some(address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48")) }, // StargatePoolUSDC
            Pool { address: address!("933597a323Eb81cAe705C5bC29985172fd5A3973"), token: Some(address!("dAC17F958D2ee523a2206206994597C13D831ec7")) }, // StargatePoolUSDT
            Pool { address: address!("268Ca24DAefF1FaC2ed883c598200CcbB79E931D"), token: Some(address!("d5F7838F5C461fefF7FE49ea5ebaF7728bB0ADfa")) }, // StargatePoolmETH
                ];
                P
            },
            token_messaging: address!("6d6620eFa72948C5f68A3C8646d58C00d3f4A980"),
            staking: Some(address!("FF551fEDdbeDC0AeE764139cCD9Cb644Bb04A6BD")),
            endpoint: address!("1a44076050125825900e736c501f859c50fe728c"),
            send_library: address!("bb2ea70c9e858123480642cf96acbcce1372dce1"),
        },
        OPTIMISM => Deployment {
            chain_id,
            eid: 30111,
            pools: {
                const P: &[Pool] = &[
            Pool { address: address!("e8CDF27AcD73a434D661C84887215F7598e7d0d3"), token: None }, // StargatePoolNative
            Pool { address: address!("cE8CcA271Ebc0533920C83d39F417ED6A0abB7D0"), token: Some(address!("0b2c639c533813f4aa9d7837caf62653d097ff85")) }, // StargatePoolUSDC
            Pool { address: address!("19cFCE47eD54a88614648DC3f19A5980097007dD"), token: Some(address!("94b008aa00579c1307b0ef2c499ad98a8ce58e58")) }, // StargatePoolUSDT
                ];
                P
            },
            token_messaging: address!("F1fCb4CBd57B67d683972A59B6a7b1e2E8Bf27E6"),
            staking: Some(address!("FBb5A71025BEf1A8166C9BCb904a120AA17d6443")),
            endpoint: address!("1a44076050125825900e736c501f859c50fe728c"),
            send_library: address!("1322871e4ab09bc7f5717189434f97bbd9546e95"),
        },
        BNB => Deployment {
            chain_id,
            eid: 30102,
            pools: {
                const P: &[Pool] = &[
            Pool { address: address!("962Bd449E630b0d928f308Ce63f1A21F02576057"), token: Some(address!("8ac76a51cc950d9822d68b83fe1ad97b32cd580d")) }, // StargatePoolUSDC
            Pool { address: address!("138EB30f73BC423c6455C53df6D89CB01d9eBc63"), token: Some(address!("55d398326f99059fF775485246999027B3197955")) }, // StargatePoolUSDT
                ];
                P
            },
            token_messaging: address!("6E3d884C96d640526F273C61dfcF08915eBd7e2B"),
            staking: Some(address!("26727C78B0209d9E787b2f9ac8f0238B122a3098")),
            endpoint: address!("1a44076050125825900e736c501f859c50fe728c"),
            send_library: address!("9f8c645f2d0b2159767bd6e0839de4be49e823de"),
        },
        UNICHAIN => Deployment {
            chain_id,
            eid: 30320,
            pools: {
                const P: &[Pool] = &[
            Pool { address: address!("e9aBA835f813ca05E50A6C0ce65D0D74390F7dE7"), token: None }, // StargatePoolNative
                ];
                P
            },
            token_messaging: address!("B1EeAD6959cb5bB9B20417d6689922523B2B86C3"),
            staking: None,
            endpoint: address!("6f475642a6e85809b1c36fa62763669b1b48dd5b"),
            send_library: address!("c39161c743d0307eb9bcc9fef03eeb9dc4802de7"),
        },
        POLYGON => Deployment {
            chain_id,
            eid: 30109,
            pools: {
                const P: &[Pool] = &[
            Pool { address: address!("9Aa02D4Fae7F58b8E8f34c66E756cC734DAc7fe4"), token: Some(address!("3c499c542cef5e3811e1192ce70d8cc03d5c3359")) }, // StargatePoolUSDC
            Pool { address: address!("d47b03ee6d86Cf251ee7860FB2ACf9f91B9fD4d7"), token: Some(address!("c2132d05d31c914a87c6611c10748aeb04b58e8f")) }, // StargatePoolUSDT
                ];
                P
            },
            token_messaging: address!("6CE9bf8CDaB780416AD1fd87b318A077D2f50EaC"),
            staking: Some(address!("4694900bDbA99Edf07A2E46C4093f88F9106a90D")),
            endpoint: address!("1a44076050125825900e736c501f859c50fe728c"),
            send_library: address!("6c26c61a97006888ea9e4fa36584c7df57cd9da3"),
        },
        BASE => Deployment {
            chain_id,
            eid: 30184,
            pools: {
                const P: &[Pool] = &[
            Pool { address: address!("87Dd5A7481726a53C5Ac6b0D296F5846f95a72f2"), token: Some(address!("60a3e35cc302bfa44cb288bc5a4f316fdb1adb42")) }, // StargatePoolEURC
            Pool { address: address!("dc181Bd607330aeeBEF6ea62e03e5e1Fb4B6F7C7"), token: None }, // StargatePoolNative
            Pool { address: address!("27a16dc786820B16E5c9028b75B99F6f604b5d26"), token: Some(address!("833589fcd6edb6e08f4c7c32d4f71b54bda02913")) }, // StargatePoolUSDC
                ];
                P
            },
            token_messaging: address!("5634c4a5FEd09819E3c46D86A965Dd9447d86e47"),
            staking: Some(address!("DFc47DCeF7e8f9Ab19a1b8Af3eeCF000C7ea0B80")),
            endpoint: address!("1a44076050125825900e736c501f859c50fe728c"),
            send_library: address!("b5320b0b3a13cc860893e2bd79fcd7e13484dda2"),
        },
        ARBITRUM => Deployment {
            chain_id,
            eid: 30110,
            pools: {
                const P: &[Pool] = &[
            Pool { address: address!("A45B5130f36CDcA45667738e2a258AB09f4A5f7F"), token: None }, // StargatePoolNative
            Pool { address: address!("e8CDF27AcD73a434D661C84887215F7598e7d0d3"), token: Some(address!("af88d065e77c8cc2239327c5edb3a432268e5831")) }, // StargatePoolUSDC
            Pool { address: address!("cE8CcA271Ebc0533920C83d39F417ED6A0abB7D0"), token: Some(address!("fd086bc7cd5c481dcc9c85ebe478a1c0b69fcbb9")) }, // StargatePoolUSDT
                ];
                P
            },
            token_messaging: address!("19cFCE47eD54a88614648DC3f19A5980097007dD"),
            staking: Some(address!("3da4f8E456AC648c489c286B99Ca37B666be7C4C")),
            endpoint: address!("1a44076050125825900e736c501f859c50fe728c"),
            send_library: address!("975bcd720be66659e3eb3c0e4f1866a3020e493a"),
        },
        AVALANCHE => Deployment {
            chain_id,
            eid: 30106,
            pools: {
                const P: &[Pool] = &[
            Pool { address: address!("0cEb237E109eE22374a567c6b09F373C73FA4cBb"), token: Some(address!("c891eb4cbdeff6e073e859e987815ed1505c2acd")) }, // StargatePoolEURC
            Pool { address: address!("5634c4a5FEd09819E3c46D86A965Dd9447d86e47"), token: Some(address!("B97EF9Ef8734C71904D8002F8b6Bc66Dd9c48a6E")) }, // StargatePoolUSDC
            Pool { address: address!("12dC9256Acc9895B076f6638D628382881e62CeE"), token: Some(address!("9702230A8Ea53601f5cD2dc00fDBc13d4dF4A8c7")) }, // StargatePoolUSDT
                ];
                P
            },
            token_messaging: address!("17E450Be3Ba9557F2378E20d64AD417E59Ef9A34"),
            staking: Some(address!("8db623d439C8c4DFA1Ca94E4CD3eB8B3Aaff8331")),
            endpoint: address!("1a44076050125825900e736c501f859c50fe728c"),
            send_library: address!("197d1333dea5fe0d6600e9b396c7f1b1cfcc558a"),
        },
        _ => return None,
    })
}

/// `(LayerZero EID, EVM chain id)` of every chain Stargate V2 is deployed on.
pub const EIDS: &[(u32, u64)] = &[
    (30101, 1), // ethereum-mainnet
    (30102, 56), // bsc-mainnet
    (30106, 43114), // avalanche-mainnet
    (30109, 137), // polygon-mainnet
    (30110, 42161), // arbitrum-mainnet
    (30111, 10), // optimism-mainnet
    (30112, 250), // fantom-mainnet
    (30126, 1284), // moonbeam-mainnet
    (30138, 122), // fuse-mainnet
    (30145, 100), // gnosis-mainnet
    (30150, 8217), // klaytn-mainnet
    (30151, 1088), // metis-mainnet
    (30153, 1116), // coredao-mainnet
    (30158, 1101), // zkpolygon-mainnet
    (30165, 324), // zksync-mainnet
    (30167, 1285), // moonriver-mainnet
    (30177, 2222), // kava-mainnet
    (30181, 5000), // mantle-mainnet
    (30183, 59144), // zkconsensys-mainnet
    (30184, 8453), // base-mainnet
    (30199, 40), // telos-mainnet
    (30202, 204), // opbnb-mainnet
    (30210, 592), // astar-mainnet
    (30211, 1313161554), // aurora-mainnet
    (30213, 291), // orderly-mainnet
    (30214, 534352), // scroll-mainnet
    (30217, 169), // manta-mainnet
    (30230, 148), // shimmer-mainnet
    (30235, 1380012617), // rarible-mainnet
    (30243, 81457), // blast-mainnet
    (30255, 252), // fraxtal-mainnet
    (30257, 3776), // zkatana-mainnet
    (30260, 34443), // mode-mainnet
    (30267, 666666666), // degen-mainnet
    (30280, 1329), // sei-mainnet
    (30284, 8822), // iota-mainnet
    (30290, 167000), // taiko-mainnet
    (30292, 42793), // etherlink-mainnet
    (30294, 1625), // gravity-mainnet
    (30295, 14), // flare-mainnet
    (30302, 3338), // peaq-mainnet
    (30309, 1890), // lightlink-mainnet
    (30312, 33139), // ape-mainnet
    (30316, 295), // hedera-mainnet
    (30320, 130), // unichain-mainnet
    (30324, 2741), // abstract-mainnet
    (30327, 55244), // superposition-mainnet
    (30328, 41923), // edu-mainnet
    (30329, 43111), // hemi-mainnet
    (30330, 1480), // islander-mainnet
    (30332, 146), // sonic-mainnet
    (30333, 30), // rootstock-mainnet
    (30334, 50104), // sophon-mainnet
    (30335, 1923), // swell-mainnet
    (30336, 747), // flow-mainnet
    (30339, 57073), // ink-mainnet
    (30340, 1868), // soneium-mainnet
    (30342, 1300), // glue-mainnet
    (30359, 25), // cronosevm-mainnet
    (30360, 388), // cronoszkevm-mainnet
    (30361, 2345), // goat-mainnet
    (30362, 80094), // bera-mainnet
    (30364, 1514), // story-mainnet
    (30365, 50), // xdc-mainnet
    (30369, 6900), // nibiru-mainnet
    (30370, 98866), // plumephoenix-mainnet
    (30374, 964), // subtensorevm-mainnet
    (30376, 3637), // botanix-mainnet
    (30380, 5031), // somnia-mainnet
    (30381, 484), // camp-mainnet
    (30383, 9745), // plasma-mainnet
    (30384, 9069), // apexfusionnexus-mainnet
    (30388, 16661), // og-mainnet
    (30389, 10088), // gatelayer-mainnet
    (30393, 97477), // doma-mainnet
    (30394, 1776), // injectiveevm-mainnet
    (30396, 988), // stable-mainnet
    (30399, 26514), // horizen-mainnet
    (30402, 151), // redbelly-mainnet
    (30404, 2288), // moca-mainnet
    (30410, 4217), // tempo-mainnet
    (30412, 685689), // gensyn-mainnet
    (30413, 904), // ault-mainnet
    (30415, 72957), // rayls-mainnet
    (30464, 222), // opn-mainnet
    (30466, 4352), // memecore-mainnet
];

pub fn chain_of_eid(eid: u32) -> Option<u64> {
    EIDS.iter().find(|(e, _)| *e == eid).map(|(_, c)| *c)
}
