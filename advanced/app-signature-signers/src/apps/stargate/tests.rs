//! Static (no RPC) tests of the Stargate policy. Fork tests are in `tests/fork_stargate.rs`.

use {
    super::{IStargate, IStargateStaking, MessagingFee, Stargate, addresses, check_options, send_param},
    crate::{
        abi::IERC20,
        policy::{AppPolicy, codes},
        request::{self, Request, WcMessage},
        simulate::Asset,
    },
    alloy::{
        primitives::{Address, Bytes, U256, address},
        sol_types::SolCall,
    },
    serde_json::{Value, json},
};

const USER: Address = address!("1111111111111111111111111111111111111111");
const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const NATIVE_POOL: Address = address!("77b2043768d28E9C9aB44E1aBfC95944bcE57931");
const USDC_POOL: Address = address!("c026395860Db2d07ee33e05fE50ed7bD583189C7");
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const STAKING: Address = address!("FF551fEDdbeDC0AeE764139cCD9Cb644Bb04A6BD");
const BASE_EID: u32 = 30184;
const FEE: u64 = 300_000_000_000_000;

fn stargate() -> Stargate {
    Stargate { max_fee_bps: 100 }
}

fn parse(method: &str, params: Value) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), 1_800_000_000).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx(to: Address, data: Vec<u8>, value: U256) -> Request {
    parse(
        "eth_sendTransaction",
        json!([{ "from": USER, "to": to, "data": Bytes::from(data), "value": format!("0x{value:x}") }]),
    )
}

fn code(r: &Request) -> &'static str {
    stargate().inspect(r).unwrap_err().code
}

fn fee() -> MessagingFee {
    MessagingFee { nativeFee: U256::from(FEE), lzTokenFee: U256::ZERO }
}

fn usdc_send(f: impl FnOnce(&mut IStargate::sendCall)) -> Request {
    let mut c = IStargate::sendCall {
        sendParam: send_param(BASE_EID, USER, U256::from(1_000_000_000u64), U256::from(999_000_000u64)),
        fee: fee(),
        refundAddress: USER,
    };
    f(&mut c);
    let value = c.fee.nativeFee;
    tx(USDC_POOL, c.abi_encode(), value)
}

#[test]
fn a_usdc_taxi_send() {
    let insp = stargate().inspect(&usdc_send(|_| {})).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: USDC }), Some(&U256::from(1_000_000_000u64)));
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&U256::from(FEE)));
    assert_eq!(insp.cross_chain[0].destination_chain, 8453);
    assert_eq!(insp.cross_chain[0].min_output, Some(U256::from(999_000_000u64)));
}

#[test]
fn bus_mode_is_accepted() {
    assert!(stargate().inspect(&usdc_send(|c| c.sendParam.oftCmd = Bytes::from(vec![0]))).is_ok());
    let r = usdc_send(|c| c.sendParam.oftCmd = Bytes::from(vec![0, 1]));
    assert_eq!(code(&r), codes::MALFORMED);
}

#[test]
fn recipient_refund_and_destination() {
    assert_eq!(code(&usdc_send(|c| c.sendParam.to = ATTACKER.into_word())), codes::RECIPIENT);
    assert_eq!(code(&usdc_send(|c| c.refundAddress = ATTACKER)), codes::RECIPIENT);
    assert_eq!(code(&usdc_send(|c| c.sendParam.dstEid = 40_000)), codes::CROSS_CHAIN);
    assert_eq!(code(&usdc_send(|c| c.sendParam.dstEid = 30101)), codes::CROSS_CHAIN);
}

#[test]
fn compose_and_lz_token_fees_are_refused() {
    assert_eq!(code(&usdc_send(|c| c.sendParam.composeMsg = Bytes::from(vec![1]))), "stargate_compose");
    assert_eq!(code(&usdc_send(|c| c.fee.lzTokenFee = U256::from(1))), codes::VALUE);
}

#[test]
fn min_amount_is_capped() {
    assert_eq!(
        code(&usdc_send(|c| c.sendParam.minAmountLD = U256::from(900_000_000u64))),
        "stargate_fee_too_high"
    );
}

#[test]
fn value_must_be_exact() {
    let c = IStargate::sendCall {
        sendParam: send_param(BASE_EID, USER, U256::from(1_000_000_000u64), U256::from(999_000_000u64)),
        fee: fee(),
        refundAddress: USER,
    };
    assert_eq!(code(&tx(USDC_POOL, c.abi_encode(), U256::from(FEE + 1))), codes::VALUE);
    // The native pool: amount plus fee.
    let eth = U256::from(10u64.pow(18));
    let c = IStargate::sendTokenCall {
        sendParam: send_param(BASE_EID, USER, eth, eth - U256::from(10u64.pow(15))),
        fee: fee(),
        refundAddress: USER,
    };
    let insp = stargate().inspect(&tx(NATIVE_POOL, c.abi_encode(), eth + U256::from(FEE))).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&(eth + U256::from(FEE))));
    assert_eq!(code(&tx(NATIVE_POOL, c.abi_encode(), eth)), codes::VALUE);
}

fn options(entries: &[(u8, u8, Vec<u8>)]) -> Vec<u8> {
    let mut v = vec![0, 3];
    for (worker, kind, params) in entries {
        v.push(*worker);
        v.extend_from_slice(&((params.len() + 1) as u16).to_be_bytes());
        v.push(*kind);
        v.extend_from_slice(params);
    }
    v
}

fn drop_to(amount: u128, to: Address) -> Vec<u8> {
    let mut p = amount.to_be_bytes().to_vec();
    p.extend_from_slice(to.into_word().as_slice());
    p
}

