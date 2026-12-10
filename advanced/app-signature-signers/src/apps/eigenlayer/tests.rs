//! Static (no RPC) tests of the EigenLayer policy. Fork tests against real transactions are in
//! `tests/fork_eigenlayer.rs`.

use {
    super::*,
    crate::{
        abi::IERC20,
        request::{self, WcMessage},
        simulate::CalledContract,
    },
    alloy::primitives::{Bytes, FixedBytes, I256, address},
    serde_json::{Value, json},
    std::collections::BTreeMap,
};

const USER: Address = address!("1111111111111111111111111111111111111111");
const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const OPERATOR: Address = address!("7777777777777777777777777777777777777777");
const STETH: Address = address!("ae7ab96520DE3A18E5e111B5EaAb095312D7fE84");
const STETH_STRATEGY: Address = address!("93c4b944D05dfe6df7645A86cd2206016c51564D");
const RETH: Address = address!("ae78736Cd615f374D3085123A210448E74Fc6393");
const NOW: u64 = 1_800_000_000;

fn eigenlayer() -> EigenLayer {
    EigenLayer { operators: BTreeSet::new(), claimers: BTreeSet::new(), proof_submitters: BTreeSet::new() }
}

fn request_on(chain: u64, method: &str, params: Value) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":format!("eip155:{chain}"),"request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), NOW).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx(to: Address, data: Vec<u8>, value: u64) -> Request {
    request_on(1, "eth_sendTransaction", json!([{ "from": USER, "to": to, "data": Bytes::from(data), "value": format!("0x{value:x}") }]))
}

fn code(r: Result<Inspection, Rejection>) -> &'static str {
    r.unwrap_err().code
}

fn deposit(strategy: Address, token: Address) -> Vec<u8> {
    IStrategyManager::depositIntoStrategyCall { strategy, token, amount: U256::from(10u64.pow(18)) }.abi_encode()
}

fn withdrawal(staker: Address, withdrawer: Address) -> Withdrawal {
    Withdrawal {
        staker,
        delegatedTo: OPERATOR,
        withdrawer,
        nonce: U256::ZERO,
        startBlock: 1,
        strategies: vec![STETH_STRATEGY],
        scaledShares: vec![U256::from(1)],
    }
}

fn claim(recipient: Address) -> Vec<u8> {
    IRewardsCoordinator::processClaimCall {
        claim: RewardsMerkleClaim {
            rootIndex: 0,
            earnerIndex: 0,
            earnerTreeProof: Bytes::new(),
            earnerLeaf: EarnerTreeMerkleLeaf { earner: USER, earnerTokenRoot: FixedBytes::ZERO },
            tokenIndices: vec![],
            tokenTreeProofs: vec![],
            tokenLeaves: vec![],
        },
        recipient,
    }
    .abi_encode()
}

#[test]
fn the_pod_address_is_the_one_the_pod_manager_computes() {
    // `EigenPodManager.getPod(0x1111…1111)` on mainnet.
    assert_eq!(eigen_pod(USER), address!("95650bb41ccdD146E84EFB759eEFB1e9D0667F6E"));
}

#[test]
fn a_deposit_into_a_listed_strategy_is_capped() {
    let insp = eigenlayer().inspect(&tx(STRATEGY_MANAGER, deposit(STETH_STRATEGY, STETH), 0)).unwrap();
    assert!(insp.simulate);
    assert!(insp.expect.counterparties.contains(&STETH_STRATEGY));
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: STETH }), Some(&U256::from(10u64.pow(18))));
}

