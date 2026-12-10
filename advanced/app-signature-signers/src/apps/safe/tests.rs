//! Static (no RPC) tests of the Safe policy. Fork tests against real transactions are in
//! `tests/fork_safe.rs`.

use {
    super::{
        Options, SAFE_OWNER_LOSES, SAFE_UNKNOWN_SINGLETON, Safe,
        abi::{
            IAllowanceModule, IMultiSend, ISafe, ISafe4337Module, ISafeProxyFactory,
            ISafeToL2Setup, ISignMessageLib,
        },
        creation::SAFE_SETUP,
        envelope::{
            self, BatchEntry, SAFE_DELEGATECALL, SAFE_FALLBACK_HANDLER, SAFE_GUARD, SAFE_INFRASTRUCTURE,
            SAFE_MESSAGES, SAFE_MODULE, SAFE_OPAQUE_HASH, SAFE_OWNERS, SAFE_REFUND,
        },
        typed::SAFE_PAYMASTER,
    },
    crate::{
        abi::IERC20,
        policy::{AppPolicy, Inspection, codes},
        request::{self, Request, WcMessage},
        simulate::{ApprovalChange, ApprovalKind, Asset, CalledContract, SimulationResult},
    },
    alloy::{
        primitives::{Address, Bytes, I256, U256, address},
        sol_types::SolCall,
    },
    serde_json::{Value, json},
    std::collections::{BTreeMap, BTreeSet},
};

const OWNER: Address = address!("1111111111111111111111111111111111111111");
const OWNER2: Address = address!("2222222222222222222222222222222222222222");
const SAFE: Address = address!("5afe5afe5afe5afe5afe5afe5afe5afe5afe5afe");
const BOB: Address = address!("b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0");
const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const DAPP: Address = address!("dddddddddddddddddddddddddddddddddddddddd");

// Ethereum mainnet deployments (src/apps/safe/addresses.rs).
const FACTORY_150: Address = address!("14F2982D601c9458F93bd70B218933A6f8165e7b");
const SAFE_150: Address = address!("Ff51A5898e281Db6DfC7855790607438dF2ca44b");
const SAFE_L2_150: Address = address!("EdD160fEBBD92E350D4D398fb636302fccd67C7e");
const TO_L2_SETUP_150: Address = address!("900C7589200010D6C6eCaaE5B06EBe653bc2D82a");
const HANDLER_150: Address = address!("3EfCBb83A4A7AfcB4F68D501E2c2203a38be77f4");
const SAFE_141: Address = address!("41675C099F32341bf84BFc5382aF534df5C7461a");
const MULTI_SEND_CALL_ONLY_141: Address = address!("9641d764fc13c8B624c04430C7356C1C7C8102e2");
const MULTI_SEND_150: Address = address!("218543288004CD07832472D464648173c77D7eB7");
const SIGN_MESSAGE_LIB_141: Address = address!("d53cd0aB83D845Ac265BE939c57F53AD838012c9");
const ALLOWANCE_MODULE: Address = address!("CFbFaC74C26F8647cBDb8c5caf80BB5b32E43134");
const MODULE_4337_V3: Address = address!("75cf11467937ce3F2f357CE24ffc3DBF8fD5c226");
const ENTRY_POINT_V07: Address = address!("0000000071727De22E5E9d8BAf0edAc6f37da032");
const NOW: u64 = 1_800_000_000;

fn safe() -> Safe {
    Safe { opts: Options::default() }
}

fn session(method: &str, params: Value) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), NOW).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx(to: Address, data: Vec<u8>) -> Request {
    session("eth_sendTransaction", json!([{ "from": OWNER, "to": to, "data": Bytes::from(data), "value": "0x0" }]))
}

fn exec_data(to: Address, value: u64, data: Vec<u8>, operation: u8) -> Vec<u8> {
    ISafe::execTransactionCall {
        to,
        value: U256::from(value),
        data: data.into(),
        operation,
        safeTxGas: U256::ZERO,
        baseGas: U256::ZERO,
        gasPrice: U256::ZERO,
        gasToken: Address::ZERO,
        refundReceiver: Address::ZERO,
        signatures: Bytes::from(vec![0u8; 65]),
    }
    .abi_encode()
}

