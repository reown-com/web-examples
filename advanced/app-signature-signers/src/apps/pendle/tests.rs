//! Static (no RPC) tests of the Pendle policy. Fork tests are in `tests/fork_pendle.rs`.

use {
    super::{
        Pendle,
        addresses::{Book, KYBERSWAP, LIMIT_ROUTER, PENDLE_SWAP, REFLECTOR, ROUTER},
        swap::{
            ApproxParams, FillOrderParams, IKyber, IPLimitRouter, IPendleRouter as R, LimitOrderData, Order,
            SwapData, SwapDescriptionV2, SwapExecutionParams, TokenInput, TokenOutput,
        },
    },
    crate::{
        abi::IERC20,
        policy::{AppPolicy, codes},
        request::{self, Request, WcMessage},
        simulate::{Asset, CalledContract, SimulationResult},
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
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const USDT: Address = address!("dAC17F958D2ee523a2206206994597C13D831ec7");
const MARKET: Address = address!("34280882267ffa6383b363e278b027be083bbe3b");
const PT: Address = address!("b253eff1104802b97ac7e3ac9fdd73aece295a2c");
const YT: Address = address!("04b7fa1e727d7290d6e24fa9b426d0c940283a95");
const SY: Address = address!("cbc72d92b2dc8187414f6734718563898740c0bc");
const NOW: u64 = 1_800_000_000;

fn pendle() -> Pendle {
    Pendle { book: Book::default(), max_order_seconds: 180 * 86_400 }
}

fn parse(method: &str, params: Value) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), NOW).unwrap() {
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
    pendle().inspect(r).unwrap_err().code
}

fn no_swap() -> SwapData {
    SwapData { swapType: 0, extRouter: Address::ZERO, extCalldata: Bytes::new(), needScale: false }
}

fn input(token: Address, amount: u64) -> TokenInput {
    TokenInput { tokenIn: token, netTokenIn: U256::from(amount), tokenMintSy: token, pendleSwap: Address::ZERO, swapData: no_swap() }
}

fn buy_pt(f: impl FnOnce(&mut R::swapExactTokenForPtSimpleCall)) -> Request {
    let mut c = R::swapExactTokenForPtSimpleCall {
        receiver: USER,
        market: MARKET,
        minPtOut: U256::from(990),
        input: input(USDC, 1_000),
    };
    f(&mut c);
    let value = if c.input.tokenIn.is_zero() { c.input.netTokenIn } else { U256::ZERO };
    tx(ROUTER, c.abi_encode(), value)
}

fn kyber(src: Address, dst: Address, receiver: Address, amount: u64) -> SwapData {
    let desc = SwapDescriptionV2 {
        srcToken: src,
        dstToken: dst,
        srcReceivers: vec![],
        srcAmounts: vec![],
        feeReceivers: vec![],
        feeAmounts: vec![],
        dstReceiver: receiver,
        amount: U256::from(amount),
        minReturnAmount: U256::from(1),
        flags: U256::ZERO,
        permit: Bytes::new(),
    };
    let exec = SwapExecutionParams {
        callTarget: ATTACKER,
        approveTarget: Address::ZERO,
        targetData: Bytes::new(),
        desc,
        clientData: Bytes::new(),
    };
    SwapData { swapType: 1, extRouter: KYBERSWAP, extCalldata: IKyber::swapCall { execution: exec }.abi_encode().into(), needScale: false }
}

#[test]
fn buying_pt_with_a_token() {
    let insp = pendle().inspect(&buy_pt(|_| {})).unwrap();
    assert!(insp.simulate);
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: USDC }), Some(&U256::from(1_000)));
    assert_eq!(insp.app_data["pendle_minimums"][0][1], "990");
}

#[test]
fn receiver_market_and_minimum() {
    assert_eq!(code(&buy_pt(|c| c.receiver = ATTACKER)), codes::RECIPIENT);
    assert_eq!(code(&buy_pt(|c| c.market = ATTACKER)), "pendle_unknown_market");
    assert_eq!(code(&buy_pt(|c| c.minPtOut = U256::ZERO)), "pendle_no_minimum");
}

