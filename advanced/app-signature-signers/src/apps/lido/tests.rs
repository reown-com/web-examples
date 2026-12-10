//! Static (no RPC) tests of the Lido policy. Fork tests against real transactions are in
//! `tests/fork_lido.rs`.

use {
    super::{
        ILido, IL2StakingReceiver, IReferralStaker, IWrapper, Lido, MAX_PERMIT_DEADLINE,
        withdrawals::{IWithdrawalQueue as Q, PermitInput},
    },
    crate::{
        abi::{IERC20, IWETH9},
        policy::{AppPolicy, Inspection, codes},
        request::{self, Request, WcMessage},
        simulate::{Asset, SimulationResult},
    },
    alloy::{
        primitives::{Address, B256, Bytes, I256, U256, address},
        sol_types::SolCall,
    },
    serde_json::{Value, json},
    std::collections::{BTreeMap, BTreeSet},
};

const USER: Address = address!("1111111111111111111111111111111111111111");
const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const PARTNER: Address = address!("7777777777777777777777777777777777777777");
const LIDO_REF: Address = address!("11d00000000000000000000000000000000011d0");
const STETH: Address = address!("ae7ab96520DE3A18E5e111B5EaAb095312D7fE84");
const WSTETH: Address = address!("7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0");
const QUEUE: Address = address!("889edC2eDab5f40e902b864aD4d7AdE8E412F9B1");
const STAKER: Address = address!("a88f0329C2c4ce51ba3fc619BBf44efE7120Dd0d");
const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
const OP_STETH: Address = address!("76A50b8c7349cCDDb7578c6627e79b5d99D24138");
const OP_WSTETH: Address = address!("1F32b1c2345538c0c6f582fCB022739c4A194Ebb");
const OP_WETH: Address = address!("4200000000000000000000000000000000000006");
const RECEIVER: Address = address!("328de900860816d29D1367F6903a24D8ed40C997");
const NOW: u64 = 1_800_000_000;
const ETH: u64 = 1_000_000_000_000_000_000;

fn lido() -> Lido {
    Lido {
        referrals: BTreeSet::from([PARTNER]),
        any_referral: false,
    }
}

fn request_on(chain: u64, method: &str, params: Value) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":format!("eip155:{chain}"),"request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), NOW).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx_on(chain: u64, to: Address, data: Vec<u8>, value: u64) -> Request {
    request_on(
        chain,
        "eth_sendTransaction",
        json!([{ "from": USER, "to": to, "data": Bytes::from(data), "value": format!("0x{value:x}") }]),
    )
}

fn tx(to: Address, data: Vec<u8>, value: u64) -> Request {
    tx_on(1, to, data, value)
}

fn code(r: Result<Inspection, crate::policy::Rejection>) -> &'static str {
    r.unwrap_err().code
}

fn submit(referral: Address, value: u64) -> Request {
    tx(STETH, ILido::submitCall { _referral: referral }.abi_encode(), value)
}

#[test]
fn staking_with_lidos_referral_expects_steth() {
    let insp = lido().inspect(&submit(LIDO_REF, ETH)).unwrap();
    assert!(insp.simulate);
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&U256::from(ETH)));
    assert!(insp.expect.counterparties.contains(&STETH));
    assert!(lido().inspect(&submit(Address::ZERO, ETH)).is_ok());
    assert!(lido().inspect(&submit(PARTNER, ETH)).is_ok());
}

#[test]
fn unknown_referrals_and_empty_stakes_are_refused() {
    assert_eq!(code(lido().inspect(&submit(ATTACKER, ETH))), "lido_unknown_referral");
    let open = Lido {
        referrals: BTreeSet::new(),
        any_referral: true,
    };
    assert!(open.inspect(&submit(ATTACKER, ETH)).is_ok());
    assert_eq!(code(lido().inspect(&submit(LIDO_REF, 0))), codes::VALUE);
}

