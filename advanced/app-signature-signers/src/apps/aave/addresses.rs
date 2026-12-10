//! Aave v3 deployments, per chain. Every address here is copied from the BGD Labs Aave address
//! book, the source the Aave interface itself builds from:
//! https://github.com/bgd-labs/aave-address-book/tree/main/src
//!
//! - markets (`POOL`, `WETH_GATEWAY`, the ParaSwap adapters `SWAP_COLLATERAL_ADAPTER`,
//!   `REPAY_WITH_COLLATERAL_ADAPTER`, `DEBT_SWAP_ADAPTER`, `WITHDRAW_SWAP_ADAPTER`,
//!   `DEFAULT_INCENTIVES_CONTROLLER`) and reserves (`<SYMBOL>_UNDERLYING`, `_A_TOKEN`,
//!   `_V_TOKEN`, `_STATA_TOKEN`): `AaveV3<Chain>.sol`;
//! - the Safety Module (`STK_AAVE`, `STK_GHO`): `AaveSafetyModule.sol`;
//! - Umbrella (`UMBRELLA_BATCH_HELPER`, `UMBRELLA_REWARDS_CONTROLLER`, `STK_*_V1`):
//!   `UmbrellaEthereum.sol`;
//! - savings GHO (`SGHO`) and GHO (`GHO_TOKEN`): `GhoEthereum.sol`.
//!
//! The reserve tables are generated from the address book (one line per `<SYMBOL>_UNDERLYING`
//! with an `_A_TOKEN` and a `_V_TOKEN`). A reserve listed after they were generated isn't here:
//! requests that touch it are refused (fail closed) until the table is regenerated.

use {
    crate::chains::{self, ARBITRUM, AVALANCHE, BASE, BNB, ETHEREUM, OPTIMISM, POLYGON},
    alloy::primitives::{Address, address},
};

/// One Aave reserve: the underlying token, its aToken, its variable debt token and, where the
/// address book lists one, its static aToken wrapper (stata token, used by Umbrella).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reserve {
    pub symbol: &'static str,
    pub underlying: Address,
    pub a_token: Address,
    pub v_token: Address,
    pub stata: Option<Address>,
}

const fn r(symbol: &'static str, underlying: Address, a_token: Address, v_token: Address, stata: Option<Address>) -> Reserve {
    Reserve { symbol, underlying, a_token, v_token, stata }
}

/// One Aave v3 market (a Pool and its periphery). The same shape fits Aave v3 forks (SparkLend).
#[derive(Debug, Clone)]
pub struct Market {
    pub name: &'static str,
    pub pool: Address,
    /// `WrappedTokenGatewayV3`: ETH (native) in and out.
    pub gateway: Option<Address>,
    /// `ParaSwapLiquiditySwapAdapter`: collateral swaps.
    pub swap_collateral_adapter: Option<Address>,
    /// `ParaSwapRepayAdapter`: repay with collateral.
    pub repay_with_collateral_adapter: Option<Address>,
    /// `ParaSwapDebtSwapAdapter`: debt swaps.
    pub debt_swap_adapter: Option<Address>,
    /// `ParaSwapWithdrawSwapAdapter`: withdraw and swap.
    pub withdraw_swap_adapter: Option<Address>,
    /// `RewardsController` (liquidity mining).
    pub incentives: Option<Address>,
    pub reserves: &'static [Reserve],
}

impl Market {
    pub fn reserve(&self, underlying: Address) -> Option<&Reserve> {
        self.reserves.iter().find(|r| r.underlying == underlying)
    }

    pub fn reserve_by_a_token(&self, a_token: Address) -> Option<&Reserve> {
        self.reserves.iter().find(|r| r.a_token == a_token)
    }

    pub fn reserve_by_v_token(&self, v_token: Address) -> Option<&Reserve> {
        self.reserves.iter().find(|r| r.v_token == v_token)
    }

    /// The ParaSwap adapters this market has.
    pub fn adapters(&self) -> impl Iterator<Item = Address> + '_ {
        [self.swap_collateral_adapter, self.repay_with_collateral_adapter, self.debt_swap_adapter, self.withdraw_swap_adapter]
            .into_iter()
            .flatten()
    }

    /// Contracts a user may approve for this market: the Pool, the gateway and the adapters.
    pub fn spenders(&self) -> impl Iterator<Item = Address> + '_ {
        [self.pool].into_iter().chain(self.gateway).chain(self.adapters())
    }

    /// Who may receive credit delegation: the gateway (`borrowETH`) and the debt swap adapter.
    pub fn delegatees(&self) -> impl Iterator<Item = Address> + '_ {
        self.gateway.into_iter().chain(self.debt_swap_adapter)
    }
}

/// The Safety Module, Umbrella and savings GHO (Ethereum only).
#[derive(Debug, Clone)]
pub struct Staking {
    /// Safety Module staked tokens (`StakedTokenV3`) and the token each one stakes.
    pub safety_module: &'static [(Address, Address)],
    pub umbrella_batch_helper: Address,
    pub umbrella_rewards_controller: Address,
    /// Umbrella stake tokens (ERC-4626) and their asset.
    pub umbrella_stake_tokens: &'static [(Address, Address)],
    /// Savings GHO (ERC-4626) and GHO.
    pub sgho: (Address, Address),
}

#[derive(Debug, Clone)]
pub struct Deployment {
    pub chain_id: u64,
    pub markets: &'static [Market],
    pub wrapped_native: Address,
    pub staking: Option<Staking>,
}

impl Deployment {
    pub fn market_of_pool(&self, pool: Address) -> Option<&Market> {
        self.markets.iter().find(|m| m.pool == pool)
    }

    pub fn market_of_gateway(&self, gw: Address) -> Option<&Market> {
        self.markets.iter().find(|m| m.gateway == Some(gw))
    }

    pub fn market_of_adapter(&self, a: Address) -> Option<&Market> {
        self.markets.iter().find(|m| m.adapters().any(|x| x == a))
    }

    /// The market and reserve an aToken belongs to.
    pub fn a_token(&self, a: Address) -> Option<(&Market, &Reserve)> {
        self.markets.iter().find_map(|m| m.reserve_by_a_token(a).map(|r| (m, r)))
    }

    pub fn v_token(&self, v: Address) -> Option<(&Market, &Reserve)> {
        self.markets.iter().find_map(|m| m.reserve_by_v_token(v).map(|r| (m, r)))
    }

    pub fn is_incentives(&self, a: Address) -> bool {
        self.markets.iter().any(|m| m.incentives == Some(a))
    }
}

pub const CHAINS: &[u64] = &[ETHEREUM, OPTIMISM, BNB, POLYGON, BASE, ARBITRUM, AVALANCHE];

const STAKING_ETHEREUM: Staking = Staking {
    // AaveSafetyModule.sol: STK_AAVE (stakes AAVE, AaveV3Ethereum.sol AAVE_UNDERLYING) and
    // STK_GHO (stakes GHO, GhoEthereum.sol GHO_TOKEN).
    safety_module: &[
        (address!("4da27a545c0c5B758a6BA100e3a049001de870f5"), address!("7Fc66500c84A76Ad7e9c93437bFc5Ac33E2DDaE9")),
        (address!("1a88Df1cFe15Af22B3c4c783D4e6F7F9e0C1885d"), address!("40D16FC0246aD3160Ccc09B8D0D3A2cD28aE6C2f")),
    ],
    umbrella_batch_helper: address!("Ce6Ced23118EDEb23054E06118a702797b13fc2F"),
    umbrella_rewards_controller: address!("4655Ce3D625a63d30bA704087E52B4C31E38188B"),
    // UmbrellaEthereum.sol STK_WA_USDC_V1, STK_WA_USDT_V1, STK_WA_WETH_V1 (assets: the USDC,
    // USDT and WETH stata tokens) and STK_GHO_V1 (asset: GHO).
    umbrella_stake_tokens: &[
        (address!("6bf183243FdD1e306ad2C4450BC7dcf6f0bf8Aa6"), address!("D4fa2D31b7968E448877f69A96DE69f5de8cD23E")),
        (address!("A484Ab92fe32B143AEE7019fC1502b1dAA522D31"), address!("7Bc3485026Ac48b6cf9BaF0A377477Fff5703Af8")),
        (address!("aAFD07D53A7365D3e9fb6F3a3B09EC19676B73Ce"), address!("0bfc9d54Fc184518A81162F8fB99c2eACa081202")),
        (address!("4f827A63755855cDf3e8f3bcD20265C833f15033"), address!("40D16FC0246aD3160Ccc09B8D0D3A2cD28aE6C2f")),
    ],
    // GhoEthereum.sol SGHO, GHO_TOKEN.
    sgho: (address!("E1753F2e00940cC31213dd92013cF019DFE4ca1d"), address!("40D16FC0246aD3160Ccc09B8D0D3A2cD28aE6C2f")),
};

