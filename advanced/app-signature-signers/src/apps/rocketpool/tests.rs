//! Static (no RPC) tests of the Rocket Pool policy. Fork tests against real transactions are in
//! `tests/fork_rocketpool.rs`.

use {
    super::{
        IRocketDepositPool, IRocketSwapRouter, IRocketTokenRETH, NO_MIN_OUT, NOT_RECEIVED,
        RocketPool, addresses::*,
    },
    crate::{
        abi::{IERC20, IERC721},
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
const MINIPOOL: Address = address!("6666666666666666666666666666666666666666");
const RPL: Address = address!("D33526068D116cE69F19A9ee46F0bd304F21A51f");
const NODE_STAKING: Address = address!("edFc7DCaE43fF954577a2875a9D805874490eE3E");
const NOW: u64 = 1_800_000_000;
const ETH: u64 = 1_000_000_000_000_000_000;

fn request_on(chain: u64, method: &str, params: Value) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":format!("eip155:{chain}"),"request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), NOW).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn call(to: Address, data: Vec<u8>, value: u64) -> Value {
    json!({ "from": USER, "to": to, "data": Bytes::from(data), "value": format!("0x{value:x}") })
}

fn tx(to: Address, data: Vec<u8>, value: u64) -> Request {
    request_on(1, "eth_sendTransaction", json!([call(to, data, value)]))
}

fn deposit(value: u64) -> Request {
    tx(
        DEPOSIT_POOL,
        IRocketDepositPool::depositCall {}.abi_encode(),
        value,
    )
}

fn burn(amount: u64) -> Request {
    tx(
        RETH,
        IRocketTokenRETH::burnCall {
            _rethAmount: U256::from(amount),
        }
        .abi_encode(),
        0,
    )
}

fn swap_to(min_out: u64) -> Vec<u8> {
    IRocketSwapRouter::swapToCall {
        _uniswapPortion: U256::from(1),
        _balancerPortion: U256::from(1),
        _minTokensOut: U256::from(min_out),
        _idealTokensOut: U256::from(min_out),
    }
    .abi_encode()
}

fn swap_from(tokens_in: u64, min_out: u64) -> Vec<u8> {
    IRocketSwapRouter::swapFromCall {
        _uniswapPortion: U256::from(1),
        _balancerPortion: U256::ZERO,
        _minTokensOut: U256::from(min_out),
        _idealTokensOut: U256::from(min_out),
        _tokensIn: U256::from(tokens_in),
    }
    .abi_encode()
}

fn approve(spender: Address) -> Vec<u8> {
    IERC20::approveCall {
        spender,
        amount: U256::MAX,
    }
    .abi_encode()
}

fn i(v: u64) -> I256 {
    I256::try_from(v).unwrap()
}

fn sim(deltas: &[(Address, Asset, I256)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, *d);
    }
    SimulationResult {
        success: true,
        deltas: m,
        ..Default::default()
    }
}

const R: Asset = Asset::Erc20 { token: RETH };

// --- Deposit pool ---

#[test]
fn a_deposit_is_inspected_and_capped_by_its_value() {
    let insp = RocketPool.inspect(&deposit(ETH)).unwrap();
    assert!(insp.simulate);
    assert_eq!(
        insp.expect.max_outflow.get(&Asset::Native),
        Some(&U256::from(ETH))
    );
    assert!(insp.expect.counterparties.contains(&DEPOSIT_POOL));
    assert!(insp.expect.counterparties.contains(&VAULT));
}

#[test]
fn a_deposit_that_pays_reth_passes_evaluation() {
    let req = deposit(ETH);
    let insp = RocketPool.inspect(&req).unwrap();
    let s = sim(&[
        (USER, Asset::Native, -i(ETH)),
        (VAULT, Asset::Native, i(ETH)),
        (USER, R, i(ETH * 9 / 10)),
    ]);
    assert!(RocketPool.evaluate(&req, &insp, &s).is_ok());
}

