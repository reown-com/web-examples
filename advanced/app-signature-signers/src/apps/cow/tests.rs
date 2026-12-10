//! Static (no RPC) tests of the CoW Swap policy. Fork tests against real transactions are in
//! `tests/fork_cow.rs`.

use {
    super::{
        Cow,
        addresses::{ETH_FLOW, ETH_FLOW_V1, SETTLEMENT, VAULT_RELAYER},
        orders::{EthFlowOrderData, ICoWSwapEthFlow, IGPv2Settlement},
    },
    crate::{
        abi::{IERC20, IWETH9},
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
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
const COW: Address = address!("DEf1CA1fb7FBcDC777520aa7f396b4E015F497aB");
const NOW: u64 = 1_800_000_000;

fn cow() -> Cow {
    Cow { allow_pre_sign: false }
}

fn request(method: &str, params: Value) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), NOW).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx(to: Address, data: Vec<u8>, value: U256) -> Request {
    request(
        "eth_sendTransaction",
        json!([{ "from": USER, "to": to, "data": Bytes::from(data), "value": format!("{value:#x}") }]),
    )
}

fn domain() -> Value {
    json!({ "name": "Gnosis Protocol", "version": "v2", "chainId": 1, "verifyingContract": SETTLEMENT })
}

fn domain_types() -> Value {
    json!([
        { "name": "name", "type": "string" },
        { "name": "version", "type": "string" },
        { "name": "chainId", "type": "uint256" },
        { "name": "verifyingContract", "type": "address" },
    ])
}

fn order_message() -> Value {
    json!({
        "sellToken": USDC, "buyToken": COW, "receiver": USER,
        "sellAmount": "1000000000", "buyAmount": "2000000000000000000000",
        "validTo": NOW + 1800,
        "appData": format!("{}", B256::repeat_byte(0xab)),
        "feeAmount": "0", "kind": "sell", "partiallyFillable": false,
        "sellTokenBalance": "erc20", "buyTokenBalance": "erc20",
    })
}

fn order_types() -> Value {
    Value::Array(
        super::orders::ORDER_TYPE
            .iter()
            .map(|(n, t)| json!({ "name": n, "type": t }))
            .collect(),
    )
}

fn signed(domain: Value, primary: &str, types: Value, message: Value) -> Request {
    let td = json!({
        "types": { "EIP712Domain": domain_types(), primary: types },
        "primaryType": primary, "domain": domain, "message": message,
    });
    request("eth_signTypedData_v4", json!([USER, td.to_string()]))
}

fn order(edit: impl FnOnce(&mut Value)) -> Request {
    let mut m = order_message();
    edit(&mut m);
    signed(domain(), "Order", order_types(), m)
}

fn code(r: &Request) -> &'static str {
    cow().inspect(r).unwrap_err().code
}

// Orders.

#[test]
fn a_sell_order_to_the_user_is_signed() {
    assert!(cow().inspect(&order(|_| {})).is_ok());
    // Zero receiver means the owner; buy orders and partial fills too.
    assert!(cow().inspect(&order(|m| m["receiver"] = json!(Address::ZERO))).is_ok());
    assert!(cow().inspect(&order(|m| m["kind"] = json!("buy"))).is_ok());
    assert!(cow().inspect(&order(|m| m["partiallyFillable"] = json!(true))).is_ok());
    // A one-year limit order.
    assert!(cow().inspect(&order(|m| m["validTo"] = json!(NOW + 365 * 86400))).is_ok());
}

#[test]
fn an_order_paying_someone_else_is_refused() {
    assert_eq!(code(&order(|m| m["receiver"] = json!(ATTACKER))), codes::RECIPIENT);
}

#[test]
fn order_deadlines_fees_balances_and_amounts_are_checked() {
    assert_eq!(code(&order(|m| m["validTo"] = json!(NOW - 1))), codes::DEADLINE);
    assert_eq!(code(&order(|m| m["validTo"] = json!(NOW + 400 * 86400))), codes::DEADLINE);
    assert_eq!(code(&order(|m| m["feeAmount"] = json!("1"))), codes::UNEXPECTED_FLOW);
    assert_eq!(code(&order(|m| m["buyAmount"] = json!("0"))), codes::UNEXPECTED_FLOW);
    assert_eq!(code(&order(|m| m["sellTokenBalance"] = json!("external"))), codes::TYPED_DATA);
    assert_eq!(code(&order(|m| m["buyTokenBalance"] = json!("internal"))), codes::TYPED_DATA);
    assert_eq!(code(&order(|m| m["kind"] = json!("swap"))), codes::TYPED_DATA);
    assert_eq!(code(&order(|m| m["buyToken"] = json!(USDC))), codes::TYPED_DATA);
}

