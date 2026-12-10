//! Static (no RPC) tests of the Blur policy: real mainnet calldata, and hand-built requests for
//! each rule. Fork tests are in `tests/fork_blur.rs`.

use {
    super::{Blur, PRICE_CODES, addresses::*, contracts::*, debt_cap},
    crate::{
        abi::{IERC20, IERC721},
        apps::opensea::{
            fills::Receipts,
            pricing::{self, FloorFeed, PriceRules},
        },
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
const MAYC: Address = address!("60E4d786628Fea6478F785A6d7e704777c86a7c6");
const NOW: u64 = 1_796_000_000;

fn blur_with(trading: bool, feed: FloorFeed) -> Blur {
    Blur {
        trading,
        prices: PriceRules {
            codes: PRICE_CODES,
            feed,
            min_price: U256::from(pricing::DEFAULT_MIN_PRICE),
            max_below_floor_bps: pricing::DEFAULT_MAX_BELOW_FLOOR_BPS,
            max_above_floor_bps: pricing::DEFAULT_MAX_ABOVE_FLOOR_BPS,
            require_floor: false,
            marketplace_fee_recipients: Default::default(),
            marketplace_max_bps: 50,
            creator_max_bps: pricing::DEFAULT_CREATOR_MAX_BPS,
        },
    }
}

fn blur() -> Blur {
    blur_with(false, FloorFeed::default())
}

fn trading() -> Blur {
    blur_with(true, FloorFeed::default())
}

/// MAYC at a 1 ETH floor.
fn mayc_feed() -> FloorFeed {
    FloorFeed::parse(&format!(r#"[{{"chainId":1,"collection":"{MAYC}","floor":"1000000000000000000"}}]"#)).unwrap()
}

fn request_at(method: &str, params: Value, now: u64) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), now).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx(from: Address, to: Address, data: Vec<u8>, value: U256, now: u64) -> Request {
    request_at("eth_sendTransaction", json!([{ "from": from, "to": to, "data": Bytes::from(data), "value": format!("0x{value:x}") }]), now)
}

fn replay(f: &fixtures::Fixture) -> Request {
    let data: Bytes = f.data.parse().unwrap();
    tx(f.from.parse().unwrap(), f.to.parse().unwrap(), data.to_vec(), U256::from(f.value), f.time)
}

fn code(b: &Blur, req: &Request) -> &'static str {
    b.inspect(req).map(|_| "ok").unwrap_or_else(|e| e.code)
}

#[test]
fn exits_are_signed_after_the_shutdown() {
    for f in [&fixtures::WITHDRAW, &fixtures::REPAY, &fixtures::SEIZE, &fixtures::START_AUCTION, &fixtures::CANCEL_TRADES, &fixtures::INCREMENT_NONCE] {
        assert_eq!(code(&blur(), &replay(f)), "ok", "{} ({})", f.name, f.hash);
    }
}

#[test]
fn trading_is_refused_after_the_shutdown() {
    for f in [&fixtures::DEPOSIT, &fixtures::TAKE_ASK_SINGLE, &fixtures::TAKE_ASK_SINGLE_POOL, &fixtures::REFINANCE_AUCTION] {
        assert_eq!(code(&blur(), &replay(f)), "blur_trading_closed", "{}", f.name);
    }
    // New delegate approvals too, while revocations pass.
    let grant = IERC721::setApprovalForAllCall { operator: DELEGATE_V2, approved: true }.abi_encode();
    assert_eq!(code(&blur(), &tx(USER, MAYC, grant, U256::ZERO, NOW)), "blur_trading_closed");
    let revoke = IERC721::setApprovalForAllCall { operator: DELEGATE_V2, approved: false }.abi_encode();
    assert_eq!(code(&blur(), &tx(USER, MAYC, revoke, U256::ZERO, NOW)), "ok");
    let revoke = IExecutionDelegate::revokeApprovalCall {}.abi_encode();
    assert_eq!(code(&blur(), &tx(USER, DELEGATE_V1, revoke, U256::ZERO, NOW)), "ok");
    let weth_revoke = IERC20::approveCall { spender: DELEGATE_V1, amount: U256::ZERO }.abi_encode();
    assert_eq!(code(&blur(), &tx(USER, WETH, weth_revoke, U256::ZERO, NOW)), "ok");
}

#[test]
fn trading_mode_signs_real_purchases() {
    for f in [&fixtures::DEPOSIT, &fixtures::TAKE_ASK_SINGLE, &fixtures::TAKE_ASK_SINGLE_POOL] {
        assert_eq!(code(&trading(), &replay(f)), "ok", "{}", f.name);
    }
    // Blend's new loans and refinancing stay refused.
    assert_eq!(code(&trading(), &replay(&fixtures::REFINANCE_AUCTION)), "blur_trading_closed");
    let insp = trading().inspect(&replay(&fixtures::TAKE_ASK_SINGLE_POOL)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&U256::from(fixtures::TAKE_ASK_SINGLE_POOL.value)));
    assert_eq!(insp.expect.max_outflow.get(&Asset::Erc20 { token: POOL }), Some(&U256::from(453_821_124_747_926_152u64)));
}

