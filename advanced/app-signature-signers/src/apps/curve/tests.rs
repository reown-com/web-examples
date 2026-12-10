//! Static (no RPC) tests of the Curve policy, on real curve.finance calldata from Ethereum
//! mainnet (December 2026) and on tampered copies of it. Fork tests are in `tests/fork_curve.rs`.

use {
    super::{
        Curve, DUST,
        addresses::NATIVE,
        registry::Registry,
        router::{IRouterNG, decode as decode_route},
    },
    crate::{
        abi::IERC20,
        policy::{AppPolicy, Inspection, codes},
        request::{self, Request, WcMessage},
        simulate::{Asset, SimulationResult},
    },
    alloy::{
        primitives::{Address, Bytes, I256, U256, address},
        sol,
        sol_types::SolCall,
    },
    serde_json::{Value, json},
    std::collections::BTreeMap,
};

sol! {
    interface ITest {
        function create_loan_extended(uint256 collateral, uint256 debt, uint256 N, address callbacker, uint256[] callback_args) external payable;
        function exchange(int128 i, int128 j, uint256 dx, uint256 min_dy, address receiver) external returns (uint256);
        function exchange_received(int128 i, int128 j, uint256 dx, uint256 min_dy) external returns (uint256);
        function liquidate(address user, uint256 min_x, bool use_eth) external;
        function deposit(uint256 assets, address receiver) external returns (uint256);
        function mint(uint256 shares, address receiver) external returns (uint256);
        function create_lock(uint256 _value, uint256 _unlock_time) external;
    }
}

const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const ROUTER: Address = address!("45312ea0eFf7E09C83CBE249fa1d7598c4C8cd4e");
const LINK: Address = address!("514910771AF9Ca656af840dff83E8264EcF986CA");
const LINK_POOL: Address = address!("7E13876B92F1a62C599C231f783f682E96B91761");
const CRVUSD_USDC: Address = address!("4DEcE678ceceb27446b35C672dC7d61F30bAD69E");
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const WSTETH_CONTROLLER: Address = address!("100daa78fc509db39ef7d04de0c1abd299f4c6ce");
const SCRVUSD: Address = address!("0655977FEb2f289A4aB78af67BAB0d17aAb84367");
const VE: Address = address!("5f3b5DfEb7B28CDbD7FAba78963EE202a494e2A2");
const LEND_VAULT: Address = address!("8cf1DE26729cfB7137AF1A6B2a665e099EC319b5");

pub struct Real {
    pub name: &'static str,
    pub from: &'static str,
    pub to: &'static str,
    pub value: &'static str,
    pub data: &'static str,
    pub now: u64,
}

