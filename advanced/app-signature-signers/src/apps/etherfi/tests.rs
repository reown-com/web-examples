//! Static (no RPC) tests of the ether.fi policy. Fork tests against real transactions are in
//! `tests/fork_etherfi.rs`.

use {
    super::*,
    crate::{
        abi::IERC20,
        request::{self, WcMessage},
        simulate::SimulationResult,
    },
    alloy::primitives::{B256, Bytes, address},
    serde_json::{Value, json},
    std::collections::BTreeMap,
};

const USER: Address = address!("1111111111111111111111111111111111111111");
const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const PARTNER: Address = address!("7777777777777777777777777777777777777777");
const NOW: u64 = 1_800_000_000;
const ETH: u64 = 1_000_000_000_000_000_000;

const LIQUID_ETH: LiquidVault = LIQUID_VAULTS[0];
const LIQUID_USD: LiquidVault = LIQUID_VAULTS[1];

fn etherfi() -> EtherFi {
    EtherFi {
        referrals: BTreeSet::from([PARTNER]),
    }
}

fn request_on(chain: u64, method: &str, params: Value) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":format!("eip155:{chain}"),"request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), NOW).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx_value(to: Address, data: Vec<u8>, value: U256) -> Request {
    request_on(
        1,
        "eth_sendTransaction",
        json!([{ "from": USER, "to": to, "data": Bytes::from(data), "value": format!("0x{value:x}") }]),
    )
}

fn tx(to: Address, data: Vec<u8>) -> Request {
    tx_value(to, data, U256::ZERO)
}

fn batch(calls: &[(Address, Vec<u8>, U256)]) -> Request {
    let calls: Vec<Value> = calls
        .iter()
        .map(|(to, data, value)| json!({ "to": to, "data": Bytes::from(data.clone()), "value": format!("0x{value:x}") }))
        .collect();
    request_on(
        1,
        "wallet_sendCalls",
        json!([{ "version": "2.0.0", "from": USER, "chainId": "0x1", "atomicRequired": true, "calls": calls }]),
    )
}

fn eth(n: u64) -> U256 {
    U256::from(n) * U256::from(ETH)
}

fn permit_input() -> PermitInput {
    PermitInput {
        value: eth(1),
        deadline: U256::from(NOW + 600),
        v: 27,
        r: B256::ZERO,
        s: B256::ZERO,
    }
}

fn code(r: Result<Inspection, Rejection>) -> &'static str {
    r.unwrap_err().code
}

fn i(v: U256) -> I256 {
    I256::try_from(v).unwrap()
}

fn sim(deltas: &[(Address, Asset, I256)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        *m.entry(*who).or_default().entry(*a).or_insert(I256::ZERO) += *d;
    }
    SimulationResult {
        success: true,
        deltas: m,
        ..Default::default()
    }
}

fn decide(req: &Request, s: &SimulationResult) -> Verdict {
    let p = etherfi();
    let insp = p.inspect(req)?;
    p.evaluate(req, &insp, s)
}

const EETH_A: Asset = Asset::Erc20 { token: EETH };
const WEETH_A: Asset = Asset::Erc20 { token: WEETH };

#[test]
fn selectors_match_the_deployed_contracts() {
    // Selectors seen in mainnet transactions from app.ether.fi users.
    assert_eq!(ILiquidityPool::deposit_0Call::SELECTOR, [0xd0, 0xe3, 0x0d, 0xb0]);
    assert_eq!(ILiquidityPool::requestWithdrawCall::SELECTOR, [0x39, 0x7a, 0x1b, 0x28]);
    assert_eq!(IDepositAdapter::depositETHForWeETHCall::SELECTOR, [0xef, 0x54, 0x59, 0x1d]);
    assert_eq!(IWeETH::wrapCall::SELECTOR, [0xea, 0x59, 0x8c, 0xb0]);
    assert_eq!(IWeETH::unwrapCall::SELECTOR, [0xde, 0x0e, 0x9a, 0x3e]);
    assert_eq!(IWeETHWithdrawAdapter::requestWithdrawCall::SELECTOR, [0xcc, 0xc1, 0x43, 0xb8]);
    assert_eq!(IWithdrawRequestNFT::claimWithdrawCall::SELECTOR, [0xb1, 0x3a, 0xce, 0xdd]);
    assert_eq!(IWithdrawRequestNFT::batchClaimWithdrawCall::SELECTOR, [0x24, 0xfc, 0xcd, 0xcf]);
    assert_eq!(IRedemptionManager::redeemEEthCall::SELECTOR, [0x6d, 0xcc, 0x07, 0x8e]);
    assert_eq!(ITeller::depositCall::SELECTOR, [0x0e, 0xfe, 0x6a, 0x8b]);
    assert_eq!(IBoringOnChainQueue::requestOnChainWithdrawWithPermitCall::SELECTOR, [0x58, 0x1b, 0x49, 0x20]);
    assert_eq!(IBoringOnChainQueue::cancelOnChainWithdrawCall::SELECTOR, [0x4a, 0x2d, 0xc5, 0xe4]);
}

