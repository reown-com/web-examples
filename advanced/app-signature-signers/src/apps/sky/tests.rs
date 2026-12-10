//! Static (no RPC) tests of the Sky policy. Fork tests against real transactions are in
//! `tests/fork_sky.rs`.

use {
    super::{IDaiUsds, ILockstakeEngine, IUsdsPsmWrapper, Sky, savings::{IPSM3, ISavings, ISavingsReferral, IStakingRewards}},
    crate::{
        abi::IERC20,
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
const DAI_USDS: Address = address!("3225737a9Bbb6473CB4a45b7244ACa2BeFdB276A");
const SUSDS: Address = address!("a3931d71877C0E7a3148CB7Eb4463524FEc27fbD");
const USDS: Address = address!("dC035D45d973E3EC169d2276DDab16f1e407384F");
const PSM_WRAPPER: Address = address!("A188EEC8F81263234dA3622A406892F3D630f98c");
const ENGINE: Address = address!("Ce01C90dE7FD1bcFa39e237FE6D8D9F569e8A6a3");
const LSSKY: Address = address!("f9A9cfD3229E985B91F99Bc866d42938044FFa1C");
const SKY: Address = address!("56072C95FAA701256059aa122697B133aDEd9279");
const FARM: Address = address!("0650CAF159C5A49f711e8169D4336ECB9b950275");
const BASE_PSM3: Address = address!("1601843c5E9bC251A3272907010AFa41Fa18347E");
const BASE_USDC: Address = address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913");
const BASE_SUSDS: Address = address!("5875eEE11Cf8398102FdAd704C9E96607675467a");
const NOW: u64 = 1_800_000_000;

fn request(chain: u64, method: &str, params: Value) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":format!("eip155:{chain}"),"request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), NOW).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx_on(chain: u64, to: Address, data: Vec<u8>) -> Request {
    request(chain, "eth_sendTransaction", json!([{ "from": USER, "to": to, "data": Bytes::from(data), "value": "0x0" }]))
}

fn tx(to: Address, data: Vec<u8>) -> Request {
    tx_on(1, to, data)
}

fn code(req: &Request) -> &'static str {
    Sky.inspect(req).unwrap_err().code
}

fn sim(deltas: &[(Address, Asset, i64)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, I256::try_from(*d).unwrap());
    }
    SimulationResult { success: true, deltas: m, ..Default::default() }
}

#[test]
fn upgrades_are_for_you_and_capped() {
    let req = tx(DAI_USDS, IDaiUsds::daiToUsdsCall { usr: USER, wad: U256::from(5) }.abi_encode());
    let insp = Sky.inspect(&req).unwrap();
    assert_eq!(insp.expect.max_outflow.values().next(), Some(&U256::from(5)));
    assert_eq!(code(&tx(DAI_USDS, IDaiUsds::daiToUsdsCall { usr: ATTACKER, wad: U256::from(5) }.abi_encode())), codes::RECIPIENT);
}

#[test]
fn savings_deposits_go_to_you() {
    let req = tx(SUSDS, ISavingsReferral::depositCall { assets: U256::from(100), receiver: USER, referral: 1001 }.abi_encode());
    let insp = Sky.inspect(&req).unwrap();
    let usds = Asset::Erc20 { token: USDS };
    assert!(Sky.evaluate(&req, &insp, &sim(&[(USER, usds, -100), (SUSDS, usds, 100)])).is_ok());
    assert_eq!(Sky.evaluate(&req, &insp, &sim(&[(USER, usds, -100), (ATTACKER, usds, 100)])).unwrap_err().code, codes::UNEXPECTED_FLOW);
    assert_eq!(code(&tx(SUSDS, ISavings::depositCall { assets: U256::from(1), receiver: ATTACKER }.abi_encode())), codes::RECIPIENT);
    assert_eq!(code(&tx(SUSDS, ISavings::redeemCall { shares: U256::from(1), receiver: USER, owner: ATTACKER }.abi_encode())), codes::RECIPIENT);
}

