//! Across deployments, per chain, and the token table the fee check reads.
//!
//! Sources (Across's own repositories):
//! - SpokePool, SpokePoolPeriphery, SpokePoolVerifier, MulticallHandler:
//!   https://github.com/across-protocol/contracts/blob/master/broadcast/deployed-addresses.json
//!   (the "current source of truth", per `deployments/README.md`), and
//!   https://github.com/across-protocol/contracts/blob/master/deployments/legacy-addresses.json.
//!   Also listed at https://docs.across.to/reference/contract-addresses.
//! - Tokens per chain, their decimals, and which symbols Across treats as the same asset
//!   (`TOKEN_SYMBOLS_MAP` and `TOKEN_EQUIVALENCE_REMAPPING`):
//!   https://github.com/across-protocol/constants/blob/master/src/tokens.ts
//! - Exchanges a swap-and-bridge may call: the Uniswap Universal Routers (from the Uniswap policy's
//!   own `addresses.rs`) and LI.FI's diamond (`LiFiDiamond` in
//!   https://github.com/lifinance/contracts/blob/main/deployments/mainnet.json, the same address on
//!   every chain). `ACROSS_EXCHANGES` adds more.
//!
//! A contract missing here is refused (fail closed).

use {
    crate::chains::{self, ARBITRUM, AVALANCHE, BASE, BNB, ETHEREUM, OPTIMISM, POLYGON, UNICHAIN},
    alloy::primitives::{Address, address},
};

/// Chains the policy signs on (the source chain of a deposit, which is simulated).
pub const CHAINS: &[u64] = &[ETHEREUM, OPTIMISM, BNB, UNICHAIN, POLYGON, BASE, ARBITRUM, AVALANCHE];

/// `SpokePoolPeriphery`, two generations, each at one address on every chain (CREATE2).
/// `deployed-addresses.json` lists the current one for chains 1, 10, 56, 130, 137, 8453, 42161,
/// 43114 and the earlier one for chains 1135, 34443, 81457, 534352, 7777777. Both are live on
/// every chain here, and the Across interface still sends swap-and-bridge through the earlier
/// one.
pub const PERIPHERIES: [Address; 2] = [
    address!("4E9eF0a5fe749079Dd11e68AAd5d75FCcfaAf9Af"),
    address!("97CCDBea4632140639aD5eA9b944aa034eb15fD4"),
];

/// `SpokePoolVerifier`, the same address on every chain that has one (not Avalanche).
pub const VERIFIER: Address = address!("3Fb9cED51E968594C87963a371Ed90c39519f65A");

/// LI.FI's diamond: the same address on every chain.
pub const AGGREGATORS: &[Address] = &[address!("1231DEB6f5749EF6cE6943a275A1D3E7486F4EaE")];

#[derive(Debug, Clone)]
pub struct Deployment {
    pub chain_id: u64,
    pub spoke_pool: Address,
    /// `SpokePoolVerifier`, for native deposits (absent on Avalanche).
    pub verifier: Option<Address>,
    pub wrapped_native: Address,
}

impl Deployment {
    /// The `SwapProxy` each periphery deploys in its constructor (its first `CREATE`, nonce 1),
    /// which runs the exchange call and hands the output back.
    pub fn swap_proxy(periphery: Address) -> Address {
        periphery.create(1)
    }