#[test]
fn withdrawals_only_from_your_balance() {
    let insp = blur().inspect(&replay(&fixtures::WITHDRAW)).unwrap();
    assert_eq!(insp.expect.max_outflow.len(), 1);
    assert!(insp.expect.max_outflow.contains_key(&Asset::Erc20 { token: POOL }));
    // BlurPool's other entry points aren't signed.
    let other = [0xde, 0xad, 0xbe, 0xef].to_vec();
    assert_eq!(code(&blur(), &tx(USER, POOL, other, U256::ZERO, NOW)), codes::SELECTOR);
}

fn lien(lender: Address, borrower: Address) -> Lien {
    Lien {
        lender,
        borrower,
        collection: MAYC,
        tokenId: U256::from(7),
        amount: U256::from(10u64.pow(18)),
        startTime: U256::from(NOW - 365 * 86_400),
        rate: U256::from(1_000),
        auctionStartBlock: U256::ZERO,
        auctionDuration: U256::from(9_000),
    }
}

#[test]
fn blend_exits_are_yours() {
    let b = blur();
    let repay = |l| IBlend::repayCall { lien: l, lienId: U256::from(1) }.abi_encode();
    let insp = b.inspect(&tx(USER, BLEND, repay(lien(ATTACKER, USER)), U256::ZERO, NOW)).unwrap();
    let r: Receipts = serde_json::from_value(insp.app_data).unwrap();
    assert_eq!(r.buys, vec![vec![Asset::Erc721 { token: MAYC, id: U256::from(7) }]]);
    // Repaying someone else's loan hands them back their NFT with your ETH.
    assert_eq!(code(&b, &tx(USER, BLEND, repay(lien(ATTACKER, ATTACKER)), U256::ZERO, NOW)), codes::RECIPIENT);
    let seize = |l| IBlend::seizeCall { lienPointers: vec![LienPointer { lien: l, lienId: U256::from(1) }] }.abi_encode();
    assert_eq!(code(&b, &tx(USER, BLEND, seize(lien(USER, ATTACKER)), U256::ZERO, NOW)), "ok");
    assert_eq!(code(&b, &tx(USER, BLEND, seize(lien(ATTACKER, USER)), U256::ZERO, NOW)), codes::RECIPIENT);
}

#[test]
fn the_repayment_cap_covers_a_year_of_interest() {
    // 1 ETH at 10% a year for a year (and a day): about 1.105 ETH, plus 1% slack.
    let cap = debt_cap(&lien(ATTACKER, USER), NOW);
    assert!(cap > U256::from(1_105_000_000_000_000_000u64) && cap < U256::from(1_120_000_000_000_000_000u64), "{cap}");
}

fn sim(deltas: &[(Address, Asset, i64)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, I256::try_from(*d).unwrap());
    }
    SimulationResult { success: true, deltas: m, ..Default::default() }
}

