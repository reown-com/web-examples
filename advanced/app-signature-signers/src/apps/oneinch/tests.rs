//! Static (no RPC) tests of the 1inch policy. Fork tests against real transactions are in
//! `tests/fork_oneinch.rs`. The real calldata below runs through `inspect` here too, so the
//! decoders are checked against what app.1inch.io actually sends.

use {
    super::{
        Checks, Config, OneInch, Receive,
        addresses::{ESCROW_FACTORY, FUSION_SETTLEMENT, NATIVE_ORDER_FACTORY, ROUTER_V6, TRUE_ERC20},
        orders::{INativeOrderFactory, Order},
        router::{IAggregationRouterV6 as R, SwapDescription},
    },
    crate::{
        abi::IERC20,
        chains::PERMIT2,
        policy::{AppPolicy, Inspection, codes},
        request::{self, Request, WcMessage},
        simulate::{Asset, SimulationResult},
    },
    alloy::{
        primitives::{Address, Bytes, I256, U256, address, hex},
        sol_types::SolCall,
    },
    serde_json::{Value, json},
    std::collections::BTreeMap,
};

const USER: Address = address!("1111111111111111111111111111111111111111");
const ATTACKER: Address = address!("5555555555555555555555555555555555555555");
const POOL: Address = address!("2222222222222222222222222222222222222222");
const EXECUTOR: Address = address!("3333333333333333333333333333333333333333");
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
const NOW: u64 = 1_800_000_000;

