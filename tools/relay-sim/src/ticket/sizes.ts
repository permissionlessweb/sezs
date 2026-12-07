/**
 * Byte sizes taken from existing code and from the measured emulator
 * artifacts. Nothing in this file is a guessed radio parameter.
 *
 * Simulation only. These constants size payloads. They do not verify
 * a Bonsai signature.
 */

/** zpq-sha2-160 / zigner `bonsai_pq` (`PUBLIC_KEY_LEN`). */
export const BONSAI_PUBLIC_KEY_BYTES = 40;

/** zpq-sha2-160 / zigner `bonsai_pq` (`SIGNATURE_LEN`). */
export const BONSAI_SIGNATURE_BYTES = 7812;

/** Host message cap in `bonsai_pq::checkin`. Longer texts are refused. */
export const CHECKIN_MESSAGE_MAX_LEN = 4096;

/**
 * `checkin::CONTEXT` is the 21-byte ASCII string `SEZS-USHER-CHECKIN-V1`.
 * `frame` prefixes one length byte. The mesh bundle stays the unframed
 * text. The sink adds this prefix only when it prepares the signed input.
 */
export const CHECKIN_CONTEXT_BYTES = 21;
export const CHECKIN_FRAME_PREFIX_BYTES = 1 + CHECKIN_CONTEXT_BYTES;

/**
 * Emulator artifact sizes, `e2e-artifacts/bonsai-usher-checkin/`
 * (sezs-e2e-bonsai-wallets). Measured with `ls`, contents not read.
 */
export const DEVICE_ARTIFACT_MESSAGE_BYTES = 152;
export const DEVICE_ARTIFACT_PUBLIC_KEY_BYTES = 40;
export const DEVICE_ARTIFACT_SIGNATURE_BYTES = 7812;

/** `encodeConsumeDevice` / `messages.mjs`: `frame_sig` is 64-byte hex. */
export const ED25519_SIG_BYTES = 64;

/**
 * Default ATT payload named in zigner `docs/sezs-usher-ble-camera.md`:
 * a 20-byte default ATT payload fragments even the small guest QR unless
 * the link requests a large MTU.
 */
export const DEFAULT_ATT_PAYLOAD_BYTES = 20;

/**
 * Copied engine: `SimulationEngine` comments the GATT handshake as
 * MTU 517. `FragmentManager` splits an application frame above 512 bytes
 * (`FRAGMENT_SIZE_THRESHOLD`), with a 469-byte data cap and 20 ms pacing.
 */
export const ENGINE_ATT_MTU = 517;
export const ENGINE_FRAGMENT_THRESHOLD = 512;
export const ENGINE_MAX_FRAGMENT_DATA = 469;
export const ENGINE_INTER_FRAGMENT_DELAY_MS = 20;

/**
 * Guest QR budgets from `apps/sezs/src/ticket/v2/guest-qr.mjs`.
 * The QR is what the usher scans. It is not the Bonsai signature.
 */
export const GUEST_QR_RAW_BUDGET = 64;
export const GUEST_QR_CHAR_BUDGET = 90;
export const GUEST_QR_TYPICAL_RAW_BYTES = 42;

/**
 * Transfer capsule sizes from hermes-ops
 * `design/ticket-transfer-pq-handshake.md` §5.1–5.2.
 * Those formulas are a design, not a shipped encoder.
 * Gift: 1+1+8+16+12+(94+16) = 148.
 * KEM: 148 + 1120 = 1268.
 * Plaintext with sku "ga" and a refund token: 1+1+8+32+32+16+4 = 94.
 */
export const TRANSFER_PLAINTEXT_GA_BYTES = 94;
export const TRANSFER_GIFT_CAPSULE_BYTES = 148;
export const TRANSFER_KEM_CAPSULE_BYTES = 1268;
export const TRANSFER_KEM_CT_BYTES = 1120;

/** Wall and indoor loss the copied engine already applies. */
export const ENGINE_WALL_LOSS_DB = 15;
export const ENGINE_BUILDING_DENSE_DB_PER_M = 4;
export const ENGINE_PATH_LOSS_EXPONENT = 2.5;
