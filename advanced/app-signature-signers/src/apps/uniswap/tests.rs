//! Static (no RPC) tests of the Uniswap policy. Fork tests against real transactions are in
//! `tests/fork_uniswap.rs`.

use {
    super::{
        FeeConfig, Uniswap,
        pools::{v2_pair, v3_pool},
        positions,
        universal_router::{self as ur, encode_execute},
        v4,
    },
    crate::{
        abi::IERC20,
        chains::PERMIT2,
        policy::{AppPolicy, codes},
        request::{self, Request, WcMessage},
        simulate::{Asset, SimulationResult},
    },
    alloy::{
        primitives::{Address, Bytes, I256, U256, address},
        sol_types::{SolCall, SolValue},
    },
    serde_json::{Value, json},
    std::collections::{BTreeMap, BTreeSet},
};

const USER: Address = address!("1111111111111111111111111111111111111111");
const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const FEE: Address = address!("7777777777777777777777777777777777777777");
const ROUTER: Address = address!("66a9893cc07d91d95644aedd05d03f95e1dba8af");
const NPM: Address = address!("C36442b4a4522E871399CD717aBDD847Ab11FE88");
const V2_FACTORY: Address = address!("5C69bEe701ef814a2B6a3EDD4B1652CB9cc5aA6f");
const V3_FACTORY: Address = address!("1F98431c8aD98523631AE4a59f267346ea31F984");
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
const DAI: Address = address!("6B175474E89094C44Da98b954EedeAC495271d0F");
const NOW: u64 = 1_800_000_000;

fn uniswap() -> Uniswap {
    Uniswap { fees: FeeConfig { recipients: BTreeSet::from([FEE]), max_bps: 25 }, allowed_hooks: BTreeSet::new() }
}

fn request(method: &str, params: Value) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), NOW).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx(to: Address, data: Vec<u8>, value: u64) -> Request {
    request(
        "eth_sendTransaction",
        json!([{ "from": USER, "to": to, "data": Bytes::from(data), "value": format!("0x{value:x}") }]),
    )
}

fn v3_path(tokens: &[Address], fees: &[u32]) -> Vec<u8> {
    let mut p = tokens[0].to_vec();
    for (t, f) in tokens[1..].iter().zip(fees) {
        p.extend_from_slice(&f.to_be_bytes()[1..]);
        p.extend_from_slice(t.as_slice());
    }
    p
}

/// `V3_SWAP_EXACT_IN(recipient, amountIn, amountOutMin, path, payerIsUser)`.
fn v3_exact_in(recipient: Address, amount_in: u64, path: Vec<u8>) -> Vec<u8> {
    (recipient, U256::from(amount_in), U256::from(1), Bytes::from(path), true).abi_encode_params()
}

fn usdc_weth_swap(recipient: Address) -> Request {
    let input = v3_exact_in(recipient, 1_000_000, v3_path(&[USDC, WETH], &[500]));
    tx(ROUTER, encode_execute(&[ur::V3_SWAP_EXACT_IN], vec![input], NOW + 1800), 0)
}

#[test]
fn a_v3_swap_to_the_user_is_inspected_with_its_pool() {
    let insp = uniswap().inspect(&usdc_weth_swap(v4::MSG_SENDER)).unwrap();
    assert!(insp.simulate);
    let pool = v3_pool(V3_FACTORY, USDC, WETH, 500);
    assert!(insp.expect.counterparties.contains(&pool));
    assert!(insp.expect.transit.contains(&ROUTER));
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: USDC }), Some(&U256::from(1_000_000)));
}

#[test]
fn swap_output_to_a_stranger_is_refused() {
    let err = uniswap().inspect(&usdc_weth_swap(ATTACKER)).unwrap_err();
    assert_eq!(err.code, codes::RECIPIENT);
}