/// Real Ethereum mainnet router v6 transactions (blocks 26601991-26602718): name, hash, from,
/// value (wei), calldata, block timestamp.
const REAL: &[(&str, &str, &str, u128, &str, u64)] = &[
    ("unoswap (Uniswap v3 pool)", "0x2fda60a55b7eba272a32d4449d02989af945916a50e3440373030221889d8b02", "0x1F4580508AA383C9Eb5C79C31A4d3B94817a58De", 0, "0x83800a8e0000000000000000000000004c9edd5852cd905f086c759e8383e09bff1e68b30000000000000000000000000000000000000000000000003dc41011b5d4c000000000000000000000000000000000000000000000000000000000000043b12f288000000000000000000000e6d7ebb9f1a9519dc06d557e03c522d53520e76a558dfd2c2a6f45f2", 1796939123),
    ("unoswap2", "0x562cdef05a6099995fec55fb853d96bcb08854e47955ed4813260f1f216cdec4", "0xCC2De005c035C534BED4E0fA73138B52c9C22697", 0, "0x8770ba91000000000000000000000000a0b86991c6218b36c1d19d4a2e9eb0ce3606eb4800000000000000000000000000000000000000000000000000000000120e055f0000000000000000000000000000000000000000000000000c4352e53cf3db0120800000000000000000000088e6a0c2ddd26feeb64f039a2c41296fcb3f564000000000000000000000000014c10b4bdccd9d3f8940fb79e0ee00121391d6de", 1796936435),
    ("unoswapTo2 to a third party", "0x6fdd3f5c4c476afbc6f8fcfae10b4bea4c6ef924813d6bf7e18296f1e8a0bc07", "0xB6Ff6531094D36c0F5b79d85836f2805993C1653", 0, "0xea76dddf0000000000000000000000000fe4b65be3215098a599512ba28ffae10a34fc3e000000000000000000000000dac17f958d2ee523a2206206994597c13d831ec7000000000000000000000000000000000000000000000000000000000098968000000000000000000000000000000000000000000000009696264701daaf9888280000000000000000000000c7bbec68d12a0d1830360f8ec58fa599ba1b0e9b00000000000000003b6d03400e85fb1be698e777f2185350b4a52e5ee8df51a63da21ccae7f55324", 1796936087),
    ("permitAndCall (DAI permit, swap)", "0x906c7c4be9acf9df62ecd14119e58cebe044e5d726a380a6ea7a271f911dafb8", "0x2568e12cC00Af3A88D2883504851c31C6AC72c89", 0, "0x5816d7230000000000000000000000000000000000000000000000000000000000000040000000000000000000000000000000000000000000000000000000000000018000000000000000000000000000000000000000000000000000000000000001146b175474e89094c44da98b954eedeac495271d0f0000000000000000000000002568e12cc00af3a88d2883504851c31c6ac72c89000000000000000000000000111111125421ca6dc452d289314280a0f8842a650000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000006b1c66990000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000001bb414102f5f982e71f37cfbe75067b0fe8ec3032e1277b84e8bd6e40cc01c574d3e1575139d5b9c21740aee5173bd75f76c8e24c97cba42ce86d475b4edcbbb59000000000000000000000000000000000000000000000000000000000000000000000000000000000000024407ed2379000000000000000000000000111117da07cd15dd3d6e0919d3503fec3242ca110000000000000000000000006b175474e89094c44da98b954eedeac495271d0f000000000000000000000000dac17f958d2ee523a2206206994597c13d831ec7000000000000000000000000111117da07cd15dd3d6e0919d3503fec3242ca110000000000000000000000002568e12cc00af3a88d2883504851c31c6ac72c8900000000000000000000000000000000000000000000009feb795a3aea58000000000000000000000000000000000000000000000000000000000000afc1a2f90000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000012000000000000000000000000000000000000000000000000000000000000000f90000000000000000000000000000000000000000000000000000db00007051203225737a9bbb6473cb4a45b7244aca2befdb276a6b175474e89094c44da98b954eedeac495271d0f0024f2c07aae000000000000000000000000111117da07cd15dd3d6e0919d3503fec3242ca11000000000000000000000000000000000000000000000000000000000000000002a0000000000000000000000000000000000000000000000000000000000000000148c9503380dac17f958d2ee523a2206206994597c13d831ec7dc035d45d973e3ec169d2276ddab16f1e407384f0000050000010000111111125421ca6dc452d289314280a0f8842a6500000000000000000000000000000000000000000000000000000000000000000000003845f5d1e7f553244a82836d", 1796937011),
    ("permitAndCall 2", "0xa5b16bc38bf64bedb3cf584854fc063f20000ba7d0c33717c4720f03e964b843", "0x75c030008c85BBFbCbDf87F54AAb22B1414Df559", 0, "0x5816d7230000000000000000000000000000000000000000000000000000000000000040000000000000000000000000000000000000000000000000000000000000016000000000000000000000000000000000000000000000000000000000000000f4a0b86991c6218b36c1d19d4a2e9eb0ce3606eb4800000000000000000000000075c030008c85bbfbcbdf87f54aab22b1414df559000000000000000000000000111111125421ca6dc452d289314280a0f8842a65ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff000000000000000000000000000000000000000000000000000000006b1c58f2000000000000000000000000000000000000000000000000000000000000001b11d27cafe87539d39788418d70f011401cb37c17b222bbdfbd0cd41eece145220838872050e2694e9f55454abb0e75b0ad7e5faf026b851db88a94fd48d2bce5000000000000000000000000000000000000000000000000000000000000000000000000000000000000008483800a8e000000000000000000000000a0b86991c6218b36c1d19d4a2e9eb0ce3606eb48000000000000000000000000000000000000000000000000000000000007a12000000000000000000000000000000000000000000000000000013181b28f59a118800000000000003b6d0340b4e16d0168e52d35cacd2c6185b44281ec28c9dc0000000000000000000000000000000000000000000000000000000090639501e7f553244a82836d", 1796933531),
    ("swap token for ETH", "0x6ec6afe23c265a3ea7010164aa9c92a65281e0a51e915f7d8093288fcc175446", "0x6C5dE30952D911Ef46647dCd29996bf3cf5a6E4e", 0, "0x07ed2379000000000000000000000000111117da07cd15dd3d6e0919d3503fec3242ca110000000000000000000000004c11249814f11b9346808179cf06e71ac328c1b5000000000000000000000000eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee000000000000000000000000111117da07cd15dd3d6e0919d3503fec3242ca110000000000000000000000006c5de30952d911ef46647dcd29996bf3cf5a6e4e00000000000000000000000000000000000000000000000394d203be5d95e000000000000000000000000000000000000000000000000000002ebb8fcf91a9a700000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000120000000000000000000000000000000000000000000000000000000000000013900000000000000000000000000000000000000011b0001050000c900004e00a0744c8c094c11249814f11b9346808179cf06e71ac328c1b5cd6b980029e6e6e0733ac8ec3e02be9410d09799000000000000000000000000000000000000000000000000024ac3d96f980e000c204c11249814f11b9346808179cf06e71ac328c1b59081b50bad8beefac48cc616694c26b027c559bb6ae4071198000000039081b50bad8beefac48cc616694c26b027c559bb000000000000000000000000000000000000000000000000002ebb8f000000004c11249814f11b9346808179cf06e71ac328c1b54101c02aaa39b223fe8d0a0e5c4f27ead9083c756cc200042e1a7d4d0000000000000000000000000000000000000000000000000000000000000000c061111111125421ca6dc452d289314280a0f8842a650000000000000076a49c952a6f45f2", 1796940815),
    ("swap 2", "0x62518bbfbdffa238e00c6cd1b3ba9e0aed032087462e42dabebe1cbb376830b8", "0xB0F304E6e5b19E517AD934c04dEbf12E870dAdDd", 0, "0x07ed2379000000000000000000000000111117da07cd15dd3d6e0919d3503fec3242ca110000000000000000000000002260fac5e5542a773aa44fbcfedf7c193bc2c599000000000000000000000000cbb7c0000ab88b473b1f5afd9ef808440eed33bf000000000000000000000000111117da07cd15dd3d6e0919d3503fec3242ca11000000000000000000000000b0f304e6e5b19e517ad934c04debf12e870daddd0000000000000000000000000000000000000000000000000000000005f62dbe0000000000000000000000000000000000000000000000000000000005f6d6610000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000012000000000000000000000000000000000000000000000000000000000000001a10000000000000000000000000000000000000000000001830001550000f500a0c9e75c4800000000000000000000000000000046001500090000000000000000000000000000000000000000000000bd00006e000037008048c95033012260fac5e5542a773aa44fbcfedf7c193bc2c599cbb7c0000ab88b473b1f5afd9ef808440eed33bf0000640000010000008048c95033012260fac5e5542a773aa44fbcfedf7c193bc2c599cbb7c0000ab88b473b1f5afd9ef808440eed33bf000032000001000002a00000000000000000000000000000000000000000000000000000000004224f4fee63c1e501e8f7c89c5efa061e340f2d2f206ec78fd8f7e1242260fac5e5542a773aa44fbcfedf7c193bc2c59900a0cd211e1ecbb7c0000ab88b473b1f5afd9ef808440eed33bf0000000000000000000000000000000000000000000000000000000005f72492000000000000000000000000000000d332643c8b6ff2eb679f0a69c98af2aab62260ba247cb380a06c4eca27cbb7c0000ab88b473b1f5afd9ef808440eed33bf111111125421ca6dc452d289314280a0f8842a6500000000000000000000000000000000000000000000000000000000000000f50f49b3d1f115cb", 1796940791),
    ("swap ETH for token", "0xe6f454f7d12dbc63a3a4f14c294715b9c987051cd70ed54268e91550bfae84fc", "0x3567F4C48dfc96e91c84a37440BD59bB3737e648", 210000000000000000, "0x07ed2379000000000000000000000000111117da07cd15dd3d6e0919d3503fec3242ca11000000000000000000000000eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee000000000000000000000000d7efb00d12c2c13131fd319336fdf952525da2af000000000000000000000000111117da07cd15dd3d6e0919d3503fec3242ca110000000000000000000000003567f4c48dfc96e91c84a37440bd59bb3737e64800000000000000000000000000000000000000000000000002ea11e32ad50000000000000000000000000000000000000000000000000000000000007b584ac60000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000012000000000000000000000000000000000000000000000000000000000000000e90000000000000000000000000000000000000000000000cb00006800004e00a0744c8c090000000000000000000000000000000000000000b1f05c103cdd519e9f9785cda23c03635a598be4000000000000000000000000000000000000000000000000001069dd92dcc0004041c02aaa39b223fe8d0a0e5c4f27ead9083c756cc2d0e30db002a0000000000000000000000000000000000000000000000000000000007b584a00ee63c1e581464bd7e6718a815c20a5ad529003d7a93a9676b3c02aaa39b223fe8d0a0e5c4f27ead9083c756cc2111111125421ca6dc452d289314280a0f8842a6500000000000000000000000000000000000000000000000a6ed5432df1ec3e", 1796940767),
    ("cancelOrder", "0xcd9f3353f79add29398a9528aaf93d58fa6be24d8ebbcf724a5093f931ef1c18", "0xC7C44A5B8c80d57674dD95CbcF567f8dcfac892a", 0, "0xb68fb020400000000000000000000000000000000000000000000000000000000000000041eaf0abef821dd801e2f240bf998064d45ef3819d6161087946a1ee20811c56", 1796940815),
    ("increaseEpoch", "0xf339df0c53ca46e375a251cd4d722991e3ccc9325e2a717bb3f043c3c15a1bdf", "0xc1f12844237308BD1a39a00A9B6419eE67FAdc5d", 0, "0xc3cf80430000000000000000000000000000000000000000000000000000000000000000", 1796940599),
    ("cancelOrders", "0x7809029e280a528dac01415e14542cb9f2c2a00b5cfb03d5aebafe34eea36550", "0x7924797110EC20C4508039F8C1B0964a1dd479a5", 0, "0x89e7c65000000000000000000000000000000000000000000000000000000000000000400000000000000000000000000000000000000000000000000000000000000080000000000000000000000000000000000000000000000000000000000000000140000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001fbf84fc2f60491c0dccda652b1c88ecae3e16bee381a812b7a8810a04a8c8d4e", 1796932079),
];

