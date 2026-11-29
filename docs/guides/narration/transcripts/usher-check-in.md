# Usher check-in

_Audience: A signed-in usher at the door, and a guest who holds a paid ticket QR._

> Producer: Recorder: this walkthrough was developed against a local event record. Do not tear down a running session. Do not speak seeded event names, venues, list prices, ports, or chain tooling. Capture checklists may still mention the local origin.

## checkin-intro  (intro)

Let's walk through check-in at the door. We scan a guest ticket. We admit the guest when the door accepts it.

*On screen:* Title card

## checkin-02  (step)

Let's start with the guest ticket. We open the ticket page. We hold the ticket QR so the usher can scan it.

*On screen:* Guest opens /ticket and holds the ticket QR
*Route:* `/ticket`

## checkin-03  (step)

We open Check-in on the usher device. We use the Door panel after an usher session is open.

*On screen:* Usher opens /check-in
*Route:* `/check-in`

## checkin-04  (step)

We select Open camera. We can also select Scan a ticket photo. We point the camera at the guest ticket QR.

*On screen:* Select Open camera or Scan a ticket photo
*Route:* `/check-in`

## checkin-05  (step)

We wait while the page builds the door proof. This device builds the proof.

*On screen:* Wait for Building the door proof…
*Route:* `/check-in`

## checkin-06  (step)

We select Authorize with Zafu. We confirm the signature on the usher device.

*On screen:* Select Authorize with Zafu and confirm in Zafu
*Route:* `/check-in`

## checkin-07  (step)

We read the door note. We admit the guest if the note reports success. We refuse the guest if the ticket is unpaid, already used, or the usher is not authorized.

*On screen:* Read the door note (admitted or refused)
*Route:* `/check-in`

## checkin-08  (step)

We select Next guest when we are ready to scan another ticket.

*On screen:* Select Next guest
*Route:* `/check-in`

## checkin-outro  (outro)

That is the door flow. Let's move to the next guest when a new ticket is ready.

*On screen:* Title card

---
Estimated speech: 73.2s at 140 wpm
