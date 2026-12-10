//! Static (no RPC) tests of the Across policy. Fork tests are in `tests/fork_across.rs`.

use {
    super::{
        Across,
        addresses::{self, PERIPHERIES},
        deposit::{HandlerCall, IAcrossEventEmitter, IMulticallHandler, ISpokePool, Instructions},
        periphery::{BaseDepositData, Fees, ISpokePoolPeriphery, SwapAndDepositData},
    },
    crate::{
        abi::IERC20,
        policy::{AppPolicy, codes},
        request::{self, Request, WcMessage},
        simulate::{Asset, SimulationResult},
    },
    alloy::{
        primitives::{Address, B256, Bytes, I256, U256, address},
        sol_types::{SolCall, SolValue},
    },
    serde_json::{Value, json},
    std::collections::{BTreeMap, BTreeSet},
};

const USER: Address = address!("1111111111111111111111111111111111111111");
const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const SPOKE: Address = address!("5c7BCd6E7De5423a257D81B442095A1a6ced35C5");
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const USDT: Address = address!("dAC17F958D2ee523a2206206994597C13D831ec7");
const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
const BASE_USDC: Address = address!("833589fCD6eDb6E08f4c7C32D4f71b54bdA02913");
const BASE_WETH: Address = address!("4200000000000000000000000000000000000006");
const BNB_USDT: Address = address!("55d398326f99059fF775485246999027B3197955");
const HANDLER: Address = address!("0F7Ae28dE1C8532170AD4ee566B5801485c13a0E");
const UR: Address = address!("66a9893cc07d91d95644aedd05d03f95e1dba8af");
const NOW: u64 = 1_800_000_000;

fn across() -> Across {
    Across { max_fee_bps: 500, extra_exchanges: BTreeSet::new() }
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

fn typed(v: Value) -> Request {
    parse("eth_signTypedData_v4", json!([USER, v.to_string()]))
}

fn w(a: Address) -> B256 {
    a.into_word()
}

/// 1,000 USDC from Ethereum to Base, 999 out.
fn usdc_to_base() -> ISpokePool::depositV3Call {
    ISpokePool::depositV3Call {
        depositor: USER,
        recipient: USER,
        inputToken: USDC,
        outputToken: BASE_USDC,
        inputAmount: U256::from(1_000_000_000u64),
        outputAmount: U256::from(999_000_000u64),
        destinationChainId: U256::from(8453),
        exclusiveRelayer: Address::ZERO,
        quoteTimestamp: (NOW - 60) as u32,
        fillDeadline: (NOW + 7200) as u32,
        exclusivityParameter: 0,
        message: Bytes::new(),
    }
}

fn deposit_tx(c: ISpokePool::depositV3Call, value: U256) -> Request {
    tx(SPOKE, c.abi_encode(), value)
}

fn code(r: &Request) -> &'static str {
    across().inspect(r).unwrap_err().code
}

#[test]
fn a_plain_deposit_is_inspected() {
    let insp = across().inspect(&deposit_tx(usdc_to_base(), U256::ZERO)).unwrap();
    assert!(insp.simulate);
    assert!(insp.expect.counterparties.contains(&SPOKE));
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: USDC }), Some(&U256::from(1_000_000_000u64)));
    assert_eq!(insp.cross_chain.len(), 1);
    assert_eq!(insp.cross_chain[0].destination_chain, 8453);
    assert_eq!(insp.cross_chain[0].recipient, w(USER));
    assert_eq!(insp.cross_chain[0].min_output, Some(U256::from(999_000_000u64)));
}

#[test]
fn recipient_and_depositor_must_be_the_user() {
    let mut c = usdc_to_base();
    c.recipient = ATTACKER;
    assert_eq!(code(&deposit_tx(c, U256::ZERO)), codes::RECIPIENT);
    let mut c = usdc_to_base();
    c.depositor = ATTACKER;
    assert_eq!(code(&deposit_tx(c, U256::ZERO)), codes::RECIPIENT);
}