fn oneinch() -> OneInch {
    OneInch { cfg: Config::default() }
}

fn request_at(method: &str, params: Value, now: u64) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), now).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx_from(from: Address, to: Address, data: impl Into<Bytes>, value: U256, now: u64) -> Request {
    request_at(
        "eth_sendTransaction",
        json!([{ "from": from, "to": to, "data": data.into(), "value": format!("0x{value:x}") }]),
        now,
    )
}

fn tx(to: Address, data: impl Into<Bytes>, value: u64) -> Request {
    tx_from(USER, to, data, U256::from(value), NOW)
}

fn real(name: &str) -> (Address, U256, Vec<u8>, u64) {
    let (_, _, from, value, data, ts) = REAL.iter().find(|r| r.0 == name).unwrap();
    (from.parse().unwrap(), U256::from(*value), hex::decode(data).unwrap(), *ts)
}

#[test]
fn selectors_match_the_deployed_router() {
    // The selectors of the real calldata below, as the router's ABI names them.
    assert_eq!(R::unoswapCall::SELECTOR, hex!("83800a8e"));
    assert_eq!(R::unoswap2Call::SELECTOR, hex!("8770ba91"));
    assert_eq!(R::unoswapTo2Call::SELECTOR, hex!("ea76dddf"));
    assert_eq!(R::swapCall::SELECTOR, hex!("07ed2379"));
    assert_eq!(R::permitAndCallCall::SELECTOR, hex!("5816d723"));
    assert_eq!(R::cancelOrderCall::SELECTOR, hex!("b68fb020"));
    assert_eq!(R::increaseEpochCall::SELECTOR, hex!("c3cf8043"));
}

