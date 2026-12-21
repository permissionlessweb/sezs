//! Ticket memos: `sezs1:<64 hex commitment>`, UTF-8 text (ZIP-302).

/// Text of a ZIP-302 memo, or None for an empty/binary memo.
pub fn memo_text(bytes: &[u8]) -> Option<String> {
    let first = *bytes.first()?;
    // 0xF5.. are "no memo" / arbitrary-data markers.
    if first >= 0xF5 {
        return None;
    }
    let end = bytes.iter().rposition(|b| *b != 0).map(|i| i + 1).unwrap_or(0);
    std::str::from_utf8(&bytes[..end]).ok().map(|s| s.to_string())
}

/// The commitment a ticket memo names (lowercase hex), if any.
pub fn commitment_of(text: &str) -> Option<String> {
    let i = text.find("sezs1:")?;
    let hex: String = text[i + 6..].chars().take(64).collect();
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

/// Optional 16-hex referral link tag from `sezs1:<64 hex>;l:<16 hex>`.
pub fn link_tag_of(text: &str) -> Option<String> {
    let i = text.find(";l:")?;
    let tag: String = text[i + 3..].chars().take(16).collect();
    (tag.len() == 16 && tag.chars().all(|c| c.is_ascii_hexdigit())).then(|| tag.to_ascii_lowercase())
}

/// Auction memo type tag. Parsers compare this literal.
///
/// It is hex(SHA-256("sezs.auction.memo.v2")[..16]). The hash input is only
/// that domain string, so the tag does not authenticate the auction id or the
/// bidder. 128 bits is a 2^64 birthday bound, which stops an accidental clash
/// with another tag. The tag is hex, so it cannot contain the ticket stem
/// `sezs1`. The server crate locks the same bytes by recomputing the hash.
pub const AUCTION_MEMO_TAG: &str = "64eca326e18e27e66a3fc8ed146d55c0";

/// `TAG:<32 hex auction>:<64 hex bidder tag>`, strict prefix, nothing after.
pub fn bid_of(text: &str) -> Option<(String, String)> {
    let rest = text.trim().strip_prefix(AUCTION_MEMO_TAG)?;
    let rest = rest.strip_prefix(':')?;
    let (auction, tag) = rest.split_once(':')?;
    if auction.len() != 32
        || tag.len() != 64
        || !auction.chars().all(|c| c.is_ascii_hexdigit())
        || !tag.chars().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    Some((auction.to_ascii_lowercase(), tag.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: &str = "912fa2e76e7b76fd58491f66e500d34a2fffc885512c3446c969e0c796d2451d";

    #[test]
    fn reads_text_memos() {
        let mut m = format!("sezs1:{C}").into_bytes();
        m.resize(512, 0);
        let t = memo_text(&m).unwrap();
        assert_eq!(commitment_of(&t).as_deref(), Some(C));
    }

    #[test]
    fn ignores_empty_binary_and_short_memos() {
        let mut empty = vec![0xF6u8];
        empty.resize(512, 0);
        assert_eq!(memo_text(&empty), None);
        assert_eq!(commitment_of("sezs1:abcd"), None);
        assert_eq!(commitment_of("hello"), None);
        assert_eq!(commitment_of(&format!("Ticket sezs1:{}", C.to_uppercase())).as_deref(), Some(C));
        let bad = format!("sezs1:{}zz", &C[..62]);
        assert_eq!(commitment_of(&bad), None);
    }

    #[test]
    fn bid_memo_is_not_a_ticket_commitment() {
        let auction = "ab".repeat(16);
        let tag = "cd".repeat(32);
        let text = format!("{AUCTION_MEMO_TAG}:{auction}:{tag}");
        assert_eq!(bid_of(&text), Some((auction.clone(), tag.clone())));
        assert_eq!(commitment_of(&text), None);
        assert_eq!(bid_of(&format!("sezs1:{C}")), None);
        assert_eq!(bid_of(&format!("sezsb1:{auction}:{tag}")), None);
        assert_eq!(bid_of(&format!("note {text}")), None);
        assert!(!AUCTION_MEMO_TAG.contains('s'));
    }

    #[test]
    fn extracts_referral_link_tag_from_ticket_memo() {
        let tag = "0123456789abcdef";
        let text = format!("sezs1:{C};l:{tag}");
        assert_eq!(commitment_of(&text).as_deref(), Some(C));
        assert_eq!(link_tag_of(&text).as_deref(), Some(tag));
        assert_eq!(link_tag_of(&format!("sezs1:{C}")), None);
        assert_eq!(link_tag_of(&format!("sezs1:{C};l:short")), None);
        assert_eq!(link_tag_of(&format!("sezs1:{C};l:zzzzzzzzzzzzzzzz")), None);
    }

    #[test]
    fn auction_tag_is_the_domain_prefix() {
        use sha2::{Digest, Sha256};
        let dig = Sha256::digest(b"sezs.auction.memo.v2");
        assert_eq!(AUCTION_MEMO_TAG, hex::encode(&dig[..16]));
    }
}