#[test]
fn evaluate_requires_the_repaid_nft_back() {
    let b = blur();
    let req = tx(USER, BLEND, IBlend::repayCall { lien: lien(ATTACKER, USER), lienId: U256::from(1) }.abi_encode(), U256::ZERO, NOW);
    let insp = b.inspect(&req).unwrap();
    let nft = Asset::Erc721 { token: MAYC, id: U256::from(7) };
    let pool = Asset::Erc20 { token: POOL };
    let ok = sim(&[(USER, pool, -1_100), (ATTACKER, pool, 1_100), (USER, nft, 1), (BLEND, nft, -1)]);
    assert!(b.evaluate(&req, &insp, &ok).is_ok());
    let kept = sim(&[(USER, pool, -1_100), (ATTACKER, pool, 1_100)]);
    assert_eq!(b.evaluate(&req, &insp, &kept).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

fn take_ask(recipient: Address, price: U256, fee: FeeRate) -> Vec<u8> {
    IBlurExchangeV2::takeAskSingleCall {
        inputs: TakeAskSingle {
            order: OrderV2 { trader: ATTACKER, collection: MAYC, listingsRoot: B256::ZERO, numberOfListings: U256::from(1), expirationTime: U256::from(NOW + 3600), assetType: ERC721, makerFee: FeeRate { recipient: Address::ZERO, rate: 0 }, salt: U256::ZERO },
            exchange: Exchange { index: U256::ZERO, proof: vec![], listing: Listing { index: U256::ZERO, tokenId: U256::from(7), amount: U256::from(1), price }, taker: Taker { tokenId: U256::from(7), amount: U256::from(1) } },
            takerFee: fee,
            signature: Bytes::new(),
            tokenRecipient: recipient,
        },
        oracleSignature: Bytes::new(),
    }
    .abi_encode()
}

#[test]
fn purchases_deliver_to_you_within_the_price() {
    let b = blur_with(true, mayc_feed());
    let eth = U256::from(10u64.pow(18));
    let none = FeeRate { recipient: Address::ZERO, rate: 0 };
    assert_eq!(code(&b, &tx(USER, EXCHANGE_V2, take_ask(USER, eth, none.clone()), eth, NOW)), "ok");
    assert_eq!(code(&b, &tx(USER, EXCHANGE_V2, take_ask(ATTACKER, eth, none.clone()), eth, NOW)), codes::RECIPIENT);
    assert_eq!(code(&b, &tx(USER, EXCHANGE_V2, take_ask(USER, eth, none.clone()), eth * U256::from(2), NOW)), codes::VALUE);
    assert_eq!(code(&b, &tx(USER, EXCHANGE_V2, take_ask(USER, eth * U256::from(3), none), eth * U256::from(3), NOW)), "blur_price_above_floor");
    let fee = FeeRate { recipient: ATTACKER, rate: 500 };
    assert_eq!(code(&b, &tx(USER, EXCHANGE_V2, take_ask(USER, eth, fee), eth, NOW)), "blur_fees");
}

fn take_bid(price: U256, maker_fee: FeeRate) -> Vec<u8> {
    IBlurExchangeV2::takeBidSingleCall {
        inputs: TakeBidSingle {
            order: OrderV2 { trader: ATTACKER, collection: MAYC, listingsRoot: B256::ZERO, numberOfListings: U256::from(1), expirationTime: U256::from(NOW + 3600), assetType: ERC721, makerFee: maker_fee, salt: U256::ZERO },
            exchange: Exchange { index: U256::ZERO, proof: vec![], listing: Listing { index: U256::ZERO, tokenId: U256::ZERO, amount: U256::from(1), price }, taker: Taker { tokenId: U256::from(7), amount: U256::from(1) } },
            takerFee: FeeRate { recipient: Address::ZERO, rate: 0 },
            signature: Bytes::new(),
        },
        oracleSignature: Bytes::new(),
    }
    .abi_encode()
}

#[test]
fn selling_into_a_bid_must_pay_you_fairly() {
    let b = blur_with(true, mayc_feed());
    let eth = U256::from(10u64.pow(18));
    let royalty = FeeRate { recipient: address!("2222222222222222222222222222222222222222"), rate: 50 };
    let req = tx(USER, EXCHANGE_V2, take_bid(eth, royalty.clone()), U256::ZERO, NOW);
    let insp = b.inspect(&req).unwrap();
    let r: Receipts = serde_json::from_value(insp.app_data.clone()).unwrap();
    // 1 ETH, minus 0.5% royalty, minus up to 0.5% protocol fee.
    assert_eq!(r.sells[0].proceeds, U256::from(990_000_000_000_000_000u64));
    let nft = Asset::Erc721 { token: MAYC, id: U256::from(7) };
    let pool = Asset::Erc20 { token: POOL };
    let paid = sim(&[(USER, nft, -1), (ATTACKER, nft, 1), (USER, pool, 995_000_000_000_000_000)]);
    assert!(b.evaluate(&req, &insp, &paid).is_ok());
    let short = sim(&[(USER, nft, -1), (ATTACKER, nft, 1), (USER, pool, 500_000_000_000_000_000)]);
    assert_eq!(b.evaluate(&req, &insp, &short).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // A dust bid against a known floor.
    assert_eq!(code(&b, &tx(USER, EXCHANGE_V2, take_bid(U256::from(10u64.pow(12)), royalty), U256::ZERO, NOW)), "blur_price_below_floor");
    // A "royalty" that takes most of the sale.
    let greedy = FeeRate { recipient: ATTACKER, rate: 5_000 };
    assert_eq!(code(&b, &tx(USER, EXCHANGE_V2, take_bid(eth, greedy), U256::ZERO, NOW)), "blur_fees");
}

// ---- Signed orders ----------------------------------------------------------------------------

fn v1_types() -> Value {
    json!({
        "EIP712Domain": [{"name":"name","type":"string"},{"name":"version","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
        "Order": [{"name":"trader","type":"address"},{"name":"side","type":"uint8"},{"name":"matchingPolicy","type":"address"},{"name":"collection","type":"address"},{"name":"tokenId","type":"uint256"},{"name":"amount","type":"uint256"},{"name":"paymentToken","type":"address"},{"name":"price","type":"uint256"},{"name":"listingTime","type":"uint256"},{"name":"expirationTime","type":"uint256"},{"name":"fees","type":"Fee[]"},{"name":"salt","type":"uint256"},{"name":"extraParams","type":"bytes"},{"name":"nonce","type":"uint256"}],
        "Fee": [{"name":"rate","type":"uint16"},{"name":"recipient","type":"address"}]
    })
}

fn v1_listing(price: &str, fee_to: Address, fee_rate: u64) -> Request {
    let td = json!({
        "types": v1_types(),
        "domain": {"name": "Blur Exchange", "version": "1.0", "chainId": 1, "verifyingContract": EXCHANGE_V1},
        "primaryType": "Order",
        "message": {
            "trader": USER, "side": 1, "matchingPolicy": SELL_POLICY, "collection": MAYC, "tokenId": "7", "amount": "1",
            "paymentToken": Address::ZERO, "price": price, "listingTime": NOW.to_string(), "expirationTime": (NOW + 86400).to_string(),
            "fees": [{"rate": fee_rate, "recipient": fee_to}], "salt": "1", "extraParams": "0x01", "nonce": "0"
        }
    });
    request_at("eth_signTypedData_v4", json!([USER, td.to_string()]), NOW)
}

#[test]
fn v1_orders_are_checked_in_trading_mode() {
    let b = blur_with(true, mayc_feed());
    let creator = address!("2222222222222222222222222222222222222222");
    assert_eq!(code(&b, &v1_listing("900000000000000000", creator, 50)), "ok");
    assert_eq!(code(&b, &v1_listing("1", creator, 50)), "blur_price_below_floor");
    assert_eq!(code(&b, &v1_listing("900000000000000000", ATTACKER, 5_000)), "blur_fees");
    assert_eq!(code(&blur(), &v1_listing("900000000000000000", creator, 50)), "blur_trading_closed");
}

#[test]
fn hidden_listings_are_never_signed() {
    let root = json!({
        "types": {"EIP712Domain": v1_types()["EIP712Domain"], "Root": [{"name":"root","type":"bytes32"}]},
        "domain": {"name": "Blur Exchange", "version": "1.0", "chainId": 1, "verifyingContract": EXCHANGE_V1},
        "primaryType": "Root",
        "message": {"root": B256::repeat_byte(1)}
    });
    assert_eq!(code(&trading(), &request_at("eth_signTypedData_v4", json!([USER, root.to_string()]), NOW)), "blur_hidden_listings");
    let v2 = json!({
        "types": {"EIP712Domain": v1_types()["EIP712Domain"],
            "Order": [{"name":"trader","type":"address"},{"name":"collection","type":"address"},{"name":"listingsRoot","type":"bytes32"},{"name":"numberOfListings","type":"uint256"},{"name":"expirationTime","type":"uint256"},{"name":"assetType","type":"uint8"},{"name":"makerFee","type":"FeeRate"},{"name":"salt","type":"uint256"},{"name":"orderType","type":"uint8"},{"name":"nonce","type":"uint256"}],
            "FeeRate": [{"name":"recipient","type":"address"},{"name":"rate","type":"uint16"}]},
        "domain": {"name": "Blur Exchange", "version": "1.0", "chainId": 1, "verifyingContract": EXCHANGE_V2},
        "primaryType": "Order",
        "message": {"trader": USER, "collection": MAYC, "listingsRoot": B256::repeat_byte(1), "numberOfListings": "1", "expirationTime": (NOW + 3600).to_string(), "assetType": 0, "makerFee": {"recipient": Address::ZERO, "rate": 0}, "salt": "1", "orderType": 0, "nonce": "0"}
    });
    assert_eq!(code(&trading(), &request_at("eth_signTypedData_v4", json!([USER, v2.to_string()]), NOW)), "blur_hidden_listings");
}

#[test]
fn other_contracts_are_refused() {
    let transfer = IERC721::transferFromCall { from: USER, to: ATTACKER, tokenId: U256::from(7) }.abi_encode();
    assert_eq!(code(&trading(), &tx(USER, MAYC, transfer, U256::ZERO, NOW)), codes::CONTRACT);
    let approve = IERC721::setApprovalForAllCall { operator: ATTACKER, approved: true }.abi_encode();
    assert_eq!(code(&trading(), &tx(USER, MAYC, approve, U256::ZERO, NOW)), codes::APPROVAL);
}

mod fixtures {
// Real Ethereum mainnet Blur transactions.
#[allow(dead_code)]
pub struct Fixture { pub name: &'static str, pub hash: &'static str, pub block: u64, pub time: u64, pub from: &'static str, pub to: &'static str, pub value: u128, pub data: &'static str }
/// BlurPool withdraw.
pub const WITHDRAW: Fixture = Fixture { name: "BlurPool withdraw", hash: "0xa4a59e028b96be915e3b18a68c5e91186b9a9fb26cf9f10da3a37fe3bc8cb77c", block: 26602062, time: 1796932931, from: "0x04443eFdc00dFaf45aDf2fc340C33BB04De02b06", to: "0x0000000000A39bb272e79075ade125fd351887Ac", value: 0, data: "0x2e1a7d4d000000000000000000000000000000000000000000000000000000444c592386" };
/// BlurPool deposit.
pub const DEPOSIT: Fixture = Fixture { name: "BlurPool deposit", hash: "0x0850bcf36643f89e55ea9ed43fdb387d16e5bf686c67ebd80a979e01683043ff", block: 26592521, time: 1796818007, from: "0x09b9C041d991298781c05021Cf1482e915923BD1", to: "0x0000000000A39bb272e79075ade125fd351887Ac", value: 500000000000000000, data: "0xd0e30db0" };
/// Blend repay.
pub const REPAY: Fixture = Fixture { name: "Blend repay", hash: "0xce4c76ac5782ba1cf215302b9b579b9ead17009dd782e1836775a7a4331b696b", block: 26596609, time: 1796867327, from: "0x77cb64FFCbEbd51C330fF9DC6a5B24DfBd0de58E", to: "0x29469395eAf6f95920E59F858042f0e28D98a20B", value: 0, data: "0xc87df1c200000000000000000000000077cb64ffcbebd51c330ff9dc6a5b24dfbd0de58e00000000000000000000000077cb64ffcbebd51c330ff9dc6a5b24dfbd0de58e000000000000000000000000bd3531da5cf5857e7cfaa92426877b022e612cf80000000000000000000000000000000000000000000000000000000000001ffd00000000000000000000000000000000000000000000000014d1120d7b160000000000000000000000000000000000000000000000000000000000006b19e15f0000000000000000000000000000000000000000000000000000000000003a98000000000000000000000000000000000000000000000000000000000195d20e0000000000000000000000000000000000000000000000000000000000002328000000000000000000000000000000000000000000000000000000000006dcf5" };
/// Blend seize.
pub const SEIZE: Fixture = Fixture { name: "Blend seize", hash: "0x50c46a31c31220def7895748a23593ac2ae147327a41d167224a98d4aea84a74", block: 26596287, time: 1796863439, from: "0x3142A9512F7EC1f9Dd697F26C3a9c865b7c62978", to: "0x29469395eAf6f95920E59F858042f0e28D98a20B", value: 0, data: "0x5b43226f000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000010000000000000000000000003142a9512f7ec1f9dd697f26c3a9c865b7c62978000000000000000000000000debef1bc308919f58f5e2270c226236f99ce3b050000000000000000000000005af0d9827e0c53e4799bb226655a1de152a425a500000000000000000000000000000000000000000000000000000000000002d80000000000000000000000000000000000000000000000000945db7e90894e82000000000000000000000000000000000000000000000000000000006b1606cb000000000000000000000000000000000000000000000000000000000000f829000000000000000000000000000000000000000000000000000000000195acc9000000000000000000000000000000000000000000000000000000000000232800000000000000000000000000000000000000000000000000000000000670c1" };
/// Blend startAuction.
pub const START_AUCTION: Fixture = Fixture { name: "Blend startAuction", hash: "0x90ac903a9c35195384fbd4da5fa61c1fb41c08c939d829ec094e658bcb63cb97", block: 26597095, time: 1796873159, from: "0x77cb64FFCbEbd51C330fF9DC6a5B24DfBd0de58E", to: "0x29469395eAf6f95920E59F858042f0e28D98a20B", value: 0, data: "0x5e05b33c00000000000000000000000077cb64ffcbebd51c330ff9dc6a5b24dfbd0de58e0000000000000000000000001fd2978ac57fb2f459ef1ab7812b58f29ab437ba000000000000000000000000ed5af388653567af2f388e6224dc7c4b3241c54400000000000000000000000000000000000000000000000000000000000013ec00000000000000000000000000000000000000000000000002a6f77371bd9139000000000000000000000000000000000000000000000000000000006b1a193300000000000000000000000000000000000000000000000000000000000001ea000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000023280000000000000000000000000000000000000000000000000000000000024cc4" };
/// Blend refinanceAuction.
pub const REFINANCE_AUCTION: Fixture = Fixture { name: "Blend refinanceAuction", hash: "0x5f8f3773643c1521d367802752b2f7baf9658d04da588fa596c2046e6b80e234", block: 26598410, time: 1796889011, from: "0xa5554DA0dfe0d58e39692e96fe24d7DD62886AE6", to: "0x29469395eAf6f95920E59F858042f0e28D98a20B", value: 0, data: "0xa49c04be00000000000000000000000077cb64ffcbebd51c330ff9dc6a5b24dfbd0de58e0000000000000000000000001fd2978ac57fb2f459ef1ab7812b58f29ab437ba000000000000000000000000ed5af388653567af2f388e6224dc7c4b3241c54400000000000000000000000000000000000000000000000000000000000013ec00000000000000000000000000000000000000000000000002a6f77371bd9139000000000000000000000000000000000000000000000000000000006b1a193300000000000000000000000000000000000000000000000000000000000001ea000000000000000000000000000000000000000000000000000000000195d6e700000000000000000000000000000000000000000000000000000000000023280000000000000000000000000000000000000000000000000000000000024cc4000000000000000000000000000000000000000000000000000000000000042b" };
/// V2 cancelTrades.
pub const CANCEL_TRADES: Fixture = Fixture { name: "V2 cancelTrades", hash: "0x5c063caff02c8ca70f6c9aa4bff034a35263e41a8572bde1069991de633cedc8", block: 26401367, time: 1794516647, from: "0x1a1660e7d83B3B2e047fb0f26A159F9dd9dCb486", to: "0xb2ecfE4E4D61f8790bbb9DE2D1259B9e2410CEA5", value: 0, data: "0x3f8fc23300000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000001be81b38c95c61cf75ddb5e00f70e95e8d8814ba8e56b9880c77c0c880982470600000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001" };
/// V2 incrementNonce.
pub const INCREMENT_NONCE: Fixture = Fixture { name: "V2 incrementNonce", hash: "0x5af5210a274d7a2bba0f5c8a7ba2da285a3e40131fef1aa6c5d535ed288a3747", block: 26408675, time: 1794604595, from: "0x6B043Cfc5C7317e4542471818170a45464a93c98", to: "0xb2ecfE4E4D61f8790bbb9DE2D1259B9e2410CEA5", value: 0, data: "0x627cdcb9" };
/// V2 takeAskSingle: buy a MAYC for 2.29 ETH.
pub const TAKE_ASK_SINGLE: Fixture = Fixture { name: "V2 takeAskSingle: buy a MAYC for 2.29 ETH", hash: "0xd7164c21b76fb35757e610f261e57fc20048556e11ffaf059f62fdb75b35ad86", block: 26401067, time: 1794513047, from: "0x6106D8B50388b1565217Ea19e4CF09B0C951E857", to: "0xb2ecfE4E4D61f8790bbb9DE2D1259B9e2410CEA5", value: 2290000000000000000, data: "0x70bce2d6000000000000000000000000000000000000000000000000000000000000004000000000000000000000000000000000000000000000000000000000000003a0000000000000000000000000dd930b9a03cc1b7342a9a7804dc2c63dae35377600000000000000000000000060e4d786628fea6478f785a6d7e704777c86a7c68329fd4b92381037a52a03699090c4e4f14d4d281614e2febd28522e0e760f8b0000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000006b1a3c1b000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000003978e29104eec77d8cabbe799f0706f800000000000000000000000000000000000000000000000000000000000001c00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002e00000000000000000000000006106d8b50388b1565217ea19e4cf09b0c951e8570000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000003c7d00000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000001fc7b6ddf7a500000000000000000000000000000000000000000000000000000000000000003c7d00000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000004109d351a9354887f0f5f7adcf3a994923ea5ce5478f57af600ec44a6d880e3da51b193f3e51aa7bf9b191e4f771a6a01f964fc90896ded93277ca26e7aa259df01c0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000597f424265162269b4510c1e76270b1cbbfd5401130cfd752f6481188d00b996c66863b8437d2063de6ae883521e098bd2ea515ad5f135ed82f0f246cc2b156d3d1c0192d9296af68e5d010513ff70a3aaed9afeb8661116e6ce00000000000000332d1229" };
/// V2 takeAskSinglePool: buy a MAYC with ETH and BlurPool.
pub const TAKE_ASK_SINGLE_POOL: Fixture = Fixture { name: "V2 takeAskSinglePool: buy a MAYC with ETH and BlurPool", hash: "0xace4f87fdc8fb0630f6b861b7b78c39c71f8048cd6ba54f00b1737245294bede", block: 26400615, time: 1794507599, from: "0x1a1660e7d83B3B2e047fb0f26A159F9dd9dCb486", to: "0xb2ecfE4E4D61f8790bbb9DE2D1259B9e2410CEA5", value: 361078875252073848, data: "0x336d8206000000000000000000000000000000000000000000000000000000000000006000000000000000000000000000000000000000000000000000000000000003c0000000000000000000000000000000000000000000000000064c4be8942b1a88000000000000000000000000738dec8877eedf8c4a0f23e03fa1df4657ef699800000000000000000000000060e4d786628fea6478f785a6d7e704777c86a7c62148d8fbab7541cbf22790a11c7d323af7237ee7b39dcbf4d4ffb7f7c7f2d58e0000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000006afdf8f200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000f5d7859d63c1e18343a557f2f4310ed500000000000000000000000000000000000000000000000000000000000001c00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002e00000000000000000000000001a1660e7d83b3b2e047fb0f26a159f9dd9dcb486000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000017c00000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000b4f1b3b83774000000000000000000000000000000000000000000000000000000000000000017c000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000041d04710f2be81b935321fb41bdc1aeb7c5267a7e269bddfdd704ae6fb8c893dd1275a3cdf0483bc495abd7d538b79102555b56397e0fea8f283b1d61cf6566e661c0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000598e480cd3558ce495742940a9653bb336aee3a268610c74c1ce67f7d2362bcb160778725e66dc182231e91bf6acacef9499484123ac380b0d41fb974265931fb41b0192d7656af68e5d010513ff70a3aaed9afeb8661116e6ce00000000000000332d1229" };
}