#[test]
fn plain_eth_to_steth_and_other_steth_calls_are_refused() {
    assert_eq!(code(lido().inspect(&tx(STETH, vec![], ETH))), codes::SELECTOR);
    let transfer = IERC20::transferCall { to: ATTACKER, amount: U256::from(1) }.abi_encode();
    assert_eq!(code(lido().inspect(&tx(STETH, transfer, 0))), codes::SELECTOR);
}

#[test]
fn wrapping_eth_through_the_staker_or_wsteth() {
    let data = IReferralStaker::stakeETHCall { _referral: LIDO_REF }.abi_encode();
    let insp = lido().inspect(&tx(STAKER, data, ETH)).unwrap();
    assert!(insp.expect.counterparties.contains(&WSTETH));
    assert!(lido().inspect(&tx(WSTETH, vec![], ETH)).is_ok());
    let bad = IReferralStaker::stakeETHCall { _referral: ATTACKER }.abi_encode();
    assert_eq!(code(lido().inspect(&tx(STAKER, bad, ETH))), "lido_unknown_referral");
}

#[test]
fn wrap_and_unwrap_cap_what_you_pay() {
    let wrap = IWrapper::wrapCall { amount: U256::from(ETH) }.abi_encode();
    let insp = lido().inspect(&tx(WSTETH, wrap.clone(), 0)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: STETH }), Some(&U256::from(ETH + 2)));
    assert_eq!(code(lido().inspect(&tx(WSTETH, wrap, 1))), codes::VALUE);
    let unwrap = IWrapper::unwrapCall { amount: U256::from(ETH) }.abi_encode();
    let insp = lido().inspect(&tx(WSTETH, unwrap, 0)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: WSTETH }), Some(&U256::from(ETH)));
}

#[test]
fn approvals_only_to_wsteth_and_the_queue() {
    let approve = |spender| IERC20::approveCall { spender, amount: U256::MAX }.abi_encode();
    assert!(lido().inspect(&tx(STETH, approve(WSTETH), 0)).is_ok());
    assert!(lido().inspect(&tx(STETH, approve(QUEUE), 0)).is_ok());
    assert!(lido().inspect(&tx(WSTETH, approve(QUEUE), 0)).is_ok());
    assert_eq!(code(lido().inspect(&tx(STETH, approve(ATTACKER), 0))), codes::APPROVAL);
    // wstETH needs no approval for itself.
    assert_eq!(code(lido().inspect(&tx(WSTETH, approve(WSTETH), 0))), codes::APPROVAL);
    // Revocations always pass.
    let revoke = IERC20::approveCall { spender: ATTACKER, amount: U256::ZERO }.abi_encode();
    assert!(lido().inspect(&tx(STETH, revoke, 0)).is_ok());
}

#[test]
fn weth_is_only_unwrapped() {
    let withdraw = IWETH9::withdrawCall { wad: U256::from(ETH) }.abi_encode();
    assert!(lido().inspect(&tx(WETH, withdraw, 0)).is_ok());
    let deposit = IWETH9::depositCall {}.abi_encode();
    assert_eq!(code(lido().inspect(&tx(WETH, deposit, ETH))), codes::SELECTOR);
    assert_eq!(code(lido().inspect(&tx(ATTACKER, vec![], ETH))), codes::CONTRACT);
}

fn request_withdrawals(owner: Address) -> Vec<u8> {
    Q::requestWithdrawalsCall { _amounts: vec![U256::from(ETH), U256::from(ETH)], _owner: owner }.abi_encode()
}

fn permit(value: u64, deadline: u64) -> PermitInput {
    PermitInput { value: U256::from(value), deadline: U256::from(deadline), v: 27, r: B256::ZERO, s: B256::ZERO }
}

#[test]
fn withdrawal_requests_belong_to_you() {
    let insp = lido().inspect(&tx(QUEUE, request_withdrawals(USER), 0)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: STETH }), Some(&U256::from(2 * ETH + 2)));
    assert!(insp.expect.counterparties.contains(&QUEUE));
    assert!(lido().inspect(&tx(QUEUE, request_withdrawals(Address::ZERO), 0)).is_ok());
    assert_eq!(code(lido().inspect(&tx(QUEUE, request_withdrawals(ATTACKER), 0))), codes::RECIPIENT);
    let wst = Q::requestWithdrawalsWstETHCall { _amounts: vec![U256::from(ETH)], _owner: USER }.abi_encode();
    let insp = lido().inspect(&tx(QUEUE, wst, 0)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: WSTETH }), Some(&U256::from(ETH)));
    let empty = Q::requestWithdrawalsCall { _amounts: vec![], _owner: USER }.abi_encode();
    assert_eq!(code(lido().inspect(&tx(QUEUE, empty, 0))), codes::VALUE);
}