#[test]
fn destination_must_be_served_and_not_this_chain() {
    let mut c = usdc_to_base();
    c.destinationChainId = U256::from(999_999);
    assert_eq!(code(&deposit_tx(c.clone(), U256::ZERO)), codes::CROSS_CHAIN);
    c.destinationChainId = U256::from(1);
    assert_eq!(code(&deposit_tx(c, U256::ZERO)), codes::CROSS_CHAIN);
}

#[test]
fn output_token_must_be_the_same_asset() {
    let mut c = usdc_to_base();
    c.outputToken = BASE_WETH;
    assert_eq!(code(&deposit_tx(c.clone(), U256::ZERO)), "across_output_token");
    c.outputToken = ATTACKER;
    assert_eq!(code(&deposit_tx(c, U256::ZERO)), "across_unknown_token");
}

#[test]
fn fees_are_capped_across_decimals() {
    let mut c = usdc_to_base();
    c.outputAmount = U256::from(900_000_000u64); // 10%
    assert_eq!(code(&deposit_tx(c, U256::ZERO)), "across_fee_too_high");
    // USDT (6 decimals) to BNB's USDT (18 decimals).
    let mut c = usdc_to_base();
    c.inputToken = USDT;
    c.outputToken = BNB_USDT;
    c.destinationChainId = U256::from(56);
    c.outputAmount = U256::from(999u64) * U256::from(10).pow(U256::from(18));
    assert!(across().inspect(&deposit_tx(c.clone(), U256::ZERO)).is_ok());
    c.outputAmount = U256::from(999_000_000u64); // read as 18 decimals: nothing arrives
    assert_eq!(code(&deposit_tx(c, U256::ZERO)), "across_fee_too_high");
}

#[test]
fn quote_fill_deadline_and_exclusivity_are_bounded() {
    let mut c = usdc_to_base();
    c.quoteTimestamp = (NOW - 4000) as u32;
    assert_eq!(code(&deposit_tx(c, U256::ZERO)), codes::DEADLINE);
    let mut c = usdc_to_base();
    c.fillDeadline = (NOW + 7 * 24 * 3600) as u32;
    assert_eq!(code(&deposit_tx(c, U256::ZERO)), codes::DEADLINE);
    let mut c = usdc_to_base();
    c.fillDeadline = (NOW - 1) as u32;
    assert_eq!(code(&deposit_tx(c, U256::ZERO)), codes::DEADLINE);
    let mut c = usdc_to_base();
    c.exclusiveRelayer = ATTACKER;
    c.exclusivityParameter = 60;
    assert!(across().inspect(&deposit_tx(c.clone(), U256::ZERO)).is_ok());
    c.exclusivityParameter = 7201;
    assert_eq!(code(&deposit_tx(c, U256::ZERO)), codes::DEADLINE);
}

#[test]
fn native_deposits_send_exactly_the_input_as_weth() {
    let mut c = usdc_to_base();
    c.inputToken = WETH;
    c.outputToken = BASE_WETH;
    c.inputAmount = U256::from(10u64.pow(18));
    c.outputAmount = U256::from(999 * 10u64.pow(15));
    let insp = across().inspect(&deposit_tx(c.clone(), c.inputAmount)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&c.inputAmount));
    assert_eq!(code(&deposit_tx(c.clone(), c.inputAmount + U256::from(1))), codes::VALUE);
    let usdc = usdc_to_base();
    assert_eq!(code(&deposit_tx(usdc, U256::from(1))), codes::VALUE);
}

fn handler_message(calls: Vec<HandlerCall>, fallback: Address) -> Bytes {
    Instructions { calls, fallbackRecipient: fallback }.abi_encode().into()
}

fn drain(token: Address, to: Address) -> HandlerCall {
    HandlerCall {
        target: HANDLER,
        callData: IMulticallHandler::drainLeftoverTokensCall { token, destination: to }.abi_encode().into(),
        value: U256::ZERO,
    }
}