pub fn deployment(chain_id: u64) -> Option<Deployment> {
    let wrapped_native = chains::wrapped_native(chain_id)?;
    let (markets, staking): (&'static [Market], _) = match chain_id {
        ETHEREUM => (ETHEREUM_MARKETS, Some(STAKING_ETHEREUM)),
        OPTIMISM => (OPTIMISM_MARKETS, None),
        BNB => (BNB_MARKETS, None),
        POLYGON => (POLYGON_MARKETS, None),
        BASE => (BASE_MARKETS, None),
        ARBITRUM => (ARBITRUM_MARKETS, None),
        AVALANCHE => (AVALANCHE_MARKETS, None),
        _ => return None,
    };
    Some(Deployment { chain_id, markets, wrapped_native, staking })
}

#[allow(clippy::too_many_arguments)]
const fn market(
    name: &'static str,
    pool: Address,
    gateway: Address,
    swap_collateral: Address,
    repay_with_collateral: Address,
    debt_swap: Address,
    withdraw_swap: Address,
    incentives: Address,
    reserves: &'static [Reserve],
) -> Market {
    Market {
        name,
        pool,
        gateway: Some(gateway),
        swap_collateral_adapter: Some(swap_collateral),
        repay_with_collateral_adapter: Some(repay_with_collateral),
        debt_swap_adapter: Some(debt_swap),
        withdraw_swap_adapter: Some(withdraw_swap),
        incentives: Some(incentives),
        reserves,
    }
}

// Arguments: POOL, WETH_GATEWAY, SWAP_COLLATERAL_ADAPTER, REPAY_WITH_COLLATERAL_ADAPTER,
// DEBT_SWAP_ADAPTER, WITHDRAW_SWAP_ADAPTER, DEFAULT_INCENTIVES_CONTROLLER.
const ETHEREUM_MARKETS: &[Market] = &[
    // AaveV3Ethereum.sol (Core market).
    market(
        "Ethereum Core",
        address!("87870Bca3F3fD6335C3F4ce8392D69350B4fA4E2"),
        address!("d01607c3C5eCABa394D8be377a08590149325722"),
        address!("ADC0A53095A0af87F3aa29FE0715B5c28016364e"),
        address!("35bb522b102326ea3F1141661dF4626C87000e3E"),
        address!("d7852E139a7097E119623de0751AE53a61efb442"),
        address!("78F8Bd884C3D738B74B420540659c82f392820e0"),
        address!("8164Cc65827dcFe994AB23944CBC90e0aa80bFcb"),
        ETHEREUM_RESERVES,
    ),
    // AaveV3EthereumLido.sol (Prime market).
    market(
        "Ethereum Prime",
        address!("4e033931ad43597d96D6bcc25c280717730B58B1"),
        address!("3167C452fA3fa1e5C16bB83Bc0fde4519C464299"),
        address!("D0887AA7fEBC8962c622493646195e7c76D94fCE"),
        address!("66E1aBdb06e7363a618D65a910c540dfED23754f"),
        address!("d1B2dec98A95B773C4909B5CD8FB455F467A527f"),
        address!("43eDB797834151D041619EEF833Edc784B509dAE"),
        address!("8164Cc65827dcFe994AB23944CBC90e0aa80bFcb"),
        ETHEREUM_LIDO_RESERVES,
    ),
];

// AaveV3Optimism.sol.
const OPTIMISM_MARKETS: &[Market] = &[market(
    "Optimism",
    address!("794a61358D6845594F94dc1DB02A252b5b4814aD"),
    address!("5f2508cAE9923b02316254026CD43d7902866725"),
    address!("830C5A67a0C95D69dA5fb7801Ac1773c6fB53857"),
    address!("5d4D4007A4c6336550DdAa2a7c0d5e7972eebd16"),
    address!("E28E2c8d240dd5eBd0adcab86fbD79df7a052034"),
    address!("78F8Bd884C3D738B74B420540659c82f392820e0"),
    address!("929EC64c34a17401F460460D4B9390518E5B473e"),
    OPTIMISM_RESERVES,
)];

// AaveV3Arbitrum.sol.
const ARBITRUM_MARKETS: &[Market] = &[market(
    "Arbitrum",
    address!("794a61358D6845594F94dc1DB02A252b5b4814aD"),
    address!("5283BEcEd7ADF6D003225C13896E536f2D4264FF"),
    address!("F3C3F14dd7BDb7E03e6EBc3bc5Ffc6D66De12251"),
    address!("E28E2c8d240dd5eBd0adcab86fbD79df7a052034"),
    address!("63dfa7c09Dc2Ff4030d6B8Dc2ce6262BF898C8A4"),
    address!("5598BbFA2f4fE8151f45bBA0a3edE1b54B51a0a9"),
    address!("929EC64c34a17401F460460D4B9390518E5B473e"),
    ARBITRUM_RESERVES,
)];

// AaveV3Base.sol.
const BASE_MARKETS: &[Market] = &[market(
    "Base",
    address!("A238Dd80C259a72e81d7e4664a9801593F98d1c5"),
    address!("a0d9C1E9E48Ca30c8d8C3B5D69FF5dc1f6DFfC24"),
    address!("2E549104c516b8657A7D888494DfbAbD7C70b464"),
    address!("63dfa7c09Dc2Ff4030d6B8Dc2ce6262BF898C8A4"),
    address!("b12e82DF057BF16ecFa89D7D089dc7E5C1Dc057B"),
    address!("5598BbFA2f4fE8151f45bBA0a3edE1b54B51a0a9"),
    address!("f9cc4F0D883F1a1eb2c253bdb46c254Ca51E1F44"),
    BASE_RESERVES,
)];

// AaveV3Polygon.sol.
const POLYGON_MARKETS: &[Market] = &[market(
    "Polygon",
    address!("794a61358D6845594F94dc1DB02A252b5b4814aD"),
    address!("BC302053db3aA514A3c86B9221082f162B91ad63"),
    address!("C4aff49fCeD8ac1D818a6DCAB063f9f97E66ec5E"),
    address!("5d4D4007A4c6336550DdAa2a7c0d5e7972eebd16"),
    address!("E28E2c8d240dd5eBd0adcab86fbD79df7a052034"),
    address!("78F8Bd884C3D738B74B420540659c82f392820e0"),
    address!("929EC64c34a17401F460460D4B9390518E5B473e"),
    POLYGON_RESERVES,
)];

// AaveV3Avalanche.sol.
const AVALANCHE_MARKETS: &[Market] = &[market(
    "Avalanche",
    address!("794a61358D6845594F94dc1DB02A252b5b4814aD"),
    address!("2825cE5921538d17cc15Ae00a8B24fF759C6CDaE"),
    address!("2Cf641F7C0eac2788A7924B82d6Ca8EB7bAa4E3A"),
    address!("5d4D4007A4c6336550DdAa2a7c0d5e7972eebd16"),
    address!("E28E2c8d240dd5eBd0adcab86fbD79df7a052034"),
    address!("78F8Bd884C3D738B74B420540659c82f392820e0"),
    address!("929EC64c34a17401F460460D4B9390518E5B473e"),
    AVALANCHE_RESERVES,
)];

// AaveV3BNB.sol.
const BNB_MARKETS: &[Market] = &[market(
    "BNB",
    address!("6807dc923806fE8Fd134338EABCA509979a7e0cB"),
    address!("0c2C95b24529664fE55D4437D7A31175CFE6c4f7"),
    address!("33E0b3fc976DC9C516926BA48CfC0A9E10a2aAA5"),
    address!("5598BbFA2f4fE8151f45bBA0a3edE1b54B51a0a9"),
    address!("5d4D4007A4c6336550DdAa2a7c0d5e7972eebd16"),
    address!("5E2d083417D12d4B0824E14Ecd48D26831F4Da7D"),
    address!("C206C2764A9dBF27d599613b8F9A63ACd1160ab4"),
    BNB_RESERVES,
)];

// Reserve tables, generated from the address book (`r(symbol, underlying, aToken, vToken,
// stata)`).

