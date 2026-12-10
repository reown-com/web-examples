//! Static (no RPC) tests of the Spark policy. Fork tests against real transactions are in
//! `tests/fork_spark.rs`.

use {
    super::{IPSMActions, ISparkRewards, IStSpk, Spark},
    crate::{
        abi::IERC20,
        apps::{aave::pool::IPool, sky::savings::{IPSM3, IUsdcVault}},
        policy::{AppPolicy, codes},
        request::{self, Request, WcMessage},
        simulate::{Asset, SimulationResult},
    },
    alloy::{
        primitives::{Address, B256, Bytes, I256, U256, address},
        sol_types::SolCall,
    },
    serde_json::{Value, json},
    std::collections::BTreeMap,
};

const USER: Address = address!("1111111111111111111111111111111111111111");
const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const POOL: Address = address!("C13e21B648A5Ee794902342038FF3aDAB66BE987");
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const SPUSDC_LEND: Address = address!("377C3bd93f2a2984E1E7bE6A5C22c525eD4A4815");
const SUSDC: Address = address!("Bc65ad17c5C0a2A4D159fa5a503f4992c7B545FE");
const ACTIONS: Address = address!("d0A61F2963622e992e6534bde4D52fd0a89F39E0");
const STSPK: Address = address!("c6132FAF04627c8d05d6E759FAbB331Ef2D8F8fD");
const REWARDS: Address = address!("baf21A27622Db71041Bd336a573DDEdC8eB65122");
const BASE_PSM3: Address = address!("1601843c5E9bC251A3272907010AFa41Fa18347E");
const BASE_USDC: Address = address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913");
const BASE_SUSDS: Address = address!("5875eEE11Cf8398102FdAd704C9E96607675467a");
const NOW: u64 = 1_800_000_000;

fn spark() -> Spark {
    Spark { referral_codes: &[0] }
}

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
    spark().inspect(req).unwrap_err().code
}

fn sim(deltas: &[(Address, Asset, i64)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, I256::try_from(*d).unwrap());
    }
    SimulationResult { success: true, deltas: m, ..Default::default() }
}

#[test]
fn sparklend_supply_goes_to_the_sptoken_for_you() {
    let supply = |on_behalf, code| IPool::supplyCall { asset: USDC, amount: U256::from(100), onBehalfOf: on_behalf, referralCode: code }.abi_encode();
    let req = tx(POOL, supply(USER, 0));
    let insp = spark().inspect(&req).unwrap();
    let usdc = Asset::Erc20 { token: USDC };
    assert!(spark().evaluate(&req, &insp, &sim(&[(USER, usdc, -100), (SPUSDC_LEND, usdc, 100)])).is_ok());
    assert_eq!(spark().evaluate(&req, &insp, &sim(&[(USER, usdc, -100), (ATTACKER, usdc, 100)])).unwrap_err().code, codes::UNEXPECTED_FLOW);
    assert_eq!(code(&tx(POOL, supply(ATTACKER, 0))), codes::RECIPIENT);
    let other = IPool::supplyCall { asset: ATTACKER, amount: U256::from(1), onBehalfOf: USER, referralCode: 0 }.abi_encode();
    assert_eq!(code(&tx(POOL, other)), "aave_unknown_reserve");
}

#[test]
fn savings_go_to_you() {
    let dep = |receiver| IUsdcVault::depositCall { assets: U256::from(1), receiver, minShares: U256::ZERO, referral: 0 }.abi_encode();
    assert!(spark().inspect(&tx(SUSDC, dep(USER))).is_ok());
    assert_eq!(code(&tx(SUSDC, dep(ATTACKER))), codes::RECIPIENT);
}

#[test]
fn psm_actions_are_for_you() {
    let swap = |receiver| IPSMActions::swapAndDepositCall { receiver, amountIn: U256::from(1), minAmountOut: U256::ZERO }.abi_encode();
    let insp = spark().inspect(&tx(ACTIONS, swap(USER))).unwrap();
    assert!(insp.expect.transit.contains(&ACTIONS));
    assert_eq!(code(&tx(ACTIONS, swap(ATTACKER))), codes::RECIPIENT);
}

#[test]
fn spk_staking_and_rewards_are_yours() {
    assert!(spark().inspect(&tx(STSPK, IStSpk::depositCall { onBehalfOf: USER, amount: U256::from(1) }.abi_encode())).is_ok());
    assert_eq!(code(&tx(STSPK, IStSpk::withdrawCall { claimer: ATTACKER, amount: U256::from(1) }.abi_encode())), codes::RECIPIENT);
    let claim = |account| {
        ISparkRewards::claimCall { epoch: U256::from(1), account, token: USDC, cumulativeAmount: U256::from(1), expectedMerkleRoot: B256::ZERO, merkleProof: vec![] }.abi_encode()
    };
    assert!(spark().inspect(&tx(REWARDS, claim(USER))).is_ok());
    assert_eq!(code(&tx(REWARDS, claim(ATTACKER))), codes::RECIPIENT);
}

#[test]
fn psm3_on_layer_2() {
    let swap = |receiver| IPSM3::swapExactInCall { assetIn: BASE_USDC, assetOut: BASE_SUSDS, amountIn: U256::from(1), minAmountOut: U256::ZERO, receiver, referralCode: U256::ZERO }.abi_encode();
    assert!(spark().inspect(&tx_on(8453, BASE_PSM3, swap(USER))).is_ok());
    assert_eq!(code(&tx_on(8453, BASE_PSM3, swap(ATTACKER))), codes::RECIPIENT);
}

#[test]
fn approvals_only_to_spark() {
    assert!(spark().inspect(&tx(USDC, IERC20::approveCall { spender: POOL, amount: U256::MAX }.abi_encode())).is_ok());
    assert_eq!(code(&tx(USDC, IERC20::approveCall { spender: ATTACKER, amount: U256::MAX }.abi_encode())), codes::APPROVAL);
}
