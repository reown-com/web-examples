//! Static (no RPC) tests of the Compound III policy. Fork tests against real transactions are in
//! `tests/fork_compound.rs`.

use {
    super::{Compound, IBulker, IComet, ICometRewards, action},
    crate::{
        abi::IERC20,
        policy::{AppPolicy, codes},
        request::{self, Request, WcMessage},
        simulate::{Asset, SimulationResult},
    },
    alloy::{
        primitives::{Address, Bytes, I256, U256, address},
        sol_types::{SolCall, SolValue},
    },
    serde_json::{Value, json},
    std::collections::BTreeMap,
};

const USER: Address = address!("1111111111111111111111111111111111111111");
const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const CUSDC: Address = address!("c3d688B66703497DAA19211EEdff47f25384cdc3");
const CWETH: Address = address!("A17581A9E3356d9A858b789D68B4d866e593aE94");
const BULKER: Address = address!("a397a8C2086C554B531c02E29f3291c9704B00c7");
const REWARDS: Address = address!("1B0e765F6224C21223AeA2af16c1C46E38885a40");
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
const NOW: u64 = 1_800_000_000;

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
    Compound.inspect(req).unwrap_err().code
}

fn sim(deltas: &[(Address, Asset, i64)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, I256::try_from(*d).unwrap());
    }
    SimulationResult { success: true, deltas: m, ..Default::default() }
}

