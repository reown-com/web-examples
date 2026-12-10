//! Morpho deployments, per chain.
//!
//! - Contracts: Morpho's own address registry, `packages/blue-sdk/src/addresses.ts` in
//!   https://github.com/morpho-org/sdks (also on https://docs.morpho.org/get-started/resources/addresses):
//!   `blue`, `bundles.{blueBundlesV1, vaultBundlesV1, vaultExitBundlesV1, zeroExLeverageBundlesV1}`,
//!   `vaultV2BluePublicAllocator`.
//! - Vaults and markets: the ones Morpho lists in its app (`listed: true` in
//!   https://api.morpho.org/graphql, `vaults`, `vaultV2s` and `markets`), fetched on 2026-12-10.
//!   Morpho Blue markets and vaults are permissionless: anyone can create one with a malicious
//!   oracle or curator, so only listed ones are signed. Add more with `MORPHO_VAULTS` /
//!   `MORPHO_MARKETS` (comma-separated addresses / market ids).

use {
    crate::chains::{self, ARBITRUM, BASE, ETHEREUM, OPTIMISM, POLYGON, UNICHAIN},
    alloy::primitives::{Address, B256, address, b256},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultKind {
    /// MetaMorpho (Vault V1).
    V1,
    /// Vault V2.
    V2,
}
use VaultKind::{V1, V2};

#[derive(Debug, Clone, Copy)]
pub struct Vault {
    pub kind: VaultKind,
    pub address: Address,
    pub asset: Address,
    pub name: &'static str,
}

const fn v(kind: VaultKind, address: Address, asset: Address, name: &'static str) -> Vault {
    Vault { kind, address, asset, name }
}

#[derive(Debug, Clone)]
pub struct Deployment {
    pub chain_id: u64,
    pub blue: Address,
    pub blue_bundles: Address,
    pub vault_bundles: Address,
    pub vault_exit_bundles: Address,
    pub zero_ex_bundles: Address,
    /// Vault V2 public allocator: paid the reallocation penalties.
    pub public_allocator: Address,
    pub wrapped_native: Address,
    pub vaults: &'static [Vault],
    pub markets: &'static [B256],
}

impl Deployment {
    pub fn bundles(&self) -> [Address; 4] {
        [self.blue_bundles, self.vault_bundles, self.vault_exit_bundles, self.zero_ex_bundles]
    }
}

pub const CHAINS: &[u64] = &[ETHEREUM, OPTIMISM, UNICHAIN, POLYGON, BASE, ARBITRUM];

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    let wrapped_native = chains::wrapped_native(chain_id)?;
    #[rustfmt::skip]
    let (blue, vault_exit_bundles, vault_bundles, blue_bundles, zero_ex_bundles, public_allocator, vaults, markets) = match chain_id {
        ETHEREUM => (address!("BBBBBbbBBb9cC5e90e3b3Af64bdAF62C37EEFFCb"), address!("af85aF286637A033BE7d59ED8cC566afa3309B02"), address!("02912516d49dE997db75B9D7858faAE59209650B"), address!("38B0C12AB81976e9417D4ebfe2A34DB6DF22e6AD"), address!("6E9Ad40D9340B6115354b219eB77e438B9F48D60"), address!("00b8e1509398ED692C3F326CbAf1694F9A881e27"), ETHEREUM_VAULTS, ETHEREUM_MARKETS),
        BASE => (address!("BBBBBbbBBb9cC5e90e3b3Af64bdAF62C37EEFFCb"), address!("E52E169C342C096C4949ABb944DC9f30E3F5Ea84"), address!("2B08A911f48dE25A7e305D910Afb5597aBE8ea7B"), address!("4D28D900e381eCE4B351302f1Abe588496793A2b"), address!("b693602B277174b5D5808395820885d4C5Ae75FB"), address!("AED282B8aD9257BB1272e93aE63A32A53621e412"), BASE_VAULTS, BASE_MARKETS),
        POLYGON => (address!("1bF0c2541F820E775182832f06c0B7Fc27A25f67"), address!("7Ae2B7012c82ea18a6BeE98ad09a684C88d6e36a"), address!("386ABE0188b7FADA897cE4dF9d72E8F57915B103"), address!("93a1B342f3DF2c2bb5D0d8D5AF819450fFA4bE78"), address!("91F08A83ED2797a7b13a9bDb3Ad78E736f9e2B01"), address!("Ab06a92cd253Bc12Dec8f719a693a6b472CCDfF4"), POLYGON_VAULTS, POLYGON_MARKETS),
        ARBITRUM => (address!("6c247b1F6182318877311737BaC0844bAa518F5e"), address!("7B885a940164eD51A068725f577a12197b76109b"), address!("5afAb0B2414E30c92a708234ea1b383Ce6317ED5"), address!("30a388A64b99192702a83D2CA9B95D79702afbf2"), address!("e9c4452E0714e59bdDC0474fF81794187c21c898"), address!("85b66Fe31e6788E5a6825EAe689f4c6c38AF3704"), ARBITRUM_VAULTS, ARBITRUM_MARKETS),
        OPTIMISM => (address!("ce95AfbB8EA029495c66020883F87aaE8864AF92"), address!("80De0F063aC662a4ee86c2F4Db0b52746094ad62"), address!("112088363eE4CcF3F37EaBD98FDDeEd98F0Be485"), address!("317ca3534f8Cf92Accb4b4366F48017E596bc34a"), address!("f5Ca1102fd22114880A1aF3f4232965202deb69a"), address!("c6945A915Bb7e2A365469f120A33D2FA42951cF3"), OPTIMISM_VAULTS, OPTIMISM_MARKETS),
        UNICHAIN => (address!("8f5ae9CddB9f68de460C77730b018Ae7E04a140A"), address!("0628B860947fA0c195988F65d53850546A489732"), address!("40755e3e2513D71cB79DC3Eeefd8Eb848d9cd899"), address!("2c4331BC5EC245da744F35832C8797456cFC8045"), address!("96FD2f50C35138ff015bF49532Df5326f90B8aD4"), address!("2b7Bf2f2027bcfE3A1F6Bc93EA80220a883a6851"), UNICHAIN_VAULTS, UNICHAIN_MARKETS),
        _ => return None,
    };
    Some(Deployment {
        chain_id,
        blue,
        blue_bundles,
        vault_bundles,
        vault_exit_bundles,
        zero_ex_bundles,
        public_allocator,
        wrapped_native,
        vaults,
        markets,
    })
}