fn exec(to: Address, value: u64, data: Vec<u8>, operation: u8) -> Request {
    tx(SAFE, exec_data(to, value, data, operation))
}

fn transfer(to: Address, amount: u64) -> Vec<u8> {
    IERC20::transferCall { to, amount: U256::from(amount) }.abi_encode()
}

fn entry(operation: u8, to: Address, value: u64, data: Vec<u8>) -> BatchEntry {
    BatchEntry { operation, to, value: U256::from(value), data: data.into() }
}

fn multi_send(entries: &[BatchEntry]) -> Vec<u8> {
    IMultiSend::multiSendCall { transactions: envelope::encode_batch(entries).into() }.abi_encode()
}

fn code(r: Result<Inspection, crate::policy::Rejection>) -> &'static str {
    r.unwrap_err().code
}

// ---- Safe creation ----

fn setup(owners: Vec<Address>, threshold: u64, to: Address, data: Vec<u8>, handler: Address, payment: u64) -> Vec<u8> {
    ISafe::setupCall {
        _owners: owners,
        _threshold: U256::from(threshold),
        to,
        data: data.into(),
        fallbackHandler: handler,
        paymentToken: Address::ZERO,
        payment: U256::from(payment),
        // Safe{Wallet}'s ecosystem tag.
        paymentReceiver: address!("5afe7A11E7000000000000000000000000000000"),
    }
    .abi_encode()
}

fn create(singleton: Address, initializer: Vec<u8>) -> Request {
    let data = ISafeProxyFactory::createProxyWithNonceCall {
        _singleton: singleton,
        initializer: initializer.into(),
        saltNonce: U256::from(7),
    }
    .abi_encode();
    tx(FACTORY_150, data)
}

fn wallet_setup() -> Vec<u8> {
    let to_l2 = ISafeToL2Setup::setupToL2Call { l2Singleton: SAFE_L2_150 }.abi_encode();
    setup(vec![OWNER, OWNER2], 2, TO_L2_SETUP_150, to_l2, HANDLER_150, 0)
}

#[test]
fn safe_wallet_creation_is_allowed() {
    // The shape of Safe{Wallet}'s v1.5.0 "Create account" (mainnet tx 0x8e1591e3…).
    let insp = safe().inspect(&create(SAFE_150, wallet_setup())).unwrap();
    assert!(insp.simulate);
    assert!(insp.summary[0].contains("2 owners"));
}

#[test]
fn creation_rules() {
    let s = safe();
    assert_eq!(code(s.inspect(&create(ATTACKER, wallet_setup()))), SAFE_SETUP);
    // A setup delegatecall into an arbitrary contract runs with the new Safe's storage.
    let evil = setup(vec![OWNER], 1, ATTACKER, vec![1, 2, 3, 4], HANDLER_150, 0);
    assert_eq!(code(s.inspect(&create(SAFE_150, evil))), SAFE_SETUP);
    let handler = setup(vec![OWNER], 1, Address::ZERO, vec![], ATTACKER, 0);
    assert_eq!(code(s.inspect(&create(SAFE_150, handler))), SAFE_FALLBACK_HANDLER);
    let paid = setup(vec![OWNER], 1, Address::ZERO, vec![], HANDLER_150, 1);
    assert_eq!(code(s.inspect(&create(SAFE_150, paid))), SAFE_SETUP);
    let threshold = setup(vec![OWNER], 2, Address::ZERO, vec![], HANDLER_150, 0);
    assert_eq!(code(s.inspect(&create(SAFE_150, threshold))), SAFE_OWNERS);
    let dup = setup(vec![OWNER, OWNER], 1, Address::ZERO, vec![], HANDLER_150, 0);
    assert_eq!(code(s.inspect(&create(SAFE_150, dup))), SAFE_OWNERS);
}

// ---- execTransaction: the envelope ----