#[test]
fn psm_swaps_are_for_you() {
    assert!(Sky.inspect(&tx(PSM_WRAPPER, IUsdsPsmWrapper::sellGemCall { usr: USER, gemAmt: U256::from(1) }.abi_encode())).is_ok());
    assert_eq!(code(&tx(PSM_WRAPPER, IUsdsPsmWrapper::buyGemCall { usr: ATTACKER, gemAmt: U256::from(1) }.abi_encode())), codes::RECIPIENT);
}

#[test]
fn farms_only_listed() {
    assert!(Sky.inspect(&tx(FARM, IStakingRewards::stake_1Call { amount: U256::from(1), referral: 0 }.abi_encode())).is_ok());
    assert_eq!(code(&tx(ATTACKER, IStakingRewards::stake_0Call { amount: U256::from(1) }.abi_encode())), codes::CONTRACT);
}

#[test]
fn staking_engine_positions_are_yours() {
    let lock = ILockstakeEngine::lockCall { owner: USER, index: U256::ZERO, wad: U256::from(10), r#ref: 0 }.abi_encode();
    let draw = |to| ILockstakeEngine::drawCall { owner: USER, index: U256::ZERO, to, wad: U256::from(1) }.abi_encode();
    let multi = |calls: Vec<Vec<u8>>| ILockstakeEngine::multicallCall { data: calls.into_iter().map(Bytes::from).collect() }.abi_encode();
    let req = tx(ENGINE, multi(vec![ILockstakeEngine::openCall { index: U256::ZERO }.abi_encode(), lock.clone(), draw(USER)]));
    let insp = Sky.inspect(&req).unwrap();
    // lsSKY minted to the urn (unknown address) is set aside.
    let urn = address!("7777777777777777777777777777777777777777");
    let s = sim(&[(USER, Asset::Erc20 { token: SKY }, -10), (ENGINE, Asset::Erc20 { token: SKY }, 10), (urn, Asset::Erc20 { token: LSSKY }, 10), (USER, Asset::Erc20 { token: USDS }, 1)]);
    assert!(Sky.evaluate(&req, &insp, &s).is_ok());
    assert_eq!(code(&tx(ENGINE, multi(vec![lock, draw(ATTACKER)]))), codes::RECIPIENT);
    let hope = ILockstakeEngine::hopeCall { owner: USER, index: U256::ZERO, usr: ATTACKER }.abi_encode();
    assert_eq!(code(&tx(ENGINE, multi(vec![hope]))), codes::SELECTOR);
    let farm = ILockstakeEngine::selectFarmCall { owner: USER, index: U256::ZERO, farm: ATTACKER, r#ref: 0 }.abi_encode();
    assert_eq!(code(&tx(ENGINE, farm)), codes::CONTRACT);
}

#[test]
fn psm3_swaps_on_layer_2() {
    let swap = |out, receiver| IPSM3::swapExactInCall { assetIn: BASE_USDC, assetOut: out, amountIn: U256::from(1), minAmountOut: U256::ZERO, receiver, referralCode: U256::ZERO }.abi_encode();
    assert!(Sky.inspect(&tx_on(8453, BASE_PSM3, swap(BASE_SUSDS, USER))).is_ok());
    assert_eq!(code(&tx_on(8453, BASE_PSM3, swap(BASE_SUSDS, ATTACKER))), codes::RECIPIENT);
    assert_eq!(code(&tx_on(8453, BASE_PSM3, swap(ATTACKER, USER))), codes::CONTRACT);
}

#[test]
fn approvals_only_to_sky() {
    assert!(Sky.inspect(&tx(USDS, IERC20::approveCall { spender: SUSDS, amount: U256::MAX }.abi_encode())).is_ok());
    assert_eq!(code(&tx(USDS, IERC20::approveCall { spender: ATTACKER, amount: U256::MAX }.abi_encode())), codes::APPROVAL);
}
