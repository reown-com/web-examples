//! Static (no RPC) tests of the OpenSea policy: real mainnet calldata from opensea.io, and
//! hand-built orders for each rule. Fork tests replaying the same transactions are in
//! `tests/fork_opensea.rs`.

use {
    super::{
        OpenSea, PRICE_CODES, addresses,
        fills::{Receipts, Sale},
        pricing::{self, FloorFeed, PriceRules},
        seaport::{AdvancedOrder, ConsiderationItem, ISeaport, OfferItem, OrderParameters},
    },
    crate::{
        abi::{IERC20, IERC721},
        policy::{AppPolicy, codes},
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
const CREATOR: Address = address!("a858ddc0445d8131dac4d1de01f834ffcba52ef1");
const BAYC: Address = address!("bc4ca0eda7647a8ab7c2061c2e118a18a936f13d");
const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
const NOW: u64 = 1_796_940_000;

fn opensea_with(feed: FloorFeed) -> OpenSea {
    OpenSea {
        prices: PriceRules {
            codes: PRICE_CODES,
            feed,
            min_price: U256::from(pricing::DEFAULT_MIN_PRICE),
            max_below_floor_bps: pricing::DEFAULT_MAX_BELOW_FLOOR_BPS,
            max_above_floor_bps: pricing::DEFAULT_MAX_ABOVE_FLOOR_BPS,
            require_floor: false,
            marketplace_fee_recipients: [addresses::FEE_RECIPIENT].into(),
            marketplace_max_bps: 250,
            creator_max_bps: pricing::DEFAULT_CREATOR_MAX_BPS,
        },
        extra_zones: BTreeSet::new(),
        extra_currencies: BTreeMap::new(),
        domain: "opensea.io".into(),
    }
}

fn opensea() -> OpenSea {
    opensea_with(FloorFeed::default())
}

/// BAYC at a 10 ETH floor, 2.5% to its creator.
fn bayc_feed() -> FloorFeed {
    FloorFeed::parse(&format!(
        r#"[{{"chainId":1,"collection":"{BAYC}","floor":"10000000000000000000","creatorFees":[{{"recipient":"{CREATOR}","bps":250}}]}}]"#
    ))
    .unwrap()
}

fn eth(milli: u64) -> U256 {
    U256::from(milli) * U256::from(10u64.pow(15))
}

fn request_at(method: &str, params: Value, now: u64) -> Request {
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":method,"params":params}}});
    match request::parse(&json.to_string(), now).unwrap() {
        WcMessage::SessionRequest(r) => r,
        _ => unreachable!(),
    }
}

fn tx_from(from: Address, to: Address, data: Vec<u8>, value: U256, now: u64) -> Request {
    request_at(
        "eth_sendTransaction",
        json!([{ "from": from, "to": to, "data": Bytes::from(data), "value": format!("0x{value:x}") }]),
        now,
    )
}

fn replay(f: &fixtures::Fixture) -> Request {
    let data: Bytes = f.data.parse().unwrap();
    tx_from(f.from.parse().unwrap(), addresses::SEAPORT_V1_6, data.to_vec(), U256::from(f.value), f.time)
}

// ---- Real transactions from opensea.io --------------------------------------------------------

#[test]
fn real_opensea_transactions_are_inspected() {
    for f in [&fixtures::BASIC_BUY, &fixtures::ADVANCED_BUY, &fixtures::COLLECTION_OFFER_ACCEPT, &fixtures::SWEEP, &fixtures::MATCH_ACCEPT, &fixtures::CANCEL] {
        let insp = opensea().inspect(&replay(f)).unwrap_or_else(|e| panic!("{} ({}) refused: {e}", f.name, f.hash));
        assert!(insp.simulate, "{}", f.name);
    }
}

#[test]
fn a_purchase_caps_eth_and_expects_the_nft() {
    let insp = opensea().inspect(&replay(&fixtures::BASIC_BUY)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&U256::from(fixtures::BASIC_BUY.value)));
    let r: Receipts = serde_json::from_value(insp.app_data).unwrap();
    assert_eq!(r.buys.len(), 1);
    assert!(insp.expect.counterparties.contains(&addresses::FEE_RECIPIENT));
    assert!(insp.expect.transit.contains(&addresses::SEAPORT_V1_6));
}

#[test]
fn accepting_a_collection_offer_resolves_the_token_and_expects_proceeds() {
    let insp = opensea().inspect(&replay(&fixtures::COLLECTION_OFFER_ACCEPT)).unwrap();
    let r: Receipts = serde_json::from_value(insp.app_data).unwrap();
    let [sale] = r.sells.as_slice() else { panic!("one sale") };
    // 0.0002 WETH offer minus the 1% OpenSea fee; token 8599 from the criteria resolver.
    assert_eq!(sale.proceeds, U256::from(198_000_000_000_000u64));
    assert_eq!(sale.currency, Asset::Erc20 { token: WETH });
    assert_eq!(sale.nfts, vec![Asset::Erc721 { token: address!("31d4Da52c12542AC3D6aAdbA5ed26a3A563a86Dc"), id: U256::from(8599) }]);
}

/// The real `fulfillAdvancedOrder` purchase, decoded so a test can change one thing.
fn tampered_buy(edit: impl FnOnce(&mut ISeaport::fulfillAdvancedOrderCall)) -> Request {
    let f = &fixtures::ADVANCED_BUY;
    let data: Bytes = f.data.parse().unwrap();
    let mut c = ISeaport::fulfillAdvancedOrderCall::abi_decode(&data).unwrap();
    edit(&mut c);
    tx_from(f.from.parse().unwrap(), addresses::SEAPORT_V1_6, c.abi_encode(), U256::from(f.value), f.time)
}

#[test]
fn a_purchase_delivered_to_someone_else_is_refused() {
    let req = tampered_buy(|c| c.recipient = ATTACKER);
    assert_eq!(opensea().inspect(&req).unwrap_err().code, codes::RECIPIENT);
}

#[test]
fn a_listing_that_also_takes_your_nft_is_refused() {
    let req = tampered_buy(|c| {
        c.advancedOrder.parameters.consideration.push(ConsiderationItem {
            itemType: 2,
            token: BAYC,
            identifierOrCriteria: U256::from(1),
            startAmount: U256::from(1),
            endAmount: U256::from(1),
            recipient: ATTACKER,
        })
    });
    assert_eq!(opensea().inspect(&req).unwrap_err().code, "opensea_order_shape");
}

#[test]
fn eth_beyond_the_price_is_capped_and_unused_eth_refused() {
    let f = &fixtures::ADVANCED_BUY;
    let data: Bytes = f.data.parse().unwrap();
    let cheap = tx_from(f.from.parse().unwrap(), addresses::SEAPORT_V1_6, data.to_vec(), U256::from(1), f.time);
    assert_eq!(opensea().inspect(&cheap).unwrap_err().code, codes::VALUE);
    let cancel: Bytes = fixtures::CANCEL.data.parse().unwrap();
    let paid = tx_from(fixtures::CANCEL.from.parse().unwrap(), addresses::SEAPORT_V1_6, cancel.to_vec(), U256::from(1), NOW);
    assert_eq!(opensea().inspect(&paid).unwrap_err().code, codes::VALUE);
}

#[test]
fn a_counter_listing_far_below_the_offer_is_refused() {
    // The real accept-offer match, with the user's counter-listing paying them 1 wei: a fill
    // that hands the bid to someone else.
    let f = &fixtures::MATCH_ACCEPT;
    let data: Bytes = f.data.parse().unwrap();
    let mut c = ISeaport::matchAdvancedOrdersCall::abi_decode(&data).unwrap();
    c.orders[1].parameters.consideration[0].startAmount = U256::from(1);
    c.orders[1].parameters.consideration[0].endAmount = U256::from(1);
    let req = tx_from(f.from.parse().unwrap(), addresses::SEAPORT_V1_6, c.abi_encode(), U256::ZERO, f.time);
    assert_eq!(opensea().inspect(&req).unwrap_err().code, "opensea_price_below_floor");
    // ... or paying someone else.
    let mut c = ISeaport::matchAdvancedOrdersCall::abi_decode(&data).unwrap();
    c.orders[1].parameters.consideration[0].recipient = ATTACKER;
    let req = tx_from(f.from.parse().unwrap(), addresses::SEAPORT_V1_6, c.abi_encode(), U256::ZERO, f.time);
    assert_eq!(opensea().inspect(&req).unwrap_err().code, codes::RECIPIENT);
}

#[test]
fn a_match_without_your_order_is_refused() {
    let f = &fixtures::MATCH_ACCEPT;
    let data: Bytes = f.data.parse().unwrap();
    let mut c = ISeaport::matchAdvancedOrdersCall::abi_decode(&data).unwrap();
    c.orders.truncate(1);
    let req = tx_from(f.from.parse().unwrap(), addresses::SEAPORT_V1_6, c.abi_encode(), U256::ZERO, f.time);
    assert_eq!(opensea().inspect(&req).unwrap_err().code, "opensea_order_shape");
}

#[test]
fn an_offer_accepted_for_dust_against_a_known_floor_is_refused() {
    // The collection offer above was 0.0002 WETH; with a 1 ETH floor in the feed it's refused.
    let collection = address!("31d4Da52c12542AC3D6aAdbA5ed26a3A563a86Dc");
    let feed = FloorFeed::parse(&format!(r#"[{{"chainId":1,"collection":"{collection}","floor":"1000000000000000000"}}]"#)).unwrap();
    let err = opensea_with(feed).inspect(&replay(&fixtures::COLLECTION_OFFER_ACCEPT)).unwrap_err();
    assert_eq!(err.code, "opensea_price_below_floor");
}

// ---- Simulation -------------------------------------------------------------------------------

fn sim(deltas: &[(Address, Asset, i64)]) -> SimulationResult {
    let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
    for (who, a, d) in deltas {
        m.entry(*who).or_default().insert(*a, I256::try_from(*d).unwrap());
    }
    SimulationResult { success: true, deltas: m, ..Default::default() }
}

#[test]
fn evaluate_requires_the_nft_bought_and_the_proceeds_of_a_sale() {
    let os = opensea();
    let nft = Asset::Erc721 { token: BAYC, id: U256::from(7) };
    let weth = Asset::Erc20 { token: WETH };
    let buy = Receipts { buys: vec![vec![nft]], sells: vec![] };
    assert!(super::check_receipts(USER, &buy, &sim(&[(USER, nft, 1)])).is_ok());
    assert_eq!(super::check_receipts(USER, &buy, &sim(&[])).unwrap_err().code, codes::UNEXPECTED_FLOW);
    let sell = Receipts { buys: vec![], sells: vec![Sale { nfts: vec![nft], currency: weth, proceeds: U256::from(100) }] };
    assert!(super::check_receipts(USER, &sell, &sim(&[(USER, nft, -1), (USER, weth, 100)])).is_ok());
    assert_eq!(super::check_receipts(USER, &sell, &sim(&[(USER, nft, -1), (USER, weth, 99)])).unwrap_err().code, codes::UNEXPECTED_FLOW);
    // Nothing left: nothing owed.
    assert!(super::check_receipts(USER, &sell, &sim(&[])).is_ok());
    // Through `evaluate`: an unexpected gainer is refused by the shared flow check first.
    let req = replay(&fixtures::BASIC_BUY);
    let insp = os.inspect(&req).unwrap();
    let from: Address = fixtures::BASIC_BUY.from.parse().unwrap();
    let stolen = sim(&[(from, Asset::Native, -17_000_000_000_000_000), (ATTACKER, Asset::Native, 17_000_000_000_000_000)]);
    assert_eq!(os.evaluate(&req, &insp, &stolen).unwrap_err().code, codes::UNEXPECTED_FLOW);
}

// ---- Approvals, wrapping, sign-in ----------------------------------------------------------------

#[test]
fn approvals_only_to_opensea_conduits() {
    let os = opensea();
    let for_all = |op| IERC721::setApprovalForAllCall { operator: op, approved: true }.abi_encode();
    assert!(os.inspect(&tx_from(USER, BAYC, for_all(addresses::CONDUIT), U256::ZERO, NOW)).is_ok());
    assert_eq!(os.inspect(&tx_from(USER, BAYC, for_all(ATTACKER), U256::ZERO, NOW)).unwrap_err().code, codes::APPROVAL);
    assert_eq!(os.inspect(&tx_from(USER, BAYC, for_all(addresses::SEAPORT_V1_6), U256::ZERO, NOW)).unwrap_err().code, codes::APPROVAL);
    let revoke = IERC721::setApprovalForAllCall { operator: ATTACKER, approved: false }.abi_encode();
    assert!(os.inspect(&tx_from(USER, BAYC, revoke, U256::ZERO, NOW)).is_ok());
    let weth = IERC20::approveCall { spender: addresses::CONDUIT, amount: U256::MAX }.abi_encode();
    assert!(os.inspect(&tx_from(USER, WETH, weth, U256::ZERO, NOW)).is_ok());
    let transfer = IERC721::transferFromCall { from: USER, to: ATTACKER, tokenId: U256::from(1) }.abi_encode();
    assert_eq!(os.inspect(&tx_from(USER, BAYC, transfer, U256::ZERO, NOW)).unwrap_err().code, codes::CONTRACT);
}

#[test]
fn sign_in_with_ethereum_only_for_opensea() {
    let os = opensea();
    let msg = |domain: &str, uri: &str, account: Address| {
        format!("{domain} wants you to sign in with your Ethereum account:\n{account}\n\nClick to sign in and accept the OpenSea Terms of Service.\n\nURI: {uri}\nVersion: 1\nChain ID: 1\nNonce: abcdef1234\nIssued At: 2026-12-10T00:00:00.000Z")
    };
    let req = tx_from(USER, BAYC, vec![], U256::ZERO, NOW);
    assert!(os.personal_sign(&req, msg("opensea.io", "https://opensea.io", USER).as_bytes()).is_ok());
    assert_eq!(os.personal_sign(&req, msg("opensea.lol", "https://opensea.lol", USER).as_bytes()).unwrap_err().code, codes::CONNECTION);
    assert_eq!(os.personal_sign(&req, msg("opensea.io", "https://evil.example", USER).as_bytes()).unwrap_err().code, codes::CONNECTION);
    assert_eq!(os.personal_sign(&req, msg("opensea.io", "https://opensea.io", ATTACKER).as_bytes()).unwrap_err().code, codes::CONNECTION);
    assert_eq!(os.personal_sign(&req, b"0xdeadbeef").unwrap_err().code, codes::UNSUPPORTED);
}

// ---- Signed orders (EIP-712) ------------------------------------------------------------------

fn types(bulk_height: usize) -> Value {
    let mut t = json!({
        "EIP712Domain": [{"name":"name","type":"string"},{"name":"version","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
        "OrderComponents": [{"name":"offerer","type":"address"},{"name":"zone","type":"address"},{"name":"offer","type":"OfferItem[]"},{"name":"consideration","type":"ConsiderationItem[]"},{"name":"orderType","type":"uint8"},{"name":"startTime","type":"uint256"},{"name":"endTime","type":"uint256"},{"name":"zoneHash","type":"bytes32"},{"name":"salt","type":"uint256"},{"name":"conduitKey","type":"bytes32"},{"name":"counter","type":"uint256"}],
        "OfferItem": [{"name":"itemType","type":"uint8"},{"name":"token","type":"address"},{"name":"identifierOrCriteria","type":"uint256"},{"name":"startAmount","type":"uint256"},{"name":"endAmount","type":"uint256"}],
        "ConsiderationItem": [{"name":"itemType","type":"uint8"},{"name":"token","type":"address"},{"name":"identifierOrCriteria","type":"uint256"},{"name":"startAmount","type":"uint256"},{"name":"endAmount","type":"uint256"},{"name":"recipient","type":"address"}]
    });
    if bulk_height > 0 {
        t["BulkOrder"] = json!([{"name":"tree","type": format!("OrderComponents{}", "[2]".repeat(bulk_height))}]);
    }
    t
}

fn domain(version: &str) -> Value {
    json!({"name":"Seaport","version":version,"chainId":1,"verifyingContract":addresses::SEAPORT_V1_6})
}

fn item(kind: u8, token: Address, id: u64, amount: U256) -> Value {
    json!({"itemType": kind, "token": token, "identifierOrCriteria": id.to_string(), "startAmount": amount.to_string(), "endAmount": amount.to_string()})
}

fn paid(kind: u8, token: Address, id: u64, amount: U256, to: Address) -> Value {
    let mut v = item(kind, token, id, amount);
    v["recipient"] = json!(to);
    v
}

fn order(offer: Vec<Value>, consideration: Vec<Value>) -> Value {
    json!({
        "offerer": USER, "zone": addresses::SIGNED_ZONE_V2, "offer": offer, "consideration": consideration,
        "orderType": 2, "startTime": NOW.to_string(), "endTime": (NOW + 30 * 86400).to_string(),
        "zoneHash": B256::ZERO, "salt": "1", "conduitKey": addresses::CONDUIT_KEY, "counter": "0"
    })
}

/// A 10 ETH BAYC #7 listing: 9.65 to you, 1% to OpenSea, 2.5% to the creator.
fn listing() -> Value {
    order(
        vec![item(2, BAYC, 7, U256::from(1))],
        vec![
            paid(0, Address::ZERO, 0, eth(9_650), USER),
            paid(0, Address::ZERO, 0, eth(100), addresses::FEE_RECIPIENT),
            paid(0, Address::ZERO, 0, eth(250), CREATOR),
        ],
    )
}

/// A 9 WETH offer on any BAYC, 1% to OpenSea, 2.5% to the creator.
fn collection_offer() -> Value {
    order(
        vec![item(1, WETH, 0, eth(9_000))],
        vec![
            paid(4, BAYC, 0, U256::from(1), USER),
            paid(1, WETH, 0, eth(90), addresses::FEE_RECIPIENT),
            paid(1, WETH, 0, eth(225), CREATOR),
        ],
    )
}

fn sign(message: Value) -> Request {
    sign_typed(json!({"types": types(0), "domain": domain("1.6"), "primaryType": "OrderComponents", "message": message}))
}

fn sign_typed(td: Value) -> Request {
    request_at("eth_signTypedData_v4", json!([USER, td.to_string()]), NOW)
}

fn code(os: &OpenSea, req: &Request) -> &'static str {
    os.inspect(req).map(|_| "ok").unwrap_or_else(|e| e.code)
}

#[test]
fn listings_and_offers_are_signed() {
    let os = opensea_with(bayc_feed());
    assert_eq!(code(&os, &sign(listing())), "ok");
    assert_eq!(code(&os, &sign(collection_offer())), "ok");
}

#[test]
fn drainer_listings_are_refused() {
    let os = opensea_with(bayc_feed());
    // Listed at (almost) zero.
    let mut l = listing();
    l["consideration"] = json!([paid(0, Address::ZERO, 0, U256::from(1), USER)]);
    assert_eq!(code(&os, &sign(l.clone())), "opensea_price_below_floor");
    assert_eq!(code(&opensea(), &sign(l)), "opensea_price_below_floor");
    // Listed far below the floor.
    let mut l = listing();
    l["consideration"] = json!([paid(0, Address::ZERO, 0, eth(4_000), USER)]);
    assert_eq!(code(&os, &sign(l)), "opensea_price_below_floor");
    // The payment goes to a third party.
    let mut l = listing();
    l["consideration"][0]["recipient"] = json!(ATTACKER);
    assert_eq!(code(&os, &sign(l)), codes::RECIPIENT);
    // A fee item quietly paying the attacker.
    let mut l = listing();
    l["consideration"][2]["recipient"] = json!(ATTACKER);
    assert_eq!(code(&os, &sign(l.clone())), "opensea_fees");
    // Without a feed, a third party may take at most 10%.
    l["consideration"][2]["startAmount"] = json!(eth(2_000).to_string());
    l["consideration"][2]["endAmount"] = json!(eth(2_000).to_string());
    assert_eq!(code(&opensea(), &sign(l)), "opensea_fees");
    // An "OpenSea fee" above the cap.
    let mut l = listing();
    l["consideration"][1]["startAmount"] = json!(eth(1_000).to_string());
    l["consideration"][1]["endAmount"] = json!(eth(1_000).to_string());
    assert_eq!(code(&os, &sign(l)), "opensea_fees");
    // Paid in a token OpenSea doesn't use.
    let mut l = listing();
    l["consideration"] = json!([paid(1, ATTACKER, 0, eth(10_000), USER)]);
    assert_eq!(code(&os, &sign(l)), "opensea_currency");
    // "Any token from the collection".
    let mut l = listing();
    l["offer"] = json!([item(4, BAYC, 0, U256::from(1))]);
    assert_eq!(code(&os, &sign(l)), "opensea_order_shape");
    // A second NFT sent to the attacker.
    let mut l = listing();
    l["consideration"].as_array_mut().unwrap().push(paid(2, BAYC, 8, U256::from(1), ATTACKER));
    assert_eq!(code(&os, &sign(l)), codes::RECIPIENT);
    // Someone else's order.
    let mut l = listing();
    l["offerer"] = json!(ATTACKER);
    assert_eq!(code(&os, &sign(l)), codes::RECIPIENT);
}

#[test]
fn private_listings_mirror_the_listed_nft() {
    let os = opensea_with(bayc_feed());
    let mut l = listing();
    // OpenSea drops its own fee for private listings and sends the NFT to the named buyer.
    l["consideration"] = json!([
        paid(0, Address::ZERO, 0, eth(9_750), USER),
        paid(0, Address::ZERO, 0, eth(250), CREATOR),
        paid(2, BAYC, 7, U256::from(1), address!("2222222222222222222222222222222222222222")),
    ]);
    assert_eq!(code(&os, &sign(l.clone())), "ok");
    // A swap (an NFT to you) isn't an OpenSea flow.
    l["consideration"][2]["recipient"] = json!(USER);
    assert_eq!(code(&os, &sign(l)), "opensea_order_shape");
}

#[test]
fn order_envelope_rules() {
    let os = opensea_with(bayc_feed());
    let mut l = listing();
    l["zone"] = json!(ATTACKER);
    assert_eq!(code(&os, &sign(l)), "opensea_zone");
    let mut l = listing();
    l["zone"] = json!(Address::ZERO);
    l["orderType"] = json!(0);
    assert_eq!(code(&os, &sign(l)), "ok");
    let mut l = listing();
    l["orderType"] = json!(4);
    assert_eq!(code(&os, &sign(l)), "opensea_contract_order");
    let mut l = listing();
    l["conduitKey"] = json!(B256::repeat_byte(7));
    assert_eq!(code(&os, &sign(l)), "opensea_conduit");
    let mut l = listing();
    l["endTime"] = json!((NOW + 400 * 86400).to_string());
    assert_eq!(code(&os, &sign(l)), codes::DEADLINE);
    let wrong_version = json!({"types": types(0), "domain": domain("1.5"), "primaryType": "OrderComponents", "message": listing()});
    assert_eq!(code(&os, &sign_typed(wrong_version)), codes::TYPED_DATA);
    let mut renamed = types(0);
    renamed["ConsiderationItem"][5]["name"] = json!("payee");
    let mut message = listing();
    for c in message["consideration"].as_array_mut().unwrap() {
        let r = c.as_object_mut().unwrap().remove("recipient").unwrap();
        c["payee"] = r;
    }
    let td = json!({"types": renamed, "domain": domain("1.6"), "primaryType": "OrderComponents", "message": message});
    assert_eq!(code(&os, &sign_typed(td)), codes::TYPED_DATA);
}

#[test]
fn drainer_offers_are_refused() {
    let os = opensea_with(bayc_feed());
    // The NFT you pay for goes to the attacker.
    let mut o = collection_offer();
    o["consideration"][0]["recipient"] = json!(ATTACKER);
    assert_eq!(code(&os, &sign(o)), codes::RECIPIENT);
    // A "fake bid" far above the floor (bait for a worthless lookalike).
    let mut o = collection_offer();
    o["offer"] = json!([item(1, WETH, 0, eth(25_000))]);
    assert_eq!(code(&os, &sign(o)), "opensea_price_above_floor");
    // An offer that gets you nothing.
    let mut o = collection_offer();
    o["consideration"] = json!([paid(1, WETH, 0, eth(90), addresses::FEE_RECIPIENT)]);
    assert_eq!(code(&os, &sign(o)), "opensea_order_shape");
}

fn bulk(leaves: Vec<Value>, height: usize) -> Request {
    let mut level: Vec<Value> = leaves;
    for _ in 0..height {
        level = level.chunks(2).map(|p| json!(p)).collect();
    }
    let tree = level.pop().unwrap();
    sign_typed(json!({"types": types(height), "domain": domain("1.6"), "primaryType": "BulkOrder", "message": {"tree": tree}}))
}

fn padding() -> Value {
    json!({
        "offerer": Address::ZERO, "zone": Address::ZERO, "offer": [], "consideration": [], "orderType": 0,
        "startTime": "0", "endTime": "0", "zoneHash": B256::ZERO, "salt": "0", "conduitKey": B256::ZERO, "counter": "0"
    })
}

#[test]
fn bulk_orders_check_every_leaf() {
    let os = opensea_with(bayc_feed());
    assert_eq!(code(&os, &bulk(vec![listing(), collection_offer(), padding(), padding()], 2)), "ok");
    // One drainer order hidden among legitimate ones.
    let mut hidden = listing();
    hidden["consideration"] = json!([paid(0, Address::ZERO, 0, U256::from(1), USER)]);
    let err = os.inspect(&bulk(vec![listing(), padding(), hidden, padding()], 2)).unwrap_err();
    assert_eq!(err.code, "opensea_price_below_floor");
    assert!(err.reason.starts_with("bulk order 2"), "{}", err.reason);
    // Padding only.
    assert_eq!(code(&os, &bulk(vec![padding(), padding()], 1)), codes::TYPED_DATA);
    // A "padding" leaf that isn't all zeros is a real order and is checked.
    let mut fake_pad = padding();
    fake_pad["offerer"] = json!(USER);
    assert_ne!(code(&os, &bulk(vec![listing(), fake_pad], 1)), "ok");
    // A tree that doesn't have the declared shape doesn't even hash: it never reaches the policy.
    let td = json!({"types": types(2), "domain": domain("1.6"), "primaryType": "BulkOrder", "message": {"tree": [listing(), padding()]}});
    let json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":"eth_signTypedData_v4","params":[USER, td.to_string()]}}});
    assert!(request::parse(&json.to_string(), NOW).is_err());
    // Trees taller than the policy reads are refused.
    let tall = bulk(std::iter::once(listing()).chain(std::iter::repeat_n(padding(), (1 << 13) - 1)).collect(), 13);
    assert_eq!(code(&os, &tall), codes::TYPED_DATA);
}

#[test]
fn validate_on_chain_is_checked_like_signing() {
    let os = opensea_with(bayc_feed());
    let params = |to_you: U256| OrderParameters {
        offerer: USER,
        zone: Address::ZERO,
        offer: vec![OfferItem { itemType: 2, token: BAYC, identifierOrCriteria: U256::from(7), startAmount: U256::from(1), endAmount: U256::from(1) }],
        consideration: vec![ConsiderationItem { itemType: 0, token: Address::ZERO, identifierOrCriteria: U256::ZERO, startAmount: to_you, endAmount: to_you, recipient: USER }],
        orderType: 0,
        startTime: U256::from(NOW),
        endTime: U256::from(NOW + 86400),
        zoneHash: B256::ZERO,
        salt: U256::from(1),
        conduitKey: addresses::CONDUIT_KEY,
        totalOriginalConsiderationItems: U256::from(1),
    };
    let validate = |p| ISeaport::validateCall { orders: vec![super::seaport::Order { parameters: p, signature: Bytes::new() }] }.abi_encode();
    assert!(os.inspect(&tx_from(USER, addresses::SEAPORT_V1_6, validate(params(eth(9_000))), U256::ZERO, NOW)).is_ok());
    assert_eq!(code(&os, &tx_from(USER, addresses::SEAPORT_V1_6, validate(params(U256::from(1))), U256::ZERO, NOW)), "opensea_price_below_floor");
    // A private-listing purchase: the user's counter order pays, the seller's order sends the NFT.
    let seller = address!("2222222222222222222222222222222222222222");
    let mut listing = params(eth(9_000));
    listing.offerer = seller;
    listing.consideration[0].recipient = seller;
    listing.consideration.push(ConsiderationItem { itemType: 2, token: BAYC, identifierOrCriteria: U256::from(7), startAmount: U256::from(1), endAmount: U256::from(1), recipient: USER });
    let counter = OrderParameters {
        offerer: USER,
        offer: vec![OfferItem { itemType: 0, token: Address::ZERO, identifierOrCriteria: U256::ZERO, startAmount: eth(9_000), endAmount: eth(9_000) }],
        consideration: vec![],
        totalOriginalConsiderationItems: U256::ZERO,
        ..params(U256::ZERO)
    };
    let adv = |p| AdvancedOrder { parameters: p, numerator: alloy::primitives::Uint::from(1), denominator: alloy::primitives::Uint::from(1), signature: Bytes::new(), extraData: Bytes::new() };
    let call = ISeaport::matchAdvancedOrdersCall { orders: vec![adv(listing.clone()), adv(counter.clone())], criteriaResolvers: vec![], fulfillments: vec![], recipient: Address::ZERO }.abi_encode();
    let insp = os.inspect(&tx_from(USER, addresses::SEAPORT_V1_6, call.clone(), eth(9_000), NOW)).unwrap();
    assert_eq!(insp.expect.max_outflow.get(&Asset::Native), Some(&eth(9_000)));
    // Without the NFT to the user, the counter order pays for nothing.
    listing.consideration.pop();
    let call = ISeaport::matchAdvancedOrdersCall { orders: vec![adv(listing), adv(counter)], criteriaResolvers: vec![], fulfillments: vec![], recipient: Address::ZERO }.abi_encode();
    assert_eq!(code(&os, &tx_from(USER, addresses::SEAPORT_V1_6, call, eth(9_000), NOW)), "opensea_order_shape");
}

#[test]
fn unknown_seaport_calls_and_chains_are_refused() {
    let os = opensea();
    assert_eq!(code(&os, &tx_from(USER, addresses::SEAPORT_V1_6, vec![1, 2, 3, 4], U256::ZERO, NOW)), codes::SELECTOR);
    let inc = ISeaport::incrementCounterCall {}.abi_encode();
    assert_eq!(code(&os, &tx_from(USER, addresses::SEAPORT_V1_6, inc, U256::ZERO, NOW)), "ok");
    // Seaport 1.5 isn't OpenSea's anymore.
    let old = address!("00000000000000ADc04C56Bf30aC9d3c0aAF14dC");
    let data: Bytes = fixtures::BASIC_BUY.data.parse().unwrap();
    assert_eq!(code(&os, &tx_from(USER, old, data.to_vec(), U256::ZERO, NOW)), codes::CONTRACT);
}

mod fixtures {
// Real Ethereum mainnet OpenSea transactions (calldata ends with OpenSea's 0x3d958fe2 domain tag).
#[allow(dead_code)]
pub struct Fixture { pub name: &'static str, pub hash: &'static str, pub block: u64, pub time: u64, pub from: &'static str, pub value: u64, pub data: &'static str }
/// basic order: buy an ERC-721 for ETH (bulk-signed listing).
pub const BASIC_BUY: Fixture = Fixture { name: "basic order: buy an ERC-721 for ETH (bulk-signed listing)", hash: "0xbb1e9effd29f7f869992b49efe3354166e663dce9a2726c2e3c10c9201080d22", block: 26602727, time: 1796940923, from: "0xc3E0fe81C304D95B8a19E182716d482a381198E6", value: 17000000000000000, data: "0x00000000000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000003bcacbbb91e000000000000000000000000000068cfd47ae3e4a96c74b255e02939749434aafba0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000a7f87e8d193e29bf1ed050fdd511b79fe0264d8b000000000000000000000000000000000000000000000000000000000001a01d00000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000006a7d8dd7000000000000000000000000000000000000000000000000000000006b6adbd700000000000000000000000000000000000000000000000000000000000000003d958fe20000000000000000000000000000000000000000a571dd5943630cc10000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f00000000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f00000000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000024000000000000000000000000000000000000000000000000000000000000002a0000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000009a9d359ca0000000000000000000000000000000a26b00c1f0df003000390027140000faa71900000000000000000000000000000000000000000000000000000000000000c334c1e77fbdb8c42c5997d2b79ccb680ca1d817d9ec9f87280f16c8e46d54e57df8a1581a9ad414b60fbfe72c5eeb9bfa246702586f3318811b380cfbe0b01b75000000a8d21988cf09a460fac78bf01d7b6f04ae953f9ffc1c2935d1fd05478cfdc05eeca6515e50ceecf39bcdb80f1dd2cbb82c8c287452ae5258aa21a160780b39e2d9331b4bf93bb9d2eff76bf29cc4deefc435dcced3e48fbdef26a737dff4bac907394304d0eab85259521d01652b9ceca2bfbb4d8b6a8fda02c67034d8e15a8900000000000000000000000000000000000000000000000000000000003d958fe2" };
/// fulfillAdvancedOrder: buy with a creator fee.
pub const ADVANCED_BUY: Fixture = Fixture { name: "fulfillAdvancedOrder: buy with a creator fee", hash: "0xcb83777ee8bff3c9f6ccc83c1dad37d80d1b0b2afb0cf404939c9be370d12714", block: 26602732, time: 1796940983, from: "0x64bDb72410b629bA48FA8bd20E909B5b64B943B9", value: 17200000000000000, data: "0xe7acab24000000000000000000000000000000000000000000000000000000000000008000000000000000000000000000000000000000000000000000000000000007a00000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f000000000000000000000000000064bdb72410b629ba48fa8bd20e909b5b64b943b900000000000000000000000000000000000000000000000000000000000000a00000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000005200000000000000000000000000000000000000000000000000000000000000660000000000000000000000000ebad3ac3a7cb423ca9205917b8e2c826f2785db5000000000000000000000000000056f7000000ece9003ca63978907a00ffd100000000000000000000000000000000000000000000000000000000000000016000000000000000000000000000000000000000000000000000000000000002200000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000006b1974fd000000000000000000000000000000000000000000000000000000006b22af7d00000000000000000000000000000000000000000000000000000000000000003d958fe20000000000000000000000000000000000000000323c6205b5d6d91e0000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f00000000000000000000000000000000000000000000000000000000000000000003000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000020000000000000000000000008fe1a377b83921fe1429adb1b8fbfecd45de9cd80000000000000000000000000000000000000000000000000000000000000d2d0000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000030000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000039227e694720000000000000000000000000000000000000000000000000000039227e69472000000000000000000000000000ebad3ac3a7cb423ca9205917b8e2c826f2785db500000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000009c6edee6c00000000000000000000000000000000000000000000000000000009c6edee6c0000000000000000000000000000000a26b00c1f0df003000390027140000faa71900000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000035c61c9f5200000000000000000000000000000000000000000000000000000035c61c9f520000000000000000000000000006dad8c31ffd65310a3135080cf70e23f2fca52a20000000000000000000000000000000000000000000000000000000000000103ebb00bbdd0201f8309bd47533334d0061b9787b690aa8a1a4c22b5f1c21d5d1911bf4baa8fb3b1946b6a41786d270572faa5a277416f5d88dc0768617dbf04e800000985f852b01b3fe63ac86ce6d61ace25fec42c436a640e25badfa694e3a891d611c096c06322947a50a06af1e5586ba45b0ccb2ab8bea0d2284792573e9cc6bde930f0cd8084ceb9ff2de5ac492d650491c526bdbf61f4b6c7d656decbfd262d69b9e5c685bd06f2cd189e69e9e676a48cceffad86fa7abbc53bc1e36d75663a9e2ab66d3fde80cfac88232b7add0ef4b5908cbe8946ee3a1c257cef7accfc0b940e49ceca6564572538ab4bf6023a80f6a6fce1474bb6f2f2a853d2647cc1ca30000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000920064bdb72410b629ba48fa8bd20e909b5b64b943b9000000006b1b25dbb3a36291c242f0c663c5fa76b383a450bd05a8d4231f9c301ada5e4bb7bbe35bc78dbdbd461552ef808af1fb29f630461b6019ab2397236ca3cd58eb406cb09a080000000000000000000000000000000000000000000000000000000000000000721c008fdff27bf06e7e123956e2fe03b63342e3000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000003d958fe2" };
/// fulfillAdvancedOrder: accept a collection offer (criteria resolver).
pub const COLLECTION_OFFER_ACCEPT: Fixture = Fixture { name: "fulfillAdvancedOrder: accept a collection offer (criteria resolver)", hash: "0xc7df2a6f7e8bb1bb3c7b4dbcb581f6616116809308c71eb6106a677bb36e51c0", block: 26602706, time: 1796940671, from: "0xA76f73559973964dB056Ed859732dA68636D9f3c", value: 0, data: "0xe7acab24000000000000000000000000000000000000000000000000000000000000008000000000000000000000000000000000000000000000000000000000000006000000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f0000000000000000000000000000a76f73559973964db056ed859732da68636d9f3c00000000000000000000000000000000000000000000000000000000000000a000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000046000000000000000000000000000000000000000000000000000000000000004e00000000000000000000000003b858837155f9ba32259b48140a48886f8c7260e000000000000000000000000000056f7000000ece9003ca63978907a00ffd100000000000000000000000000000000000000000000000000000000000000016000000000000000000000000000000000000000000000000000000000000002200000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000006b1b2276000000000000000000000000000000000000000000000000000000006b1b25fa0000000000000000000000000000000000000000000000000000000000000000360c6ebe0000000000000000000000000000000000000000c8204cc94711746e0000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f0000000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000c02aaa39b223fe8d0a0e5c4f27ead9083c756cc200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000b5e620f480000000000000000000000000000000000000000000000000000000b5e620f480000000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000400000000000000000000000031d4da52c12542ac3d6aadba5ed26a3a563a86dc0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000010000000000000000000000003b858837155f9ba32259b48140a48886f8c7260e0000000000000000000000000000000000000000000000000000000000000001000000000000000000000000c02aaa39b223fe8d0a0e5c4f27ead9083c756cc20000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001d1a94a2000000000000000000000000000000000000000000000000000000001d1a94a20000000000000000000000000000000a26b00c1f0df003000390027140000faa719000000000000000000000000000000000000000000000000000000000000004144635c9f0069f810f9ecb58110badb04b3e6890c62a3f495864918e4cd9d5ef03a255c54578e46018877cb11b1837a72233d4124e73432d2b13a6f232b3f9a9f1b00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000007e00a76f73559973964db056ed859732da68636d9f3c000000006b1b249daba292c7dce72946252bb16749b4fd0f5fa3e4589ac56b17215107d7efe6c79d922b79516074f08d59923700311ca1b9493193e9d5875d0bd0e16b626a728050000000000000000000000000000000000000000000000000000000000000002197000000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000020000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000219700000000000000000000000000000000000000000000000000000000000000a000000000000000000000000000000000000000000000000000000000000000003d958fe2" };
/// fulfillAvailableAdvancedOrders: buy two listings.
pub const SWEEP: Fixture = Fixture { name: "fulfillAvailableAdvancedOrders: buy two listings", hash: "0x61ccb1fbea7c1c659b356bd05f4ff71f11cde91846d8ac1eaedb52a031412796", block: 26602735, time: 1796941019, from: "0x9027e28208247867283770561492A0949b6D72aF", value: 3850000000000000, data: "0x87201b4100000000000000000000000000000000000000000000000000000000000000e00000000000000000000000000000000000000000000000000000000000000e000000000000000000000000000000000000000000000000000000000000000e200000000000000000000000000000000000000000000000000000000000000f400000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f00000000000000000000000000009027e28208247867283770561492a0949b6d72af00000000000000000000000000000000000000000000000000000000000000020000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000004000000000000000000000000000000000000000000000000000000000000006a000000000000000000000000000000000000000000000000000000000000000a000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000052000000000000000000000000000000000000000000000000000000000000005a000000000000000000000000033aaec8f773a0023f929eb075dc68053b6c4f5ed000000000000000000000000000056f7000000ece9003ca63978907a00ffd100000000000000000000000000000000000000000000000000000000000000016000000000000000000000000000000000000000000000000000000000000002200000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000006b1b245c000000000000000000000000000000000000000000000000000000006b1b26f000000000000000000000000000000000000000000000000000000000000000003d958fe200000000000000000000000000000000000000001e044e76f1786cd30000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f0000000000000000000000000000000000000000000000000000000000000000000300000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000002000000000000000000000000f3735222c5ce5720bf9eba23a8f647b521b698ce000000000000000000000000000000000000000000000000000000000000035a00000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000300000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000066dbb0cb8980000000000000000000000000000000000000000000000000000066dbb0cb8980000000000000000000000000033aaec8f773a0023f929eb075dc68053b6c4f5ed00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001181fd69740000000000000000000000000000000000000000000000000000001181fd6974000000000000000000000000000000a26b00c1f0df003000390027140000faa71900000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000005789f30f440000000000000000000000000000000000000000000000000000005789f30f440000000000000000000000000093bb928f51b384ab63edab11ff258e68e25dc7c30000000000000000000000000000000000000000000000000000000000000041da4e3420854049a3923613094f4dc3c36bf5aedbbef363749d47dd020e9bccc050fe9ba34e1ae51c1ade5a4e5a2cbaec31738b4195a6494be11232eb3d1be67f1b000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000092009027e28208247867283770561492a0949b6d72af000000006b1b25f0d5302646de29891a9ae68c6c2028e7c473400e71224cec0748fbc457c83e34735ed45e5a14ccbba4f081e7053bb3531c10719b347871f68cb7e91ee7f5aeaea8080000000000000000000000000000000000000000000000000000000000000000721c008fdff27bf06e7e123956e2fe03b63342e3000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000a000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000052000000000000000000000000000000000000000000000000000000000000005a000000000000000000000000033aaec8f773a0023f929eb075dc68053b6c4f5ed000000000000000000000000000056f7000000ece9003ca63978907a00ffd100000000000000000000000000000000000000000000000000000000000000016000000000000000000000000000000000000000000000000000000000000002200000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000006b1b245c000000000000000000000000000000000000000000000000000000006b1b26f000000000000000000000000000000000000000000000000000000000000000003d958fe2000000000000000000000000000000000000000091ddb7d18ba202410000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f0000000000000000000000000000000000000000000000000000000000000000000300000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000002000000000000000000000000f3735222c5ce5720bf9eba23a8f647b521b698ce000000000000000000000000000000000000000000000000000000000000091600000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000300000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000066dbb0cb8980000000000000000000000000000000000000000000000000000066dbb0cb8980000000000000000000000000033aaec8f773a0023f929eb075dc68053b6c4f5ed00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001181fd69740000000000000000000000000000000000000000000000000000001181fd6974000000000000000000000000000000a26b00c1f0df003000390027140000faa71900000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000005789f30f440000000000000000000000000000000000000000000000000000005789f30f440000000000000000000000000093bb928f51b384ab63edab11ff258e68e25dc7c3000000000000000000000000000000000000000000000000000000000000004141504cef804c52e942563164c016b6f726f0ee8533f487d6fbd8985d9621fb1b3ab5d8ad3c2bb5a7c008dbe6455350064c9f4870cbf46d0c8c2f5ada3d4c58b01b000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000092009027e28208247867283770561492a0949b6d72af000000006b1b25f0e242b996a9e108190efb31e2258645f8738a19a53b780c98a351cab30f4e892322c6e3f359b55bf4d4f35a12c394bd9b6a84b683c4333e4b7c6e9505a461971e080000000000000000000000000000000000000000000000000000000000000000721c008fdff27bf06e7e123956e2fe03b63342e3000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000004000000000000000000000000000000000000000000000000000000000000000a000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000030000000000000000000000000000000000000000000000000000000000000060000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001a00000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000020000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000023d958fe2" };
/// matchAdvancedOrders: accept an offer with a counter-listing.
pub const MATCH_ACCEPT: Fixture = Fixture { name: "matchAdvancedOrders: accept an offer with a counter-listing", hash: "0x21ae7e8c133980467ad08fa39a6407ab85a352c18f01f6c6b875dcaf9c880cda", block: 26602707, time: 1796940683, from: "0x59b0Bc0E790085A90D3EE4D0be139841C24aFaf8", value: 0, data: "0xf2d12b1200000000000000000000000000000000000000000000000000000000000000800000000000000000000000000000000000000000000000000000000000000a400000000000000000000000000000000000000000000000000000000000000b4000000000000000000000000059b0bc0e790085a90d3ee4d0be139841c24afaf80000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000004000000000000000000000000000000000000000000000000000000000000005c000000000000000000000000000000000000000000000000000000000000000a000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000046000000000000000000000000000000000000000000000000000000000000004e0000000000000000000000000369492c9bad36280d07da79af7ce20e41b575bb8000000000000000000000000000056f7000000ece9003ca63978907a00ffd100000000000000000000000000000000000000000000000000000000000000016000000000000000000000000000000000000000000000000000000000000002200000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000006b1b2272000000000000000000000000000000000000000000000000000000006b1b2c4a00000000000000000000000000000000000000000000000000000000000000003d958fe20000000000000000000000000000000000000000ddd92b3427dd04af0000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f0000000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000c02aaa39b223fe8d0a0e5c4f27ead9083c756cc200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000026b97e040d40000000000000000000000000000000000000000000000000000026b97e040d40000000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000500000000000000000000000048fbfdf6e6d361339e575e6a4efa2ff8cbbec107000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000369492c9bad36280d07da79af7ce20e41b575bb80000000000000000000000000000000000000000000000000000000000000001000000000000000000000000c02aaa39b223fe8d0a0e5c4f27ead9083c756cc20000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000063228a47d000000000000000000000000000000000000000000000000000000063228a47d0000000000000000000000000000000a26b00c1f0df003000390027140000faa71900000000000000000000000000000000000000000000000000000000000000412c17742d6bc85a03bccf4ae89d6be58398ae9d110f2f9566ddb677a3045a10443a58e500bfcf86c7043d1131715cc2301db94b5bd503f9660a008fb93ad83c241b00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000007e0059b0bc0e790085a90d3ee4d0be139841c24afaf8000000006b1b24a8ff24ec18e3f92442ab36f3dae2366fd564ade01c721c87151026bbb21677cddf814f5d391f0187c784dee8bfb1c3c44f160a0975bf9b9f2cfa0d93d1b34a9006000000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000000a00000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000003a000000000000000000000000000000000000000000000000000000000000003c000000000000000000000000059b0bc0e790085a90d3ee4d0be139841c24afaf80000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000016000000000000000000000000000000000000000000000000000000000000002200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000006b1b2272000000000000000000000000000000000000000000000000000000006b1b2c4a00000000000000000000000000000000000000000000000000000000000000003d958fe20000000000000000000000000000000000000000345172f689a88fe50000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f000000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000300000000000000000000000048fbfdf6e6d361339e575e6a4efa2ff8cbbec10700000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000001000000000000000000000000c02aaa39b223fe8d0a0e5c4f27ead9083c756cc200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000026565b79c570000000000000000000000000000000000000000000000000000026565b79c5700000000000000000000000000059b0bc0e790085a90d3ee4d0be139841c24afaf80000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000020000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000a000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000003000000000000000000000000000000000000000000000000000000000000006000000000000000000000000000000000000000000000000000000000000001600000000000000000000000000000000000000000000000000000000000000260000000000000000000000000000000000000000000000000000000000000004000000000000000000000000000000000000000000000000000000000000000a0000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000004000000000000000000000000000000000000000000000000000000000000000a0000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000004000000000000000000000000000000000000000000000000000000000000000a00000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000003d958fe2" };
/// cancel a listing.
pub const CANCEL: Fixture = Fixture { name: "cancel a listing", hash: "0x2a6b882a87d07d5e9a4773a43104e09ad619b993cbb571fc4e9fecc1d8115d56", block: 26602738, time: 1796941055, from: "0x39293D512C1939CB1c2EABE00918418bBe76C5C0", value: 0, data: "0xfd9f1e1000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000002000000000000000000000000039293d512c1939cb1c2eabe00918418bbe76c5c00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000016000000000000000000000000000000000000000000000000000000000000002200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000006b1b1cdc000000000000000000000000000000000000000000000000000000006b42a9dc00000000000000000000000000000000000000000000000000000000000000003d958fe200000000000000000000000000000000000000006127d0b07f175a3a0000007b02230091a7ed01230072f7006a004d60a8d4e71d599b8104250f000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000200000000000000000000000081c6f23722af96d6a59fd78a654af9d5b34ef48a0000000000000000000000000000000000000000000000000000000000000e8e0000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000020000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000034c1ff0eea20000000000000000000000000000000000000000000000000000034c1ff0eea200000000000000000000000000039293d512c1939cb1c2eabe00918418bbe76c5c00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000886c98b760000000000000000000000000000000000000000000000000000000886c98b760000000000000000000000000000000a26b00c1f0df003000390027140000faa719" };
}