#[test]
fn a_deposit_without_reth_back_is_refused() {
    let req = deposit(ETH);
    let insp = RocketPool.inspect(&req).unwrap();
    let s = sim(&[(USER, Asset::Native, -i(ETH)), (VAULT, Asset::Native, i(ETH))]);
    assert_eq!(
        RocketPool.evaluate(&req, &insp, &s).unwrap_err().code,
        NOT_RECEIVED
    );
}

#[test]
fn eth_assigned_by_the_deposit_pool_to_a_validator_is_expected() {
    let req = deposit(ETH);
    let insp = RocketPool.inspect(&req).unwrap();
    let mut s = sim(&[
        (USER, Asset::Native, -i(ETH)),
        (MINIPOOL, Asset::Native, i(ETH)),
        (USER, R, i(ETH * 9 / 10)),
    ]);
    assert_eq!(
        RocketPool.evaluate(&req, &insp, &s).unwrap_err().code,
        codes::UNEXPECTED_FLOW
    );
    s.calls.push(CalledContract {
        depth: 2,
        kind: "CALL".into(),
        from: DEPOSIT_POOL,
        to: MINIPOOL,
        selector: None,
        value: U256::from(ETH),
    });
    assert!(RocketPool.evaluate(&req, &insp, &s).is_ok());
}

#[test]
fn eth_sent_elsewhere_during_a_deposit_is_refused() {
    let req = deposit(ETH);
    let insp = RocketPool.inspect(&req).unwrap();
    let s = sim(&[
        (USER, Asset::Native, -i(ETH)),
        (ATTACKER, Asset::Native, i(ETH)),
        (USER, R, i(1)),
    ]);
    assert_eq!(
        RocketPool.evaluate(&req, &insp, &s).unwrap_err().code,
        codes::UNEXPECTED_FLOW
    );
}

#[test]
fn deposits_of_nothing_or_with_calldata_are_refused() {
    assert_eq!(
        RocketPool.inspect(&deposit(0)).unwrap_err().code,
        codes::VALUE
    );
    let mut data = IRocketDepositPool::depositCall {}.abi_encode();
    data.extend([0u8; 32]);
    let req = tx(DEPOSIT_POOL, data, ETH);
    assert!(RocketPool.inspect(&req).is_err());
    // Any other deposit-pool function.
    let req = tx(DEPOSIT_POOL, vec![0xde, 0xad, 0xbe, 0xef], 0);
    assert_eq!(
        RocketPool.inspect(&req).unwrap_err().code,
        codes::SELECTOR
    );
}

#[test]
fn a_retired_deposit_pool_is_refused() {
    // v1.2 (Atlas), replaced by Saturn: listed on docs.rocketpool.net as a previous version.
    let old = address!("DD3f50F8A6CafbE9b31a427582963f465E745AF8");
    let req = tx(old, IRocketDepositPool::depositCall {}.abi_encode(), ETH);
    assert_eq!(
        RocketPool.inspect(&req).unwrap_err().code,
        codes::CONTRACT
    );
}

#[test]
fn other_chains_are_refused() {
    let req = request_on(
        8453,
        "eth_sendTransaction",
        json!([call(
            DEPOSIT_POOL,
            IRocketDepositPool::depositCall {}.abi_encode(),
            ETH
        )]),
    );
    assert_eq!(RocketPool.inspect(&req).unwrap_err().code, codes::CHAIN);
}

// --- rETH burn ---

#[test]
fn a_burn_is_capped_and_must_pay_eth() {
    let req = burn(ETH);
    let insp = RocketPool.inspect(&req).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&R), Some(&U256::from(ETH)));
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), None);
    let ok = sim(&[(USER, R, -i(ETH)), (USER, Asset::Native, i(ETH))]);
    assert!(RocketPool.evaluate(&req, &insp, &ok).is_ok());
    let nothing = sim(&[(USER, R, -i(ETH))]);
    assert_eq!(
        RocketPool.evaluate(&req, &insp, &nothing).unwrap_err().code,
        NOT_RECEIVED
    );
    // Burning more than the calldata says.
    let more = sim(&[(USER, R, -i(2 * ETH)), (USER, Asset::Native, i(ETH))]);
    assert_eq!(
        RocketPool.evaluate(&req, &insp, &more).unwrap_err().code,
        codes::UNEXPECTED_FLOW
    );
}