#[test]
fn transfers_and_approvals_are_decoded() {
    let insp = safe().inspect(&exec(USDC, 0, transfer(BOB, 5), 0)).unwrap();
    assert!(insp.summary.iter().any(|l| l.contains("transfer 5")));
    assert!(safe().inspect(&exec(BOB, 1_000, vec![], 0)).is_ok());
    let approve = IERC20::approveCall { spender: DAPP, amount: U256::MAX }.abi_encode();
    assert!(safe().inspect(&exec(USDC, 0, approve, 0)).is_ok());
}

#[test]
fn any_dapp_call_is_allowed_but_opaque() {
    let insp = safe().inspect(&exec(DAPP, 0, vec![0xde, 0xad, 0xbe, 0xef], 0)).unwrap();
    assert!(insp.summary.iter().any(|l| l.contains("doesn't decode")));
}

#[test]
fn gas_refunds_are_refused() {
    let mut call = ISafe::execTransactionCall::abi_decode(&exec_data(BOB, 1, vec![], 0)).unwrap();
    call.gasPrice = U256::from(1);
    call.refundReceiver = ATTACKER;
    assert_eq!(code(safe().inspect(&tx(SAFE, call.abi_encode()))), SAFE_REFUND);
}

#[test]
fn delegatecalls_only_into_safe_libraries() {
    let s = safe();
    assert_eq!(code(s.inspect(&exec(ATTACKER, 0, vec![1, 2, 3, 4], 1))), SAFE_DELEGATECALL);
    let batch = multi_send(&[entry(0, USDC, 0, transfer(BOB, 5)), entry(0, BOB, 1, vec![])]);
    let insp = s.inspect(&exec(MULTI_SEND_CALL_ONLY_141, 0, batch, 1)).unwrap();
    assert!(insp.summary.iter().any(|l| l.contains("batch of 2")));
    // MultiSend (not CallOnly) may delegatecall, but only into Safe libraries.
    let evil = multi_send(&[entry(1, ATTACKER, 0, vec![1, 2, 3, 4])]);
    assert_eq!(code(s.inspect(&exec(MULTI_SEND_150, 0, evil, 1))), SAFE_DELEGATECALL);
    let sign = ISignMessageLib::signMessageCall { _data: vec![9; 32].into() }.abi_encode();
    let ok = multi_send(&[entry(1, SIGN_MESSAGE_LIB_141, 0, sign.clone())]);
    assert!(s.inspect(&exec(MULTI_SEND_150, 0, ok, 1)).is_ok());
    // CallOnly batches never delegatecall.
    let in_call_only = multi_send(&[entry(1, SIGN_MESSAGE_LIB_141, 0, sign)]);
    assert_eq!(code(s.inspect(&exec(MULTI_SEND_CALL_ONLY_141, 0, in_call_only, 1))), SAFE_DELEGATECALL);
    // No nested batches.
    let nested = multi_send(&[entry(1, MULTI_SEND_150, 0, multi_send(&[entry(0, BOB, 1, vec![])]))]);
    assert_eq!(code(s.inspect(&exec(MULTI_SEND_150, 0, nested, 1))), SAFE_DELEGATECALL);
}

#[test]
fn bad_batches_are_malformed() {
    assert!(envelope::decode_batch(&[0u8; 10]).is_err());
    assert!(envelope::decode_batch(&[]).is_err());
    let mut one = envelope::encode_batch(&[entry(0, BOB, 1, vec![1, 2])]);
    one.pop();
    assert_eq!(envelope::decode_batch(&one).unwrap_err().code, codes::MALFORMED);
}

