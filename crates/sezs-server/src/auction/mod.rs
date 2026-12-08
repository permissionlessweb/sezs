//! Artist auction book. Authorization state only; signing stays in zafu frostd.

pub mod machine;
pub mod service;

pub use machine::{
    parse_bid_memo, refund_due, Auction, AuctionError, DUST_ZAT, GAS_PER_BID_TX, MEMO_DOMAIN,
    MEMO_TAG,
};
pub use service::{AuctionService, AuctionServiceConfig};