#[test]
fn a_burn_with_value_or_of_nothing_is_refused() {
    let data = IRocketTokenRETH::burnCall {
        _rethAmount: U256::from(ETH),
    }
    .abi_encode();
    assert_eq!(
        RocketPool.inspect(&tx(RETH, data, 1)).unwrap_err().code,
        codes::VALUE
    );
    assert_eq!(RocketPool.inspect(&burn(0)).unwrap_err().code, codes::VALUE);
}

#[test]
fn reth_transfers_are_refused() {
    let data = IERC20::transferCall {
        to: ATTACKER,
        amount: U256::from(ETH),
    }
    .abi_encode();
    assert_eq!(
        RocketPool.inspect(&tx(RETH, data, 0)).unwrap_err().code,
        codes::SELECTOR
    );
}

// --- Swap router ---

#[test]
fn swap_to_needs_a_minimum_and_pays_at_least_it() {
    let req = tx(SWAP_ROUTER, swap_to(ETH / 2), ETH);
    let insp = RocketPool.inspect(&req).unwrap();
    assert!(insp.expect.transit.contains(&SWAP_ROUTER));
    assert!(insp.expect.counterparties.contains(&UNISWAP_RETH_WETH_POOL));
    let ok = sim(&[
        (USER, Asset::Native, -i(ETH)),
        (weth(), Asset::Native, i(ETH)),
        (UNISWAP_RETH_WETH_POOL, Asset::Erc20 { token: weth() }, i(ETH)),
        (UNISWAP_RETH_WETH_POOL, R, -i(ETH * 9 / 10)),
        (USER, R, i(ETH * 9 / 10)),
    ]);
    assert!(RocketPool.evaluate(&req, &insp, &ok).is_ok());
    let short = sim(&[(USER, Asset::Native, -i(ETH)), (USER, R, i(ETH / 4))]);
    assert_eq!(
        RocketPool.evaluate(&req, &insp, &short).unwrap_err().code,
        NOT_RECEIVED
    );
    assert_eq!(
        RocketPool
            .inspect(&tx(SWAP_ROUTER, swap_to(0), ETH))
            .unwrap_err()
            .code,
        NO_MIN_OUT
    );
    assert_eq!(
        RocketPool
            .inspect(&tx(SWAP_ROUTER, swap_to(1), 0))
            .unwrap_err()
            .code,
        codes::VALUE
    );
}

#[test]
fn router_keeping_funds_is_refused() {
    let req = tx(SWAP_ROUTER, swap_to(1), ETH);
    let insp = RocketPool.inspect(&req).unwrap();
    let s = sim(&[
        (USER, Asset::Native, -i(ETH)),
        (SWAP_ROUTER, Asset::Native, i(ETH / 2)),
        (USER, R, i(ETH / 2)),
    ]);
    assert_eq!(
        RocketPool.evaluate(&req, &insp, &s).unwrap_err().code,
        codes::UNEXPECTED_FLOW
    );
}

#[test]
fn approve_then_swap_from_in_one_batch() {
    let req = request_on(
        1,
        "wallet_sendCalls",
        json!([{ "version": "2.0.0", "chainId": "0x1", "from": USER, "atomicRequired": true, "calls": [
            { "to": RETH, "data": Bytes::from(approve(SWAP_ROUTER)), "value": "0x0" },
            { "to": SWAP_ROUTER, "data": Bytes::from(swap_from(ETH, ETH)), "value": "0x0" },
        ]}]),
    );
    let insp = RocketPool.inspect(&req).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&R), Some(&U256::from(ETH)));
    let ok = sim(&[(USER, R, -i(ETH)), (USER, Asset::Native, i(ETH + 1))]);
    assert!(RocketPool.evaluate(&req, &insp, &ok).is_ok());
    let short = sim(&[(USER, R, -i(ETH)), (USER, Asset::Native, i(ETH - 1))]);
    assert_eq!(
        RocketPool.evaluate(&req, &insp, &short).unwrap_err().code,
        NOT_RECEIVED
    );
}