#[test]
fn real_router_transactions_are_inspected() {
    for (name, hash, ..) in REAL.iter().filter(|r| !r.0.contains("third party")) {
        let (from, value, data, ts) = real(name);
        let insp = oneinch().inspect(&tx_from(from, ROUTER_V6, data, value, ts));
        assert!(insp.is_ok(), "{name} ({hash}): {:?}", insp.err());
        assert!(insp.unwrap().simulate);
    }
}

#[test]
fn a_unoswap_paid_to_someone_else_is_refused() {
    // A real unoswapTo2 that pays an address other than its sender: refused.
    let (from, value, data, ts) = real("unoswapTo2 to a third party");
    let err = oneinch().inspect(&tx_from(from, ROUTER_V6, data.clone(), value, ts)).unwrap_err();
    assert_eq!(err.code, codes::RECIPIENT);
    // The same calldata, sent by its recipient, is a swap to yourself (v3 hop, then v2 hop).
    let mut c = R::unoswapTo2Call::abi_decode(&data).unwrap();
    let to = super::router::low_address(c.to);
    let insp = oneinch().inspect(&tx_from(to, ROUTER_V6, data, value, ts)).unwrap();
    let checks: Checks = serde_json::from_value(insp.app_data).unwrap();
    assert_eq!(checks.pools.len(), 2);
    // And redirected to an attacker, it is refused again.
    c.to = U256::from_be_slice(ATTACKER.as_slice());
    let err = oneinch().inspect(&tx_from(to, ROUTER_V6, c.abi_encode(), value, ts)).unwrap_err();
    assert_eq!(err.code, codes::RECIPIENT);
}

#[test]
fn unknown_unoswap_protocols_are_refused() {
    let (from, value, data, ts) = real("unoswap (Uniswap v3 pool)");
    let mut c = R::unoswapCall::abi_decode(&data).unwrap();
    c.dex |= U256::from(7) << 253;
    let err = oneinch().inspect(&tx_from(from, ROUTER_V6, c.abi_encode(), value, ts)).unwrap_err();
    assert_eq!(err.code, codes::MALFORMED);
}

#[test]
fn a_generic_swap_paid_to_someone_else_is_refused() {
    let (from, value, data, ts) = real("swap token for ETH");
    let mut c = R::swapCall::abi_decode(&data).unwrap();
    c.desc.dstReceiver = ATTACKER;
    let err = oneinch().inspect(&tx_from(from, ROUTER_V6, c.abi_encode(), value, ts)).unwrap_err();
    assert_eq!(err.code, codes::RECIPIENT);
}

#[test]
fn executors_are_allowlisted_when_configured() {
    let (from, value, data, ts) = real("swap token for ETH");
    let mut p = oneinch();
    p.cfg.executors.insert(EXECUTOR);
    let err = p.inspect(&tx_from(from, ROUTER_V6, data, value, ts)).unwrap_err();
    assert_eq!(err.code, "oneinch_unknown_executor");
}