#[test]
fn executor_options() {
    let gas = 200_000u128.to_be_bytes().to_vec();
    assert_eq!(check_options(&options(&[(1, 1, gas.clone())]), USER).unwrap(), U256::ZERO);
    assert_eq!(check_options(&options(&[(1, 2, drop_to(5, USER))]), USER).unwrap(), U256::from(5));
    assert_eq!(check_options(&options(&[(1, 2, drop_to(5, ATTACKER))]), USER).unwrap_err().code, codes::RECIPIENT);
    // A compose call, value on lzReceive, a DVN option, another options type, truncation.
    let mut compose = 0u16.to_be_bytes().to_vec();
    compose.extend_from_slice(&gas);
    assert!(check_options(&options(&[(1, 3, compose)]), USER).is_err());
    assert!(check_options(&options(&[(1, 1, [gas.clone(), gas.clone()].concat())]), USER).is_err());
    assert!(check_options(&options(&[(2, 1, gas.clone())]), USER).is_err());
    assert!(check_options(&[0, 1, 0, 0], USER).is_err());
    let mut cut = options(&[(1, 1, gas)]);
    cut.pop();
    assert!(check_options(&cut, USER).is_err());
    let r = usdc_send(|c| c.sendParam.extraOptions = options(&[(1, 2, drop_to(5, ATTACKER))]).into());
    assert_eq!(code(&r), codes::RECIPIENT);
}

#[test]
fn liquidity() {
    let dep = IStargate::depositCall { receiver: USER, amountLD: U256::from(1_000_000u64) };
    assert!(stargate().inspect(&tx(USDC_POOL, dep.abi_encode(), U256::ZERO)).is_ok());
    assert_eq!(code(&tx(USDC_POOL, dep.abi_encode(), U256::from(1))), codes::VALUE);
    assert!(stargate().inspect(&tx(NATIVE_POOL, dep.abi_encode(), U256::from(1_000_000u64))).is_ok());
    let to_attacker = IStargate::depositCall { receiver: ATTACKER, amountLD: U256::from(1_000_000u64) };
    assert_eq!(code(&tx(USDC_POOL, to_attacker.abi_encode(), U256::ZERO)), codes::RECIPIENT);

    let red = IStargate::redeemCall { amountLD: U256::from(1_000_000u64), receiver: USER };
    let insp = stargate().inspect(&tx(USDC_POOL, red.abi_encode(), U256::ZERO)).unwrap();
    let lp = USDC_POOL.create(1);
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: lp }), Some(&U256::from(1_000_000u64)));
    let red = IStargate::redeemCall { amountLD: U256::from(1_000_000u64), receiver: ATTACKER };
    assert_eq!(code(&tx(USDC_POOL, red.abi_encode(), U256::ZERO)), codes::RECIPIENT);

    let rs = IStargate::redeemSendCall {
        sendParam: send_param(BASE_EID, USER, U256::from(1_000_000u64), U256::from(999_000u64)),
        fee: fee(),
        refundAddress: USER,
    };
    assert!(stargate().inspect(&tx(USDC_POOL, rs.abi_encode(), U256::from(FEE))).is_ok());
    let mut bus = rs.clone();
    bus.sendParam.oftCmd = Bytes::from(vec![0]);
    assert_eq!(code(&tx(USDC_POOL, bus.abi_encode(), U256::from(FEE))), codes::UNEXPECTED_FLOW);
}

#[test]
fn farming() {
    let lp = USDC_POOL.create(1);
    let c = IStargateStaking::depositCall { token: lp, amount: U256::from(5) };
    assert!(stargate().inspect(&tx(STAKING, c.abi_encode(), U256::ZERO)).is_ok());
    let c = IStargateStaking::depositCall { token: USDC, amount: U256::from(5) };
    assert_eq!(code(&tx(STAKING, c.abi_encode(), U256::ZERO)), codes::CONTRACT);
    let c = IStargateStaking::claimCall { lpTokens: vec![lp, NATIVE_POOL.create(1)] };
    assert!(stargate().inspect(&tx(STAKING, c.abi_encode(), U256::ZERO)).is_ok());
    let c = IStargateStaking::withdrawCall { token: lp, amount: U256::from(5) };
    assert!(stargate().inspect(&tx(STAKING, c.abi_encode(), U256::ZERO)).is_ok());
}

#[test]
fn approvals_and_unknown_contracts() {
    let ok = IERC20::approveCall { spender: USDC_POOL, amount: U256::MAX }.abi_encode();
    assert!(stargate().inspect(&tx(USDC, ok, U256::ZERO)).is_ok());
    let ok = IERC20::approveCall { spender: STAKING, amount: U256::MAX }.abi_encode();
    assert!(stargate().inspect(&tx(USDC_POOL.create(1), ok, U256::ZERO)).is_ok());
    let bad = IERC20::approveCall { spender: ATTACKER, amount: U256::MAX }.abi_encode();
    assert_eq!(code(&tx(USDC, bad, U256::ZERO)), codes::APPROVAL);
    // Stargate V1's Router on Ethereum: not listed.
    let v1 = address!("8731d54E9D02c286767d56ac03e8037C07e01e98");
    assert_eq!(code(&tx(v1, vec![0x9f, 0xbf, 0x10, 0xfc], U256::ZERO)), codes::CONTRACT);
}

#[test]
fn every_chain_has_its_own_eid() {
    for chain in addresses::CHAINS {
        let d = addresses::deployment(*chain).unwrap();
        assert_eq!(addresses::chain_of_eid(d.eid), Some(*chain));
        assert!(!d.pools.is_empty());
    }
}