// ---- Staking ----

#[test]
fn staking_eth_for_eeth() {
    let req = tx_value(LIQUIDITY_POOL, ILiquidityPool::deposit_0Call {}.abi_encode(), eth(1));
    let insp = etherfi().inspect(&req).unwrap();
    assert!(insp.simulate);
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&eth(1)));
    assert!(insp.expect.counterparties.contains(&LIQUIDITY_POOL));
    let ok = sim(&[
        (USER, Asset::Native, -i(eth(1))),
        (LIQUIDITY_POOL, Asset::Native, i(eth(1))),
        (USER, EETH_A, i(eth(1)) - I256::ONE),
    ]);
    assert!(decide(&req, &ok).is_ok());
    // No eETH back.
    let nothing = sim(&[(USER, Asset::Native, -i(eth(1))), (LIQUIDITY_POOL, Asset::Native, i(eth(1)))]);
    assert_eq!(decide(&req, &nothing).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // ETH diverted.
    let stolen = sim(&[(USER, Asset::Native, -i(eth(1))), (ATTACKER, Asset::Native, i(eth(1))), (USER, EETH_A, I256::ONE)]);
    assert_eq!(decide(&req, &stolen).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn stake_needs_eth_and_a_known_referral() {
    let no_eth = tx(LIQUIDITY_POOL, ILiquidityPool::deposit_0Call {}.abi_encode());
    assert_eq!(code(etherfi().inspect(&no_eth)), codes::VALUE);
    for r in [Address::ZERO, USER, PARTNER] {
        let req = tx_value(LIQUIDITY_POOL, ILiquidityPool::deposit_1Call { _referral: r }.abi_encode(), eth(1));
        assert!(etherfi().inspect(&req).is_ok(), "{r}");
    }
    let req = tx_value(LIQUIDITY_POOL, ILiquidityPool::deposit_1Call { _referral: ATTACKER }.abi_encode(), eth(1));
    assert_eq!(code(etherfi().inspect(&req)), "etherfi_unknown_referral");
}

#[test]
fn staking_for_weeth_through_the_deposit_adapter() {
    let req = tx_value(
        DEPOSIT_ADAPTER,
        IDepositAdapter::depositETHForWeETHCall { _referral: USER }.abi_encode(),
        eth(2),
    );
    let ok = sim(&[
        (USER, Asset::Native, -i(eth(2))),
        (LIQUIDITY_POOL, Asset::Native, i(eth(2))),
        (USER, WEETH_A, i(eth(1))),
        (DEPOSIT_ADAPTER, EETH_A, I256::ONE),
    ]);
    assert!(decide(&req, &ok).is_ok());
    // stETH with a permit: capped by the amount, referral checked.
    let st = |amount: U256, referral: Address| {
        tx(
            DEPOSIT_ADAPTER,
            IDepositAdapter::depositStETHForWeETHWithPermitCall {
                _amount: amount,
                _minOutAmount: amount,
                _referral: referral,
                _permit: permit_input(),
            }
            .abi_encode(),
        )
    };
    let insp = etherfi().inspect(&st(eth(3), Address::ZERO)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: STETH }), Some(&eth(3)));
    assert_eq!(code(etherfi().inspect(&st(eth(3), ATTACKER))), "etherfi_unknown_referral");
    // WETH and wstETH paths send no ETH.
    let weth = IDepositAdapter::depositWETHForWeETHCall { _amount: eth(1), _referral: USER }.abi_encode();
    assert!(etherfi().inspect(&tx(DEPOSIT_ADAPTER, weth.clone())).is_ok());
    assert_eq!(code(etherfi().inspect(&tx_value(DEPOSIT_ADAPTER, weth, eth(1)))), codes::VALUE);
}