#[test]
fn native_input_must_match_value() {
    assert!(pendle().inspect(&buy_pt(|c| c.input = input(Address::ZERO, 1_000))).is_ok());
    let c = R::swapExactTokenForPtSimpleCall {
        receiver: USER,
        market: MARKET,
        minPtOut: U256::from(1),
        input: input(Address::ZERO, 1_000),
    };
    assert_eq!(code(&tx(ROUTER, c.abi_encode(), U256::from(999))), codes::VALUE);
    assert_eq!(code(&tx(ROUTER, buy_pt_data(), U256::from(1))), codes::VALUE);
}

fn buy_pt_data() -> Vec<u8> {
    R::swapExactTokenForPtSimpleCall { receiver: USER, market: MARKET, minPtOut: U256::from(1), input: input(USDC, 1_000) }.abi_encode()
}

#[test]
fn nested_aggregator_calls_are_bound() {
    let with = |s: SwapData, mint: Address| {
        buy_pt(move |c| {
            c.input.tokenMintSy = mint;
            c.input.pendleSwap = PENDLE_SWAP;
            c.input.swapData = s;
        })
    };
    assert!(pendle().inspect(&with(kyber(USDC, USDT, ROUTER, 1_000), USDT)).is_ok());
    assert_eq!(code(&with(kyber(USDC, USDT, ATTACKER, 1_000), USDT)), codes::RECIPIENT);
    assert_eq!(code(&with(kyber(USDC, USDT, ROUTER, 2_000), USDT)), "pendle_swap_data");
    assert_eq!(code(&with(kyber(USDT, USDC, ROUTER, 1_000), USDT)), "pendle_swap_data");
    let mut fee = kyber(USDC, USDT, ROUTER, 1_000);
    let mut c = IKyber::swapCall::abi_decode(&fee.extCalldata).unwrap();
    c.execution.desc.feeReceivers = vec![ATTACKER];
    c.execution.desc.feeAmounts = vec![U256::from(1)];
    fee.extCalldata = c.abi_encode().into();
    assert_eq!(code(&with(fee, USDT)), codes::UNEXPECTED_FLOW);
    let mut other = kyber(USDC, USDT, ROUTER, 1_000);
    other.extRouter = ATTACKER;
    assert_eq!(code(&with(other, USDT)), codes::CONTRACT);
    let okx = SwapData { swapType: 4, extRouter: ATTACKER, extCalldata: Bytes::from(vec![1]), needScale: true };
    assert_eq!(code(&with(okx, USDT)), "pendle_aggregator");
    // A swap through an impostor PendleSwap.
    let r = buy_pt(|c| {
        c.input.tokenMintSy = USDT;
        c.input.pendleSwap = ATTACKER;
        c.input.swapData = kyber(USDC, USDT, ROUTER, 1_000);
    });
    assert_eq!(code(&r), codes::CONTRACT);
    // No aggregator, yet a different token.
    assert_eq!(code(&buy_pt(|c| c.input.tokenMintSy = USDT)), "pendle_swap_data");
}

fn sell_pt(limit: LimitOrderData) -> Request {
    let c = R::swapExactPtForTokenCall {
        receiver: USER,
        market: MARKET,
        exactPtIn: U256::from(1_000),
        output: TokenOutput {
            tokenOut: USDC,
            minTokenOut: U256::from(900),
            tokenRedeemSy: USDC,
            pendleSwap: Address::ZERO,
            swapData: no_swap(),
        },
        limit,
    };
    tx(ROUTER, c.abi_encode(), U256::ZERO)
}

fn order(yt: Address, maker: Address) -> Order {
    Order {
        salt: U256::from(1),
        expiry: U256::from(NOW + 3600),
        nonce: U256::ZERO,
        orderType: 1,
        token: SY,
        YT: yt,
        maker,
        receiver: maker,
        makingAmount: U256::from(5),
        lnImpliedRate: U256::from(1),
        failSafeRate: U256::from(1),
        permit: Bytes::new(),
    }
}

fn fills(router: Address, yt: Address) -> LimitOrderData {
    LimitOrderData {
        limitRouter: router,
        epsSkipMarket: U256::ZERO,
        normalFills: vec![FillOrderParams { order: order(yt, ATTACKER), signature: Bytes::new(), makingAmount: U256::from(5) }],
        flashFills: vec![],
        optData: Bytes::new(),
    }
}