/// `AaveV3Ethereum.sol`: 68 reserves.
pub const ETHEREUM_RESERVES: &[Reserve] = &[
    r("WETH", address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), address!("4d5F47FA6A74757f35C14fD3a6Ef8E3C9BC514E8"), address!("eA51d7853EEFb32b6ee06b1C12E6dcCA88Be0fFE"), Some(address!("0bfc9d54Fc184518A81162F8fB99c2eACa081202"))),
    r("wstETH", address!("7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0"), address!("0B925eD163218f6662a35e0f0371Ac234f9E9371"), address!("C96113eED8cAB59cD8A66813bCB0cEb29F06D2e4"), None),
    r("WBTC", address!("2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599"), address!("5Ee5bf7ae06D1Be5997A1A72006FE6C607eC6DE8"), address!("40aAbEf1aa8f0eEc637E0E7d92fbfFB2F26A8b7B"), Some(address!("2A5D51e22A8010701674E0c3D45E9aCf7b9C8a62"))),
    r("USDC", address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), address!("98C23E9d8f34FEFb1B7BD6a91B7FF122F4e16F5c"), address!("72E95b8931767C79bA4EeE721354d6E99a61D004"), Some(address!("D4fa2D31b7968E448877f69A96DE69f5de8cD23E"))),
    r("DAI", address!("6B175474E89094C44Da98b954EedeAC495271d0F"), address!("018008bfb33d285247A21d44E50697654f754e63"), address!("cF8d0c70c850859266f5C338b38F9D663181C314"), Some(address!("5caF5a86f39073637Ac7c8A7b5290871de80cb9b"))),
    r("LINK", address!("514910771AF9Ca656af840dff83E8264EcF986CA"), address!("5E8C8A7243651DB1384C0dDfDbE39761E8e7E51a"), address!("4228F8895C7dDA20227F6a5c6751b8Ebf19a6ba8"), None),
    r("AAVE", address!("7Fc66500c84A76Ad7e9c93437bFc5Ac33E2DDaE9"), address!("A700b4eB416Be35b2911fd5Dee80678ff64fF6C9"), address!("Bae535520Abd9f8C85E58929e0006A2c8B372F74"), None),
    r("cbETH", address!("Be9895146f7AF43049ca1c1AE358B0541Ea49704"), address!("977b6fc5dE62598B08C85AC8Cf2b745874E8b78c"), address!("0c91bcA95b5FE69164cE583A2ec9429A569798Ed"), None),
    r("USDT", address!("dAC17F958D2ee523a2206206994597C13D831ec7"), address!("23878914EFE38d27C4D67Ab83ed1b93A74D4086a"), address!("6df1C1E379bC5a00a7b4C6e67A203333772f45A8"), Some(address!("7Bc3485026Ac48b6cf9BaF0A377477Fff5703Af8"))),
    r("rETH", address!("ae78736Cd615f374D3085123A210448E74Fc6393"), address!("Cc9EE9483f662091a1de4795249E24aC0aC2630f"), address!("ae8593DD575FE29A9745056aA91C4b746eee62C8"), None),
    r("LUSD", address!("5f98805A4E8be255a32880FDeC7F6728C6568bA0"), address!("3Fe6a295459FAe07DF8A0ceCC36F37160FE86AA9"), address!("33652e48e4B74D18520f11BfE58Edd2ED2cEc5A2"), None),
    r("CRV", address!("D533a949740bb3306d119CC777fa900bA034cd52"), address!("7B95Ec873268a6BFC6427e7a28e396Db9D0ebc65"), address!("1b7D3F4b3c032a5AE656e30eeA4e8E1Ba376068F"), None),
    r("MKR", address!("9f8F72aA9304c8B593d555F12eF6589cC3A579A2"), address!("8A458A9dc9048e005d22849F470891b840296619"), address!("6Efc73E54E41b27d2134fF9f98F15550f30DF9B1"), None),
    r("SNX", address!("C011a73ee8576Fb46F5E1c5751cA3B9Fe0af2a6F"), address!("C7B4c17861357B8ABB91F25581E7263E08DCB59c"), address!("8d0de040e8aAd872eC3c33A3776dE9152D3c34ca"), None),
    r("BAL", address!("ba100000625a3754423978a60c9317c58a424e3D"), address!("2516E7B3F76294e03C42AA4c5b5b4DCE9C436fB8"), address!("3D3efceb4Ff0966D34d9545D3A2fa2dcdBf451f2"), None),
    r("UNI", address!("1f9840a85d5aF5bf1D1762F925BDADdC4201F984"), address!("F6D2224916DDFbbab6e6bd0D1B7034f4Ae0CaB18"), address!("F64178Ebd2E2719F2B1233bCb5Ef6DB4bCc4d09a"), None),
    r("LDO", address!("5A98FcBEA516Cf06857215779Fd812CA3beF1B32"), address!("9A44fd41566876A39655f74971a3A6eA0a17a454"), address!("c30808705C01289A3D306ca9CAB081Ba9114eC82"), None),
    r("ENS", address!("C18360217D8F7Ab5e7c516566761Ea12Ce7F9D72"), address!("545bD6c032eFdde65A377A6719DEF2796C8E0f2e"), address!("d180D7fdD4092f07428eFE801E17BC03576b3192"), None),
    r("ONE_INCH", address!("111111111117dC0aa78b770fA6A738034120C302"), address!("71Aef7b30728b9BB371578f36c5A1f1502a5723e"), address!("A38fCa8c6Bf9BdA52E76EB78f08CaA3BE7c5A970"), None),
    r("FRAX", address!("853d955aCEf822Db058eb8505911ED77F175b99e"), address!("d4e245848d6E1220DBE62e155d89fa327E43CB06"), address!("88B8358F5BC87c2D7E116cCA5b65A9eEb2c5EA3F"), None),
    r("GHO", address!("40D16FC0246aD3160Ccc09B8D0D3A2cD28aE6C2f"), address!("00907f9921424583e7ffBfEdf84F92B7B2Be4977"), address!("786dBff3f1292ae8F92ea68Cf93c30b34B1ed04B"), None),
    r("RPL", address!("D33526068D116cE69F19A9ee46F0bd304F21A51f"), address!("B76CF92076adBF1D9C39294FA8e7A67579FDe357"), address!("8988ECA19D502fd8b9CCd03fA3bD20a6f599bc2A"), Some(address!("91ad1f5443cF356010D2171D6D26B11C309c4b16"))),
    r("sDAI", address!("83F20F44975D03b1b09e64809B757c47f942BEeA"), address!("4C612E3B15b96Ff9A6faED838F8d07d479a8dD4c"), address!("8Db9D35e117d8b93C6Ca9b644b25BaD5d9908141"), None),
    r("STG", address!("Af5191B0De278C7286d6C7CC6ab6BB8A73bA2Cd6"), address!("1bA9843bD4327c6c77011406dE5fA8749F7E3479"), address!("655568bDd6168325EC7e58Bf39b21A856F906Dc2"), None),
    r("KNC", address!("deFA4e8a7bcBA345F687a2f1456F5Edd9CE97202"), address!("5b502e3796385E1e9755d7043B9C945C3aCCeC9C"), address!("253127Ffc04981cEA8932F406710661c2f2c3fD2"), None),
    r("FXS", address!("3432B6A60D23Ca0dFCa7761B7ab56459D9C964D0"), address!("82F9c5ad306BBa1AD0De49bB5FA6F01bf61085ef"), address!("68e9f0aD4e6f8F5DB70F6923d4d6d5b225B83b16"), None),
    r("crvUSD", address!("f939E0A03FB07F59A73314E73794Be0E57ac1b4E"), address!("b82fa9f31612989525992FCfBB09AB22Eff5c85A"), address!("028f7886F3e937f8479efaD64f31B3fE1119857a"), None),
    r("PYUSD", address!("6c3ea9036406852006290770BEdFcAbA0e23A0e8"), address!("0C0d01AbF3e6aDfcA0989eBbA9d6e85dD58EaB1E"), address!("57B67e4DE077085Fd0AF2174e9c14871BE664546"), Some(address!("b51EDdDD8c47856D81C8681EA71404Cec93E92c6"))),
    r("weETH", address!("Cd5fE23C85820F7B72D0926FC9b05b43E359b7ee"), address!("Bdfa7b7893081B35Fb54027489e2Bc7A38275129"), address!("77ad9BF13a52517AD698D65913e8D381300c8Bf3"), None),
    r("osETH", address!("f1C9acDc66974dFB6dEcB12aA385b9cD01190E38"), address!("927709711794F3De5DdBF1D176bEE2D55Ba13c21"), address!("8838eefF2af391863E1Bb8b1dF563F86743a8470"), None),
    r("USDe", address!("4c9EDD5852cd905f086C759E8383e09bff1E68B3"), address!("4F5923Fc5FD4a93352581b38B7cD26943012DECF"), address!("015396E1F286289aE23a762088E863b3ec465145"), Some(address!("5F9D59db355b4A60501544637b00e94082cA575b"))),
    r("ETHx", address!("A35b1B31Ce002FBF2058D22F30f95D405200A15b"), address!("1c0E06a0b1A4c160c17545FF2A951bfcA57C0002"), address!("08a8Dc81AeA67F84745623aC6c72CDA3967aab8b"), None),
    r("sUSDe", address!("9D39A5DE30e57443BfF2A8307A4256c8797A3497"), address!("4579a27aF00A62C0EB156349f31B345c08386419"), address!("eFFDE9BFA8EC77c14C364055a200746d6e12BeD6"), None),
    r("tBTC", address!("18084fbA666a33d37592fA2633fD49a74DD93a88"), address!("10Ac93971cdb1F5c778144084242374473c350Da"), address!("AC50890a80A2731eb1eA2e9B4F29569CeB06D960"), None),
    r("cbBTC", address!("cbB7C0000aB88B473b1f5aFd9ef808440eed33Bf"), address!("5c647cE0Ae10658ec44FA4E11A51c96e94efd1Dd"), address!("eB284A70557EFe3591b9e6D9D720040E02c54a4d"), None),
    r("USDS", address!("dC035D45d973E3EC169d2276DDab16f1e407384F"), address!("32a6268f9Ba3642Dda7892aDd74f1D34469A4259"), address!("490E0E6255bF65b43E2e02F7acB783c5e04572Ff"), Some(address!("b80B3215EA8183a064073f9892eb64236160a4dF"))),
    r("rsETH", address!("A1290d69c65A6Fe4DF752f95823fae25cB99e5A7"), address!("2D62109243b87C4bA3EE7bA1D91B0dD0A074d7b1"), address!("6De3E52A1B7294A34e271a508082b1Ff4a37E30e"), None),
    r("LBTC", address!("8236a87084f8B84306f72007F36F2618A5634494"), address!("65906988ADEe75306021C417a1A3458040239602"), address!("68aeB290C7727D899B47c56d1c96AEAC475cD0dD"), None),
    r("eBTC", address!("657e8C867D8B37dCC18fA4Caead9C45EB088C642"), address!("5fefd7069a7D91d01f269DADE14526CCF3487810"), address!("47eD0509e64615c0d5C6d39AF1B38D02Bc9fE58f"), None),
    r("RLUSD", address!("8292Bb45bf1Ee4d140127049757C2E0fF06317eD"), address!("Fa82580c16A31D0c1bC632A36F82e83EfEF3Eec0"), address!("BdFe7aD7976d5d7E0965ea83a81Ca1bCfF7e84a9"), Some(address!("6A1792a91C08e9f0bFe7a990871B786643237f0F"))),
    r("PT_eUSDE_29MAY2025", address!("50D2C7992b802Eef16c04FeADAB310f31866a545"), address!("4B0821e768Ed9039a70eD1E80E15E76a5bE5Df5F"), address!("3c20fbFD32243Dd9899301C84bCe17413EeE0A0C"), None),
    r("PT_sUSDE_31JUL2025", address!("3b3fB9C57858EF816833dC91565EFcd85D96f634"), address!("DE6eF6CB4aBd3A473ffC2942eEf5D84536F8E864"), address!("8C6FeaF5d58BA1A6541F9c4aF685f62bFCBaC3b1"), None),
    r("USDtb", address!("C139190F447e929f090Edeb554D95AbB8b18aC1C"), address!("Ec4ef66D4fCeEba34aBB4dE69dB391Bc5476ccc8"), address!("eA85a065F87FE28Aa8Fbf0D6C7deC472b106252C"), Some(address!("2FE4dC166ADbc0B39EdB47F4324F00A7374daBF7"))),
    r("PT_USDe_31JUL2025", address!("917459337CaAC939D41d7493B3999f571D20D667"), address!("312ffC57778CEfa11989733e6E08143E7E229c1c"), address!("d90DA2Df915B87fE1621A7F2201FbF4ff2cCA031"), None),
    r("PT_eUSDE_14AUG2025", address!("14Bdc3A3AE09f5518b923b69489CBcAfB238e617"), address!("2eDff5AF94334fBd7C38ae318edf1c40e072b73B"), address!("22517fE16DEd08e52E7EA3423A2EA4995b1f1731"), None),
    r("eUSDe", address!("90D2af7d622ca3141efA4d8f1F24d86E5974Cc8F"), address!("5F9190496e0DFC831C3bd307978de4a245E2F5cD"), address!("48351fCc9536dA440AE9471220F6dC921b0eB703"), None),
    r("FBTC", address!("C96dE26018A54D51c097160568752c4E3BD6C364"), address!("cCA43ceF272c30415866914351fdfc3E881bb7c2"), address!("4A35FD7F93324Cc48bc12190D3F37493437b1Eff"), None),
    r("EURC", address!("1aBaEA1f7C830bD89Acc67eC4af516284b1bC33c"), address!("AA6e91C82942aeAE040303Bf96c15a6dBcB82CA0"), address!("6c82c66622Eb360FC973D3F492f9D8E9eA538b08"), Some(address!("476a2D04AB8A7fb93E13aC14f2c077866ff13500"))),
    r("PT_sUSDE_25SEP2025", address!("9F56094C450763769BA0EA9Fe2876070c0fD5F77"), address!("5f4a0873a3A02f7C0CB0e13a1d4362a1AD90e751"), address!("c9AD8Dd111e6384128146467aAf92B81EC422848"), None),
    r("PT_USDe_25SEP2025", address!("BC6736d346a5eBC0dEbc997397912CD9b8FAe10a"), address!("38A5357Ce55c81add62aBc84Fb32981e2626ADEf"), address!("0D8486E1CAbf3C9407B3DdA0cfc4d9C3101fB683"), None),
    r("tETH", address!("D11c452fc99cF405034ee446803b6F6c1F6d5ED8"), address!("481a2acf3A72ffDc602A9541896Ca1DB87f86cf7"), address!("7EC9Afe70f8FD603282eBAcbc9058A83623E2899"), None),
    r("ezETH", address!("bf5495Efe5DB9ce00f80364C8B423567e58d2110"), address!("4E2a4d9B3DF7Aae73b418Bd39F3af9e148E3F479"), address!("730318dB7b830d324fC3fEDDB1d212Ec64bD3141"), None),
    r("XAUt", address!("68749665FF8D2d112Fa859AA293F07A622782F38"), address!("8A2b6f94Ff3A89a03E8c02Ee92b55aF90c9454A2"), address!("a665bB258D2a732C170dFD505924214c0b1AC74F"), None),
    r("PT_sUSDE_27NOV2025", address!("e6A934089BBEe34F832060CE98848359883749B3"), address!("285866acB0d60105B4Ed350a463361c2d9afA0E2"), address!("690Df181701C11C53EA33bBF303C25834b66bD14"), None),
    r("PT_USDe_27NOV2025", address!("62C6E813b9589C3631Ba0Cdb013acdB8544038B7"), address!("38C503a438185cDE29b5cF4dC1442FD6F074F1cc"), address!("2CE7e7b238985A8aD3863De03F200B245B0c1216"), None),
    r("PT_USDe_5FEB2026", address!("1F84a51296691320478c98b8d77f2Bbd17D34350"), address!("E728577e9a1Fe7032bc309B4541F58f45443866e"), address!("9D244A99801dc05cbC04183769c17056B8A1Ad53"), None),
    r("PT_sUSDE_5FEB2026", address!("E8483517077afa11A9B07f849cee2552f040d7b2"), address!("be54767735fB7Acca2aa7E2d209a6f705073536D"), address!("A803414f84fCEF00e745bE7CC2A315908927f15D"), None),
    r("mUSD", address!("acA92E438df0B2401fF60dA7E4337B687a2435DA"), address!("Aa0200d169fF3ba9385c12E073c5d1d30434AE7b"), address!("E35e6A0D3AbC28289f5d4C2d262a133Df936b98D"), None),
    r("syrupUSDT", address!("356B8d89c1e1239Cbbb9dE4815c39A1474d5BA7D"), address!("24Ab03a9a5Bc2C49E5523e8d915A3536ac38B91D"), address!("AEf73b04654931B94920a3D7AE62032b79fB6d0c"), None),
    r("USDG", address!("e343167631d89B6Ffc58B88d6b7fB0228795491D"), address!("7c0477d085ECb607CF8429f3eC91Ae5E1e460F4F"), address!("4f97B950a30321c181E974971E156E19fAD184A3"), Some(address!("2DF6DfbD281F127a3690c87E4572076778a9EDa5"))),
    r("PT_USDe_7MAY2026", address!("AeBf0Bb9f57E89260d57f31AF34eB58657d96Ce0"), address!("E036478Da9A7ed89b56FE39A06e1FC1a4b38D4Ea"), address!("04142fc546D59838852873bba5C8827601A13FC8"), None),
    r("PT_sUSDE_7MAY2026", address!("3de0ff76E8b528C092d47b9DaC775931cef80F49"), address!("81b76ff3FeD28BA0B4a5D4c76Bd5C13Bd0641d86"), address!("762Edb8D79b97487F82093f85059e42EeEf61E9e"), None),
    r("PT_srUSDe_2APR2026", address!("9Bf45ab47747F4B4dD09B3C2c73953484b4eB375"), address!("1241ec22C9BdF16BA1Eb636F2a8de7e28A4343Cf"), address!("acD3d3FaCeA0424984F662827B988f4581a3cE31"), None),
    r("BTCb", address!("B0F70C0bD6FD87dbEb7C10dC692a2a6106817072"), address!("12b70410D60f926558245f769059eA3Fc7A7353E"), address!("6C67e666BB954d4bE23e9F1cE20e7E8699d29339"), None),
    r("PT_srUSDe_25JUN2026", address!("619D75E3b790eBC21c289f2805Bb7177A7D732E2"), address!("A78Eba24D89e70A03ddB7AC195A15E53315aA5b4"), address!("9Ba896531F878Ed5f0A4F73E82d63bA7b424F910"), None),
    r("PT_USDG_28MAY2026", address!("9db38D74a0D29380899aD354121DfB521aDb0548"), address!("A9ecb0503075124cc0B786096849A331FBe9EE6D"), address!("1a83eCA2d3b0cea2595Fb11Ec60cb2D428217C2e"), None),
    r("PT_srUSDe_22OCT2026", address!("59bC9FaE5D62B19d4f8d07D758047aCb9EE19d34"), address!("01E69a58ca3ddc695820ce6f66FBdf3fA55D0545"), address!("4Af166c6F2CF882f7B196E3625c3E8f2Fe2a8083"), None),
    r("cirBTC", address!("72DFB2E44f59C5AD2bAFE84314E5b99a7cd5075E"), address!("0914FC8025D04739AA9BF2FA6c454DB159E78e35"), address!("E5E56b2Db3d13687b791004004F3C29776d97816"), None),
];

