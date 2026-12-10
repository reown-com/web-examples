//! Static (no RPC) tests of the Morpho policy. Fork tests against real transactions are in
//! `tests/fork_morpho.rs`.

use {
    super::{
        IBlueBundlesV1, IERC4626, IMorpho, IVaultBundlesV1, MarketParams, Morpho, PublicAllocations, SignedAuthorization,
        TokenPermit, market_id,
    },
    crate::{
        abi::IERC20,
        apps::morpho::addresses,
        policy::{AppPolicy, codes},
        request::{self, Request, WcMessage},
        simulate::{Asset, SimulationResult},
    },
    alloy::{
        primitives::{Address, Bytes, I256, U256, address},
        sol_types::SolCall,
    },
    serde_json::{Value, json},
    std::collections::BTreeMap,
};

const USER: Address = address!("1111111111111111111111111111111111111111");
const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const FEE_RECIPIENT: Address = address!("6666666666666666666666666666666666666666");
const BLUE: Address = address!("BBBBBbbBBb9cC5e90e3b3Af64bdAF62C37EEFFCb");
const BLUE_BUNDLES: Address = address!("38B0C12AB81976e9417D4ebfe2A34DB6DF22e6AD");
const VAULT_BUNDLES: Address = address!("02912516d49dE997db75B9D7858faAE59209650B");
const STEAKHOUSE_USDC: Address = address!("BEEF01735c132Ada46AA9aA4c54623cAA92A64CB");
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const NOW: u64 = 1_800_000_000;

fn listed_market() -> MarketParams {
    // reUSDe/USDC 77% on Ethereum (listed).
    let d = addresses::deployment(1).unwrap();
    let mp = MarketParams {
        loanToken: USDC,
        collateralToken: address!("dDC0f880ff6e4e22E4B74632fBb43Ce4DF6cCC5a"),
        oracle: address!("0D63495E3e827297C2686158055989da78Eb47fe"),
        irm: address!("870aC11D48B15DB9a138Cf899d20F13F79Ba00BC"),
        lltv: U256::from(770_000_000_000_000_000u64),
    };
    assert!(d.markets.contains(&market_id(&mp)), "pick a listed market for the tests");
    mp
}

fn rogue_market() -> MarketParams {
    MarketParams { oracle: ATTACKER, ..listed_market() }
}

fn request(method: &str, params: Value) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), NOW).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx(to: Address, data: Vec<u8>, value: u64) -> Request {
    request("eth_sendTransaction", json!([{ "from": USER, "to": to, "data": Bytes::from(data), "value": format!("0x{value:x}") }]))
}

fn code(req: &Request) -> &'static str {
    Morpho.inspect(req).unwrap_err().code
}

fn sim(deltas: &[(Address, Asset, i64)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, I256::try_from(*d).unwrap());
    }
    SimulationResult { success: true, deltas: m, ..Default::default() }
}

fn no_permit() -> TokenPermit {
    TokenPermit { kind: 0, data: Bytes::new() }
}

fn supply(mp: MarketParams, fee: u64, recipient: Address) -> Vec<u8> {
    IBlueBundlesV1::blueBundlesV1SupplyCall {
        marketParams: mp,
        assets: U256::from(100),
        loanTokenPermit: no_permit(),
        referralFeePct: U256::from(fee),
        referralFeeRecipient: recipient,
        deadline: U256::from(NOW + 600),
    }
    .abi_encode()
}