/// Real curve.finance transactions (Ethereum mainnet, blocks 26549236-26602674).
pub const REAL: &[Real] = &[
    Real { name: "router_swap", from: "0x6688ce36A9F6B11859F1f2865f375232B0b83f03", to: "0x45312ea0eFf7E09C83CBE249fa1d7598c4C8cd4e", value: "0x0", data: "0x5c9c18e2000000000000000000000000514910771af9ca656af840dff83e8264ecf986ca0000000000000000000000007e13876b92f1a62c599c231f783f682e96b91761000000000000000000000000b8b295df2cd735b15be5eb419517aa626fc43cd500000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000a0000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000003782dace9d900000000000000000000000000000000000000000000000000000377815e27dd2cd520000000000000000000000007e13876b92f1a62c599c231f783f682e96b917610000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000", now: 1796939123 },
    Real { name: "router_eth", from: "0xf9593b409512fF4D0D1bb0Cf30b964f8ffe88DB2", to: "0x45312ea0eFf7E09C83CBE249fa1d7598c4C8cd4e", value: "0x2386f26fc10000", data: "0x5c9c18e2000000000000000000000000eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee000000000000000000000000b576491f1e6e5e62f1d8f26062ee822b40b0e0d40000000000000000000000004e3fbd56cd56c3e72c1403e103b45db9da5b9d2b000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002386f26fc10000000000000000000000000000000000000000000000000000e9c8ece4cff71d47000000000000000000000000b576491f1e6e5e62f1d8f26062ee822b40b0e0d40000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000", now: 1796936051 },
    Real { name: "tricrypto_eth", from: "0xcBceFfFE8575580ce254B41bb20f6C23b8B89188", to: "0x7F86Bf177Dd4F3494b841a37e810A34dD56c829B", value: "0x24f2beb1aa000", data: "0x394747c50000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000024f2beb1aa00000000000000000000000000000000000000000000000000000000000000e7d8c0000000000000000000000000000000000000000000000000000000000000001", now: 1796933771 },
    Real { name: "add_liq", from: "0x652013Ec377499F64eAe5322F1d925f95f76B82F", to: "0x4DEcE678ceceb27446b35C672dC7d61F30bAD69E", value: "0x0", data: "0x0b4c7e4d000000000000000000000000000000000000000000000000000000004b665e400000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000042c75c84059c71bb62", now: 1796673743 },
    Real { name: "rm_one", from: "0x53Af683f4ABD7D425E117eDdaB82e49dA463CFF7", to: "0x4DEcE678ceceb27446b35C672dC7d61F30bAD69E", value: "0x0", data: "0x1a4d01d200000000000000000000000000000000000000000000043c33c1937564800000000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000045ca7787695ad2d1416", now: 1796493839 },
    Real { name: "das", from: "0x33861ebed072EaA7294aEFD31F4495919864E321", to: "0x56C526b0159a258887e0d79ec3a80dfb940d0cD7", value: "0x0", data: "0x26a38e64000000000000000000000000625e92624bc2d88619accc1788365a69767f6200000000000000000000000000625e92624bc2d88619accc1788365a69767f6200000000000000000000000000f69fb60b79e463384b40dbfdfb633ab5a863c9a20000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000014000000000000000000000000000000000000000000000000000000000000001a000000000000000000000000000000000000000000000009f8d9ca4ba7b41a73400000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000020000000000000000000000006c3ea9036406852006290770bedfcaba0e23a0e8000000000000000000000000f939e0a03fb07f59a73314e73794be0e57ac1b4e000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000b0d18d3e0000000000000000000000000000000000000000000000000000000000000000", now: 1796917727 },
    Real { name: "mint", from: "0x64E283c845BE197A119A3208A040207394845515", to: "0xd061D61a4d941c39E5453435B6345Dc261C2fcE0", value: "0x0", data: "0x6a627842000000000000000000000000bdad82e8be11de145b238426e5cb7428c3ac88f7", now: 1796938535 },
    Real { name: "claim", from: "0x03D0D021cff4faDA9f1a4392393cf43079830d33", to: "0xD16d5eC345Dd86Fb63C6a9C43c517210F1027914", value: "0x0", data: "0x1e83409a00000000000000000000000003d0d021cff4fada9f1a4392393cf43079830d33", now: 1796940287 },
    Real { name: "create_lock", from: "0x9B5560b694C692CE9df751Cc47f9238c4678Bb8F", to: "0x5f3b5DfEb7B28CDbD7FAba78963EE202a494e2A2", value: "0x0", data: "0x65fc3873000000000000000000000000000000000000000000000021a423871448290000000000000000000000000000000000000000000000000000000000006b3f25bb", now: 1796794967 },
    Real { name: "inc_time", from: "0xC72AED14386158960D0E93Fecb83642e68482E4b", to: "0x5f3b5DfEb7B28CDbD7FAba78963EE202a494e2A2", value: "0x0", data: "0xeff7a6120000000000000000000000000000000000000000000000000000000072997380", now: 1796909903 },
    Real { name: "create_loan", from: "0xe08753f2CaF86CFA29CE24B1cA765F6f3A25a68D", to: "0x100dAa78fC509Db39Ef7D04DE0c1ABD299f4C6CE", value: "0x0", data: "0x23cfed030000000000000000000000000000000000000000000000010ba66db5a6d8967e0000000000000000000000000000000000000000000002c0bb3dd30c4e2000000000000000000000000000000000000000000000000000000000000000000005", now: 1796296367 },
    Real { name: "repay", from: "0xA8e9fdC7c5959f2ADcb5E49F6eA9bB3002bD8Ad2", to: "0x100dAa78fC509Db39Ef7D04DE0c1ABD299f4C6CE", value: "0x0", data: "0x37671f930000000000000000000000000000000000000000000002c0bb3dd30c4e200000000000000000000000000000a8e9fdc7c5959f2adcb5e49f6ea9bb3002bd8ad200000000000000000000000000000000000000000000000000000000000000340000000000000000000000000000000000000000000000000000000000000000", now: 1796754347 },
    Real { name: "scrv_dep", from: "0xaDA66e3d530FB2FEbAB1Da1e6a1B0404b922A6E2", to: "0x0655977FEb2f289A4aB78af67BAB0d17aAb84367", value: "0x0", data: "0x6e553f65000000000000000000000000000000000000000000000500ae0fcb8a7a062b32000000000000000000000000ada66e3d530fb2febab1da1e6a1b0404b922a6e2", now: 1796911547 },
    Real { name: "scrv_redeem", from: "0xaDA66e3d530FB2FEbAB1Da1e6a1B0404b922A6E2", to: "0x0655977FEb2f289A4aB78af67BAB0d17aAb84367", value: "0x0", data: "0xba0876520000000000000000000000000000000000000000000002255c12c9e0d4eb5f69000000000000000000000000ada66e3d530fb2febab1da1e6a1b0404b922a6e2000000000000000000000000ada66e3d530fb2febab1da1e6a1b0404b922a6e2", now: 1796931467 },
    Real { name: "approve_router", from: "0xe86b341f0B935dDfc65A747a903D522c07cBf381", to: "0xf939E0A03FB07F59A73314E73794Be0E57ac1b4E", value: "0x0", data: "0x095ea7b300000000000000000000000045312ea0eff7e09c83cbe249fa1d7598c4c8cd4effffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff", now: 1796900051 },
    Real { name: "gauge_withdraw", from: "0x96d4AfEa427d2D0df995fD3CB75b4C5961494b76", to: "0xbFcF63294aD7105dEa65aA58F8AE5BE2D9d0952A", value: "0x0", data: "0x2e1a7d4d0000000000000000000000000000000000000000000000020104578eeb6ff7c2", now: 1796304395 },
];