const ETHEREUM_VAULTS: &[Vault] = &[
    v(V1, address!("62fE596d59fB077c2Df736dF212E0AFfb522dC78"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Clearstar USDC Reactor"),
    v(V1, address!("beEf96B330ef1Fe7Ebe41eCe0Bd4a41A94Bc03DC"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Cronos USDC"),
    v(V1, address!("34eCe536d2ae03192B06c0A67030D1Faf4c0Ba43"), address!("5F7827FDeb7c20b443265Fc2F40845B715385Ff2"), "EURCV Prime"),
    v(V1, address!("2C25f6C25770fFEC5959D34B94Bf898865e5D6b1"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Flagship USDT"),
    v(V1, address!("500331c9fF24D9d11aee6B07734Aa72343EA74a5"), address!("6B175474E89094C44Da98b954EedeAC495271d0F"), "Gauntlet DAI Core"),
    v(V1, address!("2ed10624315b74a78f11FAbedAa1A228c198aEfB"), address!("1aBaEA1f7C830bD89Acc67eC4af516284b1bC33c"), "Gauntlet EURC Core"),
    v(V1, address!("c080f56504e0278828A403269DB945F6c6D6E014"), address!("A0d69E286B938e21CBf7E51D71F6A4c8918f482F"), "Gauntlet eUSD Core"),
    v(V1, address!("4881Ef0BF6d2365D3dd6499ccd7532bcdBCE0658"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Gauntlet LRT Core"),
    v(V1, address!("8eB67A509616cd6A7c1B3c8C21D48FF57df3d458"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Gauntlet USDC Core"),
    v(V1, address!("dd0f28e19C1780eb6396170735D45153D261490d"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Gauntlet USDC Prime"),
    v(V1, address!("A8875aaeBc4f830524e35d57F9772FfAcbdD6C45"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Gauntlet USDC RWA"),
    v(V1, address!("79FD640000F8563A866322483524a4b48f1Ed702"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Gauntlet USDT Frontier"),
    v(V1, address!("8CB3649114051cA5119141a34C200D65dc0Faa73"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Gauntlet USDT Prime"),
    v(V1, address!("443df5eEE3196e9b2Dd77CaBd3eA76C3dee8f9b2"), address!("2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599"), "Gauntlet WBTC Core"),
    v(V1, address!("2371e134e3455e0593363cBF89d3b6cf53740618"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Gauntlet WETH Prime"),
    v(V1, address!("974c8FBf4fd795F66B85B73ebC988A51F1A040a9"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Hakutora USDC"),
    v(V1, address!("a71D08A159258553a5Ac190d60Fa919425Ff02EA"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Hakutora USDT"),
    v(V1, address!("777791C4d6DC2CE140D00D2828a7C93503c67777"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Hyperithm USDC Apex"),
    v(V1, address!("888883f0eDDF69Ca4BfD00Af93714Ff97F188888"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Hyperithm USDT Core"),
    v(V1, address!("701907283a57FF77E255C3f1aAD790466B8CE4ef"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Index Coop hyETH"),
    v(V1, address!("6859B34a9379122d25A9FA46f0882d434fee36c3"), address!("ab5eB14c09D416F0aC63661E57EDB7AEcDb9BEfA"), "Metronome msUSD Vault"),
    v(V1, address!("9a8bC3B04b7f3D87cfC09ba407dCED575f2d61D8"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "MEV Capital wETH"),
    v(V1, address!("78Fc2c2eD1A4cDb5402365934aE5648aDAd094d0"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Re7 WETH"),
    v(V1, address!("739d8a60ED4b14E4cB6DCAEAF79d2ec0Ca092237"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "SingularV ETH"),
    v(V1, address!("beeFfF68CC520D68f82641EFF84330C631E2490E"), address!("6B175474E89094C44Da98b954EedeAC495271d0F"), "Smokehouse DAI"),
    v(V1, address!("BEeFFF209270748ddd194831b3fa287a5386f5bC"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Smokehouse USDC"),
    v(V1, address!("A0804346780b4c2e3bE118ac957D1DB82F9d7484"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Smokehouse USDT"),
    v(V1, address!("833AdaeF212c5cD3f78906B44bBfb18258F238F0"), address!("7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0"), "Smokehouse WSTETH"),
    v(V1, address!("56A76b428244a50513ec81e225a293d128fd581D"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Spark Blue Chip USDC Vault"),
    v(V1, address!("BEEf050ecd6a16c4e7bfFbB52Ebba7846C4b8cD4"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Steakhouse ETH"),
    v(V1, address!("BeEFC1CDAfc5b4a649b54D07AFc6bF0f75C6F4E2"), address!("C139190F447e929f090Edeb554D95AbB8b18aC1C"), "Steakhouse Ethena USDtb"),
    v(V1, address!("75741A12B36D181f44F389E0c6B1E0210311e3Ff"), address!("5F7827FDeb7c20b443265Fc2F40845B715385Ff2"), "Steakhouse EURCV"),
    v(V1, address!("BEEF01735c132Ada46AA9aA4c54623cAA92A64CB"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Steakhouse USDC"),
    v(V1, address!("bEef047a543E45807105E51A8BBEFCc5950fcfBa"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Steakhouse USDT"),
    v(V1, address!("4Ff4186188f8406917293A9e01A1ca16d3cf9E59"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "SwissBorg Morpho USDC"),
    v(V1, address!("d63070114470f685b75B74D60EEc7c1113d33a3D"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Usual Boosted USDC"),
    v(V1, address!("BEefb9f61CC44895d8AEc381373555a64191A9c4"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Vault Bridge USDC"),
    v(V1, address!("c54b4E08C1Dcc199fdd35c6b5Ab589ffD3428a8d"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Vault Bridge USDT"),
    v(V1, address!("812B2C6Ab3f4471c0E43D4BB61098a9211017427"), address!("2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599"), "Vault Bridge WBTC"),
    v(V1, address!("31A5684983EeE865d943A696AAC155363bA024f9"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Vault Bridge WETH"),
    v(V1, address!("BEeF1f5Bd88285E5B239B6AAcb991d38ccA23Ac9"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Waterline infiniFi USDC"),
    v(V1, address!("beEF346d7099865208Ff331e4f648f4154DDAa05"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Waterline Reservoir USDC"),
    v(V1, address!("F9bdDd4A9b3A45f980e11fDDE96e16364dDBEc49"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Yearn OG USDC"),
    v(V1, address!("E89371eAaAC6D46d4C3ED23453241987916224FC"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Yearn OG WETH"),
    v(V1, address!("68Aea7b82Df6CcdF76235D46445Ed83f85F845A3"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Yearn USDC"),
    v(V2, address!("BEEf3f3A04e28895f3D5163d910474901981183D"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "3F x Steakhouse USDC"),
    v(V2, address!("e05faDf242331808f504661BEA65972594869826"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "3Jane Ecosystem Vault"),
    v(V2, address!("C30C60DE46dEc551B96326cBD05592C9245773ef"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "9Summits Piku Ecosystem USDC"),
    v(V2, address!("e2221Aa07ec3266DA87763E2b1e28d07A8a4e53b"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Api3 Core USDC"),
    v(V2, address!("36cfe1568461E499391ef0A555300F1ae2da2439"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Api3 dCOMP USDC"),
    v(V2, address!("3a618E9D4159dff94E90bd6239161dE4dd7C0082"), address!("98A878b1Cd98131B271883B390f68D2c90674665"), "Apyx apxUSD"),
    v(V2, address!("069662D2588fcaC24B5c209456Db965D151556f0"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Apyx USDC"),
    v(V2, address!("7ceB0f01Cb7187a2EBED5661eCC4d5701d8F2350"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "August USDC V2"),
    v(V2, address!("D6d4b804014EF27836dBe9f8f6Bf6c71251548Ec"), address!("5F7827FDeb7c20b443265Fc2F40845B715385Ff2"), "Belem RWA EURCV"),
    v(V2, address!("B344e331A3cDa61D329fb3Cca2Be5942da87c418"), address!("00000000eFE302BEAA2b3e6e1b18d08D69a9012a"), "Bitwise Premium RWA AUSD"),
    v(V2, address!("F3Cc5c9A25508D8d959618fd48F6AbC18cA4Db49"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Clearstar Boring USDC"),
    v(V2, address!("69A238Ae7ebeb3c53ff3B544E48B96a2142fc284"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Clearstar USDC Core"),
    v(V2, address!("2C4BC0EC9fdD2b1F38eD5120184d62288d3e9DCe"), address!("00000000eFE302BEAA2b3e6e1b18d08D69a9012a"), "Dialectic AUSD RWA"),
    v(V2, address!("9f3BEbF1159323f78E5c97Cc30f10907B71fCf8C"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Feather USDC"),
    v(V2, address!("d65d6E8dbC3Cd3D12418199E6f4014dB3aaa0097"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Figure USDC Main"),
    v(V2, address!("32401B9fb79065Bc15949DE0BD43927492f02F0C"), address!("00000000eFE302BEAA2b3e6e1b18d08D69a9012a"), "Flowdesk AUSD RWA Strategy"),
    v(V2, address!("b48C056C5608bA2Ee4cD94AF2bF4b1F25295Bd7e"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Flowdesk Confidential High Yield USDT"),
    v(V2, address!("fA5367bF43b9FC2a9764Ed946b29F6e6150F6439"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Flowmark fGenesis"),
    v(V2, address!("038d362028f89bcea7F598afb8d6Ff44b0a16708"), address!("CAcd6fd266aF91b8AeD52aCCc382b4e165586E29"), "Frax Ecosystem Accelerator"),
    v(V2, address!("07ecd7E0C348d526902258e3B1c4f2898057E611"), address!("CAcd6fd266aF91b8AeD52aCCc382b4e165586E29"), "Frax USDai Ecosystem"),
    v(V2, address!("d95fE7adF5075fad9D6Bf853E0f9Fe53369E8D96"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Galaxy USDC Enhanced"),
    v(V2, address!("91600E31fBeDc72433d4a57F16639cfe661Be7d8"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Galaxy USDC Quality"),
    v(V2, address!("71ffB6a81786eC285D429d531Cf655107B9D878d"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Galaxy USDT Quality"),
    v(V2, address!("1878805799273d10aE96a58201A6f5254CF9824F"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Galaxy WETH Quality"),
    v(V2, address!("842A84Df61DbE701c5dAE345F3f8E64aF727E48C"), address!("1aBaEA1f7C830bD89Acc67eC4af516284b1bC33c"), "Gauntlet EURC Core"),
    v(V2, address!("9a1D6bd5b8642C41F25e0958129B85f8E1176F3e"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Gauntlet USDC Frontier"),
    v(V2, address!("8c106EEDAd96553e64287A5A6839c3Cc78afA3D0"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Gauntlet USDC Prime"),
    v(V2, address!("18E862E34938Db06C9244966A93939E7892F5119"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Gauntlet USDC RWA"),
    v(V2, address!("E571B648569619566CF6ce1060C97B621CB635D3"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Gauntlet USDT Frontier"),
    v(V2, address!("f3557AD5E984211ac8A0874A670344f2C3376471"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Gauntlet USDT Prime"),
    v(V2, address!("5f342382D5F77F0f99E8f26161E689df6c7Cded3"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Gauntlet WETH Balanced"),
    v(V2, address!("43fCd85E8D9D003D515f886891B7C742AC9f92da"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Gauntlet WETH Prime"),
    v(V2, address!("BEEfF0d672ab7F5018dFB614c93981045D4aA98a"), address!("00000000eFE302BEAA2b3e6e1b18d08D69a9012a"), "Grove x Steakhouse AUSD"),
    v(V2, address!("BeEff4fD39F8e48b6a6e475445D650cb11e9599F"), address!("8292Bb45bf1Ee4d140127049757C2E0fF06317eD"), "Grove x Steakhouse RLUSD"),
    v(V2, address!("BeefF08dF54897e7544aB01d0e86f013DA354111"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Grove x Steakhouse USDC"),
    v(V2, address!("beef05061FE51eA482BD1b68041353490b3a5934"), address!("e343167631d89B6Ffc58B88d6b7fB0228795491D"), "Grove x Steakhouse USDG"),
    v(V2, address!("beef06DB5Aad37A31a99Ae8aE3120618845c5A23"), address!("e343167631d89B6Ffc58B88d6b7fB0228795491D"), "Grove x Steakhouse USDG"),
    v(V2, address!("8aC91877b93330f52b2979a31a4879506021475c"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Huma USDC Main"),
    v(V2, address!("093272C07700d3cA5301C3Bf9B3A392624179E2F"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Hyperithm USDC Apex"),
    v(V2, address!("54210d3f1A066413891AF9E17210E787d5C6e3f4"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Kabu USDC"),
    v(V2, address!("E9BE5f0e92E941A025d3dd32038250577756a73f"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Keyrock Prime USDT"),
    v(V2, address!("41BA71cf6b366C7489AA31D2013e9A26F4c3E2d7"), address!("8292Bb45bf1Ee4d140127049757C2E0fF06317eD"), "Keyrock RLUSD"),
    v(V2, address!("04422053aDDbc9bB2759b248B574e3FCA76Bc145"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Keyrock USDC"),
    v(V2, address!("5dbf760b4fd0cDdDe0366b33aEb338b2A6d77725"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "KPK ETH Yield"),
    v(V2, address!("4Ef53d2cAa51C447fdFEEedee8F07FD1962C9ee6"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "KPK USDC Prime"),
    v(V2, address!("1a1985F50352b58090eb36425AfdFacbaC7806F4"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "KPK USDC Prime Core"),
    v(V2, address!("D5cCe260E7a755DDf0Fb9cdF06443d593AaeaA13"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "KPK USDC Yield"),
    v(V2, address!("7a72bcD2c3F7F7e4D6679170a0625bAB15D7DDa1"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "KPK USDC Yield RWA"),
    v(V2, address!("870F0BF29A25A40E7CC087cD5C53e70C11F2C8A8"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "KPK USDT Prime"),
    v(V2, address!("b5ce3CA2C774b72955C25875022FdD91f7a7B938"), address!("0DC4F92879B7670e5f4e4e6e3c801D229129D90D"), "KPK wARS Yield"),
    v(V2, address!("7873F890A3Eec30909Bdb2cF65C4FA70DB905aac"), address!("D76f5Faf6888e24D9F04Bf92a0c8B921FE4390e0"), "KPK wBRL Yield"),
    v(V2, address!("Ab5955EB671d150527f8E61A42B703832F86616C"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "M1 USDC"),
    v(V2, address!("9480034D908989B006D78bDBBd7bD509c92E8bbC"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "MEV CAPITAL USDC"),
    v(V2, address!("802148D518A6De2aF866f9A61ffB5e5C39156dB2"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Osero x Gauntlet USDC Prime"),
    v(V2, address!("b576765fB15505433aF24FEe2c0325895C559FB2"), address!("6c3ea9036406852006290770BEdFcAbA0e23A0e8"), "Paypal USD Main"),
    v(V2, address!("cf609F8327E68b42AF54F9D529b9f65d68038435"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Pendle Ecosystem High Yield USDC"),
    v(V2, address!("55C1B6e461a6334B567bAF0FEb5D728715446f05"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Pendle Ecosystem USDC"),
    v(V2, address!("68A65f315BCd3C3456d1368Ff88bC661856548E1"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Presto USDC Forte"),
    v(V2, address!("133614490896bc02C774bc3399E4Db1B6D05a2CA"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Presto USDC Prime"),
    v(V2, address!("c92A37Fd0250F4eecF092960a2F70A1334217528"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Purinta USDC"),
    v(V2, address!("D1E9242e075Db4bdd3f3c721D7d5fd4180A94A7e"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Re Ecosystem Vault"),
    v(V2, address!("2fA7a3b008CfbcE1729AB42ac838E07f7be8a2E3"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Re Enhanced Vault"),
    v(V2, address!("181E5738D593CE29CcDC91bC562D45da3c480796"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Re7 Confidential Ondo USDC"),
    v(V2, address!("c207d3f66537D7F66456808379A0E560cF20Da36"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "RockawayX Confidential RWA USDC"),
    v(V2, address!("9C57E02bC31e7e463f439353D97bd8f42F5a7F9c"), address!("888883b5F5D21fb10Dfeb70e8f9722B9FB0E5E51"), "RockawayX EUROP"),
    v(V2, address!("2cA22cb25558fa2018ecb1CE4eD8AF92Ee7ea423"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "RockawayX f(x) Protocol Ecosystem USDC"),
    v(V2, address!("e99A27169c2aA26a8f2757949d09Fa3f9A8f0B3B"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "RockawayX Midas USDC Prime"),
    v(V2, address!("93e0F9d502eEfce8D34924ab3478C7EA0CBC5a2E"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "RockawayX NUVA Ecosystem"),
    v(V2, address!("8E83c59cE4a3b21f23DFcc75669A8CbB8e374DCc"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "RockawayX OnRe Ecosystem"),
    v(V2, address!("3BD9AdAE6643dDcddD02746b8B60075E56DF9478"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "RockawayX Tori Ecosystem"),
    v(V2, address!("5f829B1B473cBA86838E1B7BB7E144DbDE228e21"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "RockawayX USDC Prime"),
    v(V2, address!("E0181090c22579B6A217f1522cbf8c9f1F0C1965"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "RockawayX USDC Yield"),
    v(V2, address!("195B3a57dd0480534c84A5607a52a92304fA81f2"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "RockawayX USPC ecosystem vault"),
    v(V2, address!("64C18DCC4Ccb3b8D27877a4aeBB4C3126CB39cB9"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "RockawayX wETH"),
    v(V2, address!("7F876BF31089A8D13ccF8F1158Ef7bFecA2dDF94"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Saturn Confidential Tokenized Equity Vault"),
    v(V2, address!("Abe418cc8c06D265E4EB009C02eA4B265eCA7240"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Saturn USDC"),
    v(V2, address!("8381a156958711E230f325428B5eb4b6555C75D9"), address!("6c3ea9036406852006290770BEdFcAbA0e23A0e8"), "Sentora Huma PST Main"),
    v(V2, address!("7cBcfc4F64be199eDE6db1D916ddcdb69f666B57"), address!("6c3ea9036406852006290770BEdFcAbA0e23A0e8"), "Sentora mWIN Main"),
    v(V2, address!("C21b08C16458202593D4D9B26b9984Ee67b38BbD"), address!("6c3ea9036406852006290770BEdFcAbA0e23A0e8"), "Sentora PRIME Main"),
    v(V2, address!("6dC58a0FdfC8D694e571DC59B9A52EEEa780E6bf"), address!("8292Bb45bf1Ee4d140127049757C2E0fF06317eD"), "Sentora RLUSD Main"),
    v(V2, address!("FC8C624B6080a0a780583799f2A862DE936F6E22"), address!("8292Bb45bf1Ee4d140127049757C2E0fF06317eD"), "Sentora x Spark RLUSD"),
    v(V2, address!("65a6334c0e2b5f7640c2A6b9ce615e162b1E909B"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "SharpByte USDT Prime"),
    v(V2, address!("F39AC02DEc8faE8292d5f42202e4Cd885356256B"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "SingularV ETH"),
    v(V2, address!("5E5b30c5fD07da26d1e515dfEDb1D37C93417652"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "SingularV USDC"),
    v(V2, address!("56bfa6f53669B836D1E0Dfa5e99706b12c373ecf"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "sky.money USDC Risk Capital"),
    v(V2, address!("E15fcC81118895b67b6647BBd393182dF44E11E0"), address!("dC035D45d973E3EC169d2276DDab16f1e407384F"), "sky.money USDS Flagship"),
    v(V2, address!("f42bca228D9bd3e2F8EE65Fec3d21De1063882d4"), address!("dC035D45d973E3EC169d2276DDab16f1e407384F"), "sky.money USDS Risk Capital"),
    v(V2, address!("2bD3A43863c07B6A01581FADa0E1614ca5DF0E3d"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "sky.money USDT Risk Capital"),
    v(V2, address!("23f5E9c35820f4baB695Ac1F19c203cC3f8e1e11"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "sky.money USDT Savings"),
    v(V2, address!("b0c424116172B55CbB6dD3136F5989F7959e5B91"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Spark Blue Chip USDT Vault"),
    v(V2, address!("CE13e39534082FCF8f13F6D84e6D95414D14271e"), address!("CAcd6fd266aF91b8AeD52aCCc382b4e165586E29"), "Stake DAO frxUSD High Yield"),
    v(V2, address!("4b7D98a652C4ca87B3EAE4A64F7FF852de2Ef9B7"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Stake DAO USDC Core"),
    v(V2, address!("8EDCC305E633d29BFB383872e79401c506cE9E6f"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Stake DAO USDC High Yield"),
    v(V2, address!("beef04cCAfe3FB25dEc704afe592e846B8C7fd06"), address!("9a1bFb2B9E3d1959Ed11636bc56DB0aB7b4473A9"), "Steakhouse ARSs"),
    v(V2, address!("bEEF00A59B577423653A1526c7009bdE103F542B"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Steakhouse Confidential Prime USDC"),
    v(V2, address!("bEeFf89ABb7815cCD5182BD1FF82C4a4F8FCb13D"), address!("00000000eFE302BEAA2b3e6e1b18d08D69a9012a"), "Steakhouse High Yield Instant"),
    v(V2, address!("beeff2C5bF38f90e3482a8b19F12E5a6D2FCa757"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Steakhouse High Yield USDC"),
    v(V2, address!("beeff07d991C04CD640DE9F15C08ba59c4FEDEb7"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Steakhouse High Yield USDT"),
    v(V2, address!("beef0046fcab1dE47E41fB75BB3dC4Dfc94108E3"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Steakhouse Prime ETH"),
    v(V2, address!("beef003E31546C7210687f1A7b40d096BE83ec58"), address!("1aBaEA1f7C830bD89Acc67eC4af516284b1bC33c"), "Steakhouse Prime EURC"),
    v(V2, address!("beef0C075Da5D01112AE5cF34d257074fB5DDB2f"), address!("5F7827FDeb7c20b443265Fc2F40845B715385Ff2"), "Steakhouse Prime EURCV"),
    v(V2, address!("beef00B5d83C1188F07A5184230a805639c39f04"), address!("6c3ea9036406852006290770BEdFcAbA0e23A0e8"), "Steakhouse Prime Instant"),
    v(V2, address!("beef088055857739C12CD3765F20b7679Def0f51"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Steakhouse Prime USDC"),
    v(V2, address!("beef003C68896c7D2c3c60d363e8d71a49Ab2bf9"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Steakhouse Prime USDT"),
    v(V2, address!("beeffABcd0dB09589Dd21854aa760C52aB4bf04F"), address!("27f6c8289550fCE67f6B50BeD1F519966aFE5287"), "Steakhouse tGBP"),
    v(V2, address!("7d4741ba166B21cf3168A9A0ea71388531C52FF7"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Tenbin USDC"),
    v(V2, address!("e7765Dd0aA5D6346d8A2690FD48f0Fcd7da0Ec77"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Touchstone USDT"),
    v(V2, address!("98B102d24b5D03F8d840843B0C7Dd98d439ac443"), address!("68749665FF8D2d112Fa859AA293F07A622782F38"), "Touchstone XAUT"),
    v(V2, address!("cbaD74fFe6498c7eD166EEEA331dBBaAA3D44Fe7"), address!("cbB7C0000aB88B473b1f5aFd9ef808440eed33Bf"), "UltraYield cbBTC Core"),
    v(V2, address!("244f46262D9aD408B746E74aBdD010E9002fb7eE"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "UltraYield USDC Core"),
    v(V2, address!("85F3d81a39dF458E45d5EA20f9EB937fAafd282f"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "UltraYield USDT Core"),
    v(V2, address!("D42fD04D99912bB4900d8126cA1ad4fA09AEA5ce"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "UltraYield WETH Core"),
    v(V2, address!("3985e858545d784009c9420bd6ABeCA55Fd04117"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Unified Labs Prime USDC"),
    v(V2, address!("91393F69A308844a1B4830dE1a57FB489c9D88cE"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Unified Labs Regulated USDC"),
    v(V2, address!("98D2b241DA14c5dd848812708Eb8A1F3c5512f9d"), address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), "Uniswap ETH"),
    v(V2, address!("5B453493D2328E7F747eb2e66446eFe707728be7"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Uniswap USDC"),
    v(V2, address!("b8274eFADB953FE9ae052D481a3FC5B6A3ceD703"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Uniswap USDT"),
    v(V2, address!("beEFF75262b2eC16a3C62a807F02EE7627654931"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Waterline InfiniFi USDC"),
    v(V2, address!("BEeFF047C03714965a54b671A37C18beF6b96210"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Waterline Reservoir USDC"),
    v(V2, address!("3d5EcCb62974178236A768A7ef14D3ce468Fbe91"), address!("2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599"), "Wintermute Confidential WBTC"),
    v(V2, address!("5dc53a23AdC9f2Bed98de6F59F7F309a7c71FF2B"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Wintermute USDC Prime"),
    v(V2, address!("A2EAaD0D586cF9FD73bb2c09cF6A7E3e187D68cd"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Wintermute USDC Select"),
    v(V2, address!("Bf29043164660C60A2a72Cd15FFe2304e87B6838"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Wintermute USDT Prime"),
    v(V2, address!("500aE64100D7DbDb640531085C2F5d40cDC8930D"), address!("dAC17F958D2ee523a2206206994597C13D831ec7"), "Wintermute USDT Select"),
    v(V2, address!("B885F6d448dA7E2C642Ec31190B629E40E87B069"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "Yearn OG USDC"),
    v(V2, address!("355A1c6A3f1946d4DbD7cE932492925AB9F261a7"), address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), "YO Ecosystem Vault"),
];

const BASE_VAULTS: &[Vault] = &[
    v(V1, address!("6e6fcac197ee06d0164c0fBA218c7BcB878f9B5C"), address!("1fcA74D9ef54a6AC80ffE7D3b14e76c4330Fd5D8"), "Apostro VNX Swiss Franc VCHF"),
    v(V1, address!("09832347586E238841F49149C84d121Bc2191C53"), address!("4200000000000000000000000000000000000006"), "Clearstar ETH Reactor"),
    v(V1, address!("1D3b1Cd0a0f242d598834b3F2d126dC6bd774657"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Clearstar USDC Reactor"),
    v(V1, address!("5A32099837D89E3a794a44fb131CBbAD41f87a8C"), address!("4200000000000000000000000000000000000006"), "Extrafi XLend WETH"),
    v(V1, address!("6770216aC60F634483Ec073cBABC4011c94307Cb"), address!("cbB7C0000aB88B473b1f5aFd9ef808440eed33Bf"), "Gauntlet cbBTC Core"),
    v(V1, address!("c0c5689e6f4D256E861F65465b691aeEcC0dEb12"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Gauntlet USDC Core"),
    v(V1, address!("236919F11ff9eA9550A4287696C2FC9e18E6e890"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Gauntlet USDC Frontier"),
    v(V1, address!("eE8F4eC5672F09119b96Ab6fB59C27E1b7e44b61"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Gauntlet USDC Prime"),
    v(V1, address!("6b13c060F13Af1fdB319F52315BbbF3fb1D88844"), address!("4200000000000000000000000000000000000006"), "Gauntlet WETH Core"),
    v(V1, address!("43Cd00De63485618A5CEEBE0de364cD6cBeB26E7"), address!("7Ba6F01772924a82D9626c126347A28299E98c98"), "Metronome msETH Vault"),
    v(V1, address!("a0E430870c4604CcfC7B38Ca7845B1FF653D0ff1"), address!("4200000000000000000000000000000000000006"), "Moonwell Flagship ETH"),
    v(V1, address!("f24608E0CCb972b0b0f4A6446a0BBf58c701a026"), address!("60a3E35Cc302bFA44Cb288Bc5a4F316Fdb1adb42"), "Moonwell Flagship EURC"),
    v(V1, address!("c1256Ae5FF1cf2719D4937adb3bbCCab2E00A2Ca"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Moonwell Flagship USDC"),
    v(V1, address!("543257eF2161176D7C8cD90BA65C2d4CaEF5a796"), address!("cbB7C0000aB88B473b1f5aFd9ef808440eed33Bf"), "Moonwell Frontier cbBTC"),
    v(V1, address!("1401d1271C47648AC70cBcdfA3776D4A87CE006B"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Pangolins USDC"),
    v(V1, address!("7BfA7C4f149E7415b73bdeDfe609237e29CBF34A"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Spark USDC Vault"),
    v(V1, address!("bEEf050a7485865A7a8d8Ca0CC5f7536b7a3443e"), address!("4200000000000000000000000000000000000006"), "Steakhouse ETH"),
    v(V1, address!("BeEF086b8807Dc5E5A1740C5E3a7C4c366eA6ab5"), address!("60a3E35Cc302bFA44Cb288Bc5a4F316Fdb1adb42"), "Steakhouse EURC"),
    v(V1, address!("BEEFA7B88064FeEF0cEe02AAeBBd95D30df3878F"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Steakhouse High Yield USDC v1.1"),
    v(V1, address!("BEEFE94c8aD530842bfE7d8B397938fFc1cb83b2"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Steakhouse Prime USDC"),
    v(V1, address!("beeF010f9cb27031ad51e3333f9aF9C6B1228183"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Steakhouse USDC"),
    v(V1, address!("5435BC53f2C61298167cdB11Cdf0Db2BFa259ca0"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "UltraYield USDC"),
    v(V1, address!("ef417a2512C5a41f69AE4e021648b69a7CdE5D03"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Yearn OG USDC"),
    v(V1, address!("E74c499fA461AF1844fCa84204490877787cED56"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Yield Clearstar USDC"),
    v(V2, address!("8effa741061aaA2d8A5012a9B09A2d31d8B628d7"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "ARCHITECT Global Value"),
    v(V2, address!("b038cF3e233b78225F6D350AC8319bEC8457db4A"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Birch Hill Groma Ecosystem USDC"),
    v(V2, address!("39E18c066187c83e860801Befe45aE8ecd021575"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Bitso USDC Prime"),
    v(V2, address!("5e03f8965e2957291B3c6990C6Cb9023c36d3d30"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Bitwise Liquid Prime USDC"),
    v(V2, address!("116e1A65717A534B73EcB7d4F6543c65DBCd0E46"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Clearstar Base RWA"),
    v(V2, address!("91C056B6d4311a743614FBc03ac32d4E6A2d3a3c"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Clearstar cbAssets Vault"),
    v(V2, address!("BCA4E2E24A7cFa776E4282CC8Eb06f04738b71da"), address!("4200000000000000000000000000000000000006"), "Clearstar Core ETH"),
    v(V2, address!("b992132F74871677Ff4Aa83F92638C8CD33223Ec"), address!("311935Cd80B76769bF2ecC9D8Ab7635b2139cf82"), "Clearstar Solana Vault"),
    v(V2, address!("7aE6f26d0Fd2b510F4ff5A9B167f2d275a7c9dE7"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Clearstar Tokenized Stocks USDC"),
    v(V2, address!("BeEfF0be997Cca5B1c13A7433c2004637975739e"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Ethena x Steakhouse USDC"),
    v(V2, address!("BeEF00fc6e87dE086A0e29169A2f6e25cF5C11a9"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Farcaster x Steakhouse Prime"),
    v(V2, address!("1e9e47583f15D45a10Df48c0b1846E0492c795D7"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Galaxy USDC Quality"),
    v(V2, address!("94Af495DE1F56Aa5576dEB17986bDCeE5Dd9778D"), address!("60a3E35Cc302bFA44Cb288Bc5a4F316Fdb1adb42"), "Gauntlet EURC Balanced"),
    v(V2, address!("1deEfABEe758AAbdC29a542B24ca3b75aFD56765"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Gauntlet USDC Frontier"),
    v(V2, address!("050cE30b927Da55177A4914EC73480238BAD56f0"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Gauntlet USDC Prime"),
    v(V2, address!("FeFeC33668E22677c4762d0853d56245a800ff08"), address!("4200000000000000000000000000000000000006"), "Gauntlet WETH Balanced"),
    v(V2, address!("beef0786756810478b88982DE00F3CD7fdB8e7c7"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Grove x Steakhouse USDC"),
    v(V2, address!("08cc279532f159BdB450eBc0bAf6562f585Ded58"), address!("F197FFC28c23E0309B5559e7a166f2c6164C80aA"), "Juno MXNB Prime"),
    v(V2, address!("4D72Fed1b6cE42F8Dea811F7b6685EbE4Ec04E01"), address!("4200000000000000000000000000000000000006"), "Kabu WETH"),
    v(V2, address!("392B3CCf36C8adB8094F45573346B457414cD752"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "KPK USDC Yield"),
    v(V2, address!("dbA76Bc542bb07538e046B40F2e8a215B409F7A8"), address!("cbB7C0000aB88B473b1f5aFd9ef808440eed33Bf"), "Moonwell Frontier cbBTC"),
    v(V2, address!("8B12106a70FE2F8bB255F691f1CF9a9ccfB278AF"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Noon Ecosystem Vault"),
    v(V2, address!("8c1e205C408b90A0dDDbD53594049a379557c651"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Osero x Gauntlet USDC Prime"),
    v(V2, address!("618495ccC4e751178C4914b1E939C0fe0FB07b9b"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Re7 USDC"),
    v(V2, address!("cC4e96a59599A121014CB3351eaAc44020ACeD29"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Re7 Venice ecosystem USDC"),
    v(V2, address!("AE4181CFB5aaA08bbE77d269c6B595672b9F9Edc"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "RockawayX Midas USDC Prime"),
    v(V2, address!("6068B0963890f117590c404378821347A96fA5F8"), address!("B2000000000000000000002fEb517dFeC7415344"), "Sentora OUSD Reserve"),
    v(V2, address!("b88A0269C0b7E665F15DE46F634e02cE81E361c9"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "SoSoValue x Unified Labs USDC"),
    v(V2, address!("beeff7aE5E00Aae3Db302e4B0d8C883810a58100"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Steakhouse High Yield USDC"),
    v(V2, address!("beeff2490FEffa212faC2f6553682C219E6a8845"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Steakhouse High Yield USDC Edition"),
    v(V2, address!("beef00f0A818894a2Cf111644A5098421611100E"), address!("4200000000000000000000000000000000000006"), "Steakhouse Prime ETH"),
    v(V2, address!("beef009F28cCf367444a9F79096862920e025DC1"), address!("60a3E35Cc302bFA44Cb288Bc5a4F316Fdb1adb42"), "Steakhouse Prime EURC"),
    v(V2, address!("beef0e0834849aCC03f0089F01f4F1Eeb06873C9"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Steakhouse Prime USDC"),
    v(V2, address!("beef00A299ae1784Fb7740d2d469F60a1E015fe9"), address!("0A4C9cb2778aB3302996A34BeFCF9a8Bc288C33b"), "Steakhouse Prime XSGD"),
    v(V2, address!("7d2dcd67245eC2b2f214c962e14DeB32a6Ca27Fe"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Wintermute USDC Select"),
    v(V2, address!("e7D0DBE3493830e2Ab62619211A2BfF0Fc60dB42"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "Yearn OG USDC V2"),
    v(V2, address!("0548A36028FFdc7D5aaA7A182f0d1FE0264F5A5C"), address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), "К3 cbMaxxxing USDC"),
];

const ARBITRUM_VAULTS: &[Vault] = &[
    v(V1, address!("7e97fa6893871A2751B5fE961978DCCb2c201E65"), address!("af88d065e77c8cC2239327C5EDb3A432268e5831"), "Gauntlet USDC Core"),
    v(V1, address!("7c574174DA4b2be3f705c6244B4BfA0815a8B3Ed"), address!("af88d065e77c8cC2239327C5EDb3A432268e5831"), "Gauntlet USDC Prime"),
    v(V1, address!("4B6F1C9E5d470b97181786b26da0d0945A7cf027"), address!("af88d065e77c8cC2239327C5EDb3A432268e5831"), "Hyperithm USDC Apex"),
    v(V1, address!("5c0C306Aaa9F877de636f4d5822cA9F2E81563BA"), address!("af88d065e77c8cC2239327C5EDb3A432268e5831"), "Steakhouse High Yield USDC"),
    v(V2, address!("9Dd3F844747AB78d616BF76DB92756E17A064aDD"), address!("59863989d080B22476DB95656d0C3CC18be92214"), "ARGt Prime"),
    v(V2, address!("beeff1D5dE8F79ff37a151681100B039661da518"), address!("af88d065e77c8cC2239327C5EDb3A432268e5831"), "Bitget x Steakhouse USDC"),
    v(V2, address!("beeff77CE5C059445714E6A3490E273fE7F2492F"), address!("Fd086bC7CD5C481DCC9C85ebE478A1C0b69FCbb9"), "Bitget x Steakhouse USDT"),
    v(V2, address!("8dE92AFea0266A67c451b5AD1318bc0A9d834a7E"), address!("1edF5E61B6a4Fe19FEf3A695328F61aAa07728eA"), "BOLt Prime"),
    v(V2, address!("207396cBE2F6f50670EaA69584c9f723924C7Fe9"), address!("C4ed6Aba5373D78E160F4df39e011F078Be54df8"), "BRAt Prime"),
    v(V2, address!("b5cd19e8e884e8e0e6dD8eDF54C172BD865A7BAd"), address!("e8dbC4680235cCAeFf48e4C0B0EaceeBb89E5e17"), "CHLt Prime"),
    v(V2, address!("2F721BaC99D5c900b5E9F4BF020dfaFf22270151"), address!("004B506865409877C9fA29bfb1ebA929984B9bbC"), "Clearstar Core USDG"),
    v(V2, address!("55a2B207b0074E13AdCb858950a81B7a04775E0F"), address!("af88d065e77c8cC2239327C5EDb3A432268e5831"), "Gauntlet USDC Balanced"),
    v(V2, address!("610D151aE40662AE148cdBaaE1Ea5904b6AFAE78"), address!("af88d065e77c8cC2239327C5EDb3A432268e5831"), "Gauntlet USDC Prime"),
    v(V2, address!("390c1bb01F3F627144a40617e287d4cE3D5aBCfa"), address!("004B506865409877C9fA29bfb1ebA929984B9bbC"), "Gauntlet USDG Premium"),
    v(V2, address!("7bfdE3A7bd346Da92521D384563F89BB45dE1f60"), address!("0c06cCF38114ddfc35e07427B9424adcca9F44F8"), "KPK EURe Yield"),
    v(V2, address!("3046bc254bD2269eC5C3478692be619441Bb11A5"), address!("b96aA6babCcD738d6644ADd4912fE5eFbEBF5a25"), "MEXt Prime"),
    v(V2, address!("5eD1aeFACb3B6CCC3F924B1d8915754Ed780266F"), address!("899438713f62B04d6CD8e8709986F7256fB6E3d9"), "PERt Prime"),
    v(V2, address!("beeFf72B77e7584a450E887125F25E8D8819016a"), address!("004B506865409877C9fA29bfb1ebA929984B9bbC"), "Steakhouse USDG Pro"),
];

const OPTIMISM_VAULTS: &[Vault] = &[
    v(V1, address!("C30ce6A5758786e0F640cC5f881Dd96e9a1C5C59"), address!("0b2C639c533813f4Aa9D7837CAf62653d097Ff85"), "Gauntlet USDC Prime"),
    v(V2, address!("6a91D96ea3d85b9433Ce4D1609f29eA056A7703e"), address!("01bFF41798a0BcF287b996046Ca68b395DbC1071"), "Dialectic USDT0"),
    v(V2, address!("3d63934715b6D4c4DFbBC1a00Fe2A2145079DD76"), address!("4200000000000000000000000000000000000006"), "Re7 WETH"),
];

const POLYGON_VAULTS: &[Vault] = &[
    v(V1, address!("781FB7F6d845E3bE129289833b04d43Aa8558c42"), address!("3c499c542cEF5E3811e1192ce70d8cC03d5c3359"), "Compound USDC"),
    v(V1, address!("fD06859A671C21497a2EB8C5E3fEA48De924D6c8"), address!("c2132D05D31c914a87C6611C10748AEb04B58e8F"), "Compound USDT"),
    v(V1, address!("F5C81d25ee174d83f1FD202cA94AE6070d073cCF"), address!("7ceB23fD6bC0adD59E62ac25578270cFf1b9f619"), "Compound WETH"),
    v(V1, address!("B7c9988D3922F25a336a469F3bB26CA61FE79e24"), address!("c2132D05D31c914a87C6611C10748AEb04B58e8F"), "Steakhouse High Yield USDT0"),
    v(V2, address!("902Af532d51D4983DBf9B8E29d1f01E430B24435"), address!("4eD141110F6EeeAbA9A1df36d8c26f684d2475Dc"), "Feather BRZ"),
    v(V2, address!("922c843349e3Bd9e4C3572171DfCa5e08836151F"), address!("80Eede496655FB9047dd39d9f418d5483ED600df"), "Feather frxUSD"),
];

const UNICHAIN_VAULTS: &[Vault] = &[
    v(V1, address!("38f4f3B6533de0023b9DCd04b02F93d36ad1F9f9"), address!("078D782b760474a361dDA0AF3839290b0EF57AD6"), "Gauntlet USDC"),
    v(V1, address!("830898200F0E8Be8Dc1C9A836f4AB29ECEdf76eb"), address!("4200000000000000000000000000000000000006"), "Gauntlet WETH"),
];

const ETHEREUM_MARKETS: &[B256] = &[
    b256!("a44c2f20a875c1b62b31ca0f68ff46f816145e3f9a6fcb3eec931ce26f6079bc"), // AA_FalconXUSDC/AUSD 77%
    b256!("7ed51f2e62397fbbdb60facc308c5dc92f687b167f3c7333aaf6f85c1c12387b"), // AA_FalconXUSDC/AUSD 91.5%
    b256!("e83d72fa5b00dcd46d9e0e860d95aa540d5ec106da5833108a9f826f21f36f52"), // AA_FalconXUSDC/USDC 77%
    b256!("70dfbd2705d10d5dfb4d89e07e2bb860b5a624ce2f97e209ab9f5308bf6c67a1"), // API3/USDC 62.5%
    b256!("2bbdd81580c750491207e798bdcd31596a6254c5e5d1541ad901ab08c75671e4"), // AUTO/USDC 77%
    b256!("679e4c15864eb0343d24b00be9543fb9c3167e8fb0f4f0fb664b73017c70c86b"), // AUTO/USDC 86%
    b256!("aa805b43e61bba8a44e225057b4f1749e2fdd8c3c77abb4ef868c8c19d668281"), // CASH+/USDC 86%
    b256!("9b966d26e14749cdf3be6fcf44ef404f1428b3c2f8c9e9a5172437e440597715"), // COMP/USDC 62.5%
    b256!("a5f6b409e74e34a0aa8b75642db4c954c533cf537ee48e04d4bae1888869bd3f"), // CarryTradeUSDTRYLeverage/USDC 62.5%
    b256!("6d1dae6238f6f296abb77d9e17a8429132458146bc89d1d2b20516b87a40dee7"), // EIGEN/USDC 62.5%
    b256!("c0ed4e0113f9d0c72a0d6e8d43a1662b8f24c90ead3773bc4315ccc199b73018"), // ENA/USDC 62.5%
    b256!("5f8a138ba332398a9116910f4d5e5dcd9b207024c5290ce5bc87bc2dbd8e4a86"), // ETH+/WETH 94.5%
    b256!("3f4d007982a480dd99052c05d811cf6838ce61b2a2be8dc52fca107f783d1f15"), // ETH+/eUSD 77%
    b256!("d8849a4724965af31cba10bf8fe7a28008235716ed8000c375e64e53addf339a"), // EURCV/USDC 86%
    b256!("aa7231d6bee28b578efe38b52e801d5d3067023853342fc06ded437d2a80ef98"), // EUTBL/EURCV 96.5%
    b256!("af53761f4931911877474ab8c7ff856987207ee7ec15e8513ff9cf86939229a0"), // FLUID/USDC 62.5%
    b256!("4fa31e3f8ba345227d44e1cf48559eea53a90dd5311dc006984c060f2f311d96"), // FXRP/RLUSD 77%
    b256!("f5b23a40974bcc0092cefc5c1d8031f74721ea092e73a5e6c86b2d63e509d449"), // GOLDX/USDC 62.5%
    b256!("9551f52490815c3dd64dcd349050ce6f42ef64d70f5805c14920b4fd6d3b2544"), // LBTC/EURCV 86%
    b256!("6a7e36eb088bd501d73f7ab4c5b8671358559341a78ce521c9e499dc0bc642b9"), // LBTC/PYUSD 86%
    b256!("bf02d6c6852fa0b8247d5514d0c91e6c1fbde9a168ac3fd2033028b5ee5ce6d0"), // LBTC/USDC 86%
    b256!("ca8d00403e4abd941d991e2410dc8b990c04ccf5d7bb20e8cd284959c851d0aa"), // LBTC/USDC 86%
    b256!("143b1f6f4bb25d373c6c438865c4d4d875838181d20b3a4a03e7026780e505f5"), // LBTC/WBTC 86%
    b256!("a6bb1fa76ed380d7245bc56eb4fd35013342358130dd68f2b3b05c8123ea2444"), // LBTC/WETH 91.5%
    b256!("fb7d54e0ce71efc8fffd3f4e1db0afa9265882da5cc76604b62adfac64501e80"), // LsETH/USDC 86%
    b256!("d601632eb1345413cde7418f228513bae6ca7fdc52a00384ea9239c2a9f9a935"), // LsETH/WETH 86%
    b256!("6d95bf5fad1b0427205ee2b595f80b52e22394173de0832efa79fde88abb8525"), // MORPHO/USDC 62.5%
    b256!("f45438b966b877b84e77c78d122b2ee22fdde8ccad5cb7207669d16842ebf9e4"), // MSTRon/USDC 62.5%
    b256!("008bed852cd124791f0c8f4ca81893d6ad06e0eed39143ea4cfb874a88f70bec"), // NGI+/USDC 62.5%
    b256!("b8fef900b383db2dbbf4458c7f46acf5b140f26d603a6d1829963f241b82510e"), // OETH/USDC 86%
    b256!("7dea3baf843210ce0a4a9e6374cea47dcd55384fb36d2d701e69b221867b39e5"), // ONDO/USDC 62.5%
    b256!("4a19d8c748135a53182db53d8a41e40ff2726ce5e83db65626c50e16f219d866"), // ONyc/USDC 62.5%
    b256!("eea9a2431eba248f1cc4d8d3d2a34b31cbf4884ecc602f9270372f892a2ba185"), // PAXG/PYUSD 77%
    b256!("467650db29b29797c6f9cc203edef49499871774589a8e56ca93c936a55655d8"), // PAXG/tGBP 77%
    b256!("bcf05d1b8ce1e870ff430b0d6239ba23da6a996d85261e8c9576c8d136673fad"), // PGNGI+/USDC 77%
    b256!("5131d0b823d726a4080951ee49f0cbd57d0fd53776c7d8aeceb76dd9a22a1695"), // PRIME/AUSD 86%
    b256!("f3cf5009b8fc39f4a4be4e5203a4412513d11e8435ede04539bbd45ebec7523b"), // PRIME/AUSD 86%
    b256!("41c41d0c9aadbf4751f5ee215ed5a16954a4b34e1b70fca5393d4b08858fa3fa"), // PRIME/PYUSD 86%
    b256!("755f954513d31d5f24aaf3d0cdc5e913a28383f8ea8ff85be9ffffa7371fb64d"), // PRIME/USDC 86%
    b256!("f1716d76092335b01e0081a396ee560f6845d4e2e808c48458c4be3444eb6ba9"), // PRIME/USDT 86%
    b256!("4113921db628b3057d75792bb909c042e10587724e72ceda838b10184824681e"), // PRIME/msUSD 86%
    b256!("e90a6419afa96192cb088f63b779ddcb629a89f9126600d767d9442868087541"), // PST/AUSD 86%
    b256!("b4977179610abfecfc8b76255a002c16b33f46d077beb86e5911e1fe9ee6e512"), // PST/PYUSD 86%
    b256!("002278ea242ec722813b4fe3c8eeaa07dbc331c731cc0b4248a1bf0771f933ea"), // PST/USDC 86%
    b256!("42f33c1873126e8eb6f935cfd1e4e9e79b383e037b1c493bc1a396394a097739"), // PST/USDT 86%
    b256!("ecabc12c73a97c766d0c6aeb4c15c635630d78158b2ac8370455a09efcc50837"), // PT-USD3-17DEC2026/USDC 86%
    b256!("f8c5aa31ea6b2a068a9eddb46dd110cae57bf0f12be9583a3f9a818effecba89"), // PT-USD3-17DEC2026/USDC 86%
    b256!("37a584c981f6f59f7532ae5565732ee54647773d425978eb94d4cd29c21ff53b"), // PT-USD3-17DEC2026/USDT 91.5%
    b256!("2412afc9614939a5d994397fe0b94a4f6fb8bc02bfc139e1a5956a865e2efe26"), // PT-USDG-24SEP2026/USDC 91.5%
    b256!("5cebfae10f5e88d33df2421923f3d9f32359429fda2f78edacc9b4fdb09b0553"), // PT-USDG-28MAY2026/USDC 94.5%
    b256!("1e6ff1bfeb04dd5680c58d24b48cfce57474bd97bcbfaa0d2cd8015bc40c4b52"), // PT-USDG-28MAY2026/USDT 94.5%
    b256!("a458018cf1a6e77ebbcc40ba5776ac7990e523b7cc5d0c1e740a4bbc13190d8f"), // PT-USDS-14AUG2025/DAI 96.5%
    b256!("c7e49dd404825da16988955201ed22ecf8a7b25f0337db8a698d70d7a9f343ea"), // PT-USDat-14JAN2027/USDC 91.5%
    b256!("d8dd3e1d051eee97d1353a113982afac90612c775f393edea45ef7f20caec489"), // PT-USDat-14JAN2027/USDT 91.5%
    b256!("69ef7fd17b42cd7df6d885aee1b11380837afbc1664b25587041cf193b31617b"), // PT-USDat-27AUG2026/USDC 91.5%
    b256!("b0a9ac81a8c6a5274aa1a8337aed35a2cb2cd4feb5c6d3b39d41f234fbf2955b"), // PT-USDe-25SEP2025/USDT 91.5%
    b256!("760b14c9003f08ac4bf0cfb02596ee4d6f0548a4fde5826bfd56befb9ed62ae9"), // PT-USDe-31JUL2025/DAI 91.5%
    b256!("b25c41cd266fa6cb9c581d526ac9d8c0137c92cd06847f7e1ee511764ee3d42f"), // PT-apxUSD-11FEB2027/USDC 86%
    b256!("a81671bb2b0b56c04a318b7e1a3699b02508f8494e2113357a50eccb6bef4b34"), // PT-apxUSD-11FEB2027/apxUSD 94.5%
    b256!("cbc07d381ec87f070af7d94be1569458af6a95066933bb3f8f821a415ef88055"), // PT-apyUSD-11FEB2027/USDC 86%
    b256!("bcdb9e4b0488c72c3596d00671a0877c6b9cc39e3ab8fb0df0f4240acfa01d8a"), // PT-apyUSD-11FEB2027/apxUSD 91.5%
    b256!("702b7ec7628de2622e51e1bb34a7e6ad9e95f3a25a2ed361e4ce621f23f5e642"), // PT-cUSD-23JUL2026/USDC 91.5%
    b256!("86f37ab4c094c768b48eab7bce8d478daf52a5c1f5be4e3abd0bdd501f02c09e"), // PT-fxSAVE-29APR2027/USDC 91.5%
    b256!("ae992849c5f544a32dfdfcc74c0695b73b8732f449727827af6ce3768e968382"), // PT-fxSAVE-29OCT2026/USDC 91.5%
    b256!("df034d0351a4c0af947e1a37ecd5ccbce60d72eac90de6fcad48c74e2869d14c"), // PT-iUSD-25JUN2026/USDC 91.5%
    b256!("ea6abacc02dadfdb1bc2f4f1571da3fcb9c2b3028230d80fc71447a177cf4e99"), // PT-reUSD-10DEC2026/AUSD 91.5%
    b256!("1e9d614631a7df0ec07fb05b2c8cb2491575fd1a63a33bf187a6afb295a4fc64"), // PT-reUSD-10DEC2026/USDC 91.5%
    b256!("6acd18854e43f93f5a90446004c35c72a68af1ad99f08cb247782ce6457914ca"), // PT-reUSD-10DEC2026/USDT 91.5%
    b256!("0581ef747cbab91a832c9ae318cd1ae6818b36a7a7a3da4c718751ad7b10676e"), // PT-reUSD-20MAY2027/AUSD 91.5%
    b256!("3db97ef6275e32389d0b6fb5d342e8c1d04b6bd867d99cb8bdcef177a8dc5b3b"), // PT-reUSD-20MAY2027/USDC 91.5%
    b256!("cafdf03ed1f5eeb2cce2107dd0ba55faa56b86757b8b4737dccc3b0734acf7ec"), // PT-reUSD-20MAY2027/USDT 91.5%
    b256!("9bc98c2f20ac58287ef2c860eea53a2fdc27c17a7817ff1206c0b7840cc7cd79"), // PT-reUSD-25JUN2026/USDC 91.5%
    b256!("a7f7c0cdcb2a34bdc68613e9f68ed8e9db972855a314cf9f1eb65421565104e8"), // PT-reUSDe-10DEC2026/USDC 62.5%
    b256!("b62aac664f81d19f21a158aa0373967ef60fd1ac8de4a9091bd225c007973ca6"), // PT-sNUSD-4JUN2026/USDC 86%
    b256!("fa7453a6a9112c96e71e2042fbdc84d537fc8f4ac0ca11e8b0c31b17eacd56bc"), // PT-sUSDD-26NOV2026/USDC 91.5%
    b256!("f02d2e8f427a2b91785b3d09690ef9d3811bf674ba97b00bafc7665004a6dd97"), // PT-sUSDD-27AUG2026/USDC 91.5%
    b256!("df6ca97d41975a6996e9db491cb38152b65d7c00807dfe15d95d8d76e5d122e0"), // PT-sUSDD-27AUG2026/USDT 91.5%
    b256!("1749e02006bc6bd6a86af52d231511f6911d5e42318e028e51a28dfabc68dd47"), // PT-sUSDE-13AUG2026/RLUSD 91.5%
    b256!("00f01e6f516adca8e48311fcbb9e86417ea8b8067d2c584dabb9d10edb220c5d"), // PT-sUSDE-25FEB2027/USDC 91.5%
    b256!("b81eaed0df42ff6646c8daf4fe38afab93b13b6a89c9750d08e705223a45e2ef"), // PT-sUSDE-31JUL2025/DAI 91.5%
    b256!("22fe4c688161863c73571a2b8db65cc11a4a6bceee4f0dea4aa83e4b784f1bd9"), // PT-sUSDS-26NOV2026/USDC 91.5%
    b256!("9a8dab6de1059e6dc66c34b358764b70effb289e514e237f3161ffb09eaaf24f"), // PT-sUSDS-26NOV2026/USDS 91.5%
    b256!("0367161b7cb23dfd03747dd3815d1c445b0437b648a6d50346249c6e7b92ff1b"), // PT-sUSDS-26NOV2026/USDT 91.5%
    b256!("7fb1a1db36cc77c1488cd79915ce05ee56c8d256515c20caae926ba74edc4687"), // PT-sUSDat-14JAN2027/USDC 91.5%
    b256!("a94d7d784ecd1194f23f82f6b1c1acbf1d5982bab63362d094710638d2b770dc"), // PT-siUSD-20AUG2026/USDC 91.5%
    b256!("aac3ffcdf8a75919657e789fa72ab742a7bbfdf5bb0b87e4bbeb3c29bbbbb05c"), // PT-siUSD-26MAR2026/USDC 91.5%
    b256!("0c93c623fd2a78a2ffa36b019f74c400c3f3d81fcb22851c88e0c96e510f9689"), // PT-siUSD-7JAN2027/USDC 86%
    b256!("98caecbaec1d775784c8da1100849f006dd97a12561c51af28f5db63c4fd5fbd"), // PT-srUSDe-25JUN2026/AUSD 91.5%
    b256!("27b9a0a5bfee98a31eb51e3850250d103a9f8e41673c782defc66aa943af0e65"), // PT-srUSDe-2APR2026/USDC 91.5%
    b256!("5eaaebc81e9e27972ab458811d1b60828e8ab51ef6620f9b3918fd7e68eecec1"), // PT-stcUSD-23JUL2026/USDT 91.5%
    b256!("e5d3939fe34d4d504868f034a8104cb78d8863a2c5a02a060c21686f014976a8"), // PT-strUSD-25FEB2027/USDC 86%
    b256!("f062a110320da27e0e7e7d9e1bdf458dd51e2d2089e55f63ff9fd54f415ce35d"), // PT-strUSD-26NOV2026/USDC 86%
    b256!("4c958cf6158f5209d40da1eaf68957527b3b8ec08cfeaee3a20366dcd8734103"), // PT-trUSD-25FEB2027/USDC 94.5%
    b256!("d21bbc238918855461d943753ac4c90d103888e5661fd78f3378294c45f7d8df"), // PT-trUSD-26NOV2026/USDC 94.5%
    b256!("b3898f6defc35e1a041c2afebe844b02d7b35f6e2c553ffc8a2d6dbe59cff5b3"), // QQQon/USDC 62.5%
    b256!("d3c7b3668b91b90f7571817009503826025159111743b95f542730b42c94d3ea"), // QQQon/USDC 62.5%
    b256!("41b12bac98fdc74ffeb513771b0bd341a14733f57072f7236cf3730af06d7fa2"), // ROY-ST-apyUSD/USDC 91.5%
    b256!("31a277fde40c1bd37dd00cb2167fe1d5831b450efecc63323679228a101e9979"), // SPX/USDC 62.5%
    b256!("526d6d2e334afcb8ffc183eba1bdb1ed58e5a71fa9bd1a75a95eb71c6808081f"), // SPYon/USDC 62.5%
    b256!("7d64578dc35b59ccf4aaa39a247b365f9b462de2614a07f0678d6b50836a1b7d"), // SPYon/USDC 62.5%
    b256!("d4143355064409f31e6ce4f2ca2355df6a9359f620d4db3e8d7131d3b98c3034"), // STRCon/USDC 62.5%
    b256!("af947216bac982bbd222a59afdf04c9443f87d0b529ed3d14f05929a1ac3dc54"), // STRCon/USDC 77%
    b256!("38fa7d75c15a0f11cc46e2d1987a05c26a836d0da6b4430657ec5ece38a25a45"), // SYRUP/USDC 62.5%
    b256!("ce68c7aa336675e42bbc8eaa8b5ecc7ebd816bf8625b5316330c6ac2dabc4cf2"), // SolvBTC/WBTC 94.5%
    b256!("3c80fd8318295fff3b1540eb915abff4fce991e8c55af3a8e263e47118185fde"), // StockMarketTRBasisTrade/USDC 86%
    b256!("effa583f87a425f68b8ba0c62408b2afe5c30dac436c680fbd2ee3836f037e1d"), // TSLAon/USDC 62.5%
    b256!("0fa9c07baf97b3a82abc6c33eaa28b9e642963f48ab2ab9719e8727dea5265e4"), // TSLAon/USDT 62.5%
    b256!("3878c6695cb95356a248e0adbcdbc89880005ebba1e73a3c1ed85b406bba5eb8"), // UNI/USDC 77%
    b256!("1a9ccaca2dba9469cd9cba3d077466761b05f465c412d2bf2c71614c4963dd84"), // USCC/USDC 91.5%
    b256!("e3df58f9d3011b7481ff36b939fa5f8da642f34ea5792d25d3958dbf1efa26d7"), // USD3/USDC 91.5%
    b256!("d10718e2454aab539f7b128f46fd4248347bf3da0b360f5e5496709b29d3a4b3"), // USD3/USDT 91.5%
    b256!("f6422731a8f84d9ab7e8b6da15ab9ecc243e12a78200dfb7fd1cdf2391e38068"), // USD3/eUSD 86%
    b256!("ed3aa18ac0d78ccc436b17927f22cdb8f6bdee7d4bb7f0d1260d9a64357a437d"), // USD3l/USDC 86%
    b256!("9e32ab8636950d7c00bc4666d8f3a0d005feeab26fbf7097528b75bb30a7a9b8"), // USDC/ARSs 38.5%
    b256!("3f5ae84a3b35a3533114b30e6e8c61a3d6469828f237a55e13e4c6a187391574"), // USDC/EURCV 86%
    b256!("ee697d5fd14636527c282a321481bba380c4fa5d3b9d520141285c89ebab6784"), // USDC/tGBP 91.5%
    b256!("317917c5684baebf016a4ce8b34834312db1eb218b61697a367094d9df91200a"), // USDC/wARS 77%
    b256!("7bb3c45550c02e7e00ddbf2f847717dc4485df4bbae3b992178a74f0d45c4e87"), // USDC/wARS 77%
    b256!("a0315439cae75faafe6a5be9f877dc9f26340ecf3f5712299751af5b4dd53719"), // USDC/wBRL 77%
    b256!("837ce7bf66ee4d88ff9731c33e5dc48c31a66d263f106a5389d0b9923c4b8fc2"), // USDT/wARS 77%
    b256!("c581c5f70bd1afa283eed57d1418c6432cbff1d862f94eaf58fdd4e46afbb67f"), // USDe/DAI 86%
    b256!("8e6aeb10c401de3279ac79b4b2ea15fc94b7d9cfc098d6c2a1ff7b2b26d9d02c"), // USDe/DAI 91.5%
    b256!("af2e077047775d7cac1f270bba9cb4c6286114b5000d4d647a1b577c7e28d41b"), // USDe/PYUSD 91.5%
    b256!("d9d2fc090bdbab1804ea960dd6669b62357787e5816f575f14ca4e6d999614bf"), // USDe/RLUSD 91.5%
    b256!("ba5bb3ccec8df00a56ac1f4d97ae0fd1461f262b6d4f29631bdec717fa6017fd"), // USDe/USDtb 91.5%
    b256!("b5984309423c6816e422bec5fb98afa3854581f010f430e238bb1800373a15f9"), // USDi/USDC 91.5%
    b256!("5d41b8d23ccf6d9e9f7e2b1b357d92bba6ef0367d6ef8ceda965f73e52108461"), // USP/USDC 86%
    b256!("2155de91b2bad8b8173657cfd6caea9015c8b78feec16acd97982b9ecc4cb153"), // USPC/USDC 91.5%
    b256!("e3f480afde95a4ea9ee11882067d48d4bfbafdd6b79b501804c597477a169980"), // Ultra_BTC/cbBTC 91.5%
    b256!("1e77006fb059ad46ed23ac84ce044370d1566c5b152e98a95e51565a75b4046f"), // Ultra_ETH/WETH 91.5%
    b256!("3b47d7baa81e340c5b12fbde5acae5e5d9087be57afd648bb4a07034d9b4f0de"), // Ultra_USD/USDC 91.5%
    b256!("9a2e756dc954e22fd45fbc165b3e981743944b23178075f1f88470142bf7d7e4"), // WBTC/AUSD 86%
    b256!("a84573d73bcd78cd295b3a35b4419877584a4cc3208161128addf15d9a90e5fb"), // WBTC/AUSD 86%
    b256!("f7cff44cf5333952f0c04a16d3db6f9fabba22c4e947654e3f79c6d6cda763fe"), // WBTC/EURC 86%
    b256!("ff527fe9c6516f9d82a3d51422ccb031d123266e6e26d4c22c942a948c180a75"), // WBTC/EURC 86%
    b256!("80c97dd236bafc6c5e41e84797efea2853511455f189525a8df70826a38cb282"), // WBTC/EURCV 86%
    b256!("b7a75cabc2e8eadd0bc661340a9e359d9828bed6d5cbbcd64188bca8c01e399e"), // WBTC/EURCV 86%
    b256!("489a15bd078659aebeed66d5eda8993cebdb79d439cde64f32b5b40935add500"), // WBTC/EUROP 86%
    b256!("9337a95dcb09d10abb33fdb955dd27b46e345f5510d54d9403f570f8f37b5983"), // WBTC/PYUSD 86%
    b256!("be50eed784490d6c32f398902b55eb5e1bd5af89e1f554993ad5fea899be090b"), // WBTC/PYUSD 86%
    b256!("25cc86b7d19547ada6cdef99039c5772d2a8c440308d736b5780900a84aef25c"), // WBTC/RLUSD 86%
    b256!("a128dddc761075df9a9a60689f3a41a989b245aad506352c509c0c3a76a9ec6b"), // WBTC/RLUSD 86%
    b256!("09dc9e7eb5d8fc54b2bc41d1135fd4e99057a580f680321faeb90c7a21e631c1"), // WBTC/USDC 86%
    b256!("3a85e619751152991742810df6ec69ce473daef99e28a64ab2340d7b7ccfee49"), // WBTC/USDC 86%
    b256!("9366c7cdc804b1b87826fe6b55c969ed439b6508aabef6fd0ec743752d968277"), // WBTC/USDG 86%
    b256!("3c5a244b778095e1e1b2e44b7c2ecc9bf4fda9cd85cc22740e09205a7a4bf510"), // WBTC/USDT 86%
    b256!("a921ef34e2fc7a27ccc50ae7e4b154e16c9799d3387076c421423ef52ac4df99"), // WBTC/USDT 86%
    b256!("138eec0e4a1937eb92ebc70043ed539661dd7ed5a89fb92a720b341650288a40"), // WBTC/WETH 91.5%
    b256!("62aad0b7cfadc9d66eafe559ecd2a084f74062f396c193973b124db9fee481c4"), // WBTC/WETH 91.5%
    b256!("461da96754b33fec844fc5e5718bf24298a2c832d8216c5ffd17a5230548f01f"), // WBTC/eUSD 86%
    b256!("9d1d0c9b76eefefc881db90f4f646dcc088121451616634544ce8129c4e574b1"), // WBTC/tGBP 86%
    b256!("2f48b1139f096d8c352eca5b0ec832977af3a565ebfd9b45dc7f1ac1532c28d7"), // WBTC/wARS 62.5%
    b256!("bca8083f8cb7d57ae2b9c1b0efb5aa81be2eda978420d78b11ef1d7700dbed83"), // WBTC/wBRL 62.5%
    b256!("693ba455f49e69daba49904640dab1277538c5f4e524da79b2ec2070d12f694e"), // WETH/AUSD 86%
    b256!("77f2949b8d763ebc6fb103cd6b5f5226497cb564104b0c110194b53c1ba77c7f"), // WETH/AUSD 86%
    b256!("2b9a4565ad690184ba336e340792856634927b8d9f729461719e0c259fc27400"), // WETH/EURC 86%
    b256!("7384bd82fb2f2a562555d4aab25583b4e40deed124b7c95dc16be34547434193"), // WETH/EURC 86%
    b256!("631e64ae8498821a5605bd3c14e253ffbf207f87411e2aeffc91a32a126cc13d"), // WETH/PYUSD 86%
    b256!("30d99308a5f2f4673b2cc5ad1718c731e6c790e20e26d23611f6e8d3422bda41"), // WETH/RLUSD 86%
    b256!("c3b37a18d5b15f8e5b78bcdc014ffb3f22933bde4e5f6a36dedf36db87e68585"), // WETH/RLUSD 86%
    b256!("94b823e6bd8ea533b4e33fbc307faea0b307301bc48763acc4d4aa4def7636cd"), // WETH/USDC 86%
    b256!("12cacbbd1c88513cce13d54927f5f1301335779353817bc5e791e71d200f2199"), // WETH/USDS 86%
    b256!("3758a9e2abbd67b5621f23ec482608f2f98b3c792874661ce49df7843aadcfd2"), // WETH/USDT 86%
    b256!("a4942ce9152aaeb5cab0403d8b3ba08142b61460b4776e6fd4a83d234d309d0c"), // WETH/tGBP 86%
    b256!("9b633062d057927fed4e8631409b82573128969d7c611a5d16c9323eed1b4d31"), // WETH/wARS 62.5%
    b256!("ad656d430bb3d8c1469bf45c8ad4ebae1b04be04757c69fa424eec78d7b3f4dc"), // WOUSD/USDC 91.5%
    b256!("d5243ef6e9757a4e546ef7bb160a3ec62a1951aef21448c8413d324c4a438c27"), // XAUE/USDT 77%
    b256!("f94a9977bf998b162d4f9b741b3241d3bfa07e6c9c7028e4b76f7e8fefda0e8d"), // XAUE/XAUt 77%
    b256!("bd2deecb78d6ea40e22644153ec293e33774ad451a76eb2a8a4052731abf4676"), // XAUa/USDC 77%
    b256!("b7843fe78e7e7fd3106a1b939645367967d1f986c2e45edb8932ad1896450877"), // XAUt/USDT 77%
    b256!("8ef93964d88388b6421543bcadc5a3e95bfd1412166ea184303bc6b71d44e684"), // XAUt/tGBP 77%
    b256!("973e9dd45799efe8775417bcc420a3ab84a583587b2108985746e2fe201d0c83"), // YFI/USDC 77%
    b256!("2015b0fa3d69301a0f258aa1c8b7da4769992e1bc01a0e63064154420e438a7b"), // aFXArbUSDTRY/USDC 86%
    b256!("167f1d100200e7b7348a82f81e556f4f6c0271d79532073e57630ad9781a9ec8"), // aguaUSDCgc/USDC 91.5%
    b256!("9c28c8fa039a8df548a7f27adf062d751b0f2e9b9131931810535543adb23291"), // apyUSD/USDC 86%
    b256!("e23380494e365453f72f736f2d941959ae945773eb67a06cf4f538c7c4201264"), // apyUSD/apxUSD 86%
    b256!("32a5ec91d214a3888c1f4544b840d0863a093fb237051b1090c861fd2b8923f6"), // armUSDCp/WBTC 77%
    b256!("b468f20a0d0543a2a397dbfbf1d26920a5a8e84fd08442a3cd1fed0cf3780285"), // armUSDTp/WBTC 77%
    b256!("5de846e07c99a4a11060462006d033ff7bbccef63c414d6d3c6a6876fa6af18f"), // cbBTC/AUSD 86%
    b256!("7c64f8e743029ccc41ed415e348b2904bdacffc1eb71ec3e206c12a3cef1ca05"), // cbBTC/AUSD 86%
    b256!("0cb56971212f588d1ea229118f35126b50f9aec4fa1c19bf7860bdcc0e02210e"), // cbBTC/EURC 86%
    b256!("3ab41e2c5c20129a4d156c937ce4e23c3e5d310e460df8619da0f4acb68bb4b7"), // cbBTC/EURC 86%
    b256!("efcd445941835ff675c7fb5a7ef7ef9a0fae020950dec5cd46ffbaea13dde382"), // cbBTC/EURC 86%
    b256!("82053fe2fc3a3d6cb856458948e9c3589e76f20f3a2079606739b517587267ce"), // cbBTC/EURCV 86%
    b256!("b5f8d5554d85b782d7080314bba3544983755a75eb5c432f5eae1c47c6af4da4"), // cbBTC/EURCV 86%
    b256!("cb330367d8241ad8b4831a1250a9a473ccc59ae51bbded0ddbed57317e4e7492"), // cbBTC/EUROP 86%
    b256!("d8a8e6667f58aa9229e8979bd619742b1660ee856c200a93e407dbccb7222323"), // cbBTC/PYUSD 86%
    b256!("9e30a7622d6b2d68d4d4a8ef3781094c173dea388cc7298eafeb89bd905b6602"), // cbBTC/RLUSD 86%
    b256!("ffd010618ed3cb39bb2c5de0e3e58d3d2ec9f52187a180f29723c31756a939bc"), // cbBTC/RLUSD 86%
    b256!("64d65c9a2d91c36d56fbc42d69e979335320169b3df63bf92789e2c8883fcc64"), // cbBTC/USDC 86%
    b256!("ba3ba077d9c838696b76e29a394ae9f0d1517a372e30fd9a0fc19c516fb4c5a7"), // cbBTC/USDC 86%
    b256!("bc99de6a88904cd0e69042ad6f266e63182801f030c636507c3caf590ffd84fe"), // cbBTC/USDC 86%
    b256!("1ce6a6d584be62be486ac12bbd905e641bf13058900977cbbc0c705e298ff8a5"), // cbBTC/USDG 86%
    b256!("2f4ea313fb7df23a82c19d95e8b90acc8179bd053e0d9ef745cdf28d6a49499c"), // cbBTC/USDS 86%
    b256!("45671fb8d5dea1c4fbca0b8548ad742f6643300eeb8dbd34ad64a658b2b05bca"), // cbBTC/USDT 86%
    b256!("4fe72543c5c95cd6b5f3cb516cd235ba882e2e705fe3424db6f99dfe5811d0d3"), // cbBTC/USDT 86%
    b256!("ab04bdfbeef6de62e3020d44710d6461eccfb901b9659f866844805fca115f2f"), // cbBTC/WBTC 94.5%
    b256!("12dbf4937132ff2c6445212519295ce9afbee3c765ba626af5b197fe6c3941a0"), // cbBTC/WETH 91.5%
    b256!("2cbfb38723a8d9a2ad1607015591a78cfe3a5949561b39bde42c242b22874ec0"), // cbBTC/WETH 91.5%
    b256!("38db4aa4aaced737f63444a47ffa150b0cd62d4d92d2eb1809da8e9b62b50738"), // cbBTC/tGBP 86%
    b256!("14a3542032467830835944d1b7c8c989f1560bace13c67d896ee06cc544bc403"), // cbBTC/wARS 62.5%
    b256!("24852d8d7464402ddcd717415e009d42bf7427d6a8893487f83c75ee0f4a0ea6"), // dCOMP/USDC 62.5%
    b256!("e5d0934660512b15411ebcbb6d03ab8eb5ffd761c4e95c4e7d26632003b4fbf6"), // edgeUSDx/USDC 91.5%
    b256!("ff836cc9796e2889ebf73b26c2de2de74b35f985bb83e9d79380deb4229e365b"), // etrUSD/USDC 86%
    b256!("36da61bf253b8a7e07888cb96dbcde65001508159928801aeca932a5b5548119"), // eurSAFO/EURCV 94.5%
    b256!("a0534c78620867b7c8706e3b6df9e69a2bc67c783281b7a77e034ed75cee012e"), // ezETH/WETH 94.5%
    b256!("88ab06d43b089e574bbe312deee6cdb292702c3a2e765059492c34b1cd298acf"), // ftUSD/USDC 86%
    b256!("43e925e52d7873fa8acac90dd5f246087d55b3a34c344b71884a6352491ff459"), // fxSAVE/USDC 86%
    b256!("17f7ae1b52670010976b3fe41324cbb2b1eb7dd8f492e51764b2828371b86b84"), // fxSAVE/USDC 91.5%
    b256!("ec97655fab06b53bfad9d8c2358768aed5a1c97b204d3e51e2a7cb0cb786a264"), // hgETH/WETH 91.5%
    b256!("6df56abb95e9f3f96049448e1c98d208deb1add8a3d0c7a23e5e5466dba4edbd"), // iUSD/USDC 91.5%
    b256!("57f4e42c0707d3ae0ae39c9343dcba78ff79fa663da040eca45717a9b0b0557f"), // idle/DAI 0%
    b256!("8b45b8c46b2a8d69fa6a6c1d18154089875a5e7d68977ad7b14099b6660e51c2"), // idle/EURC 0%
    b256!("7c7f1531679799c7e8869876c83fba4b001ab224b5e844b906818260a4fcd5b0"), // idle/EURCV 0%
    b256!("54efdee08e272e929034a8f26f7ca34b1ebe364b275391169b28c6d7db24dbc8"), // idle/USDC 0%
    b256!("5c6aaf2dfecf6b2d60ef4ee8192b83c53ade0b35cb8e7f763a83a30db10502d1"), // idle/USDT 0%
    b256!("a3a3f7162dde3264c5675f0a82e82ab4743928d08473c29d523f5286e64dfdaa"), // idle/USDtb 0%
    b256!("a36e440fbc54d7ed744ae4895b2729642a8be5d488cdd477c59b54afbb90b5bf"), // idle/WBTC 0%
    b256!("58e212060645d18eab6d9b2af3d56fbc906a92ff5667385f616f662c70372284"), // idle/WETH 0%
    b256!("fd2d1fa27920a406bdf9f84300f7b4b086dec491a16adb5fdcdb06544ec523a5"), // idle/eUSD 0%
    b256!("e2ef7a07bb2d2b16f5c6a47aa41afe13f44951376cc53ff2c51f31ddf84f6974"), // idle/msUSD 0%
    b256!("facc1f062a8a30ff72b6cc73bc6096d9157fa0aa477a5b2e5837aa51b56f07cc"), // idle/wstETH 0%
    b256!("b23a77bb62863186a99c7e87d1a4f542cb8865eec6536206f0960bb9c00512f5"), // jrUSDe/USDC 86%
    b256!("e51f9aaad25d0e755429cf77076b3c2d37cb1228ed81f8a5482f2102c220eef5"), // kBTC/PYUSD 86%
    b256!("15bb2a6af0c909eed19fb1f2ceeead34ecbdcba626de752c6b09389ee14eec32"), // kBTC/RLUSD 86%
    b256!("7f1224a8598b97a8455d298bd58b0f720f1b4f19a815198b8cdecc9feedada93"), // kBTC/USDC 86%
    b256!("278ca5513e54e0718a93515d453442f8ecc9a3640dfaf3a88db69f4c8a4880d9"), // liUSD-1w/USDC 86%
    b256!("031c7333014af51e4fd18031d14e4eaada58348cde3f6dc6ea8cca16f7387fb2"), // mAPOLLO/USDC 86%
    b256!("39c6d1b38c8a262cc6f9ca1236c640702aa9e4fb4595cb186fd0a5b5a5a20dc4"), // mF-ONE/AUSD 91.5%
    b256!("ef2c308b5abecf5c8750a1aa82b47c558005feb7a03f4f8e1ad682d71ac8d0ba"), // mF-ONE/USDC 91.5%
    b256!("987b2c1979c6cfd6b7833d9b30c09b96ec6de1666579582d8f17730e20dd19b0"), // mGLOeuro/EURCV 77%
    b256!("3702495737953ce1c053b4c402912501eaae458f19a5c97ef0e8eb83d625334e"), // mGLOeuro/EURCV 91.5%
    b256!("9de73bf59b4b09f9b974081c30a2570174f212ea62de8da777c7770a4832ae72"), // mHYPER/USDC 77%
    b256!("95c28d447950ca6c8bbfd25fc05b80b1fd7a1cdd17a3610b4b3f1ffc8dc2e2ed"), // mHYPER/USDC 86%
    b256!("51c6fa2e3ab990af15e95a8c91e93482d7a87068c60133e1c7e8000f91ec7618"), // mHyperBTC/USDC 77%
    b256!("4abde0597e71acc6d4dacd3d3edb2929e7289a40754a20eaeccaa66ff717be99"), // mM1-USD/USDC 86%
    b256!("eecbfa4b6caa83c5000ce68a77808c80504e2ff56e81095c7742a615ecd9c774"), // mWIN/PYUSD 77%
    b256!("bd2a3db5fd995fdb01721bd9e402b44cedd7d332e200fb09c1cd1efb3b70efa5"), // nFALCON/USDC 77%
    b256!("9e553e8a22eb2b2040042965d0dc424f7c5e64744b093d2df9162dce1833eeda"), // nvPRIME/USDC 86%
    b256!("dd89d3433842afc8565a5d19a6a930414b02345cb1d6ca510ca3981d92a7e8a0"), // oTFY/USDC 77%
    b256!("0a15460ad263c2186fe0b5df20a8cf71d55f3cfa06de15edcf6138f6b8edd8bf"), // rETH/USDC 86%
    b256!("d98939d075eebc85569dbbe3a5ef7fd46e1d3efa83452173b172eb93ae557cac"), // reUSD/AUSD 91.5%
    b256!("4565ac05d38b19374ccbb04c17cca60ca9353cd41824f0803d0fc7704f60eaed"), // reUSD/USDC 91.5%
    b256!("9105a5447f3eecdf768f04da12d580a878106e2e6b234312db2ee0f304539e35"), // reUSD/USDT 91.5%
    b256!("904142eba80012455c361f3c442b9c89c0dd0fb86c7d8f062c4425bfa2314eb9"), // reUSDe/USDC 77%
    b256!("b1eac1c0f3ad13fb45b01beac8458c055c903b1bff8cb882346635996a774f77"), // sDAI/DAI 98%
    b256!("1ca7ff6b26581fe3155f391f3960d32a033b5f7d537b1f1932b2021a6cf4f706"), // sDAI/USDT 94.5%
    b256!("9972be1fc530a3f5a34db25ee8ab4962cc4099cb65b2db22897c92cc9d22f59f"), // sDOLA/USDC 91.5%
    b256!("ae60b71b407e0517ead445b7113a7ffa07ea4a9379d526ade541a3e9ec777cb4"), // sNUSD/USDC 91.5%
    b256!("29ae8cad946d861464d5e829877245a863a18157c0cde2c3524434dafa34e476"), // sUSDD/USDT 91.5%
    b256!("09cf702bb8b6fe8c6effb6021744e365f598b89bc28f3ea7cd6c55115af825df"), // sUSDS/AUSD 94.5%
    b256!("09597e3ede0ff531ac42b8c64e2a261984dc10954ae032f5e1fc07419db52f80"), // sUSDS/RLUSD 94.5%
    b256!("26b178d49895f80ca3c39b2745efc4cd9adcddfcc73dae93e531e86977ec4d96"), // sUSDS/USDT 96.5%
    b256!("3274643db77a064abd3bc851de77556a4ad2e2f502f4f0c80845fa8f909ecf0b"), // sUSDS/USDT 96.5%
    b256!("d78df901ce154470bc58e33d03cfe3af6b66e04d8e761c84f13f1de2c92ccaf1"), // sUSDS/tGBP 91.5%
    b256!("7927e12bce3393ad1e8d4fedd27b2c16a518f3bbf19a04d3b363e6c72a9f0796"), // sUSDS/wARS 77%
    b256!("69ab0544d77efb9b4fa8acc4f9cbfc18ddb1334acd9f46e5b10b893039b239b1"), // sUSDai/AUSD 86%
    b256!("13bf541e28081feeaea6f7894e2a9e7e3fae09f3bef554aeecba013020ef88ef"), // sUSDai/AUSD 91.5%
    b256!("a88715ad5edd5b3f6ef136b4c3b4b0ff1136ea75204a1cdb6f7acc3c51cf568f"), // sUSDai/USDC 86%
    b256!("e6151adff6709c6cea3276cfc940f54da76bc04199b0ec583d6a1a9d6410f5b0"), // sUSDai/USDT 91.5%
    b256!("c4f56ec8f0e89af93a7146eadb9f4330c522aa19c5d2053b0685db1f68e87550"), // sUSDai/frxUSD 86%
    b256!("582fdc4176da0ab5c65e086603ab9ecd9188e889e16efef6e35854cf14e15065"), // sUSDat/AUSD 86%
    b256!("3c4a46caa1a56d375228b3bac4c744ff858e387c78e59c54ccfb32e251d00320"), // sUSDat/USDC 91.5%
    b256!("9c714afc680250b6f9ecf759bf1c66ae36830a883194017453c9cb9c123d901f"), // sUSDat/USDT 86%
    b256!("f8680eb9c4fcd2be3d155cf7b1b0a2b56c6ad8c67beeceb5bb0bdb581a6cbbf2"), // sUSDe/AUSD 91.5%
    b256!("39d11026eae1c6ec02aa4c0910778664089cdd97c3fd23f68f7cd05e2e95af48"), // sUSDe/DAI 86%
    b256!("1247f1c237eceae0602eab1470a5061a6dd8f734ba88c7cdc5d6109fb0026b28"), // sUSDe/DAI 91.5%
    b256!("e475337d11be1db07f7c5a156e511f05d1844308e66e17d2ba5da0839d3b34d9"), // sUSDe/DAI 94.5%
    b256!("90ef0c5a0dc7c4de4ad4585002d44e9d411d212d2f6258e94948beecf8b4c0d5"), // sUSDe/PYUSD 91.5%
    b256!("85c7f4374f3a403b36d54cc284983b2b02bbd8581ee0f3c36494447b87d9fcab"), // sUSDe/USDC 91.5%
    b256!("dc5333039bcf15f1237133f74d5806675d83d9cf19cfd4cfdd9be674842651bf"), // sUSDe/USDT 91.5%
    b256!("88a18b2f4d94e7ad27a381b15531c06abf05a7c99dd5d3c3679875fed6f7e742"), // sUSDe/USDtb 91.5%
    b256!("c9098061d437a9dd53b0070cb33df6fca1a0a5ead288588c88699b0420c1c078"), // sUSDe/msUSD 91.5%
    b256!("8924445a76b678c536df977ed9222fb0b23ee5311497dd0223fe6270bb20b4e6"), // sUSN/USDC 86%
    b256!("d98cd88ae5b336086b39fb1d62ba6171282e946105b010143f0e89f8fe7cff36"), // savETH/WETH 91.5%
    b256!("e07d416323a1afbfe0bf2fe27ffb549ff565cf5c86d21b79fc60664038e597c9"), // savUSD/USDC 91.5%
    b256!("bbf7ce1b40d32d3e3048f5cf27eeaa6de8cb27b80194690aab191a63381d8c99"), // siUSD/USDC 91.5%
    b256!("64d2f82e674b764d618b630297813cd34bdc42a0fa66f92efa2ac8b1efe4bbd5"), // siUSD/msUSD 91.5%
    b256!("0ff9c1f2b9cb037ecb14029cbacd3a94470458cf5c6884f09c46ae354765d789"), // srNUSD/USDC 91.5%
    b256!("781dd4c0bd8930c7bf093baaffc4e8aaad2fcdd289bd9396c4976a97dc74d48f"), // srRoyUSDC/AUSD 91.5%
    b256!("acc49fbf58feb1ac971acce68f8adc177c43682d6a7087bbd4991a05cb7a2c67"), // srRoyUSDC/USDC 91.5%
    b256!("fdf78c1ecec460f0d54bbf1b2475227e36eb25ee7692562f5d433df2bf80259d"), // ssftUSD/USDC 86%
    b256!("cac5902b997725b46ff9cc1eecc7607d566f591d88904daf6b4491f060495308"), // stBRL/USDC 86%
    b256!("3c2ce083d3ac6329ae69fd68bf23d4fada5587271860d987788dfd4f0ac3b5f0"), // stGLD/USDC 86%
    b256!("245859412ff82dabcea25ddab15fe5ee5650e20b1af05f65ea1bd8db96416522"), // stMXN/USDC 86%
    b256!("d570c19c0dc0fbe4ab7faf4a37c4150e1c141c8aada8ca3e1b4b6c1b712af93d"), // stUSDS/USDC 86%
    b256!("77e624dd9dd980810c2b804249e88f3598d9c7ec91f16aa5fbf6e3fdf6087f82"), // stUSDS/USDS 86%
    b256!("710f02caee4555b8ff75b7d48e5b52adc48898dc0c670b977fb1ea83bf4e7d8a"), // stUSDS/USDT 86%
    b256!("328aadb887d060f3d03727f6baaee56ed88570a97dc2ab49b2064a9410ccfd06"), // stakedao-FrxMsUSD/frxUSD 91.5%
    b256!("3b2e7f3b7e5c7392110542b754ba8523c358f25a2b88c586f2f1cd97d54196cc"), // stakedao-PYcrvUSD/USDC 94.5%
    b256!("f653cb42a02c56113e954fa9370327f6665186069a68370af370c2da246e9eb1"), // stakedao-USD3frxUSD/frxUSD 86%
    b256!("532ca273e93bb52e0a50d8565dada7ec52c9fc44278405891240fddec75116c1"), // stakedao-USGfrxUSD/frxUSD 86%
    b256!("7e66ce6d3e2a27db0dab1d9c16dd313a4658eb6317a75d3bf8de8fe8a5880f96"), // stakedao-crvUSDUSDC-f/USDC 94.5%
    b256!("68d35b050f930a801087aa0aca91da1bc32f84783277813b619e3e1d0bf00a2f"), // stakedao-crvUSDUSDT-f/USDC 94.5%
    b256!("a67cfcdf2a2637c78fd6e1879e27448be7abe90c6ef1be4a1ca4337db886c8e3"), // stakedao-crvfrxUSD/USDC 94.5%
    b256!("35c92b233f962d894b5558063c926aa44fab0a5178a176211543a63039edd328"), // stakedao-crvfrxUSD/frxUSD 91.5%
    b256!("d106a1c0f40edfcd4787617cb53167bee63ea6da6cd2b21e92644b7dfa9fb7c3"), // stakedao-frx-trUSD/frxUSD 86%
    b256!("eb94eb6befbca98a0a1268e96f9690db0fd2a8b43d41a54fbd2e0304cd1aaa56"), // stakedao-frxSVUSD/frxUSD 86%
    b256!("4fbdeb7979204a25b8dec7e4ed65998d358d32debee19ae738202becc52ec4b8"), // stakedao-frxUsDOLA/frxUSD 91.5%
    b256!("1f10c0899fdab5d90b11fd830d52c0c468ba8a7cde67deaa37bebbf512ac47ca"), // stakedao-frxsUSDS/frxUSD 91.5%
    b256!("f484a05a20473481f156ef9fdbda33aad37c41ec014c0ad407dac7f7410fd605"), // stakedao-frxsUSDe/frxUSD 86%
    b256!("d87be7c34f317d0686f328633a2e7dd7578fbed60912eb17276699af5ff94487"), // stakedao-sfrxUSD2/frxUSD 86%
    b256!("eb17955ea422baeddbfb0b8d8c9086c5be7a9cfdefb292119a102e981a30062e"), // stcUSD/USDC 91.5%
    b256!("dbf4bc065d4e76f4505a523f2bba5e5ccdca94c16d67c3a6ff1dadbcbb26d4aa"), // stcUSD/USDT 91.5%
    b256!("cde1b09204b4a790e47ef833d4235762121a0e44c4dbb91cd9a2093e88ac6e82"), // steakEURCV/EURCV 91.5%
    b256!("c498f4bfdda99e60ea8eb04c1e145654a70bc59da76ef9c6ed54a1314d78e5b5"), // steakEURCV/USDC 91.5%
    b256!("c60780d85041ac1fac6967386219cf00f5ef6a0a28c53b8632d4f2ce2961fdaf"), // steakUSDC/EURC 91.5%
    b256!("f135feb27b5f2bd2d54f344fd38dbb5161ff7f0ef4494901fb23f2fe8e58145a"), // steakUSDC/EURCV 91.5%
    b256!("d6b32ebd17bdcfcb91b5a1bf4940439167067d7bca225a3bea781df1882b265d"), // steakUSDC/tGBP 91.5%
    b256!("cb0f31c185ad82b6d2bdbe87f73b6889cfbbf5b1890e94d8e411005611674daa"), // strUSD/USDC 77%
    b256!("975c6e8b71073a82216ae464bc44f67d71988450d2542d635d88bc78fca344b1"), // strUSD/USDC 86%
    b256!("ab3196447663a41382ba4b4d55eab3fa702ee2cf071db224fd72492953040056"), // syrupUSDC/AUSD 91.5%
    b256!("c9629945524f3fde56c7e8854a6c3d48e76b9d97236abbe73c750fcc7aeb8501"), // syrupUSDC/PYUSD 91.5%
    b256!("c0ae375fd761ff19b3f04de5534c0f1ec110f80e1c2ede27c42c1c43c3040394"), // syrupUSDC/RLUSD 91.5%
    b256!("729badf297ee9f2f6b3f717b96fd355fc6ec00422284ce1968e76647b258cf44"), // syrupUSDC/USDC 91.5%
    b256!("db1966b0052cc35716936b66a42982563f5c1db86a181f0b0dc6feb36dffbc28"), // syrupUSDC/USDT 91.5%
    b256!("a4774e3e693fff2ebd1dcbbd69b1b0a5b9bb0ccc753bfda5dd07bdac97c4818a"), // syrupUSDT/USDT 91.5%
    b256!("f4e9fb49e95a34320aea8b5e0ef515391a72368c39bdcf8ad8910645fd6eab97"), // syzUSD/USDC 91.5%
    b256!("e4cfbee9af4ad713b41bf79f009ca02b17c001a0c0e7bd2e6a89b1111b3d3f08"), // tBTC/USDC 77%
    b256!("8bfd8f4f146c660f201a34b7a05d5eade3dc95b7b329210703855b60ad871a24"), // tETH/WETH 91.5%
    b256!("c4df202d87a359d4c91d7d499b6b7522602df7f7f1d92998a6050f4f8826b551"), // trUSD/USDC 91.5%
    b256!("a0c6499787a7d046f91f2687558c021e2baae5a378885280a448183a926ef5f7"), // upUSDC/USDC 91.5%
    b256!("1d09bf979a167075f5608686642fd3cdb458de742a234175892fa03f23693f6b"), // v-wmtUSDC/USDC 86%
    b256!("9396095980b6a44e2b57d237af84611c488b1d716ef01b4168005a9eb187f2c3"), // v-wmtUSDT/USDT 86%
    b256!("fd3d67eec5b7fd0849cad18a4f89d0737c6ed2f04f6ab632adab924bbaf4409c"), // v-wmtWBTC/WBTC 86%
    b256!("2a0b893471c785a1f0fda00df7fca578b703eef7ae7186d2429c2824b5212467"), // wFalconX/USDC 91.5%
    b256!("b55c0ebe12c4af149ce74ba4d83ca847c3be6787921b36b51a4d98bd105163e2"), // wJAAA/USDC 98%
    b256!("bf0432567b44ef5ce013ffcd7dd756c522252503f7986a406e780715b32c74fc"), // wSPYx/AUSD 86%
    b256!("96905763efe6da2cee9553fa567ef4daa8c4d057ce8d2973c26d424d5a59eb8a"), // wUSCC/USDC 98%
    b256!("ac4c417d1b829805891a5577c04e518576df78690cc6abf3d4280deea33bb25a"), // weETH/AUSD 86%
    b256!("750817c38e23857c6a970f545857f58d354b7ac53118c3986063a84cfe0e9a63"), // weETH/EUROP 86%
    b256!("85d59152eeeab7ca024804895b358868d8dd1e134171be400d7792d5604a212c"), // weETH/PYUSD 86%
    b256!("ea4bfb18df0ee6bffb7b3f0270899a8adb92ab6b684709634c8276128813cfd4"), // weETH/RLUSD 86%
    b256!("34377fc4f617c51818e92c79df31ff270c6a91bc94ad32e367fdf59b9f4ac5dd"), // weETH/USDC 77%
    b256!("61765602144e91e5ac9f9e98b8584eae308f9951596fd7f5e0f59f21cd2bf664"), // weETH/USDC 86%
    b256!("85252bb8485c99bba46fe149c7dd2aad83672640f53c630890673cf1848ba16e"), // weETH/USDC 86%
    b256!("19cc9b90c4ecde78f4644f4d5ebc938fbadf30f6e4cae95485192f038b23e1f3"), // weETH/USDT 77%
    b256!("a6a4c1f15490a1ff39d9de3a366b408dd5647a436d8b179726d3e0562aff1292"), // weETH/USDT 86%
    b256!("c2c53d2b868e163da71de14a5113cc2743fc9b5ad7488334720ed2846566a8f6"), // weETH/USDT 86%
    b256!("698fe98247a40c5771537b5786b2f3f9d78eb487b4ce4d75533cd0e94d88a115"), // weETH/WETH 86%
    b256!("37e7484d642d90f14451f1910ba4b7b8e4c3ccdd0ec28f8b2bdb35479e472ba7"), // weETH/WETH 94.5%
    b256!("a7a12ca111ee142547e5346a473e6c7c79571276846c5cf40b63f131ccf9a72b"), // weETH/tGBP 86%
    b256!("74078d0416c5876d8c5a7a7425fc322377b4c7f80dc4d66e492dd7012b1d60b7"), // wmGLO/USDC 91.5%
    b256!("32e253d33f1594a67fc6ef51bf7a39cc4bf2d14904998dee769706fcde489ed9"), // wsrUSD/USDC 91.5%
    b256!("1590cb22d797e226df92ebc6e0153427e207299916e7e4e53461389ad68272fb"), // wsrUSD/USDC 94.5%
    b256!("a9f70093360419b4544f17a4553ac5847d896be23f020295bd95c24af4df700e"), // wsrUSD/USDT 94.5%
    b256!("77ab943f0cee8ddc5221a035b23229cf504e5a1459b7c11f73e17234245c1e9c"), // wstETH/AUSD 86%
    b256!("fcd3b104b9a592d4377edd68f48ecf60082d787b64ca97a3385f3cc4cb9bd20f"), // wstETH/AUSD 86%
    b256!("5a2a33f40130ff2211d18847521c695e7899a3132ca059ab7122f3e9a5e7cc26"), // wstETH/EURC 86%
    b256!("7421c2741e064e8c53fcb5de9faf7f0025dce75bc1caf26774dd878291c81dac"), // wstETH/EURC 86%
    b256!("0b352b7550acdb1f39fea4b8f9ef8ac2d7953613b92599610b8fbec8a98a51d1"), // wstETH/EURCV 86%
    b256!("7a25fb17b8bd83a934ad87d9d1725188fc129992ca816f3145b4ab7f673c98c3"), // wstETH/EURCV 86%
    b256!("dc72032470dda00c7cd556f3184c10babbbea7639045e2ea74580ae3f06098e8"), // wstETH/EUROP 86%
    b256!("124ddf1fa02a94085d1fcc35c46c7e180ddb8a0d3ec1181cf67a75341501c9e6"), // wstETH/PYUSD 86%
    b256!("f5c5df23559b0fb56560a7578ea17d81e245153ba64b8132df026c9358864d27"), // wstETH/PYUSD 86%
    b256!("016c61eba37bd0bca915bebc742af53677ad5d1174ba1b88cb2cab5c03217c22"), // wstETH/RLUSD 86%
    b256!("88abdf8693e663144c3544b9442e9b04520016d6ebc57aa76424c00ab1683c9d"), // wstETH/RLUSD 86%
    b256!("6d2fba32b8649d92432d036c16aa80779034b7469b63abc259b17678857f31c2"), // wstETH/USDC 86%
    b256!("7e585a933ffe8443c371b4f8cfeb4430f5f6a14c2f32a898c26662c67a1cb8b8"), // wstETH/USDC 86%
    b256!("b323495f7e4148be5643a4ea4a8221eef163e4bccfdedc2a6f4696baacbc86cc"), // wstETH/USDC 86%
    b256!("ecb215bb547611a625ea2a0c583372d81eb905912c8d03a2eb313a10dc3584de"), // wstETH/USDG 86%
    b256!("b374528d44b6ab6e0cecc87e0481f45d892f38baec90c1d318851969ec14ea5f"), // wstETH/USDS 86%
    b256!("6a57d77b9a173c5ed10d432e7009dd1ee9a97fac62a7bc970b4bd715e2fff5c8"), // wstETH/USDT 86%
    b256!("e7e9694b754c4d4f7e21faf7223f6fa71abaeb10296a4c43a54a7977149687d2"), // wstETH/USDT 86%
    b256!("a1f52bbd8060469414c848a6570f418bd0b1271a2f291456ff3a834ff692da9f"), // wstETH/WBTC 86%
    b256!("c54d7acf14de29e0e5527cabd7a576506870346a78a11a6762e2cca66322ec41"), // wstETH/WETH 94.5%
    b256!("d0e50cdac92fe2172043f5e0c36532c6369d24947e40968f34a5e8819ca9ec5d"), // wstETH/WETH 94.5%
    b256!("b8fc70e82bc5bb53e773626fcc6a23f7eefa036918d7ef216ecfb1950a94a85e"), // wstETH/WETH 96.5%
    b256!("6029eea874791e01e2f3ce361f2e08839cd18b1e26eea6243fa3e43fe8f6fa23"), // wstETH/eUSD 86%
    b256!("bd0f74a1a29311741e6f10d2c947c429a22b1d13b5ae7c6871a71a5900e761b9"), // wstETH/tGBP 86%
    b256!("4173c7e5db2370a6bba2692e65685899cc6308d539a5991b5db526fbd16efa86"), // wstETH/wARS 62.5%
    b256!("b71e16105cf820ad25ace44882e9dd163f17134e965021eb1436f9dcdad87072"), // wstETH/wARS 62.5%
    b256!("9018b49a802671b5c2ce0caecb7225a42b85510717b49001f0ab9bd9a6ff11b8"), // wstETH/wBRL 62.5%
    b256!("60bcabb1f18a4d9f83bb8f74121e70a0bbb7567a93e93ba846b18902460ff48c"), // yoUSD Edge/USDC 77%
    b256!("20e35137c177aa10018609f47c6aac573d161b4e5645b6c5fd83bc3763173e64"), // yoUSD/USDC 86%
];

const BASE_MARKETS: &[B256] = &[
    b256!("ae1a30486234bf7e7ac166c7c03d9bc5f2cd8a39be2c48e73c665ac7148c3c28"), // AAPLc/USDC 62.5%
    b256!("22f61f5cb76190408905b03f82ac00af69900e90f7b6883613fa1b48debd0d44"), // AERO/USDC 62.5%
    b256!("cca091ada0a486dd74743ab5f1b1b972adefaad357e2634fd7362a0d798dcd42"), // AMZNc/USDC 62.5%
    b256!("0cc78b1f4993015116e90626a18a1ba0e1ca73d0b75781b231d02fa5536e62a5"), // GOOGLc/USDC 62.5%
    b256!("a3913d896b7e9c0e0a84f1be27d376cf2065616101cb7c44674af8a154e684cc"), // GOOGLc/USDC 77%
    b256!("093279173e34dd4589a83f10a1cae316f6227efe8ac51342fec9e29d78b68d4e"), // GRO/USDC 62.5%
    b256!("2ea32f6f734f87db12a3b72cfe2b7381837f115411eb57171f672e2d03ed7cf7"), // JitoSOL/SOL 91.5%
    b256!("09276541cfecb6920a80679a1deced4dde3ae64bf5fc2c9c1f9c21e0c152e1a5"), // JitoSOL/USDC 62.5%
    b256!("52a2a376586d0775e3e80621facc464f6e96d81c8cb70fd461527dde195a079f"), // LBTC/USDC 86%
    b256!("4944a1169bc07b441473b830308ffe5bb535c10a9f824e33988b60738120c48e"), // LBTC/cbBTC 91.5%
    b256!("44b343b5087c0bd34207cb5c199f12030777bf6b8c0a128438246f1212f37ca5"), // METAc/USDC 62.5%
    b256!("71511d934dddf124c73b7d7328e2ed4a7d13deeecf9ef061dad924a56b72a87f"), // MORPHO/WETH 77%
    b256!("4f9329a87a70e722cdab07b3647ef705671b25079d4f3bae559be5cfe12a7318"), // MSFTc/USDC 62.5%
    b256!("b4b42dd66cef25614b94510a910d54b2c148e7621d22b4271566724beda63d13"), // NVDAc/USDC 62.5%
    b256!("48dca3ed245fb30931013a676d3451f7602b11150f92743ad93159628cbbe392"), // PAXG/USDC 77%
    b256!("ae1cc0381fb28381ef9a846fc5150f3b7e9a4869bb07946506f7e4407c607030"), // PRIME/USDC 86%
    b256!("af2657ed859dcac494afc20ba83e26fa153414da971a1f082ebfcb45d73955f1"), // PT-USDai-18JUN2026-(ARB)/USDC 91.5%
    b256!("ffa1365208775fa86454ce31209df66bbce0e00219657f80f7ce089bade3dfc9"), // PT-siUSD-7JAN2027-(ETH)/USDC 91.5%
    b256!("7dc02ff6c536b1d49d7fba770438d79f5bd1f1c78884629b7d1aaee19675782b"), // SOL/USDC 62.5%
    b256!("ce983b9ee6344e16ebbcc66812f23caafc63ae83fcc14fa29b66c7e69e9cecf6"), // SPCXc/USDC 62.5%
    b256!("c819df1685193012fc1d189e4ae22f6658442805f121303aebb04c81bd6d55d5"), // TSLAc/USDC 62.5%
    b256!("6b61d4738919b56fff396c9bb29c61af495aa24efc1aca80f2563c34a6556312"), // USDC/MXNB 91.5%
    b256!("3b3769cfca57be2eaed03fcc5299c25691b77781a1e124e7a8d520eb9a7eabb5"), // USDC/WETH 86%
    b256!("54cf9be57fdfa6457a660991907434ff9d295c465a603a50126ff647d50b7354"), // USDe/USDC 91.5%
    b256!("23c2ad09b57469016831bc5ff9b13a7ddfc559698b42876d3625298e6dd7ef9d"), // VIRTUAL/WETH 77%
    b256!("7d3f751bf7006ac705a32784935410ccd661f1c92a96b67df51107fc4ca56755"), // VVV/USDC 62.5%
    b256!("6b18063dad27c7493f47350f7c066f430e004feb78d00e9b1d46d6b5098fee92"), // VVV/USDC 77%
    b256!("a84351c9d5be1d05f6b2d93df58ff8764ba54b70daa6c41529278ac4d1bc3c5b"), // VVV/WETH 62.5%
    b256!("a9b5142fa687a24c275faf731f13b52faa9873252bb4e1cb6077aa1f412edb0b"), // WETH/EURC 86%
    b256!("8793cf302b8ffd655ab97bd1c695dbd967807e8367a65cb2f4edaf1380ba1bda"), // WETH/USDC 86%
    b256!("6ade8e4797a3e8fdf1faa832e8e524a3fbf4518465b96e08db0368ab95dfddb0"), // WETH/VCHF 77%
    b256!("4e0b2fd87ce0e662f3c39f520684074cc5c1e6122c65df247123e6066ad3e805"), // WETH/XSGD 86%
    b256!("0b2df036bb06b49d893a8f5578cb5a31619f46d7a79cbf11783838204cfdf9e3"), // YFI/USDC 77%
    b256!("d4c235d7c717d4ccf2cadb0f2ebc9239695530ef04ca9739fa74f5749cc19fa0"), // bitusdcp/MXNB 91.5%
    b256!("d7520ad198b497b6eb75bc690268f4597630dbc12e305e9d4105843bab36e41d"), // cbADA/USDC 62.5%
    b256!("f2a59ad1aec67664c564cb33c33538ab41372363204ce2bdcf00900b7d28c6ab"), // cbADA/USDC 77%
    b256!("7f04c6c639d5dbb308842b33de63707cedc4303687611bb382bbf72381da0633"), // cbADA/WETH 77%
    b256!("67ebd84b2fb39e3bc5a13d97e4c07abe1ea617e40654826e9abce252e95f049e"), // cbBTC/EURC 86%
    b256!("13ab21573e785de4a0ed5e1fe6b15a49a60946909b9b2626237c13ae0a95ef18"), // cbBTC/MXNB 86%
    b256!("9103c3b4e834476c9a62ea009ba2c884ee42e94e6e314a26f04d312434191836"), // cbBTC/USDC 86%
    b256!("cf5643451910c09d638088ab4e3ac84a932113fd15571eee615e2d93955116c1"), // cbBTC/VCHF 77%
    b256!("5dffffc7d75dc5abfa8dbe6fad9cbdadf6680cbe1428bafe661497520c84a94c"), // cbBTC/WETH 91.5%
    b256!("d5d7156a4dabe0e49ea638f4daa2fecfe90204c99099d417744134c8488d3b27"), // cbBTC/XSGD 86%
    b256!("73527ddd796e6d4f48387adaae36f6f3d49d606d7f2a15eb0c931416a58875d8"), // cbDOGE/USDC 62.5%
    b256!("cf3682357b9327af158e537ab6b02e793581b49f5454600b155f3973f201cfe5"), // cbDOGE/WETH 77%
    b256!("7fc498ddcb7707d6f85f6dc81f61edb6dc8d7f1b47a83b55808904790564929a"), // cbETH/EURC 86%
    b256!("0ca10126f6c94cbd9cf0a48cc9516ae5e3dec5aa68303e6d988ee37c5149bf0d"), // cbETH/USDC 77%
    b256!("1c21c59df9db44bf6f645d854ee710a8ca17b479451447e9f56758aee10a2fad"), // cbETH/USDC 86%
    b256!("dba352d93a64b17c71104cbddc6aef85cd432322a1446b5b65163cbbc615cd0c"), // cbETH/USDC 86%
    b256!("576db1fa04a04b81eaeb36d14c16730bcfe34c8089abe1a204032e160b459157"), // cbETH/VCHF 77%
    b256!("84662b4f95b85d6b082b68d32cf71bb565b3f22f216a65509cc2ede7dccdfe8c"), // cbETH/WETH 94.5%
    b256!("6600aae6c56d242fa6ba68bd527aff1a146e77813074413186828fd3f1cdca91"), // cbETH/WETH 96.5%
    b256!("b4a08db3b6a3acd884c853a4dabbc71659c9af1065afd2a9a8f201f29a4ad31c"), // cbETH/XSGD 86%
    b256!("76629002c9fdb20fb2092053a4f22c5c65e04a81887218b9546f2a2d82b4c0a8"), // cbHYPE/USDC 62.5%
    b256!("c1261980c0d69018b1ae4435df2e54dc9b72bc0ac56128ae9d58a4fc182effc9"), // cbHYPE/USDC 86%
    b256!("cd609ceadf0cb94a5bef201a2bb4374b8a302e0bf66c3bf79d7999c656bebcaf"), // cbHYPE/WETH 77%
    b256!("9125d0fa03c3137166df68bcc72283477830de2a4a5536512374c573ad4583c3"), // cbLTC/USDC 62.5%
    b256!("4f06ffe87a1bd5356a4278f15b6ee9b0e279956aa4925f1baad4c2aa803b7ab4"), // cbLTC/WETH 77%
    b256!("d4a903dc6d949519060c7707f9604fdc9772c046e05c2e3a8fce0bd7196e4109"), // cbXRP/USDC 62.5%
    b256!("fdfecf85a4dd90a7637ae2aaf28b35061166f0e62bfc714c565eed9f7e959783"), // cbXRP/USDC 77%
    b256!("9f52c2f3980901e7bf59502ea6de3315ab6ed8425bb6fb7c0da852f39d3aa04f"), // cbXRP/USDC 86%
    b256!("3b450af515095f290141e7eefd11a57e30d44609b6c4f4192a1187e2125367af"), // cbXRP/WETH 77%
    b256!("e458a501c1103ca3b256f2bcb45d223263fb34b6349d82675494ce3a94ce1327"), // cbZEC/USDC 62.5%
    b256!("3b82e29f0890186d7a66059699e522930c4cbe78ffbccb468c577daa5bc4bc10"), // cbZEC/USDC 77%
    b256!("ce88294a6dccb690cf329de7b13c42c4c2098491bf50056e762ff8798ee21c4f"), // cbZEC/WETH 77%
    b256!("4440abd9eff38ebf76b8f64c074682acef8c89e77555075478a7582883206604"), // deSPXA/USDC 77%
    b256!("5a99a8103b9d467c1b8e829e5bb3e41bca6eca4c443abc09911a19b71c598a13"), // idle/EURC 0%
    b256!("38c846197ac32a752a60c25d4536ebb0c3920c532e9a859c38c91efb7b8c2abb"), // idle/USDC 0%
    b256!("5cb18261fc85a1ecdaaac4144ae5b8135e05061b71a607a9e0f641856f346da9"), // idle/VCHF 0%
    b256!("e920c120b2e1c79e9f97c5219ab092f96e06ed0b58882737fe863b029395f36f"), // idle/WETH 0%
    b256!("e04a6c17bd59c9fcbc2bcf0035be0e78974f2741b15dc079635e2f0137d38f2c"), // idle/cbBTC 0%
    b256!("e2d052f9e8dd9452fbc3b9d313f2f3faf500c602cba2a01574b2c21e430d2dbe"), // idle/msETH 0%
    b256!("45f3b5688e7ba25071f78d1ce51d1b893faa3c86897b12204cdff3af6b3611f8"), // mBASIS/USDC 86%
    b256!("29ae7ac08be3a58e11151fed74701fb8e6ffd8e76b1870cf17ad70f332752d0b"), // mGLO/USDC 91.5%
    b256!("e0cda5bceeae3b1848cabfadba74ef8bf446e80874068eecbf0687d39b0021d9"), // mGLO/USDC 91.5%
    b256!("0103cbcd14c690f68a91ec7c84607153311e9954c94ac6eac06c9462db3fabb6"), // rETH/EURC 86%
    b256!("db0bc9f10a174f29a345c5f30a719933f71ccea7a2a75a632a281929bba1b535"), // rETH/USDC 86%
    b256!("dc69cf2caae7b7d1783fb5a9576dc875888afad17ab3d1a3fc102f741441c165"), // rETH/WETH 94.5%
    b256!("18316ce427a45d18852267bc90a34548bcc257efc9c8aa48186cb71a095d2f81"), // reUSD/USDC 91.5%
    b256!("2319fa118eb9f7353609796b6f70018a5384d42169503515da52bfa0b194c6ac"), // sUSDe/USDC 91.5%
    b256!("2e26ecfe44dd56f2e6b0257e421e69474e838397b7194e2c934195c6d975af62"), // sUSN/USDC 91.5%
    b256!("4217fed63c853537fb818f4ba4416bc708c3d7534913532feb34c3511ce2aba6"), // savUSD/USDC 91.5%
    b256!("41640803a24fb0ac8a3c6a5602f78ff8291a6c6ecd87f23c8bc08e46f52033f5"), // steakUSDC/XSGD 91.5%
    b256!("67a66cbacb2fe48ec4326932d4528215ad11656a86135f2795f5b90e501eb538"), // superOETHb/USDC 77%
    b256!("52f04b08a17a9d5ab3d9eaa183917b8124662eb9aea279e17bd62a59413648a5"), // syrupUSDC/USDC 91.5%
    b256!("2e2548390b8894d2ffaaababebc2b5f2501920e03a4c611b63b46e19bfc6b75d"), // uniBTC/USDC 77%
    b256!("e919777193b24cc5d1e46406602b5cba638e392e830989f6aa5826f251d57f20"), // wFalconX/USDC 91.5%
    b256!("6a331b22b56c9c0ee32a1a7d6f852d2c682ea8b27a1b0f99a9c484a37a951eb7"), // weETH/USDC 77%
    b256!("78d11c03944e0dc298398f0545dc8195ad201a18b0388cb8058b1bcb89440971"), // weETH/WETH 91.5%
    b256!("fd0895ba253889c243bf59bc4b96fd1e06d68631241383947b04d1c293a0cfea"), // weETH/WETH 94.5%
    b256!("46d8674cb73e4fc5d69ecb653025d371eb253a16b7931d6df7878a03e43bdb53"), // wmGLO/USDC 91.5%
    b256!("5f42e9a47335fc15507f0ab6ac362e9d0fcd2f6fd881852198824c5b01045cb7"), // wsrUSD/USDC 91.5%
    b256!("f7e40290f8ca1d5848b3c129502599aa0f0602eb5f5235218797a34242719561"), // wstETH/EURC 86%
    b256!("13c42741a359ac4a8aa8287d2be109dcf28344484f91185f9a79bd5a805a55ae"), // wstETH/USDC 86%
    b256!("a066f3893b780833699043f824e5bb88b8df039886f524f62b9a1ac83cb7f1f0"), // wstETH/USDC 86%
    b256!("3a4048c64ba1b375330d376b1ce40e4047d03b47ab4d48af484edec9fec801ba"), // wstETH/WETH 94.5%
    b256!("6aa81f51dfc955df598e18006deae56ce907ac02b0b5358705f1a28fcea23cc0"), // wstETH/WETH 96.5%
    b256!("ade6749e981ae94420956cc22c299054e05ac3564cc196bf62f4c0924c03bfdf"), // wstETH/WETH 96.5%
    b256!("10951a9bbb1016b926005c8234da7b2469f6886efaf0576d8cf0688ab5d6826b"), // wstETH/XSGD 86%
    b256!("ffd35206a772174c04f599e4034a2f132fc3f7a462ca732affcea92136716573"), // wstETH/msETH 94.5%
    b256!("144bf18d6bf4c59602548a825034f73bf1d20177fc5f975fc69d5a5eba929b45"), // wsuperOETHb/WETH 91.5%
    b256!("5fda67e2274d50fb63955db09382daf24270ae32f2924d31039fec3c50cbfbe4"), // wsuperOETHb/msETH 94.5%
    b256!("94f344f8db8c950faa45206c269dd0c2787a86ae3a7b988423e1e6e8173ae269"), // yoETH/WETH 91.5%
    b256!("1a3e69d0109bb1be42b80e11034bb6ee98fc466721f26845dc83b2aa8d979137"), // yoUSD/USDC 91.5%
];

const ARBITRUM_MARKETS: &[B256] = &[
    b256!("e0efd408da3b410004daccdc9c8b42c05dfd9d33afa679329029f62ac2cb534a"), // GLV [USDG-USDG]/USDG 62.5%
    b256!("958b40fcd0df023c156ec4a7eb8ffd47985b19d8bb02a36fb0af1bfc837fd605"), // PT-USDai-18JUN2026/USDC 91.5%
    b256!("ccc7e92a5331c8bb1a1639b8f2afd0521095768e30a9c82d102574ca97bc32be"), // USDC/ARGt 77%
    b256!("02528b8fac49f2b355f358d25cd82dc4734802e6f157a403392902d92a0fd923"), // USDC/BOLt 77%
    b256!("e752b1f5e00a1fe900ca1db774326e0f9541d8d3a22bdb14eb6a38216fb0c4d9"), // USDC/BRAt 77%
    b256!("786a83bc78b7aabc4936dec097ec111bb205c1b6025dd64c647af85d1c7b0148"), // USDC/CHLt 77%
    b256!("a75d3c071a1b383f94e3f34f4feb2738ab046c27795299e26ca6052f1c372c01"), // USDC/EURe 91.5%
    b256!("e8370429ce8b50b289888c3f6af18c611b5de711ee5cc481fa3a88f4cb7196d2"), // USDC/MEXt 77%
    b256!("67ae66091c9a191739f768973a6edc27087b88bf5925880a27f0cd4fd09786e6"), // USDC/PERt 77%
    b256!("83b1866f744b5113866619cd85aba571c1344a92c69fa354a16a8cacbe99c35c"), // USDT0/ARGt 77%
    b256!("16b10af1f53307cf9140b7545f004d4a2172daf5e1a0f777650a411f6a532c61"), // USDT0/BOLt 77%
    b256!("19426ef2c0f10d2f654fcc1af676c121a72b9636cad70e81fe59e5648b7f7a00"), // USDT0/BRAt 77%
    b256!("988e04cb70c883943dd44c6759e7da0232c71096959e20b1bab08a789a89dc23"), // USDT0/CHLt 77%
    b256!("90913bfe061d588aa543fcc756caa62ba0204cf826cb1e77185aa68d50e3944b"), // USDT0/MEXt 77%
    b256!("f8d3f09b4df2a1f8a500117c3d73ebbe561c5af708e282a174952826f28ec00f"), // USDT0/PERt 77%
    b256!("9539d43a0d33d04727f8d253e47e8e97034c4a15fc4d5c1fcc516a1d8d140e84"), // WBTC/EURe 86%
    b256!("e6392ff19d10454b099d692b58c361ef93e31af34ed1ef78232e07c78fe99169"), // WBTC/USDC 86%
    b256!("edf363df93b17b93cccd51751deef10abfb1758f3dd6c9ffb84564a1997230fa"), // WBTC/USDG 86%
    b256!("ed06d9e82d7c35ca80d3983194e15462a96202bd875800af18183321f4611868"), // WBTC/USDT0 86%
    b256!("ec428420f6981fe8dca020c3436bb27c90dde2fd01257841bb65387a8f829b19"), // WETH/EURe 86%
    b256!("ca83d02be579485cc10945c9597a6141e772f1cf0e0aa28d09a327b6cbd8642c"), // WETH/USDC 86%
    b256!("9f6006daaf289790c7aa043926d8d3d44fcf43e3a36db7e19cef6af56a1955e7"), // WETH/USDG 86%
    b256!("ac6a118134cc4208a22534b041a83f4ac5ca42e2ab9ea732ee53c44b7deebc62"), // WETH/USDT0 86%
    b256!("ed3f9a960d927791a354cc4549b1b44af9dd06c11566ea9d0bff66b8e4969610"), // XAUt0/USDC 77%
    b256!("1d094624063756fc61aaf061c7da056aebe3b3ad0ae0395b22e00db6c074de7c"), // XAUt0/USDT0 77%
    b256!("941f407149a7365a76829bdc1e47c88b528efdc06d34e8a4cb363462e51167d8"), // bitgetUSDC/USDT0 96.5%
    b256!("e6be8ab6e38852172dc56fe7964b6e9ced1b1641bc5685ba1ef12c3aaaa9d361"), // idle/USDC 0%
    b256!("77fe2f7c2dd6f4da6bc5f445b06052ff8df55cb70cfce9afc16ec3c69a5fd3a3"), // sUSDS/USDC 94.5%
    b256!("55dec351039134d020a0414e46feb095f0a41cfa3a970068d15832e5e7e30c71"), // sUSDS/USDG 94.5%
    b256!("de895fd4a9d1ca693485fcfc2ee47d8c3b47f810bbce3c965c60d97b855d4ed2"), // sUSDS/USDT0 94.5%
    b256!("46b81173785365f1dca52fc4c49eda0f0a020ce74fcc57ad29ce8c4fd19e1efe"), // sUSDe/USDG 91.5%
    b256!("8e58f0dea27f877db258ecbbe16e57c9bb3541448ac0d578ef08c5b93ea9b84b"), // sUSDe/USDT0 91.5%
    b256!("31438259d2506b197fad4be6d07ee4ba0d59435dbe354ccd21d2e8547a752948"), // syrupUSDC/ARGt 77%
    b256!("a186eb58c6d6ba1e60eda9ee580a41862e189000b332243a7c05cb50ba4a2349"), // syrupUSDC/BOLt 77%
    b256!("c34bc68474825fdd1894eeba3f063896b1a0ec0729637dda2642e07bdbd60057"), // syrupUSDC/BRAt 77%
    b256!("26b1fe2f61058506ad0eef4da1bbdda6e02ef49f5a8d3bf1f688c24d8e62796d"), // syrupUSDC/CHLt 77%
    b256!("2c028e4d6af223455f7325ce2e9c57d47774964bdd4deeb85a0c8a4fc23dc5f2"), // syrupUSDC/MEXt 77%
    b256!("0de03d294b346541debb49d379b6e8ca1664e01d99231e62ad248a6660370099"), // syrupUSDC/PERt 77%
    b256!("f86f3edd6f16cd8211f4d206866dc4ecd41be6211063ac11f8508e1b7112ef40"), // syrupUSDC/USDC 91.5%
    b256!("1b08d070d672eb4945e9e01f9f0cae4087e5812efd5964d732cad5c4449d729b"), // syrupUSDC/USDG 91.5%
    b256!("571cb3ac535d61d92026c071ef1df4794d0bbbe1755f916ff640746f81b52af4"), // syrupUSDC/USDT0 91.5%
    b256!("fc2a80cb390c45e7e79ad24792123fbf5a96d4653db44e29646fa7af159dda7c"), // syrupUSDG/USDG 91.5%
    b256!("d09404e9512e1341321c8ae3bd663fab7087582142ac61486635a6c072c2af12"), // weETH/USDC 86%
    b256!("e0432ceb599fbe41defbd62fe8e914824af9d891a0a92c39de7063176c8e480b"), // weETH/USDT0 86%
    b256!("75dcde4e5a91c27c73bed8ae708ba127706b5449fd49b44cdf4c04e70c7199b8"), // wstETH/EURe 86%
    b256!("33e0c8ab132390822b07e5dc95033cf250c963153320b7ffca73220664da2ea0"), // wstETH/USDC 86%
    b256!("b7e93f268db8dc60980afe9884f33b1d12069d7eb856192671f79db410efe1e9"), // wstETH/USDG 86%
    b256!("209fa1520640f664f59f7c1f955d52e8b81ead826edf439b48254d21d24b97a9"), // wstETH/USDT0 86%
];

const OPTIMISM_MARKETS: &[B256] = &[
    b256!("0587144de75bafd2078cbb8316ce282b5886ee83af77ebfd139a9212114fcc59"), // Re7ETH/WETH 94.5%
    b256!("8e77af0efaf4a3d59f37126c77f6f0ee7b56bcb1363c0986b8f6087b93ba833e"), // WBTC/USDC 86%
    b256!("e04ea8f79633b44a281b4d88ff79ce3a5e24cf7dc9e9963af6f92ae8adcc28ce"), // WBTC/USD₮0 86%
    b256!("173b66359f0741b1c7f1963075cd271c739b6dc73b658e108a54ce6febeb279b"), // WETH/USDC 86%
    b256!("ff239fbfcc8fc3b579ee12496554a51f0187e2fa04e44d6439dca4ed79c167c8"), // idle/USDC 0%
    b256!("3940cb5f3398769b019fcff39d30ed1bdd5913a349d2c18a9f38d9206c3d79b8"), // mRe7ETH/WETH 94.5%
    b256!("80aa1cba2c5907533b5f4e454786c9628ffe8e4ed1a9edcf139325c0fcf09d01"), // sUSDC/USDC 94.5%
    b256!("c7ae57c1998c67a4c21804df606db1309b68a518ba5acc8b1dc3ffcb1b26b071"), // wstETH/USDC 86%
    b256!("3913577a653eb8c69b3410096b5b4a91628e1cf56adbe63cd7a05dc42ce236cc"), // wstETH/USD₮0 86%
    b256!("ba3c3f6e38c5767a2c288fe5d8bb2bd493a8de3b573e7f0d3c17eddd6b6ac861"), // wstETH/WETH 94.5%
];

const POLYGON_MARKETS: &[B256] = &[
    b256!("bd14369b90006ddd78241663dfd0c9c1b3b174451d700f21951b895fb8b7714d"), // BRZ/frxUSD 77%
    b256!("62171410d81e20c3fc5cd668158bf5153ab030abf84a12ea645c33dfea4225c1"), // TESOURO/BRZ 86%
    b256!("1cfe584af3db05c7f39d60e458a87a8b2f6b5d8c6125631984ec489f1d13553b"), // WBTC/USDC 86%
    b256!("2476bb905e3d94acd7b402b3d70d411eeb6ace82afd3007da69a0d5904dfc998"), // WBTC/USDT0 86%
    b256!("01550b8779f4ca978fc16591537f3852c02c3491f597db93d9bb299dcbf5ddbe"), // WETH/USDT0 86%
    b256!("267f344f5af0d85e95f253a2f250985a9fb9fca34a3342299e20c83b6906fc80"), // WPOL/USDT0 77%
    b256!("a8c2e5b31d1f3fb6c000bd49355d091f71e7c866fcb74a1cb2562ef67157bc2a"), // compWETH/USDT0 86%
    b256!("facd2aaa4ba788e9161c4572a44ce7bbe0944768fac271859d9034f2422e606c"), // idle/USDC 0%
    b256!("372f25501f88e5e8b9373b8076985870b7c1cbd0903f26a1fef34790dbdb3607"), // idle/USDT0 0%
    b256!("40aa905825a89eda33acce144f9125f6568411154e8166b5c65df31c40e0b999"), // idle/WETH 0%
    b256!("74ccc05c762403b51ee1116f7242956346aac4c44ab30d0c15f864c297de1f65"), // sPOL/frxUSD 86%
    b256!("7d8b049efdd83d282f455c679a0fbafad01da4f055cfc8ac8e4016dd5af7eddb"), // sfrxUSD/BRZ 86%
    b256!("cfaf2bd0acb782afd54c20f52f7b7ea092e8745292787f78fadfdcdae68dab9b"), // sfrxUSD/frxUSD 91.5%
    b256!("5d92c2b6a72a0f8057ab7d1311409848fe68509bcb25dd78416a9634dea72aca"), // tGBP/frxUSD 86%
    b256!("b8ae474af3b91c8143303723618b31683b52e9c86566aa54c06f0bc27906bcae"), // wstETH/WETH 91.5%
];

const UNICHAIN_MARKETS: &[B256] = &[
    b256!("2b3053ca9550fec1ebfe153c6ad0c16b0736c641d777f3f628c60014046f202e"), // WBTC/USDC 86%
    b256!("2367d2792ca77f32ada2d769317bec00bdb9f0d9ef4a7215c8ab01f747c08f7f"), // idle/USDC 0%
    b256!("e920c120b2e1c79e9f97c5219ab092f96e06ed0b58882737fe863b029395f36f"), // idle/WETH 0%
    b256!("665c97ec413f4371e1c30c71153757e9b9144dfbe4284a3e910f85dedba6527d"), // wstETH/WETH 96.5%
];