#[test]
fn withdrawal_permits_match_the_request_and_expire_soon() {
    let build = |value, deadline, owner| {
        Q::requestWithdrawalsWithPermitCall { _amounts: vec![U256::from(ETH)], _owner: owner, _permit: permit(value, deadline) }
            .abi_encode()
    };
    assert!(lido().inspect(&tx(QUEUE, build(ETH, NOW + 86_400, USER), 0)).is_ok());
    assert_eq!(code(lido().inspect(&tx(QUEUE, build(ETH + 1, NOW + 86_400, USER), 0))), codes::APPROVAL);
    assert_eq!(code(lido().inspect(&tx(QUEUE, build(ETH, NOW + MAX_PERMIT_DEADLINE + 1, USER), 0))), codes::DEADLINE);
    assert_eq!(code(lido().inspect(&tx(QUEUE, build(ETH, NOW + 60, ATTACKER), 0))), codes::RECIPIENT);
    let wst = Q::requestWithdrawalsWstETHWithPermitCall { _amounts: vec![U256::from(ETH)], _owner: USER, _permit: permit(ETH, NOW + 60) };
    assert!(lido().inspect(&tx(QUEUE, wst.abi_encode(), 0)).is_ok());
}

#[test]
fn claims_pay_you_and_burn_only_the_claimed_nfts() {
    let ids = vec![U256::from(7), U256::from(8)];
    let claim = Q::claimWithdrawalsCall { _requestIds: ids.clone(), _hints: vec![U256::from(1), U256::from(1)] }.abi_encode();
    let insp = lido().inspect(&tx(QUEUE, claim, 0)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc721 { token: QUEUE, id: U256::from(7) }), Some(&U256::from(1)));
    let to = |r| Q::claimWithdrawalsToCall { _requestIds: ids.clone(), _hints: vec![U256::from(1), U256::from(1)], _recipient: r }.abi_encode();
    assert!(lido().inspect(&tx(QUEUE, to(USER), 0)).is_ok());
    assert_eq!(code(lido().inspect(&tx(QUEUE, to(ATTACKER), 0))), codes::RECIPIENT);
    let one = Q::claimWithdrawalCall { _requestId: U256::from(7) }.abi_encode();
    assert!(lido().inspect(&tx(QUEUE, one, 0)).is_ok());
    let bad_hints = Q::claimWithdrawalsCall { _requestIds: ids, _hints: vec![] }.abi_encode();
    assert_eq!(code(lido().inspect(&tx(QUEUE, bad_hints, 0))), codes::MALFORMED);
    // Moving the NFTs isn't something the widget does.
    let transfer = crate::abi::IERC721::transferFromCall { from: USER, to: ATTACKER, tokenId: U256::from(7) }.abi_encode();
    assert_eq!(code(lido().inspect(&tx(QUEUE, transfer, 0))), codes::SELECTOR);
}