fn real(name: &str) -> &'static Real {
    REAL.iter().find(|r| r.name == name).unwrap()
}

pub fn fixture_registry() -> Registry {
    let mut r = Registry::default();
    r.load_pools(&serde_json::from_str(include_str!("testdata/pools.json")).unwrap());
    r.load_lending(&serde_json::from_str(include_str!("testdata/lending.json")).unwrap());
    r
}

fn curve() -> Curve {
    Curve {
        registry: fixture_registry(),
    }
}

fn request(method: &str, params: Value, now: u64) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), now).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx(from: &str, to: Address, data: impl Into<Bytes>, value: U256, now: u64) -> Request {
    request(
        "eth_sendTransaction",
        json!([{ "from": from, "to": to, "data": data.into(), "value": format!("0x{value:x}") }]),
        now,
    )
}

fn real_tx(r: &Real) -> Request {
    tx(
        r.from,
        r.to.parse().unwrap(),
        r.data.parse::<Bytes>().unwrap(),
        U256::from_str_radix(r.value.trim_start_matches("0x"), 16).unwrap(),
        r.now,
    )
}

fn code(req: &Request) -> &'static str {
    curve().inspect(req).unwrap_err().code
}

#[test]
fn real_curve_finance_calls_pass_inspection() {
    for r in REAL {
        let insp = curve().inspect(&real_tx(r));
        assert!(insp.is_ok(), "{} was refused: {:?}", r.name, insp.err());
        assert!(insp.unwrap().simulate);
    }
}