#[test]
fn a_listed_strategy_takes_only_its_token() {
    assert_eq!(code(eigenlayer().inspect(&tx(STRATEGY_MANAGER, deposit(STETH_STRATEGY, RETH), 0))), "eigenlayer_wrong_token");
    // The EIGEN strategy takes EIGEN and bEIGEN.
    assert!(eigenlayer().inspect(&tx(STRATEGY_MANAGER, deposit(EIGEN_STRATEGY, EIGEN), 0)).is_ok());
    assert!(eigenlayer().inspect(&tx(STRATEGY_MANAGER, deposit(EIGEN_STRATEGY, BEIGEN), 0)).is_ok());
    assert_eq!(code(eigenlayer().inspect(&tx(STRATEGY_MANAGER, deposit(BEACON_CHAIN_ETH_STRATEGY, STETH), 0))), codes::UNSUPPORTED);
}

fn sim_with(calls: Vec<CalledContract>, deltas: &[(Address, Asset, i64)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, I256::try_from(*d).unwrap());
    }
    SimulationResult { success: true, deltas: m, calls, ..Default::default() }
}

fn sm_deposit_frame(strategy: Address) -> CalledContract {
    CalledContract {
        depth: 1,
        kind: "CALL".into(),
        from: STRATEGY_MANAGER,
        to: strategy,
        selector: Some(IStrategy::depositCall::SELECTOR),
        value: U256::ZERO,
    }
}