#[test]
fn safe_administration_is_decoded() {
    let s = safe();
    let self_call = |data: Vec<u8>| exec(SAFE, 0, data, 0);
    let add = ISafe::addOwnerWithThresholdCall { owner: OWNER2, _threshold: U256::from(2) }.abi_encode();
    assert!(s.inspect(&self_call(add.clone())).is_ok());
    let zero = ISafe::changeThresholdCall { _threshold: U256::ZERO }.abi_encode();
    assert_eq!(code(s.inspect(&self_call(zero))), SAFE_OWNERS);
    let no_owner_changes = Safe { opts: Options { owner_changes: false, ..Options::default() } };
    assert_eq!(code(no_owner_changes.inspect(&self_call(add))), SAFE_OWNERS);

    let module = |m| ISafe::enableModuleCall { module: m }.abi_encode();
    assert!(s.inspect(&self_call(module(ALLOWANCE_MODULE))).is_ok());
    assert!(s.inspect(&self_call(module(MODULE_4337_V3))).is_ok());
    assert_eq!(code(s.inspect(&self_call(module(ATTACKER)))), SAFE_MODULE);
    let configured = Safe { opts: Options { modules: BTreeSet::from([DAPP]), ..Options::default() } };
    assert!(configured.inspect(&self_call(module(DAPP))).is_ok());

    let guard = |g| ISafe::setGuardCall { guard: g }.abi_encode();
    assert!(s.inspect(&self_call(guard(Address::ZERO))).is_ok());
    assert_eq!(code(s.inspect(&self_call(guard(ATTACKER)))), SAFE_GUARD);

    let handler = |h| ISafe::setFallbackHandlerCall { handler: h }.abi_encode();
    assert!(s.inspect(&self_call(handler(HANDLER_150))).is_ok());
    assert_eq!(code(s.inspect(&self_call(handler(ATTACKER)))), SAFE_FALLBACK_HANDLER);

    let master = ISafe::changeMasterCopyCall { _masterCopy: ATTACKER }.abi_encode();
    assert_eq!(code(s.inspect(&self_call(master))), SAFE_DELEGATECALL);
    let approve = ISafe::approveHashCall { hashToApprove: [1u8; 32].into() }.abi_encode();
    assert_eq!(code(s.inspect(&self_call(approve))), SAFE_OPAQUE_HASH);
    // `setup`, `execTransaction` and anything else on the Safe itself.
    assert_eq!(code(s.inspect(&self_call(exec_data(BOB, 1, vec![], 0)))), codes::SELECTOR);
    // Spending-limit administration is the AllowanceModule's own.
    let limit = IAllowanceModule::setAllowanceCall {
        delegate: BOB,
        token: USDC,
        allowanceAmount: alloy::primitives::Uint::from(100u64),
        resetTimeMin: 1440,
        resetBaseMin: 0,
    }
    .abi_encode();
    assert!(s.inspect(&exec(ALLOWANCE_MODULE, 0, limit, 0)).is_ok());
    // Safe infrastructure isn't a plain-call target.
    assert_eq!(code(s.inspect(&exec(SAFE_141, 0, vec![1, 2, 3, 4], 0))), SAFE_INFRASTRUCTURE);
}

#[test]
fn owners_never_send_approve_hash_or_value() {
    let approve = ISafe::approveHashCall { hashToApprove: [1u8; 32].into() }.abi_encode();
    assert_eq!(code(safe().inspect(&tx(SAFE, approve))), SAFE_OPAQUE_HASH);
    let with_value = session(
        "eth_sendTransaction",
        json!([{ "from": OWNER, "to": SAFE, "data": Bytes::from(exec_data(BOB, 1, vec![], 0)), "value": "0x1" }]),
    );
    assert_eq!(code(safe().inspect(&with_value)), codes::VALUE);
    assert_eq!(code(safe().inspect(&tx(DAPP, vec![1, 2, 3, 4]))), codes::CONTRACT);
}

#[test]
fn owner_batch_execution() {
    let batch = multi_send(&[
        entry(0, SAFE, 0, exec_data(BOB, 1, vec![], 0)),
        entry(0, SAFE, 0, exec_data(USDC, 0, transfer(BOB, 5), 0)),
    ]);
    assert!(safe().inspect(&tx(MULTI_SEND_CALL_ONLY_141, batch)).is_ok());
    let sneaky = multi_send(&[entry(0, USDC, 0, transfer(ATTACKER, 5))]);
    assert_eq!(code(safe().inspect(&tx(MULTI_SEND_CALL_ONLY_141, sneaky))), codes::SELECTOR);
}