#[test]
fn a_message_may_only_drain_the_output_to_the_user() {
    let emit = HandlerCall {
        target: address!("BF75133b48b0a42AB9374027902E83C5E2949034"),
        callData: IAcrossEventEmitter::emitDataCall { data: Bytes::from(vec![1]) }.abi_encode().into(),
        value: U256::ZERO,
    };
    let mut c = usdc_to_base();
    c.recipient = HANDLER;
    c.message = handler_message(vec![drain(BASE_USDC, USER), emit], Address::ZERO);
    assert!(across().inspect(&deposit_tx(c.clone(), U256::ZERO)).is_ok());

    c.message = handler_message(vec![drain(BASE_USDC, ATTACKER)], Address::ZERO);
    assert_eq!(code(&deposit_tx(c.clone(), U256::ZERO)), codes::RECIPIENT);

    c.message = handler_message(vec![drain(BASE_USDC, USER)], ATTACKER);
    assert_eq!(code(&deposit_tx(c.clone(), U256::ZERO)), codes::RECIPIENT);

    // A token transfer out of the handler.
    let steal = HandlerCall {
        target: BASE_USDC,
        callData: IERC20::transferCall { to: ATTACKER, amount: U256::from(1) }.abi_encode().into(),
        value: U256::ZERO,
    };
    c.message = handler_message(vec![steal, drain(BASE_USDC, USER)], Address::ZERO);
    assert_eq!(code(&deposit_tx(c.clone(), U256::ZERO)), "across_message_not_allowed");

    // The output never reaches the user.
    c.message = handler_message(vec![drain(BASE_WETH, USER)], Address::ZERO);
    assert_eq!(code(&deposit_tx(c.clone(), U256::ZERO)), "across_message_not_allowed");

    // A message to the user directly (not the handler).
    c.recipient = USER;
    c.message = handler_message(vec![drain(BASE_USDC, USER)], Address::ZERO);
    assert_eq!(code(&deposit_tx(c, U256::ZERO)), "across_message_not_allowed");
}

#[test]
fn the_integrator_tag_is_accepted_and_other_trailing_data_refused() {
    let mut data = usdc_to_base().abi_encode();
    data.extend_from_slice(&[0x1d, 0xc0, 0xde, 0x00, 0x41]);
    assert!(across().inspect(&tx(SPOKE, data.clone(), U256::ZERO)).is_ok());
    let mut data = usdc_to_base().abi_encode();
    data.extend_from_slice(&[0xde, 0xad]);
    assert_eq!(code(&tx(SPOKE, data, U256::ZERO)), codes::MALFORMED);
}

#[test]
fn deposit_now_uses_the_block_time() {
    let c = ISpokePool::depositNowCall {
        depositor: w(USER),
        recipient: w(USER),
        inputToken: w(USDC),
        outputToken: w(BASE_USDC),
        inputAmount: U256::from(1_000_000_000u64),
        outputAmount: U256::from(999_000_000u64),
        destinationChainId: U256::from(8453),
        exclusiveRelayer: B256::ZERO,
        fillDeadlineOffset: 7200,
        exclusivityParameter: 0,
        message: Bytes::new(),
    };
    assert!(across().inspect(&tx(SPOKE, c.abi_encode(), U256::ZERO)).is_ok());
    let far = ISpokePool::depositNowCall { fillDeadlineOffset: 30 * 24 * 3600, ..c };
    assert_eq!(code(&tx(SPOKE, far.abi_encode(), U256::ZERO)), codes::DEADLINE);
}