#[test]
fn an_unlisted_strategy_needs_the_strategy_manager_to_accept_it() {
    let token = address!("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let strategy = address!("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let req = tx(STRATEGY_MANAGER, deposit(strategy, token), 0);
    let p = eigenlayer();
    let insp = p.inspect(&req).unwrap();
    let t = Asset::Erc20 { token };
    let accepted = sim_with(vec![sm_deposit_frame(strategy)], &[(USER, t, -1000), (strategy, t, 1000)]);
    assert!(p.evaluate(&req, &insp, &accepted).is_ok());
    let not_called = sim_with(vec![], &[(USER, t, -1000), (strategy, t, 1000)]);
    assert_eq!(p.evaluate(&req, &insp, &not_called).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn a_deposit_that_pays_someone_else_fails_the_flow_check() {
    let req = tx(STRATEGY_MANAGER, deposit(STETH_STRATEGY, STETH), 0);
    let p = eigenlayer();
    let insp = p.inspect(&req).unwrap();
    let t = Asset::Erc20 { token: STETH };
    let sim = sim_with(vec![sm_deposit_frame(STETH_STRATEGY)], &[(USER, t, -1000), (ATTACKER, t, 1000)]);
    assert_eq!(p.evaluate(&req, &insp, &sim).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn a_signature_deposit_credits_only_you() {
    let call = |staker| {
        IStrategyManager::depositIntoStrategyWithSignatureCall {
            strategy: STETH_STRATEGY,
            token: STETH,
            amount: U256::from(1),
            staker,
            expiry: U256::from(NOW + 60),
            signature: Bytes::new(),
        }
        .abi_encode()
    };
    assert!(eigenlayer().inspect(&tx(STRATEGY_MANAGER, call(USER), 0)).is_ok());
    assert_eq!(code(eigenlayer().inspect(&tx(STRATEGY_MANAGER, call(ATTACKER), 0))), codes::RECIPIENT);
}

#[test]
fn approvals_only_to_the_strategy_manager() {
    let approve = |spender| IERC20::approveCall { spender, amount: U256::MAX }.abi_encode();
    assert!(eigenlayer().inspect(&tx(STETH, approve(STRATEGY_MANAGER), 0)).is_ok());
    assert_eq!(code(eigenlayer().inspect(&tx(STETH, approve(ATTACKER), 0))), codes::APPROVAL);
    // bEIGEN may also approve EIGEN, to wrap.
    assert!(eigenlayer().inspect(&tx(BEIGEN, approve(EIGEN), 0)).is_ok());
    assert_eq!(code(eigenlayer().inspect(&tx(STETH, approve(EIGEN), 0))), codes::APPROVAL);
    // Revocations always pass.
    assert!(eigenlayer().inspect(&tx(STETH, approve(Address::ZERO), 0)).is_ok());
}

#[test]
fn delegation_honours_the_operator_allowlist() {
    let call = IDelegationManager::delegateToCall {
        operator: OPERATOR,
        approverSignatureAndExpiry: SignatureWithExpiry { signature: Bytes::new(), expiry: U256::ZERO },
        approverSalt: FixedBytes::ZERO,
    }
    .abi_encode();
    assert!(eigenlayer().inspect(&tx(DELEGATION_MANAGER, call.clone(), 0)).is_ok());
    let strict = EigenLayer { operators: [ATTACKER].into(), ..eigenlayer() };
    assert_eq!(code(strict.inspect(&tx(DELEGATION_MANAGER, call.clone(), 0))), "eigenlayer_operator_not_allowed");
    assert_eq!(code(eigenlayer().inspect(&tx(DELEGATION_MANAGER, call, 1))), codes::VALUE);
}

#[test]
fn undelegate_only_yourself() {
    let call = |staker| IDelegationManager::undelegateCall { staker }.abi_encode();
    assert!(eigenlayer().inspect(&tx(DELEGATION_MANAGER, call(USER), 0)).is_ok());
    assert_eq!(code(eigenlayer().inspect(&tx(DELEGATION_MANAGER, call(ATTACKER), 0))), codes::RECIPIENT);
}

#[test]
fn queued_withdrawals_never_name_another_withdrawer() {
    let call = |w| {
        IDelegationManager::queueWithdrawalsCall {
            params: vec![QueuedWithdrawalParams { strategies: vec![STETH_STRATEGY], depositShares: vec![U256::from(1)], deprecatedWithdrawer: w }],
        }
        .abi_encode()
    };
    assert!(eigenlayer().inspect(&tx(DELEGATION_MANAGER, call(USER), 0)).is_ok());
    assert!(eigenlayer().inspect(&tx(DELEGATION_MANAGER, call(Address::ZERO), 0)).is_ok());
    assert_eq!(code(eigenlayer().inspect(&tx(DELEGATION_MANAGER, call(ATTACKER), 0))), codes::RECIPIENT);
}

#[test]
fn completed_withdrawals_are_yours_with_matching_tokens() {
    let call = |w: Withdrawal, token| IDelegationManager::completeQueuedWithdrawalCall { withdrawal: w, tokens: vec![token], receiveAsTokens: true }.abi_encode();
    assert!(eigenlayer().inspect(&tx(DELEGATION_MANAGER, call(withdrawal(USER, USER), STETH), 0)).is_ok());
    assert_eq!(code(eigenlayer().inspect(&tx(DELEGATION_MANAGER, call(withdrawal(ATTACKER, ATTACKER), STETH), 0))), codes::RECIPIENT);
    assert_eq!(code(eigenlayer().inspect(&tx(DELEGATION_MANAGER, call(withdrawal(USER, USER), RETH), 0))), "eigenlayer_wrong_token");
    let many = IDelegationManager::completeQueuedWithdrawalsCall {
        withdrawals: vec![withdrawal(USER, USER)],
        tokens: vec![vec![STETH]],
        receiveAsTokens: vec![true, false],
    }
    .abi_encode();
    assert_eq!(code(eigenlayer().inspect(&tx(DELEGATION_MANAGER, many, 0))), codes::MALFORMED);
}

#[test]
fn pods_only_your_own() {
    let create = IEigenPodManager::createPodCall {}.abi_encode();
    assert!(eigenlayer().inspect(&tx(EIGEN_POD_MANAGER, create, 0)).is_ok());
    let stake = IEigenPodManager::stakeCall { pubkey: Bytes::new(), signature: Bytes::new(), depositDataRoot: FixedBytes::ZERO }.abi_encode();
    assert_eq!(code(eigenlayer().inspect(&tx(EIGEN_POD_MANAGER, stake, 32))), codes::VALUE);
    let stake = IEigenPodManager::stakeCall { pubkey: Bytes::new(), signature: Bytes::new(), depositDataRoot: FixedBytes::ZERO }.abi_encode();
    assert_eq!(code(eigenlayer().inspect(&tx(EIGEN_POD_MANAGER, stake, 0))), codes::SELECTOR);

    let checkpoint = IEigenPod::startCheckpointCall { revertIfNoBalance: true }.abi_encode();
    assert!(eigenlayer().inspect(&tx(eigen_pod(USER), checkpoint.clone(), 0)).is_ok());
    assert_eq!(code(eigenlayer().inspect(&tx(eigen_pod(ATTACKER), checkpoint, 0))), codes::CONTRACT);

    let recover = |r| IEigenPod::recoverTokensCall { tokenList: vec![STETH], amountsToWithdraw: vec![U256::from(1)], recipient: r }.abi_encode();
    assert!(eigenlayer().inspect(&tx(eigen_pod(USER), recover(USER), 0)).is_ok());
    assert_eq!(code(eigenlayer().inspect(&tx(eigen_pod(USER), recover(ATTACKER), 0))), codes::RECIPIENT);

    let submitter = |s| IEigenPod::setProofSubmitterCall { newProofSubmitter: s }.abi_encode();
    assert!(eigenlayer().inspect(&tx(eigen_pod(USER), submitter(Address::ZERO), 0)).is_ok());
    assert_eq!(code(eigenlayer().inspect(&tx(eigen_pod(USER), submitter(ATTACKER), 0))), codes::RECIPIENT);
    let configured = EigenLayer { proof_submitters: [ATTACKER].into(), ..eigenlayer() };
    assert!(configured.inspect(&tx(eigen_pod(USER), submitter(ATTACKER), 0)).is_ok());
}

#[test]
fn pod_request_fees_are_capped() {
    let exit = IEigenPod::requestWithdrawalCall { requests: vec![WithdrawalRequest { pubkey: Bytes::from(vec![0u8; 48]), amountGwei: 0 }] }.abi_encode();
    let insp = eigenlayer().inspect(&tx(eigen_pod(USER), exit.clone(), 1_000)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&U256::from(1_000)));
    assert!(insp.expect.counterparties.contains(&WITHDRAWAL_REQUEST_PREDEPLOY));
    let req = request_on(1, "eth_sendTransaction", json!([{ "from": USER, "to": eigen_pod(USER), "data": Bytes::from(exit), "value": "0xde0b6b3a7640000" }]));
    assert_eq!(code(eigenlayer().inspect(&req)), codes::VALUE);
}

#[test]
fn rewards_go_to_you() {
    let p = eigenlayer();
    let req = tx(REWARDS_COORDINATOR, claim(USER), 0);
    let insp = p.inspect(&req).unwrap();
    assert_eq!(code(eigenlayer().inspect(&tx(REWARDS_COORDINATOR, claim(ATTACKER), 0))), codes::RECIPIENT);
    let token = Asset::Erc20 { token: EIGEN };
    let paid = sim_with(vec![], &[(REWARDS_COORDINATOR, token, -5), (USER, token, 5)]);
    assert!(p.evaluate(&req, &insp, &paid).is_ok());
    assert_eq!(p.evaluate(&req, &insp, &sim_with(vec![], &[])).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn the_rewards_claimer_is_you_or_configured() {
    let call = |c| IRewardsCoordinator::setClaimerForCall { claimer: c }.abi_encode();
    assert!(eigenlayer().inspect(&tx(REWARDS_COORDINATOR, call(USER), 0)).is_ok());
    assert!(eigenlayer().inspect(&tx(REWARDS_COORDINATOR, call(Address::ZERO), 0)).is_ok());
    assert_eq!(code(eigenlayer().inspect(&tx(REWARDS_COORDINATOR, call(ATTACKER), 0))), codes::RECIPIENT);
    let configured = EigenLayer { claimers: [ATTACKER].into(), ..eigenlayer() };
    assert!(configured.inspect(&tx(REWARDS_COORDINATOR, call(ATTACKER), 0)).is_ok());
}

#[test]
fn eigen_wraps_are_capped() {
    let insp = eigenlayer().inspect(&tx(EIGEN, IEigen::wrapCall { amount: U256::from(7) }.abi_encode(), 0)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: BEIGEN }), Some(&U256::from(7)));
    let insp = eigenlayer().inspect(&tx(EIGEN, IEigen::unwrapCall { amount: U256::from(7) }.abi_encode(), 0)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: EIGEN }), Some(&U256::from(7)));
}

#[test]
fn other_contracts_selectors_and_chains_are_refused() {
    assert_eq!(code(eigenlayer().inspect(&tx(ATTACKER, vec![1, 2, 3, 4], 0))), codes::CONTRACT);
    assert_eq!(code(eigenlayer().inspect(&tx(DELEGATION_MANAGER, vec![1, 2, 3, 4], 0))), codes::SELECTOR);
    let req = request_on(8453, "eth_sendTransaction", json!([{ "from": USER, "to": STRATEGY_MANAGER, "data": Bytes::from(deposit(STETH_STRATEGY, STETH)) }]));
    assert_eq!(code(eigenlayer().inspect(&req)), codes::CHAIN);
}

#[test]
fn a_batch_of_approve_and_deposit() {
    let approve = IERC20::approveCall { spender: STRATEGY_MANAGER, amount: U256::from(10u64.pow(18)) }.abi_encode();
    let req = request_on(
        1,
        "wallet_sendCalls",
        json!([{ "version": "2.0.0", "chainId": "0x1", "from": USER, "atomicRequired": true, "calls": [
            { "to": STETH, "data": Bytes::from(approve) },
            { "to": STRATEGY_MANAGER, "data": Bytes::from(deposit(STETH_STRATEGY, STETH)) },
        ]}]),
    );
    assert!(eigenlayer().inspect(&req).is_ok());
}

fn deposit_signature(staker: Address, strategy: Address, token: Address, expiry: u64, verifying: Address) -> Request {
    let typed = json!({
        "types": {
            "EIP712Domain": [
                {"name":"name","type":"string"},{"name":"version","type":"string"},
                {"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}
            ],
            "Deposit": [
                {"name":"staker","type":"address"},{"name":"strategy","type":"address"},
                {"name":"token","type":"address"},{"name":"amount","type":"uint256"},
                {"name":"nonce","type":"uint256"},{"name":"expiry","type":"uint256"}
            ]
        },
        "primaryType": "Deposit",
        "domain": {"name":"EigenLayer","version":"v1","chainId":1,"verifyingContract":verifying},
        "message": {"staker":staker,"strategy":strategy,"token":token,"amount":"1000","nonce":"0","expiry":expiry.to_string()}
    });
    request_on(1, "eth_signTypedData_v4", json!([USER, typed.to_string()]))
}

#[test]
fn deposit_signatures() {
    let p = eigenlayer();
    assert!(p.inspect(&deposit_signature(USER, STETH_STRATEGY, STETH, NOW + 600, STRATEGY_MANAGER)).is_ok());
    assert_eq!(code(p.inspect(&deposit_signature(ATTACKER, STETH_STRATEGY, STETH, NOW + 600, STRATEGY_MANAGER))), codes::RECIPIENT);
    assert_eq!(code(p.inspect(&deposit_signature(USER, STETH_STRATEGY, STETH, NOW + 600, ATTACKER))), codes::TYPED_DATA);
    assert_eq!(code(p.inspect(&deposit_signature(USER, STETH_STRATEGY, STETH, NOW + 86_400, STRATEGY_MANAGER))), codes::DEADLINE);
    assert_eq!(code(p.inspect(&deposit_signature(USER, ATTACKER, STETH, NOW + 600, STRATEGY_MANAGER))), "eigenlayer_unknown_strategy");
    assert_eq!(code(p.inspect(&deposit_signature(USER, STETH_STRATEGY, RETH, NOW + 600, STRATEGY_MANAGER))), "eigenlayer_wrong_token");
}