#[test]
fn spending_limit_transfers_are_the_beneficiarys() {
    let t = |delegate, payment: u64| {
        IAllowanceModule::executeAllowanceTransferCall {
            safe: SAFE,
            token: USDC,
            to: BOB,
            amount: alloy::primitives::Uint::from(5u64),
            paymentToken: Address::ZERO,
            payment: alloy::primitives::Uint::from(payment),
            delegate,
            signature: Bytes::new(),
        }
        .abi_encode()
    };
    assert!(safe().inspect(&tx(ALLOWANCE_MODULE, t(OWNER, 0))).is_ok());
    assert_eq!(code(safe().inspect(&tx(ALLOWANCE_MODULE, t(ATTACKER, 0)))), codes::RECIPIENT);
    assert_eq!(code(safe().inspect(&tx(ALLOWANCE_MODULE, t(OWNER, 1)))), SAFE_REFUND);
}

// ---- evaluate ----

fn i(v: i64) -> I256 {
    I256::try_from(v).unwrap()
}

fn call(kind: &str, from: Address, to: Address) -> CalledContract {
    CalledContract { depth: 1, kind: kind.into(), from, to, selector: None, value: U256::ZERO }
}

fn sim(deltas: &[(Address, Asset, i64)], delegate_to: Address) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, i(*d));
    }
    SimulationResult {
        success: true,
        deltas: m,
        calls: vec![call("CALL", OWNER, SAFE), call("DELEGATECALL", SAFE, delegate_to)],
        ..Default::default()
    }
}

fn evaluate(req: &Request, s: &SimulationResult) -> crate::policy::Verdict {
    let p = safe();
    let insp = p.inspect(req).unwrap();
    p.evaluate(req, &insp, s)
}