#[test]
fn limit_order_fills() {
    let insp = pendle().inspect(&sell_pt(LimitOrderData::default())).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: PT }), Some(&U256::from(1_000)));
    assert!(pendle().inspect(&sell_pt(fills(LIMIT_ROUTER, YT))).is_ok());
    assert_eq!(code(&sell_pt(fills(ATTACKER, YT))), codes::CONTRACT);
    assert_eq!(code(&sell_pt(fills(LIMIT_ROUTER, ATTACKER))), codes::UNEXPECTED_FLOW);
    assert_eq!(code(&sell_pt(fills(Address::ZERO, YT))), codes::MALFORMED);
}

fn approx() -> ApproxParams {
    ApproxParams {
        guessMin: U256::ZERO,
        guessMax: U256::MAX,
        guessOffchain: U256::ZERO,
        maxIteration: U256::from(256),
        eps: U256::from(10u64.pow(14)),
    }
}

#[test]
fn batches() {
    let claim = R::redeemDueInterestAndRewardsCall { user: USER, sys: vec![SY], yts: vec![YT], markets: vec![MARKET] };
    let multi = R::multicallCall {
        calls: vec![
            super::swap::Call3 { allowFailure: false, callData: buy_pt_data().into() },
            super::swap::Call3 { allowFailure: false, callData: claim.abi_encode().into() },
        ],
    };
    assert!(pendle().inspect(&tx(ROUTER, multi.abi_encode(), U256::ZERO)).is_ok());
    let nested = R::multicallCall { calls: vec![super::swap::Call3 { allowFailure: false, callData: multi.abi_encode().into() }] };
    assert_eq!(code(&tx(ROUTER, nested.abi_encode(), U256::ZERO)), codes::UNEXPECTED_FLOW);
    let theirs = R::redeemDueInterestAndRewardsCall { user: ATTACKER, sys: vec![], yts: vec![], markets: vec![] };
    assert_eq!(code(&tx(ROUTER, theirs.abi_encode(), U256::ZERO)), codes::RECIPIENT);

    // Roll PT into another market: redeem to the reflector, which buys for you.
    let redeem = R::redeemSyToTokenCall {
        receiver: REFLECTOR,
        SY,
        netSyIn: U256::from(10),
        output: TokenOutput { tokenOut: USDC, minTokenOut: U256::from(1), tokenRedeemSy: USDC, pendleSwap: Address::ZERO, swapData: no_swap() },
    };
    let reflect = R::swapExactTokenForPtCall {
        receiver: USER,
        market: MARKET,
        minPtOut: U256::from(9),
        guessPtOut: approx(),
        input: input(USDC, 10),
        limit: LimitOrderData::default(),
    };
    let roll = |reflector: Address, reflected: Vec<u8>| R::callAndReflectCall {
        reflector,
        selfCall1: redeem.abi_encode().into(),
        selfCall2: Bytes::new(),
        reflectCall: reflected.into(),
    };
    let insp = pendle().inspect(&tx(ROUTER, roll(REFLECTOR, reflect.abi_encode()).abi_encode(), U256::ZERO)).unwrap();
    // Only the redeemed SY leaves your account; the reflected call spends the reflector's USDC.
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: SY }), Some(&U256::from(10)));
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: USDC }), None);
    assert_eq!(code(&tx(ROUTER, roll(ATTACKER, reflect.abi_encode()).abi_encode(), U256::ZERO)), codes::CONTRACT);
    let to_reflector = R::swapExactTokenForPtCall { receiver: REFLECTOR, ..reflect.clone() };
    assert_eq!(code(&tx(ROUTER, roll(REFLECTOR, to_reflector.abi_encode()).abi_encode(), U256::ZERO)), codes::RECIPIENT);
}

#[test]
fn other_router_functions_are_refused() {
    assert_eq!(code(&tx(ROUTER, vec![0xde, 0xad, 0xbe, 0xef], U256::ZERO)), codes::SELECTOR);
    let bad = IERC20::approveCall { spender: ATTACKER, amount: U256::MAX }.abi_encode();
    assert_eq!(code(&tx(USDC, bad, U256::ZERO)), codes::APPROVAL);
    let ok = IERC20::approveCall { spender: ROUTER, amount: U256::MAX }.abi_encode();
    assert!(pendle().inspect(&tx(USDC, ok, U256::ZERO)).is_ok());
    assert_eq!(code(&tx(ATTACKER, buy_pt_data(), U256::ZERO)), codes::CONTRACT);
}

