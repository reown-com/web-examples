//! Static (no RPC) tests of the Aave policy. Fork tests against real transactions are in
//! `tests/fork_aave.rs`.

use {
    super::{
        Aave, IStakeVault, IStakedToken, IUmbrellaBatchHelper, IOData,
        pool::{ICreditDelegationToken, IParaSwapLiquiditySwapAdapter, IPool, IWrappedTokenGateway, PermitSignature},
    },
    crate::{
        abi::IERC20,
        policy::{AppPolicy, codes},
        request::{self, Request, WcMessage},
        simulate::{Asset, SimulationResult},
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
const POOL: Address = address!("87870Bca3F3fD6335C3F4ce8392D69350B4fA4E2");
const GATEWAY: Address = address!("d01607c3C5eCABa394D8be377a08590149325722");
const SWAP_ADAPTER: Address = address!("ADC0A53095A0af87F3aa29FE0715B5c28016364e");
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const A_USDC: Address = address!("98C23E9d8f34FEFb1B7BD6a91B7FF122F4e16F5c");
const V_USDC: Address = address!("72E95b8931767C79bA4EeE721354d6E99a61D004");
const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
const A_WETH: Address = address!("4d5F47FA6A74757f35C14fD3a6Ef8E3C9BC514E8");
const STK_AAVE: Address = address!("4da27a545c0c5B758a6BA100e3a049001de870f5");
const UMBRELLA_HELPER: Address = address!("Ce6Ced23118EDEb23054E06118a702797b13fc2F");
const STK_WA_USDC: Address = address!("6bf183243FdD1e306ad2C4450BC7dcf6f0bf8Aa6");
const SGHO: Address = address!("E1753F2e00940cC31213dd92013cF019DFE4ca1d");
const NOW: u64 = 1_800_000_000;

fn aave() -> Aave {
    Aave { referral_codes: &[0] }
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

fn code(req: &Request) -> &'static str {
    aave().inspect(req).unwrap_err().code
}

fn supply(asset: Address, on_behalf: Address) -> Request {
    tx(POOL, IPool::supplyCall { asset, amount: U256::from(1_000_000), onBehalfOf: on_behalf, referralCode: 0 }.abi_encode(), 0)
}

fn sim(deltas: &[(Address, Asset, i64)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, I256::try_from(*d).unwrap());
    }
    SimulationResult { success: true, deltas: m, ..Default::default() }
}

fn erc20(token: Address) -> Asset {
    Asset::Erc20 { token }
}

#[test]
fn a_supply_is_capped_and_pays_the_atoken() {
    let req = supply(USDC, USER);
    let insp = aave().inspect(&req).unwrap();
    assert!(insp.simulate);
    assert_eq!(insp.expect.max_outflow[&erc20(USDC)], U256::from(1_000_000));
    assert!(insp.expect.counterparties.contains(&A_USDC));
    let ok = sim(&[(USER, erc20(USDC), -1_000_000), (A_USDC, erc20(USDC), 1_000_000), (USER, erc20(A_USDC), 1_000_000)]);
    assert!(aave().evaluate(&req, &insp, &ok).is_ok());
    // More than the calldata says, or the tokens going anywhere but the aToken, is refused.
    let more = sim(&[(USER, erc20(USDC), -2_000_000), (A_USDC, erc20(USDC), 2_000_000)]);
    assert_eq!(aave().evaluate(&req, &insp, &more).unwrap_err().code, codes::UNEXPECTED_FLOW);
    let stolen = sim(&[(USER, erc20(USDC), -1_000_000), (ATTACKER, erc20(USDC), 1_000_000)]);
    assert_eq!(aave().evaluate(&req, &insp, &stolen).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn a_supply_for_someone_else_is_refused() {
    assert_eq!(code(&supply(USDC, ATTACKER)), codes::RECIPIENT);
}

#[test]
fn a_token_that_isnt_a_reserve_is_refused() {
    assert_eq!(code(&supply(ATTACKER, USER)), "aave_unknown_reserve");
}

#[test]
fn a_foreign_referral_code_is_refused() {
    let req = tx(POOL, IPool::supplyCall { asset: USDC, amount: U256::from(1), onBehalfOf: USER, referralCode: 9 }.abi_encode(), 0);
    assert_eq!(code(&req), codes::UNEXPECTED_FLOW);
}

#[test]
fn withdrawals_pay_you() {
    let to_me = tx(POOL, IPool::withdrawCall { asset: USDC, amount: U256::MAX, to: USER }.abi_encode(), 0);
    let insp = aave().inspect(&to_me).unwrap();
    assert_eq!(insp.expect.max_outflow[&erc20(A_USDC)], U256::MAX);
    let to_them = tx(POOL, IPool::withdrawCall { asset: USDC, amount: U256::MAX, to: ATTACKER }.abi_encode(), 0);
    assert_eq!(code(&to_them), codes::RECIPIENT);
}

#[test]
fn borrowing_is_for_you_and_variable() {
    let ok = IPool::borrowCall { asset: USDC, amount: U256::from(5), interestRateMode: U256::from(2), referralCode: 0, onBehalfOf: USER };
    assert!(aave().inspect(&tx(POOL, ok.abi_encode(), 0)).is_ok());
    let stable = IPool::borrowCall { interestRateMode: U256::from(1), ..ok.clone() };
    assert_eq!(code(&tx(POOL, stable.abi_encode(), 0)), codes::UNEXPECTED_FLOW);
    let delegated = IPool::borrowCall { onBehalfOf: ATTACKER, ..ok };
    assert_eq!(code(&tx(POOL, delegated.abi_encode(), 0)), codes::RECIPIENT);
}

#[test]
fn repaying_someone_elses_debt_is_refused() {
    let c = IPool::repayCall { asset: USDC, amount: U256::from(5), interestRateMode: U256::from(2), onBehalfOf: ATTACKER };
    assert_eq!(code(&tx(POOL, c.abi_encode(), 0)), codes::RECIPIENT);
    let mine = IPool::repayCall { onBehalfOf: USER, ..c };
    let insp = aave().inspect(&tx(POOL, mine.abi_encode(), 0)).unwrap();
    // The debt token may go down by any amount.
    assert_eq!(insp.expect.max_outflow[&erc20(V_USDC)], U256::MAX);
}

#[test]
fn position_managers_can_only_be_revoked() {
    let grant = IPool::approvePositionManagerCall { positionManager: ATTACKER, approve: true };
    assert_eq!(code(&tx(POOL, grant.abi_encode(), 0)), codes::APPROVAL);
    let revoke = IPool::approvePositionManagerCall { positionManager: ATTACKER, approve: false };
    assert!(aave().inspect(&tx(POOL, revoke.abi_encode(), 0)).is_ok());
}

#[test]
fn liquidations_and_unknown_selectors_are_refused() {
    assert_eq!(code(&tx(POOL, vec![0xde, 0xad, 0xbe, 0xef], 0)), codes::SELECTOR);
}

#[test]
fn eth_through_the_gateway() {
    let dep = IWrappedTokenGateway::depositETHCall { pool: POOL, onBehalfOf: USER, referralCode: 0 };
    let insp = aave().inspect(&tx(GATEWAY, dep.abi_encode(), 1000)).unwrap();
    assert_eq!(insp.expect.max_outflow[&Asset::Native], U256::from(1000));
    assert!(insp.expect.counterparties.contains(&A_WETH) && insp.expect.counterparties.contains(&WETH));
    assert!(insp.expect.transit.contains(&GATEWAY));
    let for_them = IWrappedTokenGateway::depositETHCall { onBehalfOf: ATTACKER, ..dep };
    assert_eq!(code(&tx(GATEWAY, for_them.abi_encode(), 1000)), codes::RECIPIENT);
    let out = IWrappedTokenGateway::withdrawETHCall { pool: POOL, amount: U256::from(1), to: ATTACKER };
    assert_eq!(code(&tx(GATEWAY, out.abi_encode(), 0)), codes::RECIPIENT);
}

#[test]
fn approvals_only_to_aave_contracts() {
    let ok = IERC20::approveCall { spender: POOL, amount: U256::MAX };
    assert!(aave().inspect(&tx(USDC, ok.abi_encode(), 0)).is_ok());
    let aweth = IERC20::approveCall { spender: GATEWAY, amount: U256::MAX };
    assert!(aave().inspect(&tx(A_WETH, aweth.abi_encode(), 0)).is_ok());
    let bad = IERC20::approveCall { spender: ATTACKER, amount: U256::MAX };
    assert_eq!(code(&tx(USDC, bad.abi_encode(), 0)), codes::APPROVAL);
}

#[test]
fn credit_delegation_only_to_the_gateway_or_debt_swap() {
    let ok = ICreditDelegationToken::approveDelegationCall { delegatee: GATEWAY, amount: U256::MAX };
    assert!(aave().inspect(&tx(V_USDC, ok.abi_encode(), 0)).is_ok());
    let bad = ICreditDelegationToken::approveDelegationCall { delegatee: ATTACKER, amount: U256::MAX };
    assert_eq!(code(&tx(V_USDC, bad.abi_encode(), 0)), codes::APPROVAL);
}

#[test]
fn a_collateral_swap_may_feed_dex_pools_the_sold_token_only() {
    let c = IParaSwapLiquiditySwapAdapter::swapAndDepositCall {
        assetToSwapFrom: USDC,
        assetToSwapTo: WETH,
        amountToSwap: U256::from(1000),
        minAmountToReceive: U256::from(5),
        swapAllBalanceOffset: U256::ZERO,
        swapCalldata: Bytes::new(),
        augustus: ATTACKER,
        permitParams: PermitSignature { amount: U256::ZERO, deadline: U256::ZERO, v: 0, r: Default::default(), s: Default::default() },
    };
    let req = tx(SWAP_ADAPTER, c.abi_encode(), 0);
    let insp = aave().inspect(&req).unwrap();
    let pool = address!("8888888888888888888888888888888888888888");
    let ok = sim(&[(USER, erc20(A_USDC), -1000), (pool, erc20(USDC), 1000), (A_WETH, erc20(WETH), 6), (USER, erc20(A_WETH), 6)]);
    assert!(aave().evaluate(&req, &insp, &ok).is_ok());
    let short = sim(&[(USER, erc20(A_USDC), -1000), (pool, erc20(USDC), 1000), (A_WETH, erc20(WETH), 4), (USER, erc20(A_WETH), 4)]);
    assert_eq!(aave().evaluate(&req, &insp, &short).unwrap_err().code, codes::UNEXPECTED_FLOW);
    let skimmed = sim(&[(USER, erc20(A_USDC), -1000), (pool, erc20(USDC), 1000), (ATTACKER, erc20(WETH), 6), (USER, erc20(A_WETH), 6)]);
    assert_eq!(aave().evaluate(&req, &insp, &skimmed).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn staking_pays_you() {
    let ok = IStakedToken::stakeCall { to: USER, amount: U256::from(1) };
    assert!(aave().inspect(&tx(STK_AAVE, ok.abi_encode(), 0)).is_ok());
    let bad = IStakedToken::redeemCall { to: ATTACKER, amount: U256::from(1) };
    assert_eq!(code(&tx(STK_AAVE, bad.abi_encode(), 0)), codes::RECIPIENT);
    let vault = IStakeVault::redeemCall { shares: U256::from(1), receiver: USER, owner: ATTACKER };
    assert_eq!(code(&tx(SGHO, vault.abi_encode(), 0)), codes::RECIPIENT);
}

#[test]
fn umbrella_deposits_only_the_stake_tokens_own_assets() {
    let ok = IUmbrellaBatchHelper::depositCall { io: IOData { stakeToken: STK_WA_USDC, edgeToken: A_USDC, value: U256::from(1) } };
    assert!(aave().inspect(&tx(UMBRELLA_HELPER, ok.abi_encode(), 0)).is_ok());
    let bad = IUmbrellaBatchHelper::depositCall { io: IOData { stakeToken: STK_WA_USDC, edgeToken: WETH, value: U256::from(1) } };
    assert_eq!(code(&tx(UMBRELLA_HELPER, bad.abi_encode(), 0)), codes::UNEXPECTED_FLOW);
    let multicall = IUmbrellaBatchHelper::multicallCall { data: vec![bad.abi_encode().into()] };
    assert_eq!(code(&tx(UMBRELLA_HELPER, multicall.abi_encode(), 0)), codes::UNEXPECTED_FLOW);
}

fn typed(primary: &str, types: Value, domain: Value, message: Value) -> Request {
    let mut all = json!({ "EIP712Domain": [
        {"name":"name","type":"string"},{"name":"version","type":"string"},
        {"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}]});
    all.as_object_mut().unwrap().extend(types.as_object().unwrap().clone());
    let td = json!({ "types": all, "primaryType": primary, "domain": domain, "message": message });
    request("eth_signTypedData_v4", json!([USER, td.to_string()]))
}

fn permit(token: Address, spender: Address, deadline: u64) -> Request {
    typed(
        "Permit",
        json!({"Permit": [{"name":"owner","type":"address"},{"name":"spender","type":"address"},{"name":"value","type":"uint256"},{"name":"nonce","type":"uint256"},{"name":"deadline","type":"uint256"}]}),
        json!({"name":"USD Coin","version":"2","chainId":1,"verifyingContract":token}),
        json!({"owner":USER,"spender":spender,"value":"1000","nonce":"0","deadline":deadline.to_string()}),
    )
}

#[test]
fn permits_only_to_aave_contracts_for_aave_tokens() {
    assert!(aave().inspect(&permit(USDC, POOL, NOW + 3600)).is_ok());
    assert!(aave().inspect(&permit(A_WETH, GATEWAY, NOW + 3600)).is_ok());
    assert_eq!(code(&permit(USDC, ATTACKER, NOW + 3600)), codes::APPROVAL);
    assert_eq!(code(&permit(USDC, POOL, NOW + 30 * 24 * 3600)), codes::DEADLINE);
    assert_eq!(code(&permit(ATTACKER, POOL, NOW + 3600)), codes::TYPED_DATA);
}

#[test]
fn credit_delegation_signatures_only_to_aave_contracts() {
    let deleg = |delegatee: Address| {
        typed(
            "DelegationWithSig",
            json!({"DelegationWithSig": [{"name":"delegatee","type":"address"},{"name":"value","type":"uint256"},{"name":"nonce","type":"uint256"},{"name":"deadline","type":"uint256"}]}),
            json!({"name":"Aave Ethereum Variable Debt USDC","version":"1","chainId":1,"verifyingContract":V_USDC}),
            json!({"delegatee":delegatee,"value":"1000","nonce":"0","deadline":(NOW + 3600).to_string()}),
        )
    };
    assert!(aave().inspect(&deleg(GATEWAY)).is_ok());
    assert_eq!(code(&deleg(ATTACKER)), codes::APPROVAL);
}

#[test]
fn umbrella_cooldown_signatures_name_the_batch_helper() {
    let cooldown = |caller: Address| {
        typed(
            "CooldownWithPermit",
            json!({"CooldownWithPermit": [{"name":"user","type":"address"},{"name":"caller","type":"address"},{"name":"cooldownNonce","type":"uint256"},{"name":"deadline","type":"uint256"}]}),
            json!({"name":"Umbrella Stake waEthUSDC","version":"1","chainId":1,"verifyingContract":STK_WA_USDC}),
            json!({"user":USER,"caller":caller,"cooldownNonce":"0","deadline":(NOW + 3600).to_string()}),
        )
    };
    assert!(aave().inspect(&cooldown(UMBRELLA_HELPER)).is_ok());
    assert_eq!(code(&cooldown(ATTACKER)), codes::APPROVAL);
}

#[test]
fn other_typed_data_is_refused() {
    let order = typed(
        "Order",
        json!({"Order": [{"name":"maker","type":"address"}]}),
        json!({"name":"X","version":"1","chainId":1,"verifyingContract":POOL}),
        json!({"maker":USER}),
    );
    assert_eq!(code(&order), codes::TYPED_DATA);
}