#[test]
fn a_router_swap_is_capped_and_expects_its_output() {
    let insp = curve().inspect(&real_tx(real("router_swap"))).unwrap();
    assert_eq!(
        insp.expect.max_outflow.get(&Asset::Erc20 { token: LINK }),
        Some(&U256::from(4_000_000_000_000_000_000u128))
    );
    assert!(insp.expect.counterparties.contains(&LINK_POOL));
    assert!(insp.expect.transit.contains(&ROUTER));
}

fn tampered_route(edit: impl FnOnce(&mut IRouterNG::exchange_2Call)) -> Request {
    let r = real("router_swap");
    let x = decode_route(&crate::request::Call {
        to: ROUTER,
        data: r.data.parse().unwrap(),
        value: U256::ZERO,
    })
    .unwrap();
    let mut c = IRouterNG::exchange_2Call {
        _route: x.route,
        _swap_params: x.params,
        _amount: x.amount,
        _expected: x.expected,
        _pools: x.pools,
        _receiver: r.from.parse().unwrap(),
    };
    edit(&mut c);
    tx(r.from, ROUTER, c.abi_encode(), U256::ZERO, r.now)
}

#[test]
fn router_swaps_must_pay_the_user() {
    assert!(curve().inspect(&tampered_route(|_| {})).is_ok());
    assert_eq!(code(&tampered_route(|c| c._receiver = ATTACKER)), codes::RECIPIENT);
}

#[test]
fn router_hops_must_use_known_pools_and_their_coins() {
    assert_eq!(
        code(&tampered_route(|c| c._route[1] = ATTACKER)),
        "curve_unknown_pool"
    );
    // The hop's tokens swapped: not pool coins 0 → 1 any more.
    assert_eq!(
        code(&tampered_route(|c| c._swap_params[0].swap(0, 1))),
        codes::MALFORMED
    );
    assert_eq!(
        code(&tampered_route(|c| c._swap_params[0][2] = U256::from(9))),
        "curve_synthetix_swap"
    );
    // Data after the last hop.
    assert_eq!(
        code(&tampered_route(|c| c._route[5] = ATTACKER)),
        codes::MALFORMED
    );
}

#[test]
fn an_eth_swap_must_send_exactly_its_amount() {
    let r = real("router_eth");
    let ok = real_tx(r);
    assert!(curve().inspect(&ok).is_ok());
    let more = tx(
        r.from,
        ROUTER,
        r.data.parse::<Bytes>().unwrap(),
        U256::from(20_000_000_000_000_000u64),
        r.now,
    );
    assert_eq!(code(&more), codes::VALUE);
}

#[test]
fn pool_calls_pay_only_the_user_and_cap_coins() {
    let r = real("add_liq");
    let insp = curve().inspect(&real_tx(r)).unwrap();
    assert!(insp.expect.counterparties.contains(&CRVUSD_USDC));
    assert!(insp.expect.max_outflow.contains_key(&Asset::Erc20 { token: USDC }));
    let to_attacker = ITest::exchangeCall {
        i: 0,
        j: 1,
        dx: U256::from(1),
        min_dy: U256::from(1),
        receiver: ATTACKER,
    };
    assert_eq!(
        code(&tx(r.from, CRVUSD_USDC, to_attacker.abi_encode(), U256::ZERO, r.now)),
        codes::RECIPIENT
    );
    // exchange_received needs tokens sent to the pool first: never part of a curve.finance flow.
    let received = ITest::exchange_receivedCall {
        i: 0,
        j: 1,
        dx: U256::from(1),
        min_dy: U256::from(1),
    };
    assert_eq!(
        code(&tx(r.from, CRVUSD_USDC, received.abi_encode(), U256::ZERO, r.now)),
        codes::SELECTOR
    );
    // A coin the pool doesn't have.
    let out_of_range = ITest::exchangeCall {
        i: 0,
        j: 5,
        dx: U256::from(1),
        min_dy: U256::from(1),
        receiver: r.from.parse().unwrap(),
    };
    assert_eq!(
        code(&tx(r.from, CRVUSD_USDC, out_of_range.abi_encode(), U256::ZERO, r.now)),
        codes::MALFORMED
    );
}