#[test]
fn wrap_and_unwrap() {
    let wrap = tx(WEETH, IWeETH::wrapCall { _eETHAmount: eth(1) }.abi_encode());
    let insp = etherfi().inspect(&wrap).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&EETH_A), Some(&eth(1)));
    let ok = sim(&[(USER, EETH_A, -i(eth(1))), (WEETH, EETH_A, i(eth(1))), (USER, WEETH_A, i(eth(1)) / I256::try_from(2).unwrap())]);
    assert!(decide(&wrap, &ok).is_ok());
    let unwrap = tx(WEETH, IWeETH::unwrapCall { _weETHAmount: eth(1) }.abi_encode());
    let ok = sim(&[(USER, WEETH_A, -i(eth(1))), (WEETH, EETH_A, -i(eth(1))), (USER, EETH_A, i(eth(1)))]);
    assert!(decide(&unwrap, &ok).is_ok());
    // Unknown weETH function.
    assert_eq!(code(etherfi().inspect(&tx(WEETH, vec![0xde, 0xad, 0xbe, 0xef]))), codes::SELECTOR);
}

#[test]
fn stake_then_wrap_in_one_batch_needs_only_weeth_back() {
    let req = batch(&[
        (LIQUIDITY_POOL, ILiquidityPool::deposit_0Call {}.abi_encode(), eth(1)),
        (EETH, IERC20::approveCall { spender: WEETH, amount: eth(1) }.abi_encode(), U256::ZERO),
        (WEETH, IWeETH::wrapCall { _eETHAmount: eth(1) }.abi_encode(), U256::ZERO),
    ]);
    let ok = sim(&[
        (USER, Asset::Native, -i(eth(1))),
        (LIQUIDITY_POOL, Asset::Native, i(eth(1))),
        (USER, EETH_A, I256::ONE),
        (WEETH, EETH_A, i(eth(1)) - I256::ONE),
        (USER, WEETH_A, i(eth(1)) / I256::try_from(2).unwrap()),
    ]);
    assert!(decide(&req, &ok).is_ok());
}

// ---- Approvals and permits ----

#[test]
fn approvals_only_to_the_contract_each_token_is_used_with() {
    let approve = |token: Address, spender: Address| tx(token, IERC20::approveCall { spender, amount: U256::MAX }.abi_encode());
    for (token, spender) in [
        (EETH, WEETH),
        (EETH, LIQUIDITY_POOL),
        (EETH, REDEMPTION_MANAGER),
        (WEETH, WEETH_WITHDRAW_ADAPTER),
        (STETH, DEPOSIT_ADAPTER),
        (WETH, DEPOSIT_ADAPTER),
        (USDC, LIQUID_USD.vault),
        (LIQUID_ETH.vault, LIQUID_ETH.queue),
    ] {
        assert!(etherfi().inspect(&approve(token, spender)).is_ok(), "{token} -> {spender}");
    }
    assert_eq!(code(etherfi().inspect(&approve(EETH, ATTACKER))), codes::APPROVAL);
    // A spender of another token.
    assert_eq!(code(etherfi().inspect(&approve(USDC, LIQUID_ETH.vault))), codes::APPROVAL);
    // A token ether.fi doesn't use.
    let dai = address!("6B175474E89094C44Da98b954EedeAC495271d0F");
    assert_eq!(code(etherfi().inspect(&approve(dai, LIQUIDITY_POOL))), codes::CONTRACT);
    // Revocations are fine.
    let revoke = tx(EETH, IERC20::approveCall { spender: ATTACKER, amount: U256::ZERO }.abi_encode());
    assert!(etherfi().inspect(&revoke).is_ok());
}