#[test]
fn a_supply_pays_the_comet_and_is_capped() {
    let req = tx(CUSDC, IComet::supplyCall { asset: USDC, amount: U256::from(100) }.abi_encode(), 0);
    let insp = Compound.inspect(&req).unwrap();
    assert_eq!(insp.expect.max_outflow[&Asset::Erc20 { token: USDC }], U256::from(100));
    let usdc = Asset::Erc20 { token: USDC };
    assert!(Compound.evaluate(&req, &insp, &sim(&[(USER, usdc, -100), (CUSDC, usdc, 100)])).is_ok());
    assert_eq!(Compound.evaluate(&req, &insp, &sim(&[(USER, usdc, -100), (ATTACKER, usdc, 100)])).unwrap_err().code, codes::UNEXPECTED_FLOW);
    assert_eq!(Compound.evaluate(&req, &insp, &sim(&[(USER, usdc, -101), (CUSDC, usdc, 101)])).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn recipients_are_you() {
    assert_eq!(code(&tx(CUSDC, IComet::supplyToCall { dst: ATTACKER, asset: USDC, amount: U256::from(1) }.abi_encode(), 0)), codes::RECIPIENT);
    assert_eq!(code(&tx(CUSDC, IComet::withdrawToCall { to: ATTACKER, asset: USDC, amount: U256::from(1) }.abi_encode(), 0)), codes::RECIPIENT);
    assert!(Compound.inspect(&tx(CUSDC, IComet::withdrawCall { asset: USDC, amount: U256::MAX }.abi_encode(), 0)).is_ok());
}

#[test]
fn unknown_markets_are_refused() {
    assert_eq!(code(&tx(ATTACKER, IComet::supplyCall { asset: USDC, amount: U256::from(1) }.abi_encode(), 0)), codes::CONTRACT);
}

#[test]
fn only_the_bulker_may_manage_your_position() {
    assert!(Compound.inspect(&tx(CWETH, IComet::allowCall { manager: BULKER, isAllowed: true }.abi_encode(), 0)).is_ok());
    assert_eq!(code(&tx(CWETH, IComet::allowCall { manager: ATTACKER, isAllowed: true }.abi_encode(), 0)), codes::APPROVAL);
    assert!(Compound.inspect(&tx(CWETH, IComet::allowCall { manager: ATTACKER, isAllowed: false }.abi_encode(), 0)).is_ok());
    assert_eq!(code(&tx(CWETH, IComet::approveCall { spender: ATTACKER, amount: U256::MAX }.abi_encode(), 0)), codes::APPROVAL);
}

fn invoke(actions: &[(&str, Vec<u8>)]) -> Vec<u8> {
    IBulker::invokeCall { actions: actions.iter().map(|(a, _)| action(a)).collect(), data: actions.iter().map(|(_, d)| Bytes::from(d.clone())).collect() }.abi_encode()
}

#[test]
fn bulker_supplies_eth_for_you() {
    let data = (CWETH, USER, U256::from(1000)).abi_encode_params();
    let req = tx(BULKER, invoke(&[("ACTION_SUPPLY_NATIVE_TOKEN", data.clone())]), 1000);
    let insp = Compound.inspect(&req).unwrap();
    assert_eq!(insp.expect.max_outflow[&Asset::Native], U256::from(1000));
    assert!(insp.expect.transit.contains(&BULKER) && insp.expect.counterparties.contains(&WETH));
    // The value must match what the actions supply.
    assert_eq!(code(&tx(BULKER, invoke(&[("ACTION_SUPPLY_NATIVE_TOKEN", data)]), 2000)), codes::VALUE);
    let for_them = (CWETH, ATTACKER, U256::from(1000)).abi_encode_params();
    assert_eq!(code(&tx(BULKER, invoke(&[("ACTION_SUPPLY_NATIVE_TOKEN", for_them)]), 1000)), codes::RECIPIENT);
}

#[test]
fn bulker_transfers_and_unknown_actions_are_refused() {
    let data = (CUSDC, ATTACKER, USDC, U256::from(1)).abi_encode_params();
    assert_eq!(code(&tx(BULKER, invoke(&[("ACTION_TRANSFER_ASSET", data)]), 0)), codes::UNSUPPORTED);
    let withdraw = (CUSDC, ATTACKER, USDC, U256::from(1)).abi_encode_params();
    assert_eq!(code(&tx(BULKER, invoke(&[("ACTION_WITHDRAW_ASSET", withdraw)]), 0)), codes::RECIPIENT);
    let claim = (CUSDC, ATTACKER, USER, true).abi_encode_params();
    assert_eq!(code(&tx(BULKER, invoke(&[("ACTION_CLAIM_REWARD", claim)]), 0)), codes::CONTRACT);
}

#[test]
fn rewards_go_to_you() {
    assert!(Compound.inspect(&tx(REWARDS, ICometRewards::claimCall { comet: CUSDC, src: USER, shouldAccrue: true }.abi_encode(), 0)).is_ok());
    assert_eq!(code(&tx(REWARDS, ICometRewards::claimToCall { comet: CUSDC, src: USER, to: ATTACKER, shouldAccrue: true }.abi_encode(), 0)), codes::RECIPIENT);
}

#[test]
fn approvals_only_to_comets_and_the_bulker() {
    assert!(Compound.inspect(&tx(USDC, IERC20::approveCall { spender: CUSDC, amount: U256::MAX }.abi_encode(), 0)).is_ok());
    assert_eq!(code(&tx(USDC, IERC20::approveCall { spender: ATTACKER, amount: U256::MAX }.abi_encode(), 0)), codes::APPROVAL);
}

fn authorization(manager: Address, expiry: u64) -> Request {
    let td = json!({
        "types": {
            "EIP712Domain": [{"name":"name","type":"string"},{"name":"version","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
            "Authorization": [{"name":"owner","type":"address"},{"name":"manager","type":"address"},{"name":"isAllowed","type":"bool"},{"name":"nonce","type":"uint256"},{"name":"expiry","type":"uint256"}]
        },
        "primaryType": "Authorization",
        "domain": {"name":"Compound WETH","version":"0","chainId":1,"verifyingContract":CWETH},
        "message": {"owner":USER,"manager":manager,"isAllowed":true,"nonce":"0","expiry":expiry.to_string()}
    });
    request("eth_signTypedData_v4", json!([USER, td.to_string()]))
}

#[test]
fn authorization_signatures_only_for_the_bulker() {
    assert!(Compound.inspect(&authorization(BULKER, NOW + 600)).is_ok());
    assert_eq!(code(&authorization(ATTACKER, NOW + 600)), codes::APPROVAL);
    assert_eq!(code(&authorization(BULKER, NOW + 365 * 24 * 3600)), codes::DEADLINE);
}