    /// Exchanges a swap-and-bridge may call on this chain.
    pub fn exchanges(&self) -> Vec<Address> {
        let mut v: Vec<Address> = crate::apps::uniswap::addresses::deployment(self.chain_id)
            .map(|d| d.routers().collect())
            .unwrap_or_default();
        v.extend_from_slice(AGGREGATORS);
        v
    }
}

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    let (spoke_pool, verifier) = match chain_id {
        ETHEREUM => (address!("5c7BCd6E7De5423a257D81B442095A1a6ced35C5"), Some(VERIFIER)),
        OPTIMISM => (address!("6f26Bf09B1C792e3228e5467807a900A503c0281"), Some(VERIFIER)),
        BNB => (address!("4e8E101924eDE233C13e2D8622DC8aED2872d505"), Some(VERIFIER)),
        UNICHAIN => (address!("09aea4b2242abC8bb4BB78D537A67a245A7bEC64"), Some(VERIFIER)),
        POLYGON => (address!("9295ee1d8C5b022Be115A2AD3c30C72E34e7F096"), Some(VERIFIER)),
        BASE => (address!("09aea4b2242abC8bb4BB78D537A67a245A7bEC64"), Some(VERIFIER)),
        ARBITRUM => (address!("e35e9842fceaCA96570B734083f4a58e8F7C5f2A"), Some(VERIFIER)),
        AVALANCHE => (address!("FE9D541c92E4e90437C7152A00244886dE37a658"), None),
        _ => return None,
    };
    Some(Deployment { chain_id, spoke_pool, verifier, wrapped_native: chains::wrapped_native(chain_id)? })
}