fn permit(token: Address, chain: u64, owner: Address, spender: Address, deadline: u64) -> Request {
    let typed = json!({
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
        "domain": {"name":"x","version":"1","chainId":chain,"verifyingContract":token},
        "message": {"owner":owner,"spender":spender,"value":"1000","nonce":"0","deadline":deadline.to_string()}
    });
    request_on(chain, "eth_signTypedData_v4", json!([USER, typed.to_string()]))
}

#[test]
fn permits() {
    let ok = |token, spender| etherfi().inspect(&permit(token, 1, USER, spender, NOW + 3600));
    assert!(ok(EETH, WEETH).is_ok());
    assert!(ok(WEETH, WEETH_WITHDRAW_ADAPTER).is_ok());
    assert!(ok(STETH, DEPOSIT_ADAPTER).is_ok());
    assert!(ok(WSTETH, DEPOSIT_ADAPTER).is_ok());
    // Liquid withdraw: share permit for the queue, 3 days.
    assert!(etherfi().inspect(&permit(LIQUID_ETH.vault, 1, USER, LIQUID_ETH.queue, NOW + 3 * 86_400)).is_ok());
    assert_eq!(code(ok(EETH, ATTACKER)), codes::APPROVAL);
    // Someone else's permit.
    assert_eq!(code(etherfi().inspect(&permit(EETH, 1, ATTACKER, WEETH, NOW + 60))), codes::TYPED_DATA);
    // Too long.
    assert_eq!(code(etherfi().inspect(&permit(EETH, 1, USER, WEETH, NOW + 5 * 86_400))), codes::DEADLINE);
    // Another chain.
    assert_eq!(code(etherfi().inspect(&permit(EETH, 42161, USER, WEETH, NOW + 60))), codes::CHAIN);
    // Not an ether.fi token.
    let dai = address!("6B175474E89094C44Da98b954EedeAC495271d0F");
    assert_eq!(code(etherfi().inspect(&permit(dai, 1, USER, LIQUIDITY_POOL, NOW + 60))), codes::TYPED_DATA);
}

