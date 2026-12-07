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
    // `sezsb1:` is an auction bid, not a ticket. `sezs1` is not a prefix of it.
    let hex: String = text[i + 6..].chars().take(64).collect();
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

/// Auction bid memo `sezsb1:<32 hex auction>:<64 hex bidder tag>`.
pub fn bid_of(text: &str) -> Option<(String, String)> {
    let rest = text.trim().strip_prefix("sezsb1:")?;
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
        let text = format!("sezsb1:{auction}:{tag}");
        assert_eq!(bid_of(&text), Some((auction, tag)));
        assert_eq!(commitment_of(&text), None);
        assert_eq!(bid_of(&format!("sezs1:{C}")), None);
    }
}