#[test]
fn swap_from_rules() {
    assert_eq!(
        RocketPool
            .inspect(&tx(SWAP_ROUTER, swap_from(ETH, 0), 0))
            .unwrap_err()
            .code,
        NO_MIN_OUT
    );
    assert_eq!(
        RocketPool
            .inspect(&tx(SWAP_ROUTER, swap_from(ETH, 1), 1))
            .unwrap_err()
            .code,
        codes::VALUE
    );
    let no_split = IRocketSwapRouter::swapFromCall {
        _uniswapPortion: U256::ZERO,
        _balancerPortion: U256::ZERO,
        _minTokensOut: U256::from(1),
        _idealTokensOut: U256::from(1),
        _tokensIn: U256::from(1),
    }
    .abi_encode();
    assert_eq!(
        RocketPool
            .inspect(&tx(SWAP_ROUTER, no_split, 0))
            .unwrap_err()
            .code,
        codes::MALFORMED
    );
    // The router's quote helpers aren't something a user signs.
    assert_eq!(
        RocketPool
            .inspect(&tx(SWAP_ROUTER, vec![1, 2, 3, 4], 0))
            .unwrap_err()
            .code,
        codes::SELECTOR
    );
}

// --- Approvals ---

#[test]
fn reth_approvals_only_to_the_swap_router() {
    assert!(
        RocketPool
            .inspect(&tx(RETH, approve(SWAP_ROUTER), 0))
            .is_ok()
    );
    assert_eq!(
        RocketPool
            .inspect(&tx(RETH, approve(ATTACKER), 0))
            .unwrap_err()
            .code,
        codes::APPROVAL
    );
    // Revoking is always fine.
    let revoke = IERC20::approveCall {
        spender: ATTACKER,
        amount: U256::ZERO,
    }
    .abi_encode();
    assert!(RocketPool.inspect(&tx(RETH, revoke, 0)).is_ok());
    let for_all = IERC721::setApprovalForAllCall {
        operator: ATTACKER,
        approved: true,
    }
    .abi_encode();
    assert_eq!(
        RocketPool.inspect(&tx(RETH, for_all, 0)).unwrap_err().code,
        codes::APPROVAL
    );
}

// --- Refused on purpose ---

#[test]
fn node_operator_and_rpl_calls_are_refused() {
    assert_eq!(
        RocketPool
            .inspect(&tx(RPL, approve(NODE_STAKING), 0))
            .unwrap_err()
            .code,
        codes::CONTRACT
    );
    assert_eq!(
        RocketPool
            .inspect(&tx(NODE_STAKING, vec![1, 2, 3, 4], 0))
            .unwrap_err()
            .code,
        codes::CONTRACT
    );
}

#[test]
fn typed_data_is_refused() {
    let td = json!({
        "types": {
            "EIP712Domain": [{"name":"name","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
            "Permit": [{"name":"owner","type":"address"},{"name":"spender","type":"address"},{"name":"value","type":"uint256"},{"name":"nonce","type":"uint256"},{"name":"deadline","type":"uint256"}]
        },
        "primaryType": "Permit",
        "domain": {"name":"Rocket Pool ETH","chainId":1,"verifyingContract":RETH},
        "message": {"owner":USER,"spender":SWAP_ROUTER,"value":"1","nonce":"0","deadline":"1800000600"}
    });
    let req = request_on(1, "eth_signTypedData_v4", json!([USER, td.to_string()]));
    assert_eq!(
        RocketPool.inspect(&req).unwrap_err().code,
        codes::TYPED_DATA
    );
}

#[test]
fn a_failed_simulation_is_refused() {
    let req = deposit(ETH);
    let insp = RocketPool.inspect(&req).unwrap();
    let s = SimulationResult {
        success: false,
        ..Default::default()
    };
    assert_eq!(
        RocketPool.evaluate(&req, &insp, &s).unwrap_err().code,
        codes::SIMULATION_FAILED
    );
}