#[test]
fn a_mixed_route_may_pay_the_next_v2_pair_directly() {
    // v3 USDC->WETH paid straight into the WETH/DAI v2 pair, then v2 WETH->DAI to the user.
    let pair = v2_pair(V2_FACTORY, WETH, DAI);
    let v3 = v3_exact_in(pair, 1_000_000, v3_path(&[USDC, WETH], &[500]));
    let v2 = (v4::MSG_SENDER, U256::ZERO, U256::from(1), vec![WETH, DAI], false).abi_encode_params();
    let req = tx(ROUTER, encode_execute(&[ur::V3_SWAP_EXACT_IN, ur::V2_SWAP_EXACT_IN], vec![v3, v2], NOW + 60), 0);
    let insp = uniswap().inspect(&req).unwrap();
    assert!(insp.expect.counterparties.contains(&pair));
}

#[test]
fn fees_only_to_configured_recipients_within_the_cap() {
    let swap = v3_exact_in(ur_this(), 1_000_000, v3_path(&[USDC, WETH], &[500]));
    let fee = |to: Address, bps: u64| (WETH, to, U256::from(bps)).abi_encode_params();
    let sweep = (WETH, v4::MSG_SENDER, U256::from(1)).abi_encode_params();
    let build = |to, bps| {
        tx(ROUTER, encode_execute(&[ur::V3_SWAP_EXACT_IN, ur::PAY_PORTION, ur::SWEEP], vec![swap.clone(), fee(to, bps), sweep.clone()], NOW + 60), 0)
    };
    assert!(uniswap().inspect(&build(FEE, 25)).is_ok());
    assert_eq!(uniswap().inspect(&build(FEE, 26)).unwrap_err().code, codes::UNEXPECTED_FLOW);
    assert_eq!(uniswap().inspect(&build(ATTACKER, 25)).unwrap_err().code, codes::RECIPIENT);
}

fn ur_this() -> Address {
    v4::ADDRESS_THIS
}

#[test]
fn commands_outside_the_interface_are_refused() {
    let across = tx(ROUTER, encode_execute(&[ur::ACROSS_V4_DEPOSIT_V3], vec![vec![0; 64]], NOW + 60), 0);
    assert_eq!(uniswap().inspect(&across).unwrap_err().code, codes::CROSS_CHAIN);
    let unknown = tx(ROUTER, encode_execute(&[0x3f], vec![vec![]], NOW + 60), 0);
    assert_eq!(uniswap().inspect(&unknown).unwrap_err().code, codes::SELECTOR);
}

#[test]
fn router_calls_need_a_bounded_deadline() {
    let input = v3_exact_in(v4::MSG_SENDER, 1, v3_path(&[USDC, WETH], &[500]));
    let late = tx(ROUTER, encode_execute(&[ur::V3_SWAP_EXACT_IN], vec![input.clone()], NOW + 10 * 86400), 0);
    assert_eq!(uniswap().inspect(&late).unwrap_err().code, codes::DEADLINE);
    let no_deadline = ur::IUniversalRouter::execute_1Call { commands: vec![0u8].into(), inputs: vec![input.into()] }.abi_encode();
    assert_eq!(uniswap().inspect(&tx(ROUTER, no_deadline, 0)).unwrap_err().code, codes::SELECTOR);
}

#[test]
fn eth_sent_to_the_router_must_be_used() {
    let swap = v3_exact_in(v4::MSG_SENDER, 1, v3_path(&[USDC, WETH], &[500]));
    let req = tx(ROUTER, encode_execute(&[ur::V3_SWAP_EXACT_IN], vec![swap], NOW + 60), 5);
    assert_eq!(uniswap().inspect(&req).unwrap_err().code, codes::VALUE);
    let wrap = (ur_this(), U256::from(5)).abi_encode_params();
    let swap = (v4::MSG_SENDER, U256::from(5), U256::from(1), Bytes::from(v3_path(&[WETH, USDC], &[500])), false).abi_encode_params();
    let req = tx(ROUTER, encode_execute(&[ur::WRAP_ETH, ur::V3_SWAP_EXACT_IN], vec![wrap, swap], NOW + 60), 5);
    let insp = uniswap().inspect(&req).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&U256::from(5)));
}