#[test]
fn cancelling_orders() {
    let mine = IPLimitRouter::cancelSingleCall { order: order(YT, USER) };
    assert!(pendle().inspect(&tx(LIMIT_ROUTER, mine.abi_encode(), U256::ZERO)).is_ok());
    let theirs = IPLimitRouter::cancelBatchCall { orders: vec![order(YT, ATTACKER)] };
    assert_eq!(code(&tx(LIMIT_ROUTER, theirs.abi_encode(), U256::ZERO)), codes::RECIPIENT);
}

fn order_typed(f: impl FnOnce(&mut Value)) -> Request {
    let mut v = json!({
        "types": {
            "EIP712Domain": [{"name":"name","type":"string"},{"name":"version","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
            "Order": super::ORDER_TYPE.iter().map(|(n, t)| json!({"name": n, "type": t})).collect::<Vec<_>>()
        },
        "primaryType": "Order",
        "domain": {"name":"Pendle Limit Order Protocol","version":"1","chainId":1,"verifyingContract":LIMIT_ROUTER},
        "message": {
            "salt":"1","expiry":(NOW + 86_400).to_string(),"nonce":"0","orderType":"2","token":SY,"YT":YT,
            "maker":USER,"receiver":USER,"makingAmount":"1000","lnImpliedRate":"1","failSafeRate":"1","permit":"0x"
        }
    });
    f(&mut v);
    parse("eth_signTypedData_v4", json!([USER, v.to_string()]))
}

#[test]
fn limit_order_signatures() {
    assert!(pendle().inspect(&order_typed(|_| {})).is_ok());
    assert_eq!(code(&order_typed(|v| v["message"]["receiver"] = json!(ATTACKER))), codes::RECIPIENT);
    assert_eq!(code(&order_typed(|v| v["message"]["permit"] = json!("0x01"))), codes::TYPED_DATA);
    assert_eq!(code(&order_typed(|v| v["message"]["expiry"] = json!((NOW + 400 * 86_400).to_string()))), codes::DEADLINE);
    assert_eq!(code(&order_typed(|v| v["message"]["YT"] = json!(ATTACKER))), "pendle_unknown_market");
    assert_eq!(code(&order_typed(|v| v["domain"]["name"] = json!("Other"))), codes::TYPED_DATA);
    assert_eq!(code(&order_typed(|v| v["domain"]["verifyingContract"] = json!(ATTACKER))), codes::TYPED_DATA);
}

fn sim(deltas: &[(Address, Asset, i64)], ran: &[Address]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, I256::try_from(*d).unwrap());
    }
    SimulationResult {
        success: true,
        deltas: m,
        calls: ran
            .iter()
            .map(|a| CalledContract { depth: 1, kind: "CALL".into(), from: ROUTER, to: *a, selector: None, value: U256::ZERO })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn evaluation_checks_minimums_and_who_gains() {
    let req = buy_pt(|_| {});
    let insp = pendle().inspect(&req).unwrap();
    let (u, p) = (Asset::Erc20 { token: USDC }, Asset::Erc20 { token: PT });
    let ok = sim(&[(USER, u, -1_000), (SY, u, 1_000), (MARKET, p, -995), (USER, p, 995)], &[SY, MARKET]);
    assert!(pendle().evaluate(&req, &insp, &ok).is_ok());
    let short = sim(&[(USER, u, -1_000), (SY, u, 1_000), (MARKET, p, -900), (USER, p, 900)], &[SY, MARKET]);
    assert_eq!(pendle().evaluate(&req, &insp, &short).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // Someone who neither ran code nor gave anything up gains.
    let skim = sim(&[(USER, u, -1_000), (SY, u, 990), (ATTACKER, u, 10), (MARKET, p, -995), (USER, p, 995)], &[SY, MARKET]);
    assert_eq!(pendle().evaluate(&req, &insp, &skim).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // The router keeping anything.
    let kept = sim(&[(USER, u, -1_000), (ROUTER, u, 1_000), (MARKET, p, -995), (USER, p, 995)], &[SY, MARKET]);
    assert_eq!(pendle().evaluate(&req, &insp, &kept).unwrap_err().code, codes::UNEXPECTED_FLOW);
}