fn permit_td(token: Address, spender: Address, deadline: u64, chain: u64) -> Request {
    let td = json!({
        "types": {
            "EIP712Domain": [
                {"name":"name","type":"string"},{"name":"version","type":"string"},
                {"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}
            ],
            "Permit": [
                {"name":"owner","type":"address"},{"name":"spender","type":"address"},
                {"name":"value","type":"uint256"},{"name":"nonce","type":"uint256"},
                {"name":"deadline","type":"uint256"}
            ]
        },
        "primaryType": "Permit",
        "domain": {"name":"Liquid staked Ether 2.0","version":"2","chainId":chain,"verifyingContract":token},
        "message": {"owner":USER,"spender":spender,"value":ETH.to_string(),"nonce":"0","deadline":deadline.to_string()}
    });
    request_on(chain, "eth_signTypedData_v4", json!([USER, td.to_string()]))
}

#[test]
fn permits_only_for_the_withdrawal_queue() {
    assert!(lido().inspect(&permit_td(STETH, QUEUE, NOW + 86_400, 1)).is_ok());
    assert!(lido().inspect(&permit_td(WSTETH, QUEUE, NOW + 86_400, 1)).is_ok());
    assert_eq!(code(lido().inspect(&permit_td(STETH, ATTACKER, NOW + 86_400, 1))), codes::APPROVAL);
    assert_eq!(code(lido().inspect(&permit_td(ATTACKER, QUEUE, NOW + 86_400, 1))), codes::TYPED_DATA);
    assert_eq!(code(lido().inspect(&permit_td(STETH, QUEUE, NOW + MAX_PERMIT_DEADLINE + 1, 1))), codes::DEADLINE);
    // stake.lido.fi signs nothing on L2.
    assert_eq!(code(lido().inspect(&permit_td(OP_WSTETH, QUEUE, NOW + 60, 10))), codes::TYPED_DATA);
}

#[test]
fn l2_wrap_and_unwrap() {
    let unwrap = IWrapper::unwrapCall { amount: U256::from(ETH) }.abi_encode();
    let insp = lido().inspect(&tx_on(10, OP_STETH, unwrap, 0)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: OP_STETH }), Some(&U256::from(ETH + 2)));
    let wrap = IWrapper::wrapCall { amount: U256::from(ETH) }.abi_encode();
    assert!(lido().inspect(&tx_on(10, OP_STETH, wrap, 0)).is_ok());
    let approve = |s| IERC20::approveCall { spender: s, amount: U256::from(ETH) }.abi_encode();
    assert!(lido().inspect(&tx_on(10, OP_WSTETH, approve(OP_STETH), 0)).is_ok());
    assert_eq!(code(lido().inspect(&tx_on(10, OP_WSTETH, approve(ATTACKER), 0))), codes::APPROVAL);
    // Base has no rebasable stETH: the Optimism address means nothing there.
    let unwrap = IWrapper::unwrapCall { amount: U256::from(ETH) }.abi_encode();
    assert_eq!(code(lido().inspect(&tx_on(8453, OP_STETH, unwrap, 0))), codes::CONTRACT);
}

fn fast_stake(token: Address, amount: u64, min_out: u64, referral: Address) -> Vec<u8> {
    IL2StakingReceiver::fastStakeReferralCall {
        token,
        amount: U256::from(amount),
        minAmountOut: U256::from(min_out),
        referral,
    }
    .abi_encode()
}

#[test]
fn l2_fast_stake() {
    let insp = lido().inspect(&tx_on(10, RECEIVER, fast_stake(Address::ZERO, ETH, ETH / 2, LIDO_REF), ETH)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&U256::from(ETH)));
    assert!(lido().inspect(&tx_on(8453, RECEIVER, fast_stake(OP_WETH, ETH, 1, LIDO_REF), 0)).is_ok());
    let approve = IERC20::approveCall { spender: RECEIVER, amount: U256::from(ETH) }.abi_encode();
    assert!(lido().inspect(&tx_on(8453, OP_WETH, approve, 0)).is_ok());
    // ETH sent doesn't match the amount.
    assert_eq!(code(lido().inspect(&tx_on(10, RECEIVER, fast_stake(Address::ZERO, ETH, 1, LIDO_REF), 1))), codes::VALUE);
    // No minimum output.
    assert_eq!(code(lido().inspect(&tx_on(10, RECEIVER, fast_stake(Address::ZERO, ETH, 0, LIDO_REF), ETH))), "lido_no_min_out");
    // Some other token.
    assert_eq!(code(lido().inspect(&tx_on(10, RECEIVER, fast_stake(ATTACKER, ETH, 1, LIDO_REF), 0))), codes::UNSUPPORTED);
    assert_eq!(code(lido().inspect(&tx_on(10, RECEIVER, fast_stake(Address::ZERO, ETH, 1, ATTACKER), ETH))), "lido_unknown_referral");
    // Unichain has no fast stake.
    assert_eq!(code(lido().inspect(&tx_on(130, RECEIVER, fast_stake(Address::ZERO, ETH, 1, LIDO_REF), ETH))), codes::CONTRACT);
}