#[test]
fn orders_for_another_contract_chain_or_type_are_refused() {
    let mut d = domain();
    d["verifyingContract"] = json!(ATTACKER);
    assert_eq!(code(&signed(d, "Order", order_types(), order_message())), codes::TYPED_DATA);
    let mut d = domain();
    d["chainId"] = json!(137);
    assert_eq!(code(&signed(d, "Order", order_types(), order_message())), codes::TYPED_DATA);
    let mut d = domain();
    d["name"] = json!("Evil Protocol");
    assert_eq!(code(&signed(d, "Order", order_types(), order_message())), codes::TYPED_DATA);
    // A look-alike type with a different field list.
    let mut types = order_types();
    types.as_array_mut().unwrap().pop();
    let mut m = order_message();
    m.as_object_mut().unwrap().remove("buyTokenBalance");
    assert_eq!(code(&signed(domain(), "Order", types, m)), codes::TYPED_DATA);
}

fn uid(owner: Address, valid_to: u32) -> Bytes {
    let mut u = vec![0xcd; 32];
    u.extend_from_slice(owner.as_slice());
    u.extend_from_slice(&valid_to.to_be_bytes());
    u.into()
}

#[test]
fn off_chain_cancellations_of_your_orders_are_signed() {
    let types = json!([{ "name": "orderUids", "type": "bytes[]" }]);
    let mine = json!({ "orderUids": [uid(USER, 1), uid(USER, 2)] });
    assert!(cow().inspect(&signed(domain(), "OrderCancellations", types.clone(), mine)).is_ok());
    let theirs = json!({ "orderUids": [uid(USER, 1), uid(ATTACKER, 2)] });
    assert_eq!(code(&signed(domain(), "OrderCancellations", types, theirs)), codes::RECIPIENT);
}

#[test]
fn permits_only_for_the_vault_relayer() {
    let types = json!([
        { "name": "owner", "type": "address" }, { "name": "spender", "type": "address" },
        { "name": "value", "type": "uint256" }, { "name": "nonce", "type": "uint256" },
        { "name": "deadline", "type": "uint256" },
    ]);
    let d = json!({ "name": "USD Coin", "version": "2", "chainId": 1, "verifyingContract": USDC });
    let permit = |spender: Address| {
        json!({ "owner": USER, "spender": spender, "value": U256::MAX.to_string(), "nonce": "0", "deadline": NOW + 5 * 365 * 86400 })
    };
    assert!(cow().inspect(&signed(d.clone(), "Permit", types.clone(), permit(VAULT_RELAYER))).is_ok());
    assert_eq!(code(&signed(d, "Permit", types, permit(ATTACKER))), codes::APPROVAL);
}

// Transactions.

#[test]
fn approvals_only_to_the_vault_relayer() {
    let approve = |s| IERC20::approveCall { spender: s, amount: U256::MAX }.abi_encode();
    let insp = cow().inspect(&tx(USDC, approve(VAULT_RELAYER), U256::ZERO)).unwrap();
    assert!(insp.simulate);
    assert_eq!(code(&tx(USDC, approve(ATTACKER), U256::ZERO)), codes::APPROVAL);
    // Anything else on an unknown contract.
    let transfer = IERC20::transferCall { to: ATTACKER, amount: U256::from(1) }.abi_encode();
    assert_eq!(code(&tx(USDC, transfer, U256::ZERO)), codes::CONTRACT);
}

#[test]
fn wrapping_is_signed() {
    let insp = cow().inspect(&tx(WETH, IWETH9::depositCall {}.abi_encode(), U256::from(5))).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&U256::from(5)));
}

fn eth_order(edit: impl FnOnce(&mut EthFlowOrderData)) -> EthFlowOrderData {
    let mut o = EthFlowOrderData {
        buyToken: USDC,
        receiver: USER,
        sellAmount: U256::from(10u64.pow(18)),
        buyAmount: U256::from(3_000_000_000u64),
        appData: B256::repeat_byte(0xab),
        feeAmount: U256::ZERO,
        validTo: (NOW + 1800) as u32,
        partiallyFillable: false,
        quoteId: 42,
    };
    edit(&mut o);
    o
}

fn create(o: EthFlowOrderData, value: U256) -> Request {
    tx(ETH_FLOW, ICoWSwapEthFlow::createOrderCall { order: o }.abi_encode(), value)
}

#[test]
fn an_eth_flow_order_is_signed_with_its_value() {
    let one = U256::from(10u64.pow(18));
    let insp = cow().inspect(&create(eth_order(|_| {}), one)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&one));
    assert!(insp.expect.counterparties.contains(&ETH_FLOW));
}