#[test]
fn pools_curve_doesnt_list_are_refused() {
    let r = real("add_liq");
    let mut empty = curve();
    empty.registry = Registry::default();
    assert_eq!(
        empty.inspect(&real_tx(r)).unwrap_err().code,
        codes::CONTRACT
    );
}

#[test]
fn deposit_and_stake_must_use_one_pools_gauge() {
    let r = real("das");
    let wrong_gauge = r.data.to_lowercase().replace(
        "f69fb60b79e463384b40dbfdfb633ab5a863c9a2",
        "985ca600257bfc1adc2b630b8a7e2110b834a20e",
    );
    let req = tx(
        r.from,
        r.to.parse().unwrap(),
        wrong_gauge.parse::<Bytes>().unwrap(),
        U256::ZERO,
        r.now,
    );
    assert_eq!(code(&req), codes::CONTRACT);
}

#[test]
fn approvals_only_to_curve_contracts() {
    let r = real("approve_router");
    assert!(curve().inspect(&real_tx(r)).is_ok());
    let evil = IERC20::approveCall {
        spender: ATTACKER,
        amount: U256::MAX,
    };
    assert_eq!(
        code(&tx(r.from, USDC, evil.abi_encode(), U256::ZERO, r.now)),
        codes::APPROVAL
    );
    // Revoking is always fine.
    let revoke = IERC20::approveCall {
        spender: ATTACKER,
        amount: U256::ZERO,
    };
    assert!(curve()
        .inspect(&tx(r.from, USDC, revoke.abi_encode(), U256::ZERO, r.now))
        .is_ok());
    // Gauges, LlamaLend vaults and controllers are spenders.
    for spender in [
        address!("f69fb60b79e463384b40dbfdfb633ab5a863c9a2"),
        LEND_VAULT,
        WSTETH_CONTROLLER,
    ] {
        let a = IERC20::approveCall {
            spender,
            amount: U256::MAX,
        };
        assert!(curve()
            .inspect(&tx(r.from, USDC, a.abi_encode(), U256::ZERO, r.now))
            .is_ok());
    }
}

#[test]
fn locks_last_at_most_four_years() {
    let r = real("create_lock");
    let long = ITest::create_lockCall {
        _value: U256::from(1),
        _unlock_time: U256::from(r.now + 5 * 365 * 86400),
    };
    assert_eq!(
        code(&tx(r.from, VE, long.abi_encode(), U256::ZERO, r.now)),
        codes::DEADLINE
    );
}

#[test]
fn leverage_and_liquidating_others_are_refused() {
    let r = real("create_loan");
    let lev = ITest::create_loan_extendedCall {
        collateral: U256::from(1),
        debt: U256::from(1),
        N: U256::from(10),
        callbacker: ATTACKER,
        callback_args: vec![],
    };
    assert_eq!(
        code(&tx(r.from, WSTETH_CONTROLLER, lev.abi_encode(), U256::ZERO, r.now)),
        "curve_unsupported_loan_action"
    );
    let liq = ITest::liquidateCall {
        user: ATTACKER,
        min_x: U256::ZERO,
        use_eth: false,
    };
    assert_eq!(
        code(&tx(r.from, WSTETH_CONTROLLER, liq.abi_encode(), U256::ZERO, r.now)),
        codes::RECIPIENT
    );
    let me = ITest::liquidateCall {
        user: r.from.parse().unwrap(),
        min_x: U256::ZERO,
        use_eth: false,
    };
    assert!(curve()
        .inspect(&tx(r.from, WSTETH_CONTROLLER, me.abi_encode(), U256::ZERO, r.now))
        .is_ok());
}

