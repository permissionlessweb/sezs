# Overlay: BitChat BLE / Sealed Chat

Apply these additional BitChat & offline-mesh UI checks:
- **Focal point**: the active channel/DM privacy state (Noise XX encrypted DM vs public mesh), peer/transport badge, and message composer must be immediately scannable.
- **contrast**: distinguish encrypted DM badges, refusal/warning notices, and incoming vs outgoing message bubbles clearly without low-contrast text.
- **overflow**: long peer IDs (16-hex), command replies, and ticket references must wrap or truncate cleanly without pushing the send button off-screen.
- **clipping**: virtual BLE device pairing panels, status pills, and chat scroll view must not clip the latest message or composer input.