#[test]
fn eth_flow_orders_are_checked() {
    let one = U256::from(10u64.pow(18));
    assert_eq!(code(&create(eth_order(|o| o.receiver = ATTACKER), one)), codes::RECIPIENT);
    assert_eq!(code(&create(eth_order(|_| {}), one + U256::from(1))), codes::VALUE);
    assert_eq!(
        code(&create(eth_order(|o| o.feeAmount = U256::from(1)), one + U256::from(1))),
        codes::UNEXPECTED_FLOW
    );
    assert_eq!(code(&create(eth_order(|o| o.validTo = (NOW + 86400) as u32), one)), codes::DEADLINE);
    assert_eq!(code(&create(eth_order(|o| o.buyToken = WETH), one)), codes::UNEXPECTED_FLOW);
    // The legacy contract only cancels.
    let legacy = tx(ETH_FLOW_V1, ICoWSwapEthFlow::createOrderCall { order: eth_order(|_| {}) }.abi_encode(), one);
    assert_eq!(code(&legacy), codes::SELECTOR);
    let cancel = ICoWSwapEthFlow::invalidateOrderCall { order: eth_order(|_| {}) }.abi_encode();
    assert!(cow().inspect(&tx(ETH_FLOW_V1, cancel, U256::ZERO)).is_ok());
}

#[test]
fn settlement_calls_are_for_your_orders() {
    let inv = |owner| IGPv2Settlement::invalidateOrderCall { orderUid: uid(owner, 1) }.abi_encode();
    assert!(cow().inspect(&tx(SETTLEMENT, inv(USER), U256::ZERO)).is_ok());
    assert_eq!(code(&tx(SETTLEMENT, inv(ATTACKER), U256::ZERO)), codes::RECIPIENT);
    let pre = |owner, signed| {
        IGPv2Settlement::setPreSignatureCall { orderUid: uid(owner, (NOW + 600) as u32), signed }.abi_encode()
    };
    // Revoking is fine; signing is off by default.
    assert!(cow().inspect(&tx(SETTLEMENT, pre(USER, false), U256::ZERO)).is_ok());
    assert_eq!(code(&tx(SETTLEMENT, pre(USER, true), U256::ZERO)), "cow_pre_sign_disabled");
    let on = Cow { allow_pre_sign: true };
    assert!(on.inspect(&tx(SETTLEMENT, pre(USER, true), U256::ZERO)).is_ok());
    assert_eq!(on.inspect(&tx(SETTLEMENT, pre(ATTACKER, true), U256::ZERO)).unwrap_err().code, codes::RECIPIENT);
    // settle() and other selectors are refused.
    assert_eq!(code(&tx(SETTLEMENT, vec![0x13, 0xd7, 0x9a, 0x0b], U256::ZERO)), codes::SELECTOR);
}

#[test]
fn unsupported_chains_and_personal_sign_are_refused() {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:10","request":{"method":"eth_sendTransaction","params":[{"from":USER,"to":SETTLEMENT,"data":"0x"}]}}});
    let WcMessage::SessionRequest(r) = request::parse(&json.to_string(), NOW).unwrap() else { unreachable!() };
    assert_eq!(code(&r), codes::CHAIN);
    let ps = request("personal_sign", json!(["0xdeadbeef", USER]));
    assert_eq!(cow().personal_sign(&ps, b"x").unwrap_err().code, codes::UNSUPPORTED);
}

#[test]
fn evaluate_refuses_eth_kept_by_a_stranger() {
    let one = U256::from(10u64.pow(18));
    let r = create(eth_order(|_| {}), one);
    let insp = cow().inspect(&r).unwrap();
    let sim = |to: Address| {
        let mut deltas: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
        deltas.entry(USER).or_default().insert(Asset::Native, -I256::try_from(one).unwrap());
        deltas.entry(to).or_default().insert(Asset::Native, I256::try_from(one).unwrap());
        SimulationResult { success: true, deltas, ..Default::default() }
    };
    assert!(cow().evaluate(&r, &insp, &sim(ETH_FLOW)).is_ok());
    assert_eq!(cow().evaluate(&r, &insp, &sim(ATTACKER)).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

/// Real calldata from swap.cow.fi: eth-flow `createOrder` in mainnet tx
/// 0xdd95b24eaa6c1a2020e86ab205158ab57b8469966c9da7cbbc14753331d4e486 (block 26602680).
#[test]
fn a_real_eth_flow_order_is_signed() {
    let from = address!("c0cBAF1b462FB2f98B0212916ffB115Cbc88327a");
    let data = "0x322bba2100000000000000000000000057e114b691db790c35207b2e685d4a43181e6061000000000000000000000000c0cbaf1b462fb2f98b0212916ffb115cbc88327a000000000000000000000000000000000000000000000000006d6c053962f01e000000000000000000000000000000000000000000000018e35260adeb6a92bc02da01c224edcfcba4bb1db9623cf9adfcfb96360e85c6e7902afadff5adfb4d0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000006b1b294500000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000114b4cb5b";
    let req = |sender: Address| {
        let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":"eth_sendTransaction","params":[{"from":sender,"to":ETH_FLOW,"data":data,"value":"0x6d6c053962f01e"}]}}});
        match request::parse(&json.to_string(), 1_796_940_359).unwrap() {
            WcMessage::SessionRequest(r) => r,
            _ => unreachable!(),
        }
    };
    assert!(cow().inspect(&req(from)).is_ok());
    // The same order sent by another account pays the original one.
    assert_eq!(cow().inspect(&req(ATTACKER)).unwrap_err().code, codes::RECIPIENT);
}