#[test]
fn eth_swaps_must_send_the_amount() {
    let (from, value, data, ts) = real("swap ETH for token");
    let err = oneinch().inspect(&tx_from(from, ROUTER_V6, data, value + U256::from(1), ts)).unwrap_err();
    assert_eq!(err.code, codes::VALUE);
}

#[test]
fn permits_inside_permit_and_call_must_be_yours_for_the_router() {
    let (from, value, data, ts) = real("permitAndCall (DAI permit, swap)");
    let c = R::permitAndCallCall::abi_decode(&data).unwrap();
    // DAI permit: token ‖ holder, spender, nonce, expiry, allowed, v, r, s. Point the spender
    // elsewhere.
    let mut permit = c.permit.to_vec();
    permit[20 + 32 + 12..20 + 64].copy_from_slice(ATTACKER.as_slice());
    let tampered = R::permitAndCallCall { permit: permit.into(), action: c.action.clone() };
    let err = oneinch().inspect(&tx_from(from, ROUTER_V6, tampered.abi_encode(), value, ts)).unwrap_err();
    assert_eq!(err.code, codes::APPROVAL);
    // The action must be a swap.
    let cancel = R::increaseEpochCall { series: alloy::primitives::Uint::from(0) }.abi_encode();
    let wrapped = R::permitAndCallCall { permit: c.permit, action: cancel.into() };
    let err = oneinch().inspect(&tx_from(from, ROUTER_V6, wrapped.abi_encode(), value, ts)).unwrap_err();
    assert_eq!(err.code, codes::SELECTOR);
}

#[test]
fn clipper_trades_pay_you_before_the_quote_expires() {
    let call = |to: Address, good_until: u64| {
        R::clipperSwapToCall {
            clipperExchange: POOL,
            recipient: to,
            srcToken: U256::from_be_slice(USDC.as_slice()),
            dstToken: WETH,
            inputAmount: U256::from(1_000_000),
            outputAmount: U256::from(400_000_000_000_000u64),
            goodUntil: U256::from(good_until),
            r: Default::default(),
            vs: Default::default(),
        }
        .abi_encode()
    };
    let insp = oneinch().inspect(&tx(ROUTER_V6, call(USER, NOW + 60), 0)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: USDC }), Some(&U256::from(1_000_000)));
    assert_eq!(oneinch().inspect(&tx(ROUTER_V6, call(ATTACKER, NOW + 60), 0)).unwrap_err().code, codes::RECIPIENT);
    assert_eq!(oneinch().inspect(&tx(ROUTER_V6, call(USER, NOW - 1), 0)).unwrap_err().code, codes::DEADLINE);
}

#[test]
fn taking_other_peoples_orders_is_refused() {
    let fill = hex::decode(&REAL[0].4[..10]).unwrap();
    let mut data = R::cancelOrderCall { makerTraits: U256::ZERO, orderHash: Default::default() }.abi_encode();
    // fillOrder((...),bytes32,bytes32,uint256,uint256): 0x9fda64bd.
    data[..4].copy_from_slice(&hex!("9fda64bd"));
    assert_eq!(oneinch().inspect(&tx(ROUTER_V6, data, 0)).unwrap_err().code, codes::SELECTOR);
    assert_eq!(fill.len(), 4);
}

#[test]
fn approvals_only_to_the_router_or_permit2() {
    let approve = |spender| IERC20::approveCall { spender, amount: U256::MAX }.abi_encode();
    assert!(oneinch().inspect(&tx(USDC, approve(ROUTER_V6), 0)).is_ok());
    assert!(oneinch().inspect(&tx(USDC, approve(PERMIT2), 0)).is_ok());
    assert_eq!(oneinch().inspect(&tx(USDC, approve(ATTACKER), 0)).unwrap_err().code, codes::APPROVAL);
    // A revocation is always fine.
    let revoke = IERC20::approveCall { spender: ATTACKER, amount: U256::ZERO }.abi_encode();
    assert!(oneinch().inspect(&tx(USDC, revoke, 0)).is_ok());
    // Permit2 allowances only for the router.
    let p2 = |spender| crate::abi::IPermit2::approveCall { token: USDC, spender, amount: alloy::primitives::Uint::MAX, expiration: alloy::primitives::Uint::from(NOW + 60) }.abi_encode();
    assert!(oneinch().inspect(&tx(PERMIT2, p2(ROUTER_V6), 0)).is_ok());
    assert_eq!(oneinch().inspect(&tx(PERMIT2, p2(ATTACKER), 0)).unwrap_err().code, codes::APPROVAL);
}