#[test]
fn speed_up_transactions_keep_the_recipient() {
    let c = ISpokePool::speedUpV3DepositCall {
        depositor: USER,
        depositId: U256::from(7),
        updatedOutputAmount: U256::from(990_000_000u64),
        updatedRecipient: USER,
        updatedMessage: Bytes::new(),
        depositorSignature: Bytes::from(vec![0; 65]),
    };
    assert!(across().inspect(&tx(SPOKE, c.abi_encode(), U256::ZERO)).is_ok());
    let c2 = ISpokePool::speedUpV3DepositCall { updatedRecipient: ATTACKER, ..c.clone() };
    assert_eq!(code(&tx(SPOKE, c2.abi_encode(), U256::ZERO)), codes::RECIPIENT);
    let c3 = ISpokePool::speedUpV3DepositCall { depositor: ATTACKER, ..c };
    assert_eq!(code(&tx(SPOKE, c3.abi_encode(), U256::ZERO)), codes::RECIPIENT);
}

#[test]
fn approvals_only_to_across() {
    let ok = IERC20::approveCall { spender: SPOKE, amount: U256::MAX }.abi_encode();
    assert!(across().inspect(&tx(USDC, ok, U256::ZERO)).is_ok());
    let ok = IERC20::approveCall { spender: PERIPHERIES[1], amount: U256::MAX }.abi_encode();
    assert!(across().inspect(&tx(USDC, ok, U256::ZERO)).is_ok());
    let bad = IERC20::approveCall { spender: ATTACKER, amount: U256::MAX }.abi_encode();
    assert_eq!(code(&tx(USDC, bad, U256::ZERO)), codes::APPROVAL);
}

fn base_deposit(input: Address, output: Address, out_amount: u64) -> BaseDepositData {
    BaseDepositData {
        inputToken: input,
        outputToken: w(output),
        outputAmount: U256::from(out_amount),
        depositor: USER,
        recipient: w(USER),
        destinationChainId: U256::from(8453),
        exclusiveRelayer: B256::ZERO,
        quoteTimestamp: (NOW - 60) as u32,
        fillDeadline: 7200, // relative: the periphery adds the block time
        exclusivityParameter: 0,
        message: Bytes::new(),
    }
}

fn swap_data(exchange: Address) -> SwapAndDepositData {
    SwapAndDepositData {
        submissionFees: Fees { amount: U256::ZERO, recipient: Address::ZERO },
        depositData: base_deposit(USDC, BASE_USDC, 999_000_000),
        swapToken: USDT,
        exchange,
        transferType: 0,
        swapTokenAmount: U256::from(1_001_000_000u64),
        minExpectedInputTokenAmount: U256::from(1_000_000_000u64),
        routerCalldata: Bytes::from(vec![0x24, 0x85, 0x6b, 0xc3]),
        enableProportionalAdjustment: true,
        spokePool: SPOKE,
        nonce: U256::ZERO,
    }
}

fn swap_tx(d: SwapAndDepositData) -> Request {
    tx(PERIPHERIES[1], ISpokePoolPeriphery::swapAndBridgeCall { swapAndDepositData: d }.abi_encode(), U256::ZERO)
}