#[test]
fn approvals_only_to_permit2_or_the_position_manager() {
    let approve = |spender| tx(USDC, IERC20::approveCall { spender, amount: U256::MAX }.abi_encode(), 0);
    assert!(uniswap().inspect(&approve(PERMIT2)).is_ok());
    assert!(uniswap().inspect(&approve(NPM)).is_ok());
    assert_eq!(uniswap().inspect(&approve(ATTACKER)).unwrap_err().code, codes::APPROVAL);
    let transfer = tx(USDC, IERC20::transferCall { to: ATTACKER, amount: U256::from(1) }.abi_encode(), 0);
    assert_eq!(uniswap().inspect(&transfer).unwrap_err().code, codes::CONTRACT);
}

#[test]
fn v3_mint_must_go_to_the_user() {
    use positions::INonfungiblePositionManager::{MintParams, mintCall, refundETHCall};
    let mint = |recipient| {
        mintCall {
            params: MintParams {
                token0: USDC,
                token1: WETH,
                fee: alloy::primitives::aliases::U24::from(500),
                tickLower: alloy::primitives::aliases::I24::try_from(-887_270).unwrap(),
                tickUpper: alloy::primitives::aliases::I24::try_from(887_270).unwrap(),
                amount0Desired: U256::from(100),
                amount1Desired: U256::from(100),
                amount0Min: U256::ZERO,
                amount1Min: U256::ZERO,
                recipient,
                deadline: U256::from(NOW + 60),
            },
        }
        .abi_encode()
    };
    let ok = tx(NPM, positions::encode_v3_multicall(vec![mint(USER), refundETHCall {}.abi_encode()]), 0);
    let insp = uniswap().inspect(&ok).unwrap();
    assert!(insp.expect.counterparties.contains(&v3_pool(V3_FACTORY, USDC, WETH, 500)));
    let bad = tx(NPM, positions::encode_v3_multicall(vec![mint(ATTACKER)]), 0);
    assert_eq!(uniswap().inspect(&bad).unwrap_err().code, codes::RECIPIENT);
}

#[test]
fn v4_take_to_a_stranger_is_refused() {
    let pm = address!("bd216513d74c8cf14cf4747e6aaa6420ff64ee9e");
    let take = |to: Address| {
        let plan = v4::encode_plan(&[v4::TAKE_PAIR], vec![(USDC, WETH, to).abi_encode_params()]);
        positions::IPositionManager::modifyLiquiditiesCall { unlockData: plan.into(), deadline: U256::from(NOW + 60) }.abi_encode()
    };
    assert!(uniswap().inspect(&tx(pm, take(v4::MSG_SENDER), 0)).is_ok());
    assert_eq!(uniswap().inspect(&tx(pm, take(ATTACKER), 0)).unwrap_err().code, codes::RECIPIENT);
}