// ---- Orders ------------------------------------------------------------------------------------

const HAS_EXTENSION: u32 = 249;
const POST_INTERACTION: u32 = 251;
const PRE_INTERACTION: u32 = 252;

fn traits(expiration: u64, flags: &[u32]) -> U256 {
    let mut t = U256::from(expiration) << 80;
    for f in flags {
        t |= U256::from(1) << *f;
    }
    t
}

fn order_json(maker: Address, receiver: Address, taker_asset: Address, traits: U256) -> Value {
    json!({
        "salt": "12345", "maker": maker, "receiver": receiver, "makerAsset": USDC, "takerAsset": taker_asset,
        "makingAmount": "1000000", "takingAmount": "400000000000000", "makerTraits": traits.to_string()
    })
}

fn order_request(message: Value, verifying: Address, name: &str) -> Request {
    let typed = json!({
        "types": {
            "EIP712Domain": [{"name":"name","type":"string"},{"name":"version","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
            "Order": [{"name":"salt","type":"uint256"},{"name":"maker","type":"address"},{"name":"receiver","type":"address"},{"name":"makerAsset","type":"address"},{"name":"takerAsset","type":"address"},{"name":"makingAmount","type":"uint256"},{"name":"takingAmount","type":"uint256"},{"name":"makerTraits","type":"uint256"}]
        },
        "domain": {"name": name, "version": "6", "chainId": 1, "verifyingContract": verifying},
        "primaryType": "Order",
        "message": message
    });
    request_at("eth_signTypedData_v4", json!([USER, typed.to_string()]), NOW)
}

fn order(maker: Address, receiver: Address, taker_asset: Address, traits: U256) -> Request {
    order_request(order_json(maker, receiver, taker_asset, traits), ROUTER_V6, "1inch Aggregation Router")
}

fn fusion() -> U256 {
    traits(NOW + 600, &[HAS_EXTENSION, POST_INTERACTION])
}

#[test]
fn limit_orders_by_you_for_you() {
    let limit = traits(NOW + 7 * 86400, &[]);
    assert!(oneinch().inspect(&order(USER, Address::ZERO, WETH, limit)).is_ok());
    assert!(oneinch().inspect(&order(USER, USER, WETH, limit)).is_ok());
    assert_eq!(oneinch().inspect(&order(ATTACKER, USER, WETH, limit)).unwrap_err().code, codes::RECIPIENT);
    assert_eq!(oneinch().inspect(&order(USER, ATTACKER, WETH, limit)).unwrap_err().code, codes::RECIPIENT);
}

#[test]
fn orders_must_expire_within_bounds() {
    assert_eq!(oneinch().inspect(&order(USER, USER, WETH, traits(0, &[]))).unwrap_err().code, codes::DEADLINE);
    assert_eq!(oneinch().inspect(&order(USER, USER, WETH, traits(NOW + 400 * 86400, &[]))).unwrap_err().code, codes::DEADLINE);
    // Fusion orders are short-lived.
    let long = traits(NOW + 2 * 86400, &[HAS_EXTENSION, POST_INTERACTION]);
    assert_eq!(oneinch().inspect(&order(USER, USER, WETH, long)).unwrap_err().code, codes::DEADLINE);
}

#[test]
fn fusion_orders_and_their_hidden_receivers() {
    assert!(oneinch().inspect(&order(USER, Address::ZERO, WETH, fusion())).is_ok());
    // With fees, the receiver is the settlement extension and the real one is hidden: refused
    // unless switched on.
    let fees = order(USER, FUSION_SETTLEMENT, WETH, fusion());
    assert_eq!(oneinch().inspect(&fees).unwrap_err().code, codes::RECIPIENT);
    let mut p = oneinch();
    p.cfg.allow_hidden_receiver = true;
    assert!(p.inspect(&fees).is_ok());
    // A settlement receiver only makes sense with an extension.
    assert_eq!(p.inspect(&order(USER, FUSION_SETTLEMENT, WETH, traits(NOW + 600, &[]))).unwrap_err().code, codes::RECIPIENT);
    // Extension orders can be switched off.
    p.cfg.sign_extension_orders = false;
    assert_eq!(p.inspect(&order(USER, USER, WETH, fusion())).unwrap_err().code, "oneinch_extension_order");
    // Pre-interactions are never signed.
    let pre = traits(NOW + 600, &[HAS_EXTENSION, POST_INTERACTION, PRE_INTERACTION]);
    assert_eq!(oneinch().inspect(&order(USER, USER, WETH, pre)).unwrap_err().code, "oneinch_pre_interaction");
}

#[test]
fn fusion_plus_orders_pay_you_on_the_destination() {
    assert!(oneinch().inspect(&order(USER, Address::ZERO, TRUE_ERC20, fusion())).is_ok());
    assert_eq!(oneinch().inspect(&order(USER, ATTACKER, TRUE_ERC20, fusion())).unwrap_err().code, codes::RECIPIENT);
    // The escrow factory isn't a receiver for a cross-chain order.
    assert_eq!(oneinch().inspect(&order(USER, ESCROW_FACTORY, TRUE_ERC20, fusion())).unwrap_err().code, codes::RECIPIENT);
    // Without its extension a cross-chain order can't settle.
    let bare = traits(NOW + 600, &[]);
    assert_eq!(oneinch().inspect(&order(USER, USER, TRUE_ERC20, bare)).unwrap_err().code, codes::CROSS_CHAIN);
}

#[test]
fn orders_for_another_contract_or_type_are_refused() {
    let m = order_json(USER, USER, WETH, fusion());
    assert_eq!(oneinch().inspect(&order_request(m.clone(), ATTACKER, "1inch Aggregation Router")).unwrap_err().code, codes::TYPED_DATA);
    assert_eq!(oneinch().inspect(&order_request(m, ROUTER_V6, "1inch Limit Order Protocol")).unwrap_err().code, codes::TYPED_DATA);
}

#[test]
fn native_orders_send_exactly_the_making_amount() {
    let o = |receiver: Address| Order {
        salt: U256::from(1),
        maker: U256::from_be_slice(USER.as_slice()),
        receiver: U256::from_be_slice(receiver.as_slice()),
        makerAsset: U256::from_be_slice(WETH.as_slice()),
        takerAsset: U256::from_be_slice(USDC.as_slice()),
        makingAmount: U256::from(1_000),
        takingAmount: U256::from(1),
        makerTraits: fusion(),
    };
    let create = |o| INativeOrderFactory::createCall { makerOrder: o }.abi_encode();
    let insp = oneinch().inspect(&tx(NATIVE_ORDER_FACTORY, create(o(USER)), 1_000)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&U256::from(1_000)));
    assert_eq!(oneinch().inspect(&tx(NATIVE_ORDER_FACTORY, create(o(USER)), 999)).unwrap_err().code, codes::VALUE);
    assert_eq!(oneinch().inspect(&tx(NATIVE_ORDER_FACTORY, create(o(ATTACKER)), 1_000)).unwrap_err().code, codes::RECIPIENT);
}

#[test]
fn erc20_permits_only_for_the_router() {
    let permit = |spender: Address| {
        let typed = json!({
            "types": {
                "EIP712Domain": [{"name":"name","type":"string"},{"name":"version","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
                "Permit": [{"name":"owner","type":"address"},{"name":"spender","type":"address"},{"name":"value","type":"uint256"},{"name":"nonce","type":"uint256"},{"name":"deadline","type":"uint256"}]
            },
            "domain": {"name": "USD Coin", "version": "2", "chainId": 1, "verifyingContract": USDC},
            "primaryType": "Permit",
            "message": {"owner": USER, "spender": spender, "value": "1000000", "nonce": "0", "deadline": (NOW + 1800).to_string()}
        });
        request_at("eth_signTypedData_v4", json!([USER, typed.to_string()]), NOW)
    };
    assert!(oneinch().inspect(&permit(ROUTER_V6)).is_ok());
    assert_eq!(oneinch().inspect(&permit(ATTACKER)).unwrap_err().code, codes::APPROVAL);
}

// ---- Simulation --------------------------------------------------------------------------------

fn sim(deltas: &[(Address, Asset, i64)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, I256::try_from(*d).unwrap());
    }
    SimulationResult { success: true, deltas: m, ..Default::default() }
}

const A: Asset = Asset::Erc20 { token: USDC };
const B: Asset = Asset::Erc20 { token: WETH };

fn unoswap_inspection() -> (Request, Inspection) {
    let dex = U256::from_be_slice(POOL.as_slice()) | (U256::from(1) << 253);
    let call = R::unoswapCall { token: U256::from_be_slice(USDC.as_slice()), amount: U256::from(100), minReturn: U256::from(40), dex };
    let req = tx(ROUTER_V6, call.abi_encode(), 0);
    let insp = oneinch().inspect(&req).unwrap();
    (req, insp)
}

#[test]
fn unoswap_pools_must_pay_out_and_you_must_get_the_minimum() {
    let (req, insp) = unoswap_inspection();
    let good = sim(&[(USER, A, -100), (POOL, A, 100), (POOL, B, -50), (USER, B, 50)]);
    assert!(oneinch().evaluate(&req, &insp, &good).is_ok());
    // A "pool" that just takes the input.
    let sink = sim(&[(USER, A, -100), (POOL, A, 100)]);
    assert_eq!(oneinch().evaluate(&req, &insp, &sink).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // Less than minReturn.
    let short = sim(&[(USER, A, -100), (POOL, A, 100), (POOL, B, -30), (USER, B, 30)]);
    assert_eq!(oneinch().evaluate(&req, &insp, &short).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // More than amount.
    let over = sim(&[(USER, A, -101), (POOL, A, 101), (POOL, B, -50), (USER, B, 50)]);
    assert_eq!(oneinch().evaluate(&req, &insp, &over).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

fn generic_inspection() -> (Request, Inspection) {
    let call = R::swapCall {
        executor: EXECUTOR,
        desc: SwapDescription {
            srcToken: USDC,
            dstToken: WETH,
            srcReceiver: EXECUTOR,
            dstReceiver: USER,
            amount: U256::from(10_000),
            minReturnAmount: U256::from(40),
            flags: U256::ZERO,
        },
        data: Bytes::new(),
    };
    let req = tx(ROUTER_V6, call.abi_encode(), 0);
    let insp = oneinch().inspect(&req).unwrap();
    (req, insp)
}

#[test]
fn generic_swaps_go_through_venues_and_leave_only_dust() {
    let (req, insp) = generic_inspection();
    let good = sim(&[(USER, A, -10_000), (EXECUTOR, A, 1), (POOL, A, 9_999), (POOL, B, -50), (USER, B, 50)]);
    assert!(oneinch().evaluate(&req, &insp, &good).is_ok());
    // The executor keeps more than dust.
    let kept = sim(&[(USER, A, -10_000), (EXECUTOR, A, 6_000), (POOL, A, 4_000), (POOL, B, -50), (USER, B, 50)]);
    assert_eq!(oneinch().evaluate(&req, &insp, &kept).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // Part of the input goes to an address that only takes.
    let skim = sim(&[(USER, A, -10_000), (ATTACKER, A, 10), (POOL, A, 9_990), (POOL, B, -50), (USER, B, 50)]);
    assert_eq!(oneinch().evaluate(&req, &insp, &skim).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // Less than minReturnAmount.
    let short = sim(&[(USER, A, -10_000), (POOL, A, 10_000), (POOL, B, -39), (USER, B, 39)]);
    assert_eq!(oneinch().evaluate(&req, &insp, &short).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn inspection_data_round_trips() {
    let (_, insp) = generic_inspection();
    let c: Checks = serde_json::from_value(insp.app_data).unwrap();
    assert!(c.any_venue);
    assert_eq!(c.receives, vec![Receive::Asset { asset: B, min: U256::from(40) }]);
}

#[test]
fn integrator_fees_only_to_configured_recipients_within_the_cap() {
    let (req, _) = generic_inspection();
    const FEE: Address = address!("7777777777777777777777777777777777777777");
    // 0.25% of the input to a fee address.
    let with_fee = sim(&[(USER, A, -10_000), (FEE, A, 25), (POOL, A, 9_975), (POOL, B, -50), (USER, B, 50)]);
    let mut p = oneinch();
    let insp = p.inspect(&req).unwrap();
    assert_eq!(p.evaluate(&req, &insp, &with_fee).unwrap_err().code, codes::UNEXPECTED_FLOW);
    p.cfg.fee_recipients.insert(FEE);
    p.cfg.max_fee_bps = 25;
    let insp = p.inspect(&req).unwrap();
    assert!(p.evaluate(&req, &insp, &with_fee).is_ok());
    let greedy = sim(&[(USER, A, -10_000), (FEE, A, 100), (POOL, A, 9_900), (POOL, B, -50), (USER, B, 50)]);
    assert_eq!(p.evaluate(&req, &insp, &greedy).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

#[test]
fn executors_may_keep_dust_of_what_they_route() {
    let (req, insp) = generic_inspection();
    // 0.1% of the 10_000 moved is 10.
    let dust = sim(&[(USER, A, -10_000), (EXECUTOR, A, 10), (POOL, A, 9_990), (POOL, B, -50), (USER, B, 50)]);
    assert!(oneinch().evaluate(&req, &insp, &dust).is_ok());
    let more = sim(&[(USER, A, -10_000), (EXECUTOR, A, 20), (POOL, A, 9_980), (POOL, B, -50), (USER, B, 50)]);
    assert_eq!(oneinch().evaluate(&req, &insp, &more).unwrap_err().code, codes::UNEXPECTED_FLOW);
}