fn i(v: u64) -> I256 {
    I256::try_from(v).unwrap()
}

fn sim(deltas: &[(Address, Asset, I256)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, *d);
    }
    SimulationResult { success: true, deltas: m, ..Default::default() }
}

#[test]
fn a_stake_must_pay_you_steth() {
    let req = submit(LIDO_REF, ETH);
    let insp = lido().inspect(&req).unwrap();
    let steth = Asset::Erc20 { token: STETH };
    let ok = sim(&[(USER, Asset::Native, -i(ETH)), (STETH, Asset::Native, i(ETH)), (USER, steth, i(ETH - 1))]);
    assert!(lido().evaluate(&req, &insp, &ok).is_ok());
    let nothing = sim(&[(USER, Asset::Native, -i(ETH)), (STETH, Asset::Native, i(ETH))]);
    assert_eq!(lido().evaluate(&req, &insp, &nothing).unwrap_err().code, codes::UNEXPECTED_FLOW);
    let stolen = sim(&[(USER, Asset::Native, -i(ETH)), (ATTACKER, Asset::Native, i(ETH)), (USER, steth, i(1))]);
    assert_eq!(lido().evaluate(&req, &insp, &stolen).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn a_request_must_give_you_the_nft_and_a_claim_eth() {
    let req = tx(QUEUE, request_withdrawals(USER), 0);
    let insp = lido().inspect(&req).unwrap();
    let steth = Asset::Erc20 { token: STETH };
    let nft = Asset::Erc721 { token: QUEUE, id: U256::from(5) };
    let ok = sim(&[(USER, steth, -i(2 * ETH)), (QUEUE, steth, i(2 * ETH)), (USER, nft, i(1))]);
    assert!(lido().evaluate(&req, &insp, &ok).is_ok());
    let no_nft = sim(&[(USER, steth, -i(2 * ETH)), (QUEUE, steth, i(2 * ETH))]);
    assert_eq!(lido().evaluate(&req, &insp, &no_nft).unwrap_err().code, codes::UNEXPECTED_FLOW);

    let claim = Q::claimWithdrawalsCall { _requestIds: vec![U256::from(5)], _hints: vec![U256::from(1)] }.abi_encode();
    let req = tx(QUEUE, claim, 0);
    let insp = lido().inspect(&req).unwrap();
    let ok = sim(&[(USER, nft, -i(1)), (USER, Asset::Native, i(ETH))]);
    assert!(lido().evaluate(&req, &insp, &ok).is_ok());
    let other_nft = Asset::Erc721 { token: QUEUE, id: U256::from(6) };
    let burns_more = sim(&[(USER, nft, -i(1)), (USER, other_nft, -i(1)), (USER, Asset::Native, i(ETH))]);
    assert_eq!(lido().evaluate(&req, &insp, &burns_more).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn a_fast_stake_must_pay_at_least_the_minimum() {
    let req = tx_on(10, RECEIVER, fast_stake(Address::ZERO, ETH, 900, LIDO_REF), ETH);
    let insp = lido().inspect(&req).unwrap();
    let wst = Asset::Erc20 { token: OP_WSTETH };
    let pool = address!("ac143bF41BBA4a8014b4Ef5a5F46b39a36AE40A8");
    let ok = sim(&[(USER, Asset::Native, -i(ETH)), (OP_WETH, Asset::Native, i(ETH)), (USER, wst, i(900))]);
    assert!(lido().evaluate(&req, &insp, &ok).is_ok());
    let short = sim(&[(USER, Asset::Native, -i(ETH)), (pool, Asset::Native, i(ETH)), (USER, wst, i(899))]);
    assert_eq!(lido().evaluate(&req, &insp, &short).unwrap_err().code, codes::UNEXPECTED_FLOW);
}