/// `MulticallHandler` per destination chain: the contract a deposit with destination actions
/// pays, which then runs the message's calls.
pub const MULTICALL_HANDLERS: &[(u64, Address)] = &[
    (1, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (10, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (56, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (130, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (137, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (143, address!("eC41F75c686e376Ab2a4F18bde263ab5822c4511")),
    (232, address!("1Ed0D59019a52870337b51DEe8190486a8663037")),
    (324, address!("68d3806E57148D6c6793C78EbDDbc272fE605dbf")),
    (480, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (999, address!("5E7840E06fAcCb6d1c3b5F5E0d1d3d07F2829bba")),
    (1135, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (1868, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (4217, address!("0108f181a1c798c01b2215FCCA78807566430941")),
    (4326, address!("Ffc1285082deAB9bf0ECA5699e4930bb310aFbE4")),
    (5042, address!("A07480456C4EbaD7626e4FdF4a180709E238547b")),
    (8453, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (9745, address!("5E7840E06fAcCb6d1c3b5F5E0d1d3d07F2829bba")),
    (34443, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (42161, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (43114, address!("9610954AcDCA5FF7905f051A040ce33fe613c60e")),
    (57073, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (59144, address!("dF1C940487574EEfa79989a79a4936A0F979cDa2")),
    (81457, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (534352, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
    (7777777, address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E")),
];

pub fn multicall_handler(chain_id: u64) -> Option<Address> {
    MULTICALL_HANDLERS.iter().find(|(c, _)| *c == chain_id).map(|(_, a)| *a)
}

/// An asset Across bridges 1:1, after `TOKEN_EQUIVALENCE_REMAPPING` (USDC.e, USDbC, USDzC and
/// BNB's USDC are USDC; BNB's USDT is USDT; BNB's WBTC is WBTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Usdc,
    Usdt,
    Weth,
    Dai,
    Wbtc,
}

/// `(chain, token, asset, decimals)`: every EVM mainnet entry of `TOKEN_SYMBOLS_MAP` for the
/// assets above.
pub const TOKENS: &[(u64, Address, Class, u8)] = &[
    (1, address!("2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599"), Class::Wbtc, 8), // WBTC
    (1, address!("6B175474E89094C44Da98b954EedeAC495271d0F"), Class::Dai, 18), // DAI
    (1, address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), Class::Usdc, 6), // USDC
    (1, address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), Class::Weth, 18), // WETH
    (1, address!("dAC17F958D2ee523a2206206994597C13D831ec7"), Class::Usdt, 6), // USDT
    (10, address!("0b2C639c533813f4Aa9D7837CAf62653d097Ff85"), Class::Usdc, 6), // USDC
    (10, address!("4200000000000000000000000000000000000006"), Class::Weth, 18), // WETH
    (10, address!("68f180fcCe6836688e9084f035309E29Bf0A2095"), Class::Wbtc, 8), // WBTC
    (10, address!("7F5c764cBc14f9669B88837ca1490cCa17c31607"), Class::Usdc, 6), // USDC.e
    (10, address!("94b008aA00579c1307B0EF2c499aD98a8ce58e58"), Class::Usdt, 6), // USDT
    (10, address!("DA10009cBd5D07dd0CeCc66161FC93D7c9000da1"), Class::Dai, 18), // DAI
    (56, address!("2170Ed0880ac9A755fd29B2688956BD959F933F8"), Class::Weth, 18), // WETH
    (56, address!("55d398326f99059fF775485246999027B3197955"), Class::Usdt, 18), // USDT-BNB
    (56, address!("7130d2A12B9BCbFAe4f2634d864A1Ee1Ce3Ead9c"), Class::Wbtc, 18), // WBTC-BNB
    (56, address!("8AC76a51cc950d9822D68b83fE1Ad97B32Cd580d"), Class::Usdc, 18), // USDC-BNB
    (130, address!("0555E30da8f98308EdB960aa94C0Db47230d2B9c"), Class::Wbtc, 8), // WBTC
    (130, address!("078D782b760474a361dDA0AF3839290b0EF57AD6"), Class::Usdc, 6), // USDC
    (130, address!("4200000000000000000000000000000000000006"), Class::Weth, 18), // WETH
    (130, address!("9151434b16b9763660705744891fA906F660EcC5"), Class::Usdt, 6), // USDT
    (137, address!("1BFD67037B42Cf73acF2047067bd4F2C47D9BfD6"), Class::Wbtc, 8), // WBTC
    (137, address!("2791Bca1f2de4661ED88A30C99A7a9449Aa84174"), Class::Usdc, 6), // USDC.e
    (137, address!("3c499c542cEF5E3811e1192ce70d8cC03d5c3359"), Class::Usdc, 6), // USDC
    (137, address!("7ceB23fD6bC0adD59E62ac25578270cFf1b9f619"), Class::Weth, 18), // WETH
    (137, address!("8f3Cf7ad23Cd3CaDbD9735AFf958023239c6A063"), Class::Dai, 18), // DAI
    (137, address!("c2132D05D31c914a87C6611C10748AEb04B58e8F"), Class::Usdt, 6), // USDT
    (143, address!("0555E30da8f98308EdB960aa94C0Db47230d2B9c"), Class::Wbtc, 8), // WBTC
    (143, address!("754704Bc059F8C67012fEd69BC8A327a5aafb603"), Class::Usdc, 6), // USDC
    (143, address!("EE8c0E9f1BFFb4Eb878d8f15f368A02a35481242"), Class::Weth, 18), // WETH
    (143, address!("e7cd86e13AC4309349F30B3435a9d337750fC82D"), Class::Usdt, 6), // USDT
    (232, address!("88F08E304EC4f90D644Cec3Fb69b8aD414acf884"), Class::Usdc, 6), // USDC
    (232, address!("E5ecd226b3032910CEaa43ba92EE8232f8237553"), Class::Weth, 18), // WETH
    (288, address!("5DE1677344D3Cb0D7D465c10b72A8f60699C062d"), Class::Usdt, 6), // USDT
    (288, address!("66a2A913e447d6b4BF33EFbec43aAeF87890FBbc"), Class::Usdc, 6), // USDC.e
    (288, address!("DeadDeAddeAddEAddeadDEaDDEAdDeaDDeAD0000"), Class::Weth, 18), // WETH
    (288, address!("dc0486f8bf31DF57a952bcd3c1d3e166e3d9eC8b"), Class::Wbtc, 8), // WBTC
    (288, address!("f74195Bb8a5cf652411867c5C2C5b8C2a402be35"), Class::Dai, 18), // DAI
    (324, address!("3355df6D4c9C3035724Fd0e3914dE96A5a83aaf4"), Class::Usdc, 6), // USDC.e
    (324, address!("493257fD37EDB34451f62EDf8D2a0C418852bA4C"), Class::Usdt, 6), // USDT
    (324, address!("4B9eb6c0b6ea15176BBF62841C6B2A8a398cb656"), Class::Dai, 18), // DAI
    (324, address!("5AEa5775959fBC2557Cc8789bC1bf90A239D9a91"), Class::Weth, 18), // WETH
    (324, address!("BBeB516fb02a01611cBBE0453Fe3c580D7281011"), Class::Wbtc, 8), // WBTC
    (480, address!("03C7054BCB39f7b2e5B2c7AcB37583e32D70Cfa3"), Class::Wbtc, 8), // WBTC
    (480, address!("4200000000000000000000000000000000000006"), Class::Weth, 18), // WETH
    (480, address!("79A02482A880bCE3F13e09Da970dC34db4CD24d1"), Class::Usdc, 6), // USDC
    (690, address!("4200000000000000000000000000000000000006"), Class::Weth, 18), // WETH
    (999, address!("B8CE59FC3717ada4C02eaDF9682A9e934F625ebb"), Class::Usdt, 6), // USDT
    (999, address!("b88339CB7199b77E23DB6E890353E22632Ba630f"), Class::Usdc, 6), // USDC
    (1135, address!("03C7054BCB39f7b2e5B2c7AcB37583e32D70Cfa3"), Class::Wbtc, 8), // WBTC
    (1135, address!("05D032ac25d322df992303dCa074EE7392C117b9"), Class::Usdt, 6), // USDT
    (1135, address!("4200000000000000000000000000000000000006"), Class::Weth, 18), // WETH
    (1135, address!("F242275d3a6527d877f2c927a82D9b057609cc71"), Class::Usdc, 6), // USDC.e
    (1868, address!("3A337a6adA9d885b6Ad95ec48F9b75f197b5AE35"), Class::Usdt, 6), // USDT
    (1868, address!("4200000000000000000000000000000000000006"), Class::Weth, 18), // WETH
    (1868, address!("bA9986D2381edf1DA03B0B9c1f8b00dc4AacC369"), Class::Usdc, 6), // USDC.e
    (4217, address!("20C00000000000000000000014f22CA97301EB73"), Class::Usdt, 6), // USDT
    (4217, address!("20C000000000000000000000b9537d11c60E8b50"), Class::Usdc, 6), // USDC.e
    (4326, address!("4200000000000000000000000000000000000006"), Class::Weth, 18), // WETH
    (4326, address!("B8CE59FC3717ada4C02eaDF9682A9e934F625ebb"), Class::Usdt, 6), // USDT
    (4663, address!("0Bd7D308f8E1639FAb988df18A8011f41EAcAD73"), Class::Weth, 18), // WETH
    (5042, address!("3600000000000000000000000000000000000000"), Class::Usdc, 6), // USDC
    (8453, address!("4200000000000000000000000000000000000006"), Class::Weth, 18), // WETH
    (8453, address!("50c5725949A6F0c72E6C4a641F24049A917DB0Cb"), Class::Dai, 18), // DAI
    (8453, address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), Class::Usdc, 6), // USDC
    (8453, address!("d9aAEc86B65D86f6A7B5B1b0c42FFA531710b6CA"), Class::Usdc, 6), // USDbC
    (8453, address!("fde4C96c8593536E31F229EA8f37b2ADa2699bb2"), Class::Usdt, 6), // USDT
    (9745, address!("2d661C89D812261039AF9764eceaAee884f5F67F"), Class::Usdc, 6), // USDC
    (9745, address!("9895D81bB462A195b4922ED7De0e3ACD007c32CB"), Class::Weth, 18), // WETH
    (9745, address!("B8CE59FC3717ada4C02eaDF9682A9e934F625ebb"), Class::Usdt, 6), // USDT
    (34443, address!("4200000000000000000000000000000000000006"), Class::Weth, 18), // WETH
    (34443, address!("cDd475325D6F564d27247D1DddBb0DAc6fA0a5CF"), Class::Wbtc, 8), // WBTC
    (34443, address!("d988097fb8612cc24eeC14542bC03424c656005f"), Class::Usdc, 6), // USDC.e
    (34443, address!("f0F161fDA2712DB8b566946122a5af183995e2eD"), Class::Usdt, 6), // USDT
    (41455, address!("18d25B4e18165c97e1285212e5d1f80eDD6d3Aa7"), Class::Usdc, 6), // USDC.e
    (41455, address!("B3f0eE446723f4258862D949B4c9688e7e7d35d3"), Class::Weth, 18), // WETH
    (41455, address!("D648529D4803d3467bA8850577BEd4e4b8Ae583C"), Class::Usdt, 6), // USDT
    (42161, address!("2f2a2543B76A4166549F7aaB2e75Bef0aefC5B0f"), Class::Wbtc, 8), // WBTC
    (42161, address!("82aF49447D8a07e3bd95BD0d56f35241523fBab1"), Class::Weth, 18), // WETH
    (42161, address!("DA10009cBd5D07dd0CeCc66161FC93D7c9000da1"), Class::Dai, 18), // DAI
    (42161, address!("FF970A61A04b1cA14834A43f5dE4533eBDDB5CC8"), Class::Usdc, 6), // USDC.e
    (42161, address!("Fd086bC7CD5C481DCC9C85ebE478A1C0b69FCbb9"), Class::Usdt, 6), // USDT
    (42161, address!("af88d065e77c8cC2239327C5EDb3A432268e5831"), Class::Usdc, 6), // USDC
    (43114, address!("9702230A8Ea53601f5cD2dc00fDBc13d4dF4A8c7"), Class::Usdt, 6), // USDT
    (43114, address!("B97EF9Ef8734C71904D8002F8b6Bc66Dd9c48a6E"), Class::Usdc, 6), // USDC
    (57073, address!("0200C29006150606B650577BBE7B6248F58470c1"), Class::Usdt, 6), // USDT
    (57073, address!("2D270e6886d130D724215A266106e6832161EAEd"), Class::Usdc, 6), // USDC
    (57073, address!("4200000000000000000000000000000000000006"), Class::Weth, 18), // WETH
    (59144, address!("176211869cA2b568f2A7D4EE941E073a821EE1ff"), Class::Usdc, 6), // USDC
    (59144, address!("3aAB2285ddcDdaD8edf438C1bAB47e1a9D05a9b4"), Class::Wbtc, 8), // WBTC
    (59144, address!("4AF15ec2A0BD43Db75dd04E62FAA3B8EF36b00d5"), Class::Dai, 18), // DAI
    (59144, address!("A219439258ca9da29E9Cc4cE5596924745e12B93"), Class::Usdt, 6), // USDT
    (59144, address!("e5D7C2a44FfDDf6b295A15c148167daaAf5Cf34f"), Class::Weth, 18), // WETH
    (81457, address!("4300000000000000000000000000000000000004"), Class::Weth, 18), // WETH
    (81457, address!("F7bc58b8D8f97ADC129cfC4c9f45Ce3C0E1D2692"), Class::Wbtc, 8), // WBTC
    (534352, address!("06eFdBFf2a14a7c8E15944D1F4A48F9F95F663A4"), Class::Usdc, 6), // USDC
    (534352, address!("3C1BCa5a656e69edCD0D4E36BEbb3FcDAcA60Cf1"), Class::Wbtc, 8), // WBTC
    (534352, address!("5300000000000000000000000000000000000004"), Class::Weth, 18), // WETH
    (534352, address!("f55BEC9cafDbE8730f096Aa55dad6D22d44099Df"), Class::Usdt, 6), // USDT
    (7777777, address!("4200000000000000000000000000000000000006"), Class::Weth, 18), // WETH
    (7777777, address!("CccCCccc7021b32EBb4e8C08314bD62F7c653EC4"), Class::Usdc, 6), // USDzC
];

pub fn token(chain_id: u64, token: Address) -> Option<(Class, u8)> {
    TOKENS.iter().find(|(c, t, ..)| *c == chain_id && *t == token).map(|(_, _, k, d)| (*k, *d))
}

/// Destination chains: every EVM chain with an Across token listed.
pub fn is_destination(chain_id: u64) -> bool {
    TOKENS.iter().any(|(c, ..)| *c == chain_id)
}