#[test]
fn a_bundle_supply_to_a_listed_market_is_capped() {
    let req = tx(BLUE_BUNDLES, supply(listed_market(), 0, Address::ZERO), 0);
    let insp = Morpho.inspect(&req).unwrap();
    assert_eq!(insp.expect.max_outflow[&Asset::Erc20 { token: USDC }], U256::from(100));
    assert!(insp.expect.transit.contains(&BLUE_BUNDLES) && insp.expect.counterparties.contains(&BLUE));
    let usdc = Asset::Erc20 { token: USDC };
    assert!(Morpho.evaluate(&req, &insp, &sim(&[(USER, usdc, -100), (BLUE, usdc, 100)])).is_ok());
    assert_eq!(Morpho.evaluate(&req, &insp, &sim(&[(USER, usdc, -100), (ATTACKER, usdc, 100)])).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn unlisted_markets_and_referral_fees_are_refused() {
    assert_eq!(code(&tx(BLUE_BUNDLES, supply(rogue_market(), 0, Address::ZERO), 0)), "morpho_unlisted_market");
    assert_eq!(code(&tx(BLUE_BUNDLES, supply(listed_market(), 10u64.pow(16), ATTACKER), 0)), "morpho_referral_fee");
}

#[test]
fn eth_only_for_a_wrapped_native_leg_of_the_same_amount() {
    // USDC market, but the call sends ETH.
    assert_eq!(code(&tx(BLUE_BUNDLES, supply(listed_market(), 0, Address::ZERO), 100)), codes::VALUE);
}

#[test]
fn reallocations_only_from_listed_vaults_into_the_market() {
    let mp = listed_market();
    let realloc = |vault: Address, into: MarketParams, penalty: u64| PublicAllocations {
        vault,
        adapter: Address::ZERO,
        marketParams: into,
        fromIdle: true,
        sourceAdapter: Address::ZERO,
        sourceMarketParams: mp.clone(),
        assets: 1000,
        penalty,
    };
    let borrow = |r: Vec<PublicAllocations>| {
        tx(
            BLUE_BUNDLES,
            IBlueBundlesV1::blueBundlesV1SupplyCollateralAndBorrowCall {
                marketParams: mp.clone(),
                collateralAssets: U256::from(1),
                borrowAssets: U256::from(10_000),
                maxLtv: U256::MAX,
                collateralPermit: no_permit(),
                signedAuthorization: SignedAuthorization::default(),
                reallocations: r,
                referralFeePct: U256::ZERO,
                referralFeeRecipient: Address::ZERO,
                deadline: U256::from(NOW + 600),
            }
            .abi_encode(),
            0,
        )
    };
    assert!(Morpho.inspect(&borrow(vec![realloc(STEAKHOUSE_USDC, mp.clone(), 100)])).is_ok());
    assert_eq!(code(&borrow(vec![realloc(ATTACKER, mp.clone(), 100)])), "morpho_unlisted_vault");
    assert_eq!(code(&borrow(vec![realloc(STEAKHOUSE_USDC, rogue_market(), 100)])), codes::UNEXPECTED_FLOW);
    assert_eq!(code(&borrow(vec![realloc(STEAKHOUSE_USDC, mp.clone(), 101)])), codes::UNEXPECTED_FLOW);
}

#[test]
fn vault_deposits_only_into_listed_vaults() {
    let deposit = |vault| {
        IVaultBundlesV1::vaultBundlesV1DepositCall {
            vault,
            assets: U256::from(100),
            maxSharePriceE27: U256::MAX,
            assetPermit: no_permit(),
            referralFeePct: U256::ZERO,
            referralFeeRecipient: Address::ZERO,
            deadline: U256::from(NOW + 600),
        }
        .abi_encode()
    };
    let req = tx(VAULT_BUNDLES, deposit(STEAKHOUSE_USDC), 0);
    let insp = Morpho.inspect(&req).unwrap();
    // The curator's fee shares, minted as interest accrues, are set aside.
    let usdc = Asset::Erc20 { token: USDC };
    let shares = Asset::Erc20 { token: STEAKHOUSE_USDC };
    let s = sim(&[(USER, usdc, -100), (USER, shares, 95), (BLUE, usdc, 100), (FEE_RECIPIENT, shares, 1)]);
    assert!(Morpho.evaluate(&req, &insp, &s).is_ok());
    assert_eq!(code(&tx(VAULT_BUNDLES, deposit(ATTACKER), 0)), "morpho_unlisted_vault");
    // Depositing straight into the vault: shares go to you.
    let direct = IERC4626::depositCall { assets: U256::from(1), receiver: ATTACKER }.abi_encode();
    assert_eq!(code(&tx(STEAKHOUSE_USDC, direct, 0)), codes::RECIPIENT);
    let direct = IERC4626::redeemCall { shares: U256::from(1), receiver: USER, owner: USER }.abi_encode();
    assert!(Morpho.inspect(&tx(STEAKHOUSE_USDC, direct, 0)).is_ok());
}

#[test]
fn blue_calls_are_for_you() {
    let mp = listed_market();
    let borrow = |receiver| IMorpho::borrowCall { marketParams: mp.clone(), assets: U256::from(1), shares: U256::ZERO, onBehalf: USER, receiver }.abi_encode();
    assert!(Morpho.inspect(&tx(BLUE, borrow(USER), 0)).is_ok());
    assert_eq!(code(&tx(BLUE, borrow(ATTACKER), 0)), codes::RECIPIENT);
    let callback = IMorpho::supplyCall { marketParams: mp, assets: U256::from(1), shares: U256::ZERO, onBehalf: USER, data: Bytes::from(vec![1]) }.abi_encode();
    assert_eq!(code(&tx(BLUE, callback, 0)), codes::UNSUPPORTED);
}

#[test]
fn only_bundles_may_be_authorized() {
    let auth = |who, on| IMorpho::setAuthorizationCall { authorized: who, newIsAuthorized: on }.abi_encode();
    assert!(Morpho.inspect(&tx(BLUE, auth(BLUE_BUNDLES, true), 0)).is_ok());
    assert_eq!(code(&tx(BLUE, auth(ATTACKER, true), 0)), codes::APPROVAL);
    assert!(Morpho.inspect(&tx(BLUE, auth(ATTACKER, false), 0)).is_ok());
}

#[test]
fn approvals_only_to_morpho() {
    assert!(Morpho.inspect(&tx(USDC, IERC20::approveCall { spender: BLUE_BUNDLES, amount: U256::MAX }.abi_encode(), 0)).is_ok());
    assert!(Morpho.inspect(&tx(USDC, IERC20::approveCall { spender: STEAKHOUSE_USDC, amount: U256::MAX }.abi_encode(), 0)).is_ok());
    assert_eq!(code(&tx(USDC, IERC20::approveCall { spender: ATTACKER, amount: U256::MAX }.abi_encode(), 0)), codes::APPROVAL);
    // Vault shares are approved to the bundles for a withdrawal.
    assert!(Morpho.inspect(&tx(STEAKHOUSE_USDC, IERC20::approveCall { spender: VAULT_BUNDLES, amount: U256::MAX }.abi_encode(), 0)).is_ok());
}

fn authorization(authorized: Address, deadline: u64) -> Request {
    let td = json!({
        "types": {
            "EIP712Domain": [{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
            "Authorization": [{"name":"authorizer","type":"address"},{"name":"authorized","type":"address"},{"name":"isAuthorized","type":"bool"},{"name":"nonce","type":"uint256"},{"name":"deadline","type":"uint256"}]
        },
        "primaryType": "Authorization",
        "domain": {"chainId":1,"verifyingContract":BLUE},
        "message": {"authorizer":USER,"authorized":authorized,"isAuthorized":true,"nonce":"0","deadline":deadline.to_string()}
    });
    request("eth_signTypedData_v4", json!([USER, td.to_string()]))
}

#[test]
fn authorization_signatures_only_for_bundles() {
    assert!(Morpho.inspect(&authorization(BLUE_BUNDLES, NOW + 600)).is_ok());
    assert_eq!(code(&authorization(ATTACKER, NOW + 600)), codes::APPROVAL);
    assert_eq!(code(&authorization(BLUE_BUNDLES, NOW + 30 * 24 * 3600)), codes::DEADLINE);
}