#[test]
fn vaults_pay_only_the_user() {
    let r = real("scrv_dep");
    let other = ITest::depositCall {
        assets: U256::from(1),
        receiver: ATTACKER,
    };
    assert_eq!(
        code(&tx(r.from, SCRVUSD, other.abi_encode(), U256::ZERO, r.now)),
        codes::RECIPIENT
    );
    let mine = ITest::depositCall {
        assets: U256::from(1),
        receiver: r.from.parse().unwrap(),
    };
    assert!(curve()
        .inspect(&tx(r.from, LEND_VAULT, mine.abi_encode(), U256::ZERO, r.now))
        .is_ok());
    let mint = ITest::mintCall {
        shares: U256::from(1),
        receiver: r.from.parse().unwrap(),
    };
    assert_eq!(
        code(&tx(r.from, LEND_VAULT, mint.abi_encode(), U256::ZERO, r.now)),
        codes::SELECTOR
    );
}

#[test]
fn unknown_contracts_typed_data_and_other_chains_are_refused() {
    let r = real("mint");
    assert_eq!(
        code(&tx(r.from, ATTACKER, r.data.parse::<Bytes>().unwrap(), U256::ZERO, r.now)),
        codes::CONTRACT
    );
    let td = request(
        "eth_signTypedData_v4",
        json!([r.from, json!({
            "types": {"EIP712Domain": [{"name":"chainId","type":"uint256"}], "M": [{"name":"a","type":"uint256"}]},
            "primaryType": "M", "domain": {"chainId": 1}, "message": {"a": 1}
        }).to_string()]),
        r.now,
    );
    assert_eq!(code(&td), codes::TYPED_DATA);
}

fn sim(deltas: &[(Address, Asset, i128)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who)
            .or_default()
            .insert(*a, I256::try_from(*d).unwrap());
    }
    SimulationResult {
        success: true,
        deltas: m,
        ..Default::default()
    }
}

fn router_swap() -> (Request, Inspection, Address, Asset) {
    let req = real_tx(real("router_swap"));
    let insp = curve().inspect(&req).unwrap();
    let out = Asset::Erc20 {
        token: address!("b8b295df2cd735b15BE5Eb419517Aa626fc43cD5"),
    };
    (req, insp, LINK_POOL, out)
}

#[test]
fn the_swap_must_deliver_its_minimum_and_the_router_keep_only_dust() {
    let (req, insp, pool, out) = router_swap();
    let link = Asset::Erc20 { token: LINK };
    let user = req.account;
    let amount: i128 = 4_000_000_000_000_000_000;
    let expected: i128 = 3_996_968_731_809_074_514;
    let ok = sim(&[
        (user, link, -amount),
        (pool, link, amount),
        (pool, out, -expected),
        (user, out, expected),
    ]);
    assert!(curve().evaluate(&req, &insp, &ok).is_ok());
    let short = sim(&[
        (user, link, -amount),
        (pool, link, amount),
        (pool, out, -(expected - 1)),
        (user, out, expected - 1),
    ]);
    assert_eq!(
        curve().evaluate(&req, &insp, &short).unwrap_err().code,
        codes::UNEXPECTED_FLOW
    );
    let dust = DUST as i128;
    let rounding = sim(&[
        (user, link, -amount),
        (pool, link, amount - dust),
        (ROUTER, link, dust),
        (pool, out, -expected),
        (user, out, expected),
    ]);
    assert!(curve().evaluate(&req, &insp, &rounding).is_ok());
    let kept = sim(&[
        (user, link, -amount),
        (pool, link, amount - dust - 1),
        (ROUTER, link, dust + 1),
        (pool, out, -expected),
        (user, out, expected),
    ]);
    assert!(curve().evaluate(&req, &insp, &kept).is_err());
    let stranger = sim(&[
        (user, link, -amount),
        (ATTACKER, link, amount),
        (user, out, expected),
    ]);
    assert!(curve().evaluate(&req, &insp, &stranger).is_err());
}

#[test]
fn native_coin_marker_maps_to_native() {
    assert_eq!(super::asset(NATIVE), Asset::Native);
}