/// `AaveV3EthereumLido.sol`: 9 reserves.
pub const ETHEREUM_LIDO_RESERVES: &[Reserve] = &[
    r("wstETH", address!("7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0"), address!("C035a7cf15375cE2706766804551791aD035E0C2"), address!("E439edd2625772AA635B437C099C607B6eb7d35f"), Some(address!("775F661b0bD1739349b9A2A3EF60be277c5d2D29"))),
    r("WETH", address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"), address!("fA1fDbBD71B0aA16162D76914d69cD8CB3Ef92da"), address!("91b7d78BF92db564221f6B5AeE744D1727d1Dd1e"), Some(address!("0FE906e030a44eF24CA8c7dC7B7c53A6C4F00ce9"))),
    r("USDS", address!("dC035D45d973E3EC169d2276DDab16f1e407384F"), address!("09AA30b182488f769a9824F15E6Ce58591Da4781"), address!("2D9fe18b6c35FE439cC15D932cc5C943bf2d901E"), None),
    r("USDC", address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"), address!("2A1FBcb52Ed4d9b23daD17E1E8Aed4BB0E6079b8"), address!("eD90dE2D824Ee766c6Fd22E90b12e598f681dc9F"), None),
    r("ezETH", address!("bf5495Efe5DB9ce00f80364C8B423567e58d2110"), address!("74e5664394998f13B07aF42446380ACef637969f"), address!("08e1bba76D27841dD91FAb4b3a636A0D5CF8c3E9"), None),
    r("sUSDe", address!("9D39A5DE30e57443BfF2A8307A4256c8797A3497"), address!("c2015641564a5914A17CB9A92eC8d8feCfa8f2D0"), address!("2ABbAab3EF4e4A899d39e7EC996b5715E76b399a"), None),
    r("GHO", address!("40D16FC0246aD3160Ccc09B8D0D3A2cD28aE6C2f"), address!("18eFE565A5373f430e2F809b97De30335B3ad96A"), address!("18577F0f4A0B2Ee6F4048dB51c7acd8699F97DB8"), Some(address!("C71Ea051a5F82c67ADcF634c36FFE6334793D24C"))),
    r("rsETH", address!("A1290d69c65A6Fe4DF752f95823fae25cB99e5A7"), address!("56D919E7B25aA42F3F8a4BC77b8982048F2E84B4"), address!("2c2163f120cf58631368981BC16e90190Bc6C644"), None),
    r("tETH", address!("D11c452fc99cF405034ee446803b6F6c1F6d5ED8"), address!("ce8c60fd8390eFCc3Fc66A3f0bd64BEb969e750E"), address!("e7ea6125490ae4594aD9B44D05dFF9F2A4343134"), None),
];

/// `AaveV3Optimism.sol`: 14 reserves.
pub const OPTIMISM_RESERVES: &[Reserve] = &[
    r("DAI", address!("DA10009cBd5D07dd0CeCc66161FC93D7c9000da1"), address!("82E64f49Ed5EC1bC6e43DAD4FC8Af9bb3A2312EE"), address!("8619d80FB0141ba7F184CbF22fd724116D9f7ffC"), Some(address!("61b620FAd391b53A2D0973b10a3Ed69558d5c66E"))),
    r("LINK", address!("350a791Bfc2C21F9Ed5d10980Dad2e2638ffa7f6"), address!("191c10Aa4AF7C30e871E70C95dB0E4eb77237530"), address!("953A573793604aF8d41F306FEb8274190dB4aE0e"), Some(address!("C438643b0eee8a314eEC53eb8A1Ee6467C88fc24"))),
    r("USDCe", address!("7F5c764cBc14f9669B88837ca1490cCa17c31607"), address!("625E7708f30cA75bfd92586e17077590C60eb4cD"), address!("FCCf3cAbbe80101232d343252614b6A3eE81C989"), Some(address!("0B590eF479c8e03825Ae779839aCb4583aCc15FD"))),
    r("WBTC", address!("68f180fcCe6836688e9084f035309E29Bf0A2095"), address!("078f358208685046a11C85e8ad32895DED33A249"), address!("92b42c66840C7AD907b4BF74879FF3eF7c529473"), Some(address!("EA9020a9e04C557478daD749A1aaD242b443042C"))),
    r("WETH", address!("4200000000000000000000000000000000000006"), address!("e50fA9b3c56FfB159cB0FCA61F5c9D750e8128c8"), address!("0c84331e39d6658Cd6e6b9ba04736cC4c4734351"), Some(address!("464b808c2C7E04b07e860fDF7a91870620246148"))),
    r("USDT", address!("94b008aA00579c1307B0EF2c499aD98a8ce58e58"), address!("6ab707Aca953eDAeFBc4fD23bA73294241490620"), address!("fb00AC187a8Eb5AFAE4eACE434F493Eb62672df7"), Some(address!("927CfF131fD5B43FC992D071929b2c095d6E4b70"))),
    r("AAVE", address!("76FB31fb4af56892A25e32cFC43De717950c9278"), address!("f329e36C7bF6E5E86ce2150875a84Ce77f477375"), address!("E80761Ea617F66F96274eA5e8c37f03960ecC679"), Some(address!("527604E4D87A7562ec653dbe2878D0DCAB7f1972"))),
    r("sUSD", address!("8c6f28f2F1A3C87F0f938b96d27520d9751ec8d9"), address!("6d80113e533a2C0fe82EaBD35f1875DcEA89Ea97"), address!("4a1c3aD6Ed28a636ee1751C69071f6be75DEb8B8"), Some(address!("0ec63A55a688E5Ba26afe8d9250114505E8b60a0"))),
    r("OP", address!("4200000000000000000000000000000000000042"), address!("513c7E3a9c69cA3e22550eF58AC1C0088e918FFf"), address!("77CA01483f379E58174739308945f044e1a764dc"), Some(address!("712Ef4D78f43ecAfa106ea003704a908C99D7f11"))),
    r("wstETH", address!("1F32b1c2345538c0c6f582fCB022739c4A194Ebb"), address!("c45A479877e1e9Dfe9FcD4056c699575a1045dAA"), address!("34e2eD44EF7466D5f9E0b782B5c08b57475e7907"), Some(address!("baF95bB30CDab3d5b7a11B67EDeF5631bD62be86"))),
    r("LUSD", address!("c40F949F8a4e094D1b49a23ea9241D289B7b2819"), address!("8Eb270e296023E9D92081fdF967dDd7878724424"), address!("CE186F6Cccb0c955445bb9d10C59caE488Fea559"), Some(address!("413093E03d6aeE4F2F7e48D4b88881bf4932b249"))),
    r("MAI", address!("dFA46478F9e5EA86d57387849598dbFB2e964b02"), address!("8ffDf2DE812095b1D19CB146E4c004587C0A0692"), address!("A8669021776Bc142DfcA87c21b4A52595bCbB40a"), None),
    r("rETH", address!("9Bcef72be871e61ED4fBbc7630889beE758eb81D"), address!("724dc807b04555b71ed48a6896b6F41593b8C637"), address!("f611aEb5013fD2c0511c9CD55c7dc5C1140741A6"), Some(address!("8e6a81b9d541A0CeA090818B62C4B2DE7f2A2Cf7"))),
    r("USDCn", address!("0b2C639c533813f4Aa9D7837CAf62653d097Ff85"), address!("38d693cE1dF5AaDF7bC62595A37D667aD57922e5"), address!("5D557B07776D12967914379C71a1310e917C7555"), Some(address!("41B334E9F2C0ED1f30fD7c351874a6071C53a78E"))),
];

/// `AaveV3Arbitrum.sol`: 20 reserves.
pub const ARBITRUM_RESERVES: &[Reserve] = &[
    r("DAI", address!("DA10009cBd5D07dd0CeCc66161FC93D7c9000da1"), address!("82E64f49Ed5EC1bC6e43DAD4FC8Af9bb3A2312EE"), address!("8619d80FB0141ba7F184CbF22fd724116D9f7ffC"), Some(address!("f253BD61aEd0E9D62523eA76CD6F38B4a51dA145"))),
    r("LINK", address!("f97f4df75117a78c1A5a0DBb814Af92458539FB4"), address!("191c10Aa4AF7C30e871E70C95dB0E4eb77237530"), address!("953A573793604aF8d41F306FEb8274190dB4aE0e"), Some(address!("EAB84053B99f2ec4433F5121A1CB1524c8c998F8"))),
    r("USDCe", address!("FF970A61A04b1cA14834A43f5dE4533eBDDB5CC8"), address!("625E7708f30cA75bfd92586e17077590C60eb4cD"), address!("FCCf3cAbbe80101232d343252614b6A3eE81C989"), Some(address!("E6D5923281c89DC989D00817387292387552d5C1"))),
    r("WBTC", address!("2f2a2543B76A4166549F7aaB2e75Bef0aefC5B0f"), address!("078f358208685046a11C85e8ad32895DED33A249"), address!("92b42c66840C7AD907b4BF74879FF3eF7c529473"), Some(address!("52Dc1FEeFA4f9a99221F93D79da46Ae89b8c0967"))),
    r("WETH", address!("82aF49447D8a07e3bd95BD0d56f35241523fBab1"), address!("e50fA9b3c56FfB159cB0FCA61F5c9D750e8128c8"), address!("0c84331e39d6658Cd6e6b9ba04736cC4c4734351"), Some(address!("4cE13a79f45C1Be00BdABD38B764aC28C082704E"))),
    r("USDT", address!("Fd086bC7CD5C481DCC9C85ebE478A1C0b69FCbb9"), address!("6ab707Aca953eDAeFBc4fD23bA73294241490620"), address!("fb00AC187a8Eb5AFAE4eACE434F493Eb62672df7"), Some(address!("a6D12574eFB239FC1D2099732bd8b5dC6306897F"))),
    r("AAVE", address!("ba5DdD1f9d7F570dc94a51479a000E3BCE967196"), address!("f329e36C7bF6E5E86ce2150875a84Ce77f477375"), address!("E80761Ea617F66F96274eA5e8c37f03960ecC679"), Some(address!("d3642A6e9fa95961130497727DC3aE6c38D625E7"))),
    r("EURS", address!("D22a58f79e9481D1a88e00c343885A588b34b68B"), address!("6d80113e533a2C0fe82EaBD35f1875DcEA89Ea97"), address!("4a1c3aD6Ed28a636ee1751C69071f6be75DEb8B8"), None),
    r("wstETH", address!("5979D7b546E38E414F7E9822514be443A4800529"), address!("513c7E3a9c69cA3e22550eF58AC1C0088e918FFf"), address!("77CA01483f379E58174739308945f044e1a764dc"), Some(address!("e98fc055c99DECD8Da0c111B090885d5d15C774E"))),
    r("MAI", address!("3F56e0c36d275367b8C502090EDF38289b3dEa0d"), address!("c45A479877e1e9Dfe9FcD4056c699575a1045dAA"), address!("34e2eD44EF7466D5f9E0b782B5c08b57475e7907"), None),
    r("rETH", address!("EC70Dcb4A1EFa46b8F2D97C310C9c4790ba5ffA8"), address!("8Eb270e296023E9D92081fdF967dDd7878724424"), address!("CE186F6Cccb0c955445bb9d10C59caE488Fea559"), Some(address!("bB8A61425DFE172AA3a6f882aAFaBA00B32b7d59"))),
    r("LUSD", address!("93b346b6BC2548dA6A1E7d98E9a421B42541425b"), address!("8ffDf2DE812095b1D19CB146E4c004587C0A0692"), address!("A8669021776Bc142DfcA87c21b4A52595bCbB40a"), None),
    r("USDCn", address!("af88d065e77c8cC2239327C5EDb3A432268e5831"), address!("724dc807b04555b71ed48a6896b6F41593b8C637"), address!("f611aEb5013fD2c0511c9CD55c7dc5C1140741A6"), Some(address!("7F6501d3B98eE91f9b9535E4b0ac710Fb0f9e0bc"))),
    r("FRAX", address!("17FC002b466eEc40DaE837Fc4bE5c67993ddBd6F"), address!("38d693cE1dF5AaDF7bC62595A37D667aD57922e5"), address!("5D557B07776D12967914379C71a1310e917C7555"), None),
    r("ARB", address!("912CE59144191C1204E64559FE8253a0e49E6548"), address!("6533afac2E7BCCB20dca161449A13A32D391fb00"), address!("44705f578135cC5d703b4c9c122528C73Eb87145"), Some(address!("f09EDbF2655B2A56753bD60D22CeAB2AC5D04188"))),
    r("weETH", address!("35751007a407ca6FEFfE80b3cB397736D2cf4dbe"), address!("8437d7C167dFB82ED4Cb79CD44B7a32A1dd95c77"), address!("3ca5FA07689F266e907439aFd1fBB59c44fe12f6"), Some(address!("D9E3Ef2c12de90E3b03F7b7E3964956a71920d40"))),
    r("GHO", address!("7dfF72693f6A4149b17e7C6314655f6A9F7c8B33"), address!("eBe517846d0F36eCEd99C735cbF6131e1fEB775D"), address!("18248226C16BF76c032817854E7C83a2113B4f06"), Some(address!("D089B4cb88Dacf4e27be869A00e9f7e2E3C18193"))),
    r("ezETH", address!("2416092f143378750bb29b79eD961ab195CcEea5"), address!("EA1132120ddcDDA2F119e99Fa7A27a0d036F7Ac9"), address!("1fFD28689DA7d0148ff0fCB669e9f9f0Fc13a219"), Some(address!("4ff50C17df0D1b788d021ACd85039810a1aA68A1"))),
    r("rsETH", address!("4186BFC76E2E237523CBC30FD220FE055156b41F"), address!("6b030Ff3FB9956B1B69f475B77aE0d3Cf2CC5aFa"), address!("80cA0d8C38d2e2BcbaB66aA1648Bd1C7160500FE"), None),
    r("tBTC", address!("6c84a8f1c29108F47a79964b5Fe888D4f4D0dE40"), address!("62fC96b27a510cF4977B59FF952Dc32378Cc221d"), address!("B5b46F918C2923fC7f26DB76e8a6A6e9C4347Cf9"), None),
];

/// `AaveV3Base.sol`: 15 reserves.
pub const BASE_RESERVES: &[Reserve] = &[
    r("WETH", address!("4200000000000000000000000000000000000006"), address!("D4a0e0b9149BCee3C920d2E00b5dE09138fd8bb7"), address!("24e6e0795b3c7c71D965fCc4f371803d1c1DcA1E"), Some(address!("e298b938631f750DD409fB18227C4a23dCdaab9b"))),
    r("cbETH", address!("2Ae3F1Ec7F1F5012CFEab0185bfc7aa3cf0DEc22"), address!("cf3D55c10DB69f28fD1A75Bd73f3D8A2d9c595ad"), address!("1DabC36f19909425f654777249815c073E8Fd79F"), Some(address!("5e8B674127B321DC344c078e58BBACc3f3008962"))),
    r("USDbC", address!("d9aAEc86B65D86f6A7B5B1b0c42FFA531710b6CA"), address!("0a1d576f3eFeF75b330424287a95A366e8281D54"), address!("7376b2F323dC56fCd4C191B34163ac8a84702DAB"), Some(address!("74D4D1D440c9679b1013999Bd91507eAa2fff651"))),
    r("wstETH", address!("c1CBa3fCea344f92D9239c08C0568f6F2F0ee452"), address!("99CBC45ea5bb7eF3a5BC08FB1B7E56bB2442Ef0D"), address!("41A7C3f5904ad176dACbb1D99101F59ef0811DC1"), Some(address!("0830820D1A9aa1554364752d6D8F55C836871B74"))),
    r("USDC", address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"), address!("4e65fE4DbA92790696d040ac24Aa414708F5c0AB"), address!("59dca05b6c26dbd64b5381374aAaC5CD05644C28"), Some(address!("C768c589647798a6EE01A91FdE98EF2ed046DBD6"))),
    r("weETH", address!("04C0599Ae5A44757c0af6F9eC3b93da8976c150A"), address!("7C307e128efA31F540F2E2d976C995E0B65F51F6"), address!("8D2e3F1f4b38AA9f1ceD22ac06019c7561B03901"), Some(address!("6acD0a165fD70A84b6b50d955ff3628700bAAf4b"))),
    r("cbBTC", address!("cbB7C0000aB88B473b1f5aFd9ef808440eed33Bf"), address!("Bdb9300b7CDE636d9cD4AFF00f6F009fFBBc8EE6"), address!("05e08702028de6AaD395DC6478b554a56920b9AD"), Some(address!("FA2A03b6f4A65fB1Af64f7d935fDBf78693df9aF"))),
    r("ezETH", address!("2416092f143378750bb29b79eD961ab195CcEea5"), address!("DD5745756C2de109183c6B5bB886F9207bEF114D"), address!("bc4f5631f2843488792e4F1660d0A51Ba489bdBd"), Some(address!("F8F10f39116716e89498c1c5E94137ADa11b2BC7"))),
    r("GHO", address!("6Bb7a212910682DCFdbd5BCBb3e28FB4E8da10Ee"), address!("067ae75628177FD257c2B1e500993e1a0baBcBd1"), address!("38e59ADE183BbEb94583d44213c8f3297e9933e9"), Some(address!("88b1Cd4b430D95b406E382C3cDBaE54697a0286E"))),
    r("wrsETH", address!("EDfa23602D0EC14714057867A78d01e94176BEA0"), address!("80a94C36747CF51b2FbabDfF045f6D22c1930eD1"), address!("e9541C77a111bCAa5dF56839bbC50894eba7aFcb"), Some(address!("Ca79190050739D27B61e24B085DD4Af990254Ec2"))),
    r("LBTC", address!("ecAc9C5F704e954931349Da37F60E39f515c11c1"), address!("90072A4aA69B5Eb74984Ab823EFC5f91e90b3a72"), address!("a2525b3f058846075506903d792d58C5a0D834c9"), None),
    r("EURC", address!("60a3E35Cc302bFA44Cb288Bc5a4F316Fdb1adb42"), address!("90DA57E0A6C0d166Bf15764E03b83745Dc90025B"), address!("03D01595769333174036832e18fA2f17C74f8161"), Some(address!("729F75Aff28c726e32403e80cef2aFb518CFbfa7"))),
    r("AAVE", address!("63706e401c06ac8513145b7687A14804d17f814b"), address!("67EAF2BeE4384a2f84Da9Eb8105C661C123736BA"), address!("cEC1Ea95dDEF7CFC27D3D9615E05b035af460978"), Some(address!("4170aa42631d60160171C60d523A2783565261b9"))),
    r("tBTC", address!("236aa50979D5f3De3Bd1Eeb40E81137F22ab794b"), address!("bcFFB4B3beADc989Bd1458740952aF6EC8fBE431"), address!("182cDEEC1D52ccad869d621bA422F449FA5809f5"), None),
    r("syrupUSDC", address!("660975730059246A68521a3e2FBD4740173100f5"), address!("D7424238CcbE7b7198Ab3cFE232e0271E22da7bd"), address!("57B8C05ee2cD9d0143eBC21FBD9288C39B9F716c"), Some(address!("aD785bd1666c582FcAb74088ce73BDF4c9da1f20"))),
];

/// `AaveV3Polygon.sol`: 21 reserves.
pub const POLYGON_RESERVES: &[Reserve] = &[
    r("DAI", address!("8f3Cf7ad23Cd3CaDbD9735AFf958023239c6A063"), address!("82E64f49Ed5EC1bC6e43DAD4FC8Af9bb3A2312EE"), address!("8619d80FB0141ba7F184CbF22fd724116D9f7ffC"), None),
    r("LINK", address!("53E0bca35eC356BD5ddDFebbD1Fc0fD03FaBad39"), address!("191c10Aa4AF7C30e871E70C95dB0E4eb77237530"), address!("953A573793604aF8d41F306FEb8274190dB4aE0e"), None),
    r("USDCe", address!("2791Bca1f2de4661ED88A30C99A7a9449Aa84174"), address!("625E7708f30cA75bfd92586e17077590C60eb4cD"), address!("FCCf3cAbbe80101232d343252614b6A3eE81C989"), Some(address!("E1a9178Ad1815099004145eC00Eb516B54c93CEB"))),
    r("WBTC", address!("1BFD67037B42Cf73acF2047067bd4F2C47D9BfD6"), address!("078f358208685046a11C85e8ad32895DED33A249"), address!("92b42c66840C7AD907b4BF74879FF3eF7c529473"), None),
    r("WETH", address!("7ceB23fD6bC0adD59E62ac25578270cFf1b9f619"), address!("e50fA9b3c56FfB159cB0FCA61F5c9D750e8128c8"), address!("0c84331e39d6658Cd6e6b9ba04736cC4c4734351"), None),
    r("USDT0", address!("c2132D05D31c914a87C6611C10748AEb04B58e8F"), address!("6ab707Aca953eDAeFBc4fD23bA73294241490620"), address!("fb00AC187a8Eb5AFAE4eACE434F493Eb62672df7"), Some(address!("2eaD203C5C1C00612B1DdbBb20e4180dA822d6ff"))),
    r("AAVE", address!("D6DF932A45C0f255f85145f286eA0b292B21C90B"), address!("f329e36C7bF6E5E86ce2150875a84Ce77f477375"), address!("E80761Ea617F66F96274eA5e8c37f03960ecC679"), None),
    r("WPOL", address!("0d500B1d8E8eF31E21C99d1Db9A6444d3ADf1270"), address!("6d80113e533a2C0fe82EaBD35f1875DcEA89Ea97"), address!("4a1c3aD6Ed28a636ee1751C69071f6be75DEb8B8"), None),
    r("CRV", address!("172370d5Cd63279eFa6d502DAB29171933a610AF"), address!("513c7E3a9c69cA3e22550eF58AC1C0088e918FFf"), address!("77CA01483f379E58174739308945f044e1a764dc"), None),
    r("SUSHI", address!("0b3F868E0BE5597D5DB7fEB59E1CADBb0fdDa50a"), address!("c45A479877e1e9Dfe9FcD4056c699575a1045dAA"), address!("34e2eD44EF7466D5f9E0b782B5c08b57475e7907"), None),
    r("GHST", address!("385Eeac5cB85A38A9a07A70c73e0a3271CfB54A7"), address!("8Eb270e296023E9D92081fdF967dDd7878724424"), address!("CE186F6Cccb0c955445bb9d10C59caE488Fea559"), None),
    r("BAL", address!("9a71012B13CA4d3D0Cdc72A177DF3ef03b0E76A3"), address!("8ffDf2DE812095b1D19CB146E4c004587C0A0692"), address!("A8669021776Bc142DfcA87c21b4A52595bCbB40a"), None),
    r("DPI", address!("85955046DF4668e1DD369D2DE9f3AEB98DD2A369"), address!("724dc807b04555b71ed48a6896b6F41593b8C637"), address!("f611aEb5013fD2c0511c9CD55c7dc5C1140741A6"), None),
    r("EURS", address!("E111178A87A3BFf0c8d18DECBa5798827539Ae99"), address!("38d693cE1dF5AaDF7bC62595A37D667aD57922e5"), address!("5D557B07776D12967914379C71a1310e917C7555"), None),
    r("jEUR", address!("4e3Decbb3645551B8A19f0eA1678079FCB33fB4c"), address!("6533afac2E7BCCB20dca161449A13A32D391fb00"), address!("44705f578135cC5d703b4c9c122528C73Eb87145"), None),
    r("EURA", address!("E0B52e49357Fd4DAf2c15e02058DCE6BC0057db4"), address!("8437d7C167dFB82ED4Cb79CD44B7a32A1dd95c77"), address!("3ca5FA07689F266e907439aFd1fBB59c44fe12f6"), None),
    r("miMATIC", address!("a3Fa99A148fA48D14Ed51d610c367C61876997F1"), address!("eBe517846d0F36eCEd99C735cbF6131e1fEB775D"), address!("18248226C16BF76c032817854E7C83a2113B4f06"), None),
    r("stMATIC", address!("3A58a54C066FdC0f2D55FC9C89F0415C92eBf3C4"), address!("EA1132120ddcDDA2F119e99Fa7A27a0d036F7Ac9"), address!("6b030Ff3FB9956B1B69f475B77aE0d3Cf2CC5aFa"), None),
    r("MaticX", address!("fa68FB4628DFF1028CFEc22b4162FCcd0d45efb6"), address!("80cA0d8C38d2e2BcbaB66aA1648Bd1C7160500FE"), address!("B5b46F918C2923fC7f26DB76e8a6A6e9C4347Cf9"), None),
    r("wstETH", address!("03b54A6e9a984069379fae1a4fC4dBAE93B3bCCD"), address!("f59036CAEBeA7dC4b86638DFA2E3C97dA9FcCd40"), address!("77fA66882a8854d883101Fb8501BD3CaD347Fc32"), None),
    r("USDCn", address!("3c499c542cEF5E3811e1192ce70d8cC03d5c3359"), address!("A4D94019934D8333Ef880ABFFbF2FDd611C762BD"), address!("E701126012EC0290822eEA17B794454d1AF8b030"), Some(address!("79261231698B26Ed9085b59ae89d59843Ae925a8"))),
];

/// `AaveV3Avalanche.sol`: 18 reserves.
pub const AVALANCHE_RESERVES: &[Reserve] = &[
    r("DAIe", address!("d586E7F844cEa2F87f50152665BCbc2C279D8d70"), address!("82E64f49Ed5EC1bC6e43DAD4FC8Af9bb3A2312EE"), address!("8619d80FB0141ba7F184CbF22fd724116D9f7ffC"), Some(address!("C38aD3527A4B821BF437639cBA8Bf567BFa63A13"))),
    r("LINKe", address!("5947BB275c521040051D82396192181b413227A3"), address!("191c10Aa4AF7C30e871E70C95dB0E4eb77237530"), address!("953A573793604aF8d41F306FEb8274190dB4aE0e"), Some(address!("61933AF56431280EE4e5667133D8aF6322D64B32"))),
    r("USDC", address!("B97EF9Ef8734C71904D8002F8b6Bc66Dd9c48a6E"), address!("625E7708f30cA75bfd92586e17077590C60eb4cD"), address!("FCCf3cAbbe80101232d343252614b6A3eE81C989"), Some(address!("e1bFC96d95BAdCB10Ff013Cb0C9C6c737ca07009"))),
    r("WBTCe", address!("50b7545627a5162F82A992c33b87aDc75187B218"), address!("078f358208685046a11C85e8ad32895DED33A249"), address!("92b42c66840C7AD907b4BF74879FF3eF7c529473"), None),
    r("WETHe", address!("49D5c2BdFfac6CE2BFdB6640F4F80f226bc10bAB"), address!("e50fA9b3c56FfB159cB0FCA61F5c9D750e8128c8"), address!("0c84331e39d6658Cd6e6b9ba04736cC4c4734351"), Some(address!("dFD2b2437a94108323045C282fF1916de5Ac6Af7"))),
    r("USDt", address!("9702230A8Ea53601f5cD2dc00fDBc13d4dF4A8c7"), address!("6ab707Aca953eDAeFBc4fD23bA73294241490620"), address!("fb00AC187a8Eb5AFAE4eACE434F493Eb62672df7"), Some(address!("59933c571d200dc6A7Fd1CDa22495dB442082E34"))),
    r("AAVEe", address!("63a72806098Bd3D9520cC43356dD78afe5D386D9"), address!("f329e36C7bF6E5E86ce2150875a84Ce77f477375"), address!("E80761Ea617F66F96274eA5e8c37f03960ecC679"), Some(address!("7883978D1F322641a3AaA82Bac3b0a6Dee7A171E"))),
    r("WAVAX", address!("B31f66AA3C1e785363F0875A1B74E27b85FD66c7"), address!("6d80113e533a2C0fe82EaBD35f1875DcEA89Ea97"), address!("4a1c3aD6Ed28a636ee1751C69071f6be75DEb8B8"), Some(address!("D7da0De6Ef4f51d6206bF2A35fCd2030F54c3F7B"))),
    r("sAVAX", address!("2b2C81e08f1Af8835a78Bb2A90AE924ACE0eA4bE"), address!("513c7E3a9c69cA3e22550eF58AC1C0088e918FFf"), address!("77CA01483f379E58174739308945f044e1a764dc"), Some(address!("7D0394F8898fBA73836Bf12bD606228887705895"))),
    r("FRAX", address!("D24C2Ad096400B6FBcd2ad8B24E7acBc21A1da64"), address!("c45A479877e1e9Dfe9FcD4056c699575a1045dAA"), address!("34e2eD44EF7466D5f9E0b782B5c08b57475e7907"), Some(address!("3929336Afd0BBa6FCAbB67dFB78610379C66B43B"))),
    r("MAI", address!("5c49b268c9841AFF1Cc3B0a418ff5c3442eE3F3b"), address!("8Eb270e296023E9D92081fdF967dDd7878724424"), address!("CE186F6Cccb0c955445bb9d10C59caE488Fea559"), None),
    r("BTCb", address!("152b9d0FdC40C096757F570A51E494bd4b943E50"), address!("8ffDf2DE812095b1D19CB146E4c004587C0A0692"), address!("A8669021776Bc142DfcA87c21b4A52595bCbB40a"), Some(address!("2d324fD1Ca86D90f61B0965d2db2f86d22eA4B74"))),
    r("AUSD", address!("00000000eFE302BEAA2b3e6e1b18d08D69a9012a"), address!("724dc807b04555b71ed48a6896b6F41593b8C637"), address!("DC1fad70953Bb3918592b6fCc374fe05F5811B6a"), Some(address!("45cf39EeB437FA95Bb9b52c0105254a6BD25D01e"))),
    r("GHO", address!("fc421aD3C883Bf9E7C4f42dE845C4e4405799e73"), address!("f611aEb5013fD2c0511c9CD55c7dc5C1140741A6"), address!("38d693cE1dF5AaDF7bC62595A37D667aD57922e5"), Some(address!("79459f4C9AfC902488109D058C3E76ed0B037c41"))),
    r("EURC", address!("C891EB4cbdEFf6e073e859e987815Ed1505c2ACD"), address!("8a9FdE6925a839F6B1932d16B36aC026F8d3FbdB"), address!("5D557B07776D12967914379C71a1310e917C7555"), None),
    r("USDe", address!("5d3a1Ff2b6BAb83b63cd9AD0787074081a52ef34"), address!("6533afac2E7BCCB20dca161449A13A32D391fb00"), address!("6B4b37618D85Db2a7b469983C888040F7F05Ea3D"), None),
    r("sUSDe", address!("211Cc4DD073734dA055fbF44a2b4667d5E5fE5d2"), address!("44705f578135cC5d703b4c9c122528C73Eb87145"), address!("8437d7C167dFB82ED4Cb79CD44B7a32A1dd95c77"), None),
    r("wrsETH", address!("7bFd4CA2a6Cf3A3fDDd645D10B323031afe47FF0"), address!("40B4BAEcc69B882e8804f9286b12228C27F8c9BF"), address!("3ca5FA07689F266e907439aFd1fBB59c44fe12f6"), None),
];

/// `AaveV3BNB.sol`: 8 reserves.
pub const BNB_RESERVES: &[Reserve] = &[
    r("Cake", address!("0E09FaBB73Bd3Ade0a17ECC321fD13a19e81cE82"), address!("4199CC1F5ed0d796563d7CcB2e036253E2C18281"), address!("E20dBC7119c635B1B51462f844861258770e0699"), None),
    r("WBNB", address!("bb4CdB9CBd36B01bD1cBaEBF2De08d9173bc095c"), address!("9B00a09492a626678E5A3009982191586C444Df9"), address!("0E76414d433ddfe8004d2A7505d218874875a996"), None),
    r("BTCB", address!("7130d2A12B9BCbFAe4f2634d864A1Ee1Ce3Ead9c"), address!("56a7ddc4e848EbF43845854205ad71D5D5F72d3D"), address!("7b1E82F4f542fbB25D64c5523Fe3e44aBe4F2702"), None),
    r("ETH", address!("2170Ed0880ac9A755fd29B2688956BD959F933F8"), address!("2E94171493fAbE316b6205f1585779C887771E2F"), address!("8FDea7891b4D6dbdc746309245B316aF691A636C"), None),
    r("USDC", address!("8AC76a51cc950d9822D68b83fE1Ad97B32Cd580d"), address!("00901a076785e0906d1028c7d6372d247bec7d61"), address!("cDBBEd5606d9c5C98eEedd67933991dC17F0c68d"), None),
    r("USDT", address!("55d398326f99059fF775485246999027B3197955"), address!("a9251ca9DE909CB71783723713B21E4233fbf1B1"), address!("F8bb2Be50647447Fb355e3a77b81be4db64107cd"), None),
    r("FDUSD", address!("c5f0f7b66764F6ec8C8Dff7BA683102295E16409"), address!("75bd1A659bdC62e4C313950d44A2416faB43E785"), address!("E628B8a123e6037f1542e662B9F55141a16945C8"), None),
    r("wstETH", address!("26c5e01524d2E6280A48F2c50fF6De7e52E9611C"), address!("BDFd4E51D3c14a232135f04988a42576eFb31519"), address!("2c391998308c56D7572A8F501D58CB56fB9Fe1C5"), None),
];