#[test]
fn swap_and_bridge_through_an_allowed_exchange() {
    let insp = across().inspect(&swap_tx(swap_data(UR))).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: USDT }), Some(&U256::from(1_001_000_000u64)));
    assert!(insp.expect.transit.contains(&PERIPHERIES[1]));
    assert!(insp.expect.transit.contains(&addresses::Deployment::swap_proxy(PERIPHERIES[1])));
    assert_eq!(code(&swap_tx(swap_data(ATTACKER))), "across_exchange_not_allowed");
    let mut fee = swap_data(UR);
    fee.submissionFees.amount = U256::from(1);
    assert_eq!(code(&swap_tx(fee)), codes::UNEXPECTED_FLOW);
    let mut to = swap_data(UR);
    to.depositData.recipient = w(ATTACKER);
    assert_eq!(code(&swap_tx(to)), codes::RECIPIENT);
    let mut pool = swap_data(UR);
    pool.spokePool = ATTACKER;
    assert_eq!(code(&swap_tx(pool)), codes::CONTRACT);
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
            .map(|a| crate::simulate::CalledContract { depth: 1, kind: "CALL".into(), from: USER, to: *a, selector: None, value: U256::ZERO })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn swap_and_bridge_must_deliver_the_minimum_to_the_spoke_pool() {
    let req = swap_tx(swap_data(UR));
    let insp = across().inspect(&req).unwrap();
    let pool = address!("3416cF6C708Da44DB2624D63ea0AAef7113527C6");
    let (t, u) = (Asset::Erc20 { token: USDT }, Asset::Erc20 { token: USDC });
    let ok = sim(&[(USER, t, -1_001_000_000), (pool, t, 1_001_000_000), (pool, u, -1_000_100_000), (SPOKE, u, 1_000_100_000)], &[pool]);
    assert!(across().evaluate(&req, &insp, &ok).is_ok());
    let short = sim(&[(USER, t, -1_001_000_000), (pool, t, 1_001_000_000), (pool, u, -900_000_000), (SPOKE, u, 900_000_000)], &[pool]);
    assert_eq!(across().evaluate(&req, &insp, &short).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // An address that never ran code (an EOA) may not gain anything.
    let eoa = sim(&[(USER, t, -1_001_000_000), (ATTACKER, t, 1_001_000_000), (pool, u, -1_000_100_000), (SPOKE, u, 1_000_100_000)], &[pool]);
    assert_eq!(across().evaluate(&req, &insp, &eoa).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn plain_deposits_use_the_default_flow_check() {
    let req = deposit_tx(usdc_to_base(), U256::ZERO);
    let insp = across().inspect(&req).unwrap();
    let u = Asset::Erc20 { token: USDC };
    assert!(across().evaluate(&req, &insp, &sim(&[(USER, u, -1_000_000_000), (SPOKE, u, 1_000_000_000)], &[])).is_ok());
    let stolen = sim(&[(USER, u, -1_000_000_000), (ATTACKER, u, 1_000_000_000)], &[ATTACKER]);
    assert!(across().evaluate(&req, &insp, &stolen).is_err());
}

fn speed_up_typed(recipient: Address, chain: u64, with_contract: bool) -> Value {
    let mut domain = json!({ "name": "ACROSS-V2", "version": "1.0.0", "chainId": chain });
    let mut domain_types = vec![json!({"name":"name","type":"string"}), json!({"name":"version","type":"string"}), json!({"name":"chainId","type":"uint256"})];
    if with_contract {
        domain["verifyingContract"] = json!(SPOKE);
        domain_types.push(json!({"name":"verifyingContract","type":"address"}));
    }
    json!({
        "types": {
            "EIP712Domain": domain_types,
            "UpdateDepositDetails": [
                {"name":"depositId","type":"uint256"},
                {"name":"originChainId","type":"uint256"},
                {"name":"updatedOutputAmount","type":"uint256"},
                {"name":"updatedRecipient","type":"bytes32"},
                {"name":"updatedMessage","type":"bytes"}
            ]
        },
        "primaryType": "UpdateDepositDetails",
        "domain": domain,
        "message": {
            "depositId": "7",
            "originChainId": chain.to_string(),
            "updatedOutputAmount": "990000000",
            "updatedRecipient": w(recipient).to_string(),
            "updatedMessage": "0x"
        }
    })
}

#[test]
fn speed_up_signatures() {
    assert!(across().inspect(&typed(speed_up_typed(USER, 1, false))).is_ok());
    assert_eq!(code(&typed(speed_up_typed(ATTACKER, 1, false))), codes::RECIPIENT);
    assert_eq!(code(&typed(speed_up_typed(USER, 10, false))), codes::TYPED_DATA);
    assert_eq!(code(&typed(speed_up_typed(USER, 1, true))), codes::TYPED_DATA);
}

#[test]
fn erc3009_authorizations_are_refused() {
    let v = json!({
        "types": {
            "EIP712Domain": [{"name":"name","type":"string"},{"name":"version","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
            "ReceiveWithAuthorization": [{"name":"from","type":"address"},{"name":"to","type":"address"},{"name":"value","type":"uint256"},{"name":"validAfter","type":"uint256"},{"name":"validBefore","type":"uint256"},{"name":"nonce","type":"bytes32"}]
        },
        "primaryType": "ReceiveWithAuthorization",
        "domain": {"name":"USD Coin","version":"2","chainId":1,"verifyingContract":USDC},
        "message": {"from":USER,"to":PERIPHERIES[1],"value":"1000","validAfter":"0","validBefore":(NOW+600).to_string(),"nonce":B256::repeat_byte(1).to_string()}
    });
    assert_eq!(code(&typed(v)), "across_unverifiable_authorization");
}

fn base_deposit_types() -> Value {
    json!([
        {"name":"inputToken","type":"address"},{"name":"outputToken","type":"bytes32"},{"name":"outputAmount","type":"uint256"},
        {"name":"depositor","type":"address"},{"name":"recipient","type":"bytes32"},{"name":"destinationChainId","type":"uint256"},
        {"name":"exclusiveRelayer","type":"bytes32"},{"name":"quoteTimestamp","type":"uint32"},{"name":"fillDeadline","type":"uint32"},
        {"name":"exclusivityParameter","type":"uint32"},{"name":"message","type":"bytes"}
    ])
}

fn permit2_deposit(spender: Address, amount: u64, recipient: Address) -> Value {
    json!({
        "types": {
            "EIP712Domain": [{"name":"name","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
            "PermitWitnessTransferFrom": [{"name":"permitted","type":"TokenPermissions"},{"name":"spender","type":"address"},{"name":"nonce","type":"uint256"},{"name":"deadline","type":"uint256"},{"name":"witness","type":"DepositData"}],
            "TokenPermissions": [{"name":"token","type":"address"},{"name":"amount","type":"uint256"}],
            "DepositData": [{"name":"submissionFees","type":"Fees"},{"name":"baseDepositData","type":"BaseDepositData"},{"name":"inputAmount","type":"uint256"},{"name":"spokePool","type":"address"},{"name":"nonce","type":"uint256"}],
            "Fees": [{"name":"amount","type":"uint256"},{"name":"recipient","type":"address"}],
            "BaseDepositData": base_deposit_types()
        },
        "primaryType": "PermitWitnessTransferFrom",
        "domain": {"name":"Permit2","chainId":1,"verifyingContract":crate::chains::PERMIT2},
        "message": {
            "permitted": {"token": USDC, "amount": amount.to_string()},
            "spender": spender,
            "nonce": "42",
            "deadline": (NOW + 900).to_string(),
            "witness": {
                "submissionFees": {"amount": "1000000", "recipient": ATTACKER},
                "baseDepositData": {
                    "inputToken": USDC, "outputToken": w(BASE_USDC).to_string(), "outputAmount": "995000000",
                    "depositor": USER, "recipient": w(recipient).to_string(), "destinationChainId": "8453",
                    "exclusiveRelayer": B256::ZERO.to_string(), "quoteTimestamp": (NOW - 30).to_string(),
                    "fillDeadline": "7200", "exclusivityParameter": "0", "message": "0x"
                },
                "inputAmount": "1000000000",
                "spokePool": SPOKE,
                "nonce": "42"
            }
        }
    })
}

#[test]
fn gasless_permit2_deposits() {
    assert!(across().inspect(&typed(permit2_deposit(PERIPHERIES[0], 1_001_000_000, USER))).is_ok());
    // Permits more than the deposit and its fee.
    assert_eq!(code(&typed(permit2_deposit(PERIPHERIES[0], 2_000_000_000, USER))), codes::TYPED_DATA);
    assert_eq!(code(&typed(permit2_deposit(ATTACKER, 1_001_000_000, USER))), codes::APPROVAL);
    assert_eq!(code(&typed(permit2_deposit(PERIPHERIES[0], 1_001_000_000, ATTACKER))), codes::RECIPIENT);
}
