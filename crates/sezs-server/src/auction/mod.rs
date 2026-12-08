//! Artist auction book. Book state only. Signing stays in zafu frostd.
//! This process does not authorize a spend.

pub mod machine;
pub mod service;

pub use machine::{
    parse_bid_memo, refund_due, Auction, AuctionError, DUST_ZAT, GAS_PER_BID_TX, MEMO_DOMAIN,
    MEMO_TAG,
};
pub use service::{AuctionService, AuctionServiceConfig};
