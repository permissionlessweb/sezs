//! Check-in framing from zigner `sezs/bonsai-usher-checkin` `0ac6daa00`.
//!
//! `frame` is `[context.len() as u8] || context || message`. The
//! check-in context is `SEZS-USHER-CHECKIN-V1`. A Zcash spend context
//! is a different value and must not be accepted as a check-in.

pub const CHECKIN_CONTEXT: &[u8] = b"SEZS-USHER-CHECKIN-V1";
pub const PUBLIC_KEY_LEN: usize = 40;
pub const SIGNATURE_LEN: usize = 7812;
pub const MESSAGE_MAX_LEN: usize = 4096;

pub fn frame_context(context: &[u8], message: &[u8]) -> Result<Vec<u8>, &'static str> {
    let length = u8::try_from(context.len()).map_err(|_| "context")?;
    let mut bytes = Vec::with_capacity(1 + context.len() + message.len());
    bytes.push(length);
    bytes.extend_from_slice(context);
    bytes.extend_from_slice(message);
    Ok(bytes)
}

pub fn canonical_checkin(
    event_id: &str,
    public_key: &[u8],
    ticket_id: &str,
    nonce: u64,
) -> Result<String, &'static str> {
    if event_id.is_empty() || event_id.contains('\n') || event_id.contains('\r') {
        return Err("event id");
    }
    if ticket_id.is_empty() || ticket_id.contains('\n') || ticket_id.contains('\r') {
        return Err("ticket id");
    }
    if public_key.len() != PUBLIC_KEY_LEN {
        return Err("public key");
    }
    let text = format!(
        "SEZS-USHER-CHECKIN-V1\nevent: {event_id}\nusher: {}\nticket: {ticket_id}\nnonce: {nonce}",
        hex_encode(public_key)
    );
    if text.len() > MESSAGE_MAX_LEN {
        return Err("message too long");
    }
    Ok(text)
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn decode_hex(text: &str) -> Result<Vec<u8>, &'static str> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("hex");
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hi = hex_val(bytes[i])?;
        let lo = hex_val(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}

fn hex_val(byte: u8) -> Result<u8, &'static str> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err("hex"),
    }
}

/// What the runtime will hand a future chain client. The signature
/// length is checked. The signature is not verified.
#[derive(Debug)]
pub struct FramedCheckin {
    pub framed: Vec<u8>,
    pub public_key: Vec<u8>,
}

pub fn accept_checkin(
    message: &str,
    public_key_hex: &str,
    signature_hex: &str,
    context: &[u8],
) -> Result<FramedCheckin, &'static str> {
    if context != CHECKIN_CONTEXT {
        return Err("context");
    }
    if message.len() > MESSAGE_MAX_LEN || message.contains('\r') || message.ends_with('\n') {
        return Err("message");
    }
    if !message.starts_with("SEZS-USHER-CHECKIN-V1\n") {
        return Err("message");
    }
    let public_key = decode_hex(public_key_hex)?;
    if public_key.len() != PUBLIC_KEY_LEN {
        return Err("public key");
    }
    let signature = decode_hex(signature_hex)?;
    if signature.len() != SIGNATURE_LEN {
        return Err("signature");
    }
    let usher_line = format!("usher: {}", hex_encode(&public_key));
    if !message.split('\n').any(|line| line == usher_line) {
        return Err("usher");
    }
    let framed = frame_context(context, message.as_bytes())?;
    if framed.len() <= message.len() || framed[0] != context.len() as u8 {
        return Err("frame");
    }
    Ok(FramedCheckin { framed, public_key })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn golden_text_frames_with_the_length_byte_and_keeps_the_raw_hash() {
        let pk = [0xabu8; PUBLIC_KEY_LEN];
        let text = canonical_checkin("e2e-night", &pk, "ticket-1", 0).unwrap();
        let digest = hex_encode(&Sha256::digest(text.as_bytes()));
        assert_eq!(
            digest,
            "151d292964b8ed9015a325616e5bb308aff57b45101b79b80ee181513e0e2c67"
        );
        let framed = frame_context(CHECKIN_CONTEXT, text.as_bytes()).unwrap();
        assert_eq!(framed[0], 21);
        assert_eq!(&framed[1..22], CHECKIN_CONTEXT);
        assert_eq!(&framed[22..], text.as_bytes());
        assert_eq!(framed.len(), text.len() + 22);
        let spend = b"ZCASH/PQ/OUT/test\x00\x01";
        let accepted = accept_checkin(
            &text,
            &hex_encode(&pk),
            &"ab".repeat(SIGNATURE_LEN),
            CHECKIN_CONTEXT,
        )
        .unwrap();
        assert_eq!(accepted.framed.len(), framed.len());
        assert_eq!(
            accept_checkin(&text, &hex_encode(&pk), &"ab".repeat(SIGNATURE_LEN), spend)
                .unwrap_err(),
            "context"
        );
        assert!(frame_context(&[1u8; 256], b"m").is_err());
    }
}