#[test]
fn other_typed_data_is_refused() {
    let typed = json!({
        "types": {"EIP712Domain": [{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
                  "Order": [{"name":"maker","type":"address"}]},
        "primaryType": "Order",
        "domain": {"chainId":1,"verifyingContract":LIQUIDITY_POOL},
        "message": {"maker": USER}
    });
    let req = request_on(1, "eth_signTypedData_v4", json!([USER, typed.to_string()]));
    assert_eq!(code(etherfi().inspect(&req)), codes::TYPED_DATA);
}

// ---- Withdrawals ----

#[test]
fn queued_withdrawals_belong_to_the_user() {
    let req = tx(LIQUIDITY_POOL, ILiquidityPool::requestWithdrawCall { recipient: USER, amount: eth(1) }.abi_encode());
    let insp = etherfi().inspect(&req).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&EETH_A), Some(&eth(1)));
    let nft = Asset::Erc721 { token: WITHDRAW_REQUEST_NFT, id: U256::from(7) };
    let ok = sim(&[(USER, EETH_A, -i(eth(1))), (WITHDRAW_REQUEST_NFT, EETH_A, i(eth(1))), (USER, nft, I256::ONE)]);
    assert!(decide(&req, &ok).is_ok());
    let no_nft = sim(&[(USER, EETH_A, -i(eth(1))), (WITHDRAW_REQUEST_NFT, EETH_A, i(eth(1)))]);
    assert_eq!(decide(&req, &no_nft).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // To someone else.
    let other = tx(LIQUIDITY_POOL, ILiquidityPool::requestWithdrawCall { recipient: ATTACKER, amount: eth(1) }.abi_encode());
    assert_eq!(code(etherfi().inspect(&other)), codes::RECIPIENT);
    let other = tx(
        LIQUIDITY_POOL,
        ILiquidityPool::requestWithdrawWithPermitCall { _owner: ATTACKER, _amount: eth(1), _permit: permit_input() }.abi_encode(),
    );
    assert_eq!(code(etherfi().inspect(&other)), codes::RECIPIENT);
    // From weETH.
    let w = |r| tx(WEETH_WITHDRAW_ADAPTER, IWeETHWithdrawAdapter::requestWithdrawCall { weETHAmount: eth(1), recipient: r }.abi_encode());
    assert_eq!(etherfi().inspect(&w(USER)).unwrap().expect.max_outflow.get(&WEETH_A), Some(&eth(1)));
    assert_eq!(code(etherfi().inspect(&w(ATTACKER))), codes::RECIPIENT);
}

#[test]
fn claims_pay_the_user() {
    let ids = vec![U256::from(1), U256::from(2)];
    let req = tx(WITHDRAW_REQUEST_NFT, IWithdrawRequestNFT::batchClaimWithdrawCall { tokenIds: ids }.abi_encode());
    let nft = |id: u64| Asset::Erc721 { token: WITHDRAW_REQUEST_NFT, id: U256::from(id) };
    let ok = sim(&[
        (USER, nft(1), -I256::ONE),
        (USER, nft(2), -I256::ONE),
        (WITHDRAW_REQUEST_NFT, Asset::Native, -i(eth(2))),
        (USER, Asset::Native, i(eth(2))),
    ]);
    assert!(decide(&req, &ok).is_ok());
    // Someone else's request: the contract pays its owner.
    let theirs = sim(&[(ATTACKER, nft(1), -I256::ONE), (WITHDRAW_REQUEST_NFT, Asset::Native, -i(eth(1))), (ATTACKER, Asset::Native, i(eth(1)))]);
    let single = tx(WITHDRAW_REQUEST_NFT, IWithdrawRequestNFT::claimWithdrawCall { tokenId: U256::from(1) }.abi_encode());
    assert_eq!(decide(&single, &theirs).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // Burning an NFT the calldata doesn't name.
    let other_nft = sim(&[(USER, nft(9), -I256::ONE), (USER, Asset::Native, i(eth(1))), (WITHDRAW_REQUEST_NFT, Asset::Native, -i(eth(1)))]);
    assert_eq!(decide(&single, &other_nft).unwrap_err().code, codes::UNEXPECTED_FLOW);
    let empty = tx(WITHDRAW_REQUEST_NFT, IWithdrawRequestNFT::batchClaimWithdrawCall { tokenIds: vec![] }.abi_encode());
    assert_eq!(code(etherfi().inspect(&empty)), codes::MALFORMED);
}

#[test]
fn instant_redemptions() {
    let redeem = |receiver, output| tx(REDEMPTION_MANAGER, IRedemptionManager::redeemEEthCall { eEthAmount: eth(10), receiver, outputToken: output }.abi_encode());
    assert!(etherfi().inspect(&redeem(USER, NATIVE)).is_ok());
    assert!(etherfi().inspect(&redeem(USER, STETH)).is_ok());
    assert_eq!(code(etherfi().inspect(&redeem(ATTACKER, NATIVE))), codes::RECIPIENT);
    assert_eq!(code(etherfi().inspect(&redeem(USER, USDC))), "etherfi_unknown_output");
    let req = redeem(USER, NATIVE);
    let with_fee = |fee: U256, out: U256| {
        sim(&[
            (USER, EETH_A, -i(eth(10))),
            (TREASURY, EETH_A, i(fee)),
            (LIQUIDITY_POOL, Asset::Native, -i(out)),
            (USER, Asset::Native, i(out)),
        ])
    };
    // 0.3% fee, half to the treasury.
    let fee = eth(10) * U256::from(15) / U256::from(10_000);
    assert!(decide(&req, &with_fee(fee, eth(10) - fee * U256::from(2))).is_ok());
    // A 10% cut.
    assert_eq!(decide(&req, &with_fee(eth(1), eth(9))).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // Nothing back.
    assert_eq!(decide(&req, &sim(&[(USER, EETH_A, -i(eth(10)))])).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

// ---- Liquid vaults ----

#[test]
fn liquid_deposits() {
    let eth_in = tx_value(LIQUID_ETH.teller, ITeller::depositCall { depositAsset: NATIVE, depositAmount: U256::ZERO, minimumMint: U256::ZERO }.abi_encode(), eth(5));
    let insp = etherfi().inspect(&eth_in).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&eth(5)));
    assert!(insp.expect.transit.contains(&LIQUID_ETH.teller));
    let shares = Asset::Erc20 { token: LIQUID_ETH.vault };
    let ok = sim(&[
        (USER, Asset::Native, -i(eth(5))),
        (WETH, Asset::Native, i(eth(5))),
        (LIQUID_ETH.vault, Asset::Erc20 { token: WETH }, i(eth(5))),
        (USER, shares, i(eth(4))),
    ]);
    assert!(decide(&eth_in, &ok).is_ok());
    let no_shares = sim(&[(USER, Asset::Native, -i(eth(5))), (WETH, Asset::Native, i(eth(5))), (LIQUID_ETH.vault, Asset::Erc20 { token: WETH }, i(eth(5)))]);
    assert_eq!(decide(&eth_in, &no_shares).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // USDC into Liquid USD, but not into Liquid ETH.
    let usdc = |teller| tx(teller, ITeller::depositCall { depositAsset: USDC, depositAmount: U256::from(1_000_000), minimumMint: U256::ZERO }.abi_encode());
    assert_eq!(
        etherfi().inspect(&usdc(LIQUID_USD.teller)).unwrap().expect.max_outflow.get(&Asset::Erc20 { token: USDC }),
        Some(&U256::from(1_000_000))
    );
    assert_eq!(code(etherfi().inspect(&usdc(LIQUID_ETH.teller))), "etherfi_unknown_asset");
    // ETH sent with a token deposit.
    let dual = tx_value(LIQUID_USD.teller, ITeller::depositCall { depositAsset: USDC, depositAmount: U256::from(1), minimumMint: U256::ZERO }.abi_encode(), eth(1));
    assert_eq!(code(etherfi().inspect(&dual)), codes::VALUE);
    // Bridging deposits are refused.
    assert_eq!(code(etherfi().inspect(&tx(LIQUID_ETH.teller, vec![0xca, 0xb7, 0x16, 0xe8, 0]))), codes::SELECTOR);
}

#[test]
fn liquid_withdraw_requests() {
    let req = |asset, discount: u16, secs: u32| {
        tx(
            LIQUID_ETH.queue,
            IBoringOnChainQueue::requestOnChainWithdrawCall {
                assetOut: asset,
                amountOfShares: 1_000,
                discount,
                secondsToDeadline: alloy::primitives::Uint::from(secs),
            }
            .abi_encode(),
        )
    };
    let insp = etherfi().inspect(&req(WEETH, 0, 259_200)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: LIQUID_ETH.vault }), Some(&U256::from(1_000)));
    assert_eq!(code(etherfi().inspect(&req(USDC, 0, 259_200))), "etherfi_unknown_asset");
    assert_eq!(code(etherfi().inspect(&req(WEETH, 500, 259_200))), "etherfi_discount");
    assert_eq!(code(etherfi().inspect(&req(WEETH, 0, 60 * 86_400))), codes::DEADLINE);
    let request = |user| OnChainWithdraw {
        nonce: alloy::primitives::Uint::from(1),
        user,
        assetOut: WEETH,
        amountOfShares: 1_000,
        amountOfAssets: 1_000,
        creationTime: alloy::primitives::Uint::from(NOW),
        secondsToMaturity: alloy::primitives::Uint::from(3600),
        secondsToDeadline: alloy::primitives::Uint::from(259_200),
    };
    let cancel = |user| tx(LIQUID_ETH.queue, IBoringOnChainQueue::cancelOnChainWithdrawCall { request: request(user) }.abi_encode());
    assert!(etherfi().inspect(&cancel(USER)).is_ok());
    assert_eq!(code(etherfi().inspect(&cancel(ATTACKER))), codes::RECIPIENT);
}

#[test]
fn unknown_contracts_and_chains_are_refused() {
    assert_eq!(code(etherfi().inspect(&tx(ATTACKER, vec![1, 2, 3, 4]))), codes::CONTRACT);
    let l2 = request_on(
        42161,
        "eth_sendTransaction",
        json!([{ "from": USER, "to": LIQUIDITY_POOL, "data": "0xd0e30db0", "value": "0x1" }]),
    );
    assert_eq!(code(etherfi().inspect(&l2)), codes::CHAIN);
    assert_eq!(etherfi().chains(), vec![1]);
}