#[test]
fn a_transfer_must_do_what_it_says() {
    let usdc = Asset::Erc20 { token: USDC };
    let req = exec(USDC, 0, transfer(BOB, 5), 0);
    assert!(evaluate(&req, &sim(&[(SAFE, usdc, -5), (BOB, usdc, 5)], SAFE_141)).is_ok());
    // More leaves the Safe, or someone else gets it.
    assert_eq!(evaluate(&req, &sim(&[(SAFE, usdc, -6), (BOB, usdc, 6)], SAFE_141)).unwrap_err().code, codes::UNEXPECTED_FLOW);
    assert_eq!(evaluate(&req, &sim(&[(SAFE, usdc, -5), (ATTACKER, usdc, 5)], SAFE_141)).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn only_a_real_safe_and_never_the_owners_funds() {
    let req = exec(BOB, 1, vec![], 0);
    let ok = sim(&[(SAFE, Asset::Native, -1), (BOB, Asset::Native, 1)], SAFE_141);
    assert!(evaluate(&req, &ok).is_ok());
    // `to` isn't a proxy of an official singleton.
    let fake = sim(&[(SAFE, Asset::Native, -1), (BOB, Asset::Native, 1)], ATTACKER);
    assert_eq!(evaluate(&req, &fake).unwrap_err().code, SAFE_DELEGATECALL);
    let mut no_proxy = ok.clone();
    no_proxy.calls.truncate(1);
    assert_eq!(evaluate(&req, &no_proxy).unwrap_err().code, SAFE_UNKNOWN_SINGLETON);
    // The owner's own wallet pays or approves.
    let drained = sim(&[(OWNER, Asset::Native, -1), (BOB, Asset::Native, 1)], SAFE_141);
    assert_eq!(evaluate(&req, &drained).unwrap_err().code, SAFE_OWNER_LOSES);
    let mut approves = ok.clone();
    approves.approvals.push(ApprovalChange {
        kind: ApprovalKind::Erc20,
        contract: USDC,
        token: None,
        owner: OWNER,
        spender: ATTACKER,
        amount: U256::MAX,
    });
    assert_eq!(evaluate(&req, &approves).unwrap_err().code, codes::APPROVAL);
    let reverted = SimulationResult { success: false, ..ok };
    assert_eq!(evaluate(&req, &reverted).unwrap_err().code, codes::SIMULATION_FAILED);
}

#[test]
fn opaque_calls_skip_the_flow_bounds() {
    let req = exec(DAPP, 0, vec![0xde, 0xad, 0xbe, 0xef], 0);
    let usdc = Asset::Erc20 { token: USDC };
    assert!(evaluate(&req, &sim(&[(SAFE, usdc, -5), (DAPP, usdc, 5)], SAFE_141)).is_ok());
}

#[test]
fn a_created_safe_runs_official_code() {
    let req = create(SAFE_150, wallet_setup());
    let new_safe = address!("9999999999999999999999999999999999999999");
    let mut s = SimulationResult {
        success: true,
        calls: vec![
            call("CALL", OWNER, FACTORY_150),
            call("CREATE2", FACTORY_150, new_safe),
            call("DELEGATECALL", new_safe, SAFE_150),
            call("DELEGATECALL", new_safe, TO_L2_SETUP_150),
        ],
        created: vec![new_safe],
        ..Default::default()
    };
    assert!(evaluate(&req, &s).is_ok());
    s.calls[2].to = ATTACKER;
    assert_eq!(evaluate(&req, &s).unwrap_err().code, SAFE_DELEGATECALL);
}

// ---- typed data ----

fn typed(primary: &str, types: Value, domain: Value, message: Value) -> Request {
    let td = json!({ "types": types, "primaryType": primary, "domain": domain, "message": message });
    session("eth_signTypedData_v4", json!([OWNER, td.to_string()]))
}

fn safe_domain_types() -> Value {
    json!([{ "name": "chainId", "type": "uint256" }, { "name": "verifyingContract", "type": "address" }])
}

fn safe_tx(to: Address, data: Vec<u8>, operation: u8, gas_price: u64) -> Request {
    let fields: Vec<Value> = [
        ("to", "address"),
        ("value", "uint256"),
        ("data", "bytes"),
        ("operation", "uint8"),
        ("safeTxGas", "uint256"),
        ("baseGas", "uint256"),
        ("gasPrice", "uint256"),
        ("gasToken", "address"),
        ("refundReceiver", "address"),
        ("nonce", "uint256"),
    ]
    .iter()
    .map(|(n, t)| json!({ "name": n, "type": t }))
    .collect();
    typed(
        "SafeTx",
        json!({ "EIP712Domain": safe_domain_types(), "SafeTx": fields }),
        json!({ "chainId": 1, "verifyingContract": SAFE }),
        json!({
            "to": to, "value": "0", "data": Bytes::from(data), "operation": operation,
            "safeTxGas": "0", "baseGas": "0", "gasPrice": gas_price.to_string(),
            "gasToken": Address::ZERO, "refundReceiver": Address::ZERO, "nonce": "12"
        }),
    )
}

#[test]
fn off_chain_confirmations_follow_the_envelope() {
    let s = safe();
    let insp = s.inspect(&safe_tx(USDC, transfer(BOB, 5), 0, 0)).unwrap();
    assert!(!insp.simulate);
    assert!(insp.summary[0].contains("#12"));
    assert_eq!(code(s.inspect(&safe_tx(USDC, transfer(BOB, 5), 0, 1))), SAFE_REFUND);
    assert_eq!(code(s.inspect(&safe_tx(ATTACKER, vec![1, 2, 3, 4], 1, 0))), SAFE_DELEGATECALL);
    let module = ISafe::enableModuleCall { module: ATTACKER }.abi_encode();
    assert_eq!(code(s.inspect(&safe_tx(SAFE, module, 0, 0))), SAFE_MODULE);
}

#[test]
fn safe_tx_domain_and_types_are_exact() {
    let base = safe_tx(USDC, transfer(BOB, 5), 0, 0);
    let crate::request::Action::TypedData(td) = &base.action else { panic!() };
    let mutate = |f: &dyn Fn(&mut Value)| {
        let mut raw = td.raw.clone();
        f(&mut raw);
        session("eth_signTypedData_v4", json!([OWNER, raw.to_string()]))
    };
    // Another chain.
    let other_chain = mutate(&|r| r["domain"]["chainId"] = json!(10));
    assert_eq!(code(safe().inspect(&other_chain)), codes::TYPED_DATA);
    // No chainId: a pre-v1.3.0 Safe signature, replayable across chains.
    let no_chain = mutate(&|r| {
        r["domain"].as_object_mut().unwrap().remove("chainId");
        r["types"]["EIP712Domain"] = json!([{ "name": "verifyingContract", "type": "address" }]);
    });
    assert_eq!(code(safe().inspect(&no_chain)), codes::TYPED_DATA);
    // A SafeTx with a field renamed or an extra type.
    // (Safe v1.0.0's `dataGas` instead of `baseGas`.)
    let renamed = mutate(&|r| {
        r["types"]["SafeTx"][5]["name"] = json!("dataGas");
        let m = r["message"].as_object_mut().unwrap();
        let v = m.remove("baseGas").unwrap();
        m.insert("dataGas".into(), v);
    });
    assert_eq!(code(safe().inspect(&renamed)), codes::TYPED_DATA);
    let extra = mutate(&|r| r["types"]["Extra"] = json!([{ "name": "x", "type": "uint256" }]));
    assert_eq!(code(safe().inspect(&extra)), codes::TYPED_DATA);
}

fn safe_message() -> Request {
    typed(
        "SafeMessage",
        json!({ "EIP712Domain": safe_domain_types(), "SafeMessage": [{ "name": "message", "type": "bytes" }] }),
        json!({ "chainId": 1, "verifyingContract": SAFE }),
        json!({ "message": Bytes::from(vec![7u8; 32]) }),
    )
}

#[test]
fn safe_messages_follow_the_switch() {
    assert!(safe().inspect(&safe_message()).is_ok());
    let off = Safe { opts: Options { sign_messages: false, ..Options::default() } };
    assert_eq!(code(off.inspect(&safe_message())), SAFE_MESSAGES);
    let sign = ISignMessageLib::signMessageCall { _data: vec![9; 32].into() }.abi_encode();
    assert_eq!(code(off.inspect(&exec(SIGN_MESSAGE_LIB_141, 0, sign, 1))), SAFE_MESSAGES);
}

fn safe_op(module: Address, inner_to: Address, inner: Vec<u8>, operation: u8, paymaster: Vec<u8>) -> Request {
    let fields: Vec<Value> = [
        ("safe", "address"),
        ("nonce", "uint256"),
        ("initCode", "bytes"),
        ("callData", "bytes"),
        ("verificationGasLimit", "uint128"),
        ("callGasLimit", "uint128"),
        ("preVerificationGas", "uint256"),
        ("maxPriorityFeePerGas", "uint128"),
        ("maxFeePerGas", "uint128"),
        ("paymasterAndData", "bytes"),
        ("validAfter", "uint48"),
        ("validUntil", "uint48"),
        ("entryPoint", "address"),
    ]
    .iter()
    .map(|(n, t)| json!({ "name": n, "type": t }))
    .collect();
    let call_data = ISafe4337Module::executeUserOpCall { to: inner_to, value: U256::ZERO, data: inner.into(), operation }.abi_encode();
    typed(
        "SafeOp",
        json!({ "EIP712Domain": safe_domain_types(), "SafeOp": fields }),
        json!({ "chainId": 1, "verifyingContract": module }),
        json!({
            "safe": SAFE, "nonce": "0", "initCode": "0x", "callData": Bytes::from(call_data),
            "verificationGasLimit": "100000", "callGasLimit": "100000", "preVerificationGas": "50000",
            "maxPriorityFeePerGas": "1", "maxFeePerGas": "10", "paymasterAndData": Bytes::from(paymaster),
            "validAfter": "0", "validUntil": (NOW + 600).to_string(), "entryPoint": ENTRY_POINT_V07
        }),
    )
}

#[test]
fn safe_4337_operations() {
    let s = safe();
    assert!(s.inspect(&safe_op(MODULE_4337_V3, USDC, transfer(BOB, 5), 0, vec![])).is_ok());
    assert_eq!(code(s.inspect(&safe_op(ATTACKER, USDC, transfer(BOB, 5), 0, vec![]))), codes::TYPED_DATA);
    assert_eq!(code(s.inspect(&safe_op(MODULE_4337_V3, ATTACKER, vec![1, 2, 3, 4], 1, vec![]))), SAFE_DELEGATECALL);
    let pm = ATTACKER.to_vec();
    assert_eq!(code(s.inspect(&safe_op(MODULE_4337_V3, USDC, transfer(BOB, 5), 0, pm.clone()))), SAFE_PAYMASTER);
    let configured = Safe { opts: Options { paymasters: BTreeSet::from([ATTACKER]), ..Options::default() } };
    assert!(configured.inspect(&safe_op(MODULE_4337_V3, USDC, transfer(BOB, 5), 0, pm)).is_ok());
}

fn delegate(totp: u64) -> Request {
    typed(
        "Delegate",
        json!({
            "EIP712Domain": [{ "name": "name", "type": "string" }, { "name": "version", "type": "string" }, { "name": "chainId", "type": "uint256" }],
            "Delegate": [{ "name": "delegateAddress", "type": "address" }, { "name": "totp", "type": "uint256" }]
        }),
        json!({ "name": "Safe Transaction Service", "version": "1.0", "chainId": 1 }),
        json!({ "delegateAddress": BOB, "totp": totp }),
    )
}

#[test]
fn proposer_registration() {
    assert!(safe().inspect(&delegate(NOW / 3600)).is_ok());
    assert_eq!(code(safe().inspect(&delegate(NOW / 3600 - 5))), codes::DEADLINE);
}

#[test]
fn other_typed_data_is_refused() {
    let permit = typed(
        "Permit",
        json!({ "Permit": [{ "name": "owner", "type": "address" }] }),
        json!({ "chainId": 1, "verifyingContract": USDC }),
        json!({ "owner": OWNER }),
    );
    assert_eq!(code(safe().inspect(&permit)), codes::TYPED_DATA);
}

// ---- sign-in ----

fn siwe(domain: &str, uri: &str, chain: u64) -> String {
    format!(
        "{domain} wants you to sign in with your Ethereum account:\n{OWNER}\n\nBy signing, you are agreeing to store this data in the Safe infrastructure. This does not initiate a transaction or cost any fees.\n\nURI: {uri}\nVersion: 1\nChain ID: {chain}\nNonce: abc123\nIssued At: 2027-01-15T08:00:00.000Z"
    )
}

#[test]
fn sign_in_is_for_safe_wallet() {
    let s = safe();
    let req = session("personal_sign", json!(["0x00", OWNER]));
    assert!(s.personal_sign(&req, siwe("app.safe.global", "https://app.safe.global", 1).as_bytes()).is_ok());
    assert!(s.personal_sign(&req, siwe("evil.example", "https://app.safe.global", 1).as_bytes()).is_err());
    assert!(s.personal_sign(&req, siwe("app.safe.global", "https://evil.example", 1).as_bytes()).is_err());
    assert!(s.personal_sign(&req, siwe("app.safe.global", "https://app.safe.global", 999).as_bytes()).is_err());
    // A raw hash (an eth_sign-style Safe confirmation) is opaque.
    assert!(s.personal_sign(&req, &[0xab; 32]).is_err());
}

#[test]
fn chains() {
    let req = {
        let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:324","request":{"method":"eth_sendTransaction","params":[{"from": OWNER, "to": SAFE, "data": "0x"}]}}});
        match request::parse(&json.to_string(), NOW).unwrap() {
            WcMessage::SessionRequest(r) => r,
            _ => unreachable!(),
        }
    };
    assert_eq!(code(safe().inspect(&req)), codes::CHAIN);
}

#[test]
fn queue_service_proposer_registration() {
    // The Queue Service domain carries a non-standard `safe` field.
    let req = |action: &str| {
        typed(
            "Delegate",
            json!({
                "EIP712Domain": [{ "name": "name", "type": "string" }, { "name": "version", "type": "string" }, { "name": "chainId", "type": "uint256" }, { "name": "safe", "type": "address" }],
                "Delegate": [{ "name": "delegateAddress", "type": "address" }, { "name": "totp", "type": "uint256" }, { "name": "action", "type": "string" }]
            }),
            json!({ "name": "Safe Queue Service", "version": "1.0", "chainId": 1, "safe": SAFE }),
            json!({ "delegateAddress": BOB, "totp": NOW / 3600, "action": action }),
        )
    };
    assert!(safe().inspect(&req("add")).is_ok());
    assert_eq!(code(safe().inspect(&req("steal"))), codes::TYPED_DATA);
}
