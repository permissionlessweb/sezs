# BitChat BLE mesh and ticket DM flow

_Audience: A guest or door usher using BitChat over Bluetooth LE (or the local ict-rs virtual BLE simulator) to verify ticket state and coordinate offline._

## bitchat-intro  (intro)

Speak-Ez Sessions lets guests and door ushers coordinate offline over BitChat Bluetooth LE using encrypted Noise XX direct messages.

*On screen:* Show the event landing screen and virtual BLE simulator status.
*Route:* `/tickets`

## bitchat-02  (step)

First, confirm the event is open on the Tickets page so your local ticket commitment matches the active event.

*On screen:* Open /tickets and inspect the active event and shielded ZEC rail.
*Route:* `/tickets`

## bitchat-03  (step)

Next, open the Bluetooth outpost view while the virtual BitChat peer completes a Noise XX handshake with the local event runtime.

*On screen:* Open the BLE outpost panel with the simulated BitChat peer connected.
*Route:* `/admin?bleShot=1`

## bitchat-04  (step)

Finally, check the sealed usher chat surface where private ticket and door updates stay strictly separated from public mesh traffic.

*On screen:* Scroll to the Usher chat panel on /admin and review privacy status.
*Route:* `/admin`

---
Estimated speech: 34.0s at 140 wpm