fn uniswapx_order(recipient: Address, fee_amount: u64, reactor: &str) -> Request {
    let typed = json!({
        "types": {
            "EIP712Domain": [{"name":"name","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
            "PermitWitnessTransferFrom": [{"name":"permitted","type":"TokenPermissions"},{"name":"spender","type":"address"},{"name":"nonce","type":"uint256"},{"name":"deadline","type":"uint256"},{"name":"witness","type":"V2DutchOrder"}],
            "TokenPermissions": [{"name":"token","type":"address"},{"name":"amount","type":"uint256"}],
            "V2DutchOrder": [{"name":"info","type":"OrderInfo"},{"name":"cosigner","type":"address"},{"name":"baseInputToken","type":"address"},{"name":"baseInputStartAmount","type":"uint256"},{"name":"baseInputEndAmount","type":"uint256"},{"name":"baseOutputs","type":"DutchOutput[]"}],
            "OrderInfo": [{"name":"reactor","type":"address"},{"name":"swapper","type":"address"},{"name":"nonce","type":"uint256"},{"name":"deadline","type":"uint256"},{"name":"additionalValidationContract","type":"address"},{"name":"additionalValidationData","type":"bytes"}],
            "DutchOutput": [{"name":"token","type":"address"},{"name":"startAmount","type":"uint256"},{"name":"endAmount","type":"uint256"},{"name":"recipient","type":"address"}]
        },
        "domain": {"name":"Permit2","chainId":1,"verifyingContract":PERMIT2},
        "primaryType": "PermitWitnessTransferFrom",
        "message": {
            "permitted": {"token": USDC, "amount": "1000000"},
            "spender": reactor,
            "nonce": "7",
            "deadline": (NOW + 120).to_string(),
            "witness": {
                "info": {"reactor": reactor, "swapper": USER, "nonce": "7", "deadline": (NOW + 120).to_string(), "additionalValidationContract": Address::ZERO, "additionalValidationData": "0x"},
                "cosigner": "0x4449Cd34d1eB1FEDCF02A1Be3834FfDe8E6A6180",
                "baseInputToken": USDC, "baseInputStartAmount": "1000000", "baseInputEndAmount": "1000000",
                "baseOutputs": [
                    {"token": WETH, "startAmount": "400000000000000", "endAmount": "390000000000000", "recipient": recipient},
                    {"token": WETH, "startAmount": fee_amount.to_string(), "endAmount": fee_amount.to_string(), "recipient": FEE}
                ]
            }
        }
    });
    request("eth_signTypedData_v4", json!([USER, typed.to_string()]))
}

#[test]
fn uniswapx_orders() {
    let reactor = "0x00000011F84B9aa48e5f8aA8B9897600006289Be";
    assert!(uniswap().inspect(&uniswapx_order(USER, 900_000_000_000, reactor)).is_ok());
    // Output to someone else.
    assert_eq!(uniswap().inspect(&uniswapx_order(ATTACKER, 0, reactor)).unwrap_err().code, codes::RECIPIENT);
    // A fee above 25 bps of what the user gets.
    assert_eq!(uniswap().inspect(&uniswapx_order(USER, 2_000_000_000_000, reactor)).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // Not a reactor.
    assert_eq!(
        uniswap().inspect(&uniswapx_order(USER, 0, "0x5555555555555555555555555555555555555555")).unwrap_err().code,
        codes::APPROVAL
    );
}

#[test]
fn evaluate_recognizes_the_pool_behind_a_position() {
    use positions::INonfungiblePositionManager::{IncreaseLiquidityParams, increaseLiquidityCall};
    let call = increaseLiquidityCall {
        params: IncreaseLiquidityParams {
            tokenId: U256::from(1),
            amount0Desired: U256::from(100),
            amount1Desired: U256::from(100),
            amount0Min: U256::ZERO,
            amount1Min: U256::ZERO,
            deadline: U256::from(NOW + 60),
        },
    };
    let req = tx(NPM, call.abi_encode(), 0);
    let u = uniswap();
    let insp = u.inspect(&req).unwrap();
    let pool = v3_pool(V3_FACTORY, USDC, WETH, 3000);
    let sim = |to: Address, amount: i64| {
        let mut deltas: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
        deltas.entry(USER).or_default().insert(Asset::Erc20 { token: USDC }, I256::try_from(-amount).unwrap());
        deltas.entry(to).or_default().insert(Asset::Erc20 { token: USDC }, I256::try_from(amount).unwrap());
        deltas.entry(USER).or_default().insert(Asset::Erc20 { token: WETH }, I256::try_from(-1).unwrap());
        deltas.entry(to).or_default().insert(Asset::Erc20 { token: WETH }, I256::try_from(1).unwrap());
        SimulationResult { success: true, deltas, ..Default::default() }
    };
    assert!(u.evaluate(&req, &insp, &sim(pool, 90)).is_ok());
    assert_eq!(u.evaluate(&req, &insp, &sim(ATTACKER, 90)).unwrap_err().code, codes::UNEXPECTED_FLOW);
    assert_eq!(u.evaluate(&req, &insp, &sim(pool, 1000)).unwrap_err().code, codes::UNEXPECTED_FLOW);
}
