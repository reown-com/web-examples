//! ABI bindings for Blur's contracts, from the verified sources of the implementations behind
//! the proxies in [`super::addresses`] (`OrderStructs.sol` for V1, `Structs.sol` for V2 and
//! Blend, `BlurPool.sol`, `ExecutionDelegate.sol`).

#![allow(missing_docs)]

use alloy::sol;

sol! {
    // ---- Blur Exchange V1 ----
    struct Fee {
        uint16 rate;
        address recipient;
    }

    struct Order {
        address trader;
        uint8 side;
        address matchingPolicy;
        address collection;
        uint256 tokenId;
        uint256 amount;
        address paymentToken;
        uint256 price;
        uint256 listingTime;
        uint256 expirationTime;
        Fee[] fees;
        uint256 salt;
        bytes extraParams;
    }

    interface IBlurExchange {
        function cancelOrder(Order order) external;
        function cancelOrders(Order[] orders) external;
        function incrementNonce() external;
    }

    // ---- Blur Exchange V2 ----
    struct FeeRate {
        address recipient;
        uint16 rate;
    }

    struct OrderV2 {
        address trader;
        address collection;
        bytes32 listingsRoot;
        uint256 numberOfListings;
        uint256 expirationTime;
        uint8 assetType;
        FeeRate makerFee;
        uint256 salt;
    }

    struct Listing {
        uint256 index;
        uint256 tokenId;
        uint256 amount;
        uint256 price;
    }

    struct Taker {
        uint256 tokenId;
        uint256 amount;
    }

    struct Exchange {
        uint256 index;
        bytes32[] proof;
        Listing listing;
        Taker taker;
    }

    struct TakeAsk {
        OrderV2[] orders;
        Exchange[] exchanges;
        FeeRate takerFee;
        bytes signatures;
        address tokenRecipient;
    }

    struct TakeAskSingle {
        OrderV2 order;
        Exchange exchange;
        FeeRate takerFee;
        bytes signature;
        address tokenRecipient;
    }

    struct TakeBid {
        OrderV2[] orders;
        Exchange[] exchanges;
        FeeRate takerFee;
        bytes signatures;
    }

    struct TakeBidSingle {
        OrderV2 order;
        Exchange exchange;
        FeeRate takerFee;
        bytes signature;
    }

    struct Cancel {
        bytes32 hash;
        uint256 index;
        uint256 amount;
    }

    interface IBlurExchangeV2 {
        function takeAsk(TakeAsk inputs, bytes oracleSignature) external payable;
        function takeAskPool(TakeAsk inputs, bytes oracleSignature, uint256 amountToWithdraw) external payable;
        function takeAskSingle(TakeAskSingle inputs, bytes oracleSignature) external payable;
        function takeAskSinglePool(TakeAskSingle inputs, bytes oracleSignature, uint256 amountToWithdraw) external payable;
        function takeBid(TakeBid inputs, bytes oracleSignature) external;
        function takeBidSingle(TakeBidSingle inputs, bytes oracleSignature) external;
        function cancelTrades(Cancel[] cancels) external;
        function incrementNonce() external;
    }

    // ---- BlurPool ----
    interface IBlurPool {
        function deposit() external payable;
        function deposit(address user) external payable;
        function withdraw(uint256 amount) external;
    }

    // ---- Blend ----
    struct Lien {
        address lender;
        address borrower;
        address collection;
        uint256 tokenId;
        uint256 amount;
        uint256 startTime;
        uint256 rate;
        uint256 auctionStartBlock;
        uint256 auctionDuration;
    }

    struct LienPointer {
        Lien lien;
        uint256 lienId;
    }

    interface IBlend {
        function repay(Lien lien, uint256 lienId) external;
        function seize(LienPointer[] lienPointers) external;
        function startAuction(Lien lien, uint256 lienId) external;
        function cancelOffer(uint256 salt) external;
        function cancelOffers(uint256[] salts) external;
        function incrementNonce() external;
    }

    // ---- ExecutionDelegate (V1) ----
    interface IExecutionDelegate {
        function grantApproval() external;
        function revokeApproval() external;
    }
}

/// V1 `Side`.
pub const BUY: u8 = 0;
pub const SELL: u8 = 1;
/// V2 `AssetType`.
pub const ERC721: u8 = 0;
pub const ERC1155: u8 = 1;
