# Narration voice

Derived from an audit of all spoken lines. The schema enforces shape; this
file is the taste the linter cannot check.

## Rules

0. **Say who you are talking to, first.** The intro step names the listener's
   role ("You're the guest buying a ticket"), so the guide can address them
   directly instead of narrating in third person. The linter checks that the
   intro says "you" and names a role, and refuses "the user" anywhere in a
   spoken line.
1. **Open with what the viewer is about to do, not the widget you touch.**
   Good: "We get the ticket onto this phone."
   Bad: "We select Keep a copy for this device."
2. **One action per sentence.** Do not chain controls with "and".
   Good: "We open Register. We enter the key."
   Bad: "We open Register and enter the key and the name."
3. **Name an on-screen label once, only when the viewer must hunt for it.**
   Good: "We select Send copy in the Tickets panel."
   Bad: "We find the movement titled Tickets and transfers."
4. **Do not narrate chrome.** Headings, panel names, and captions are not
   actions.
   Good: "The Usher channel opens."
   Bad: "The panel heading is Usher channel."
5. **Put a product absence second, or move it to `producer_note`.**
   Good: "We install Zafu from its own site, then come back."
   Bad: "This app does not include a Zafu installer."
6. **No roadmap, architecture, or threat-model talk on camera.**
   Good: "We open the channel on a staff device only."
   Bad: "A later method can keep the room secret out of the page."
7. **Name the actor when two people share the screen.**
   Good: "The guest holds the QR; the usher scans it."
   Bad: "We confirm the signature on the usher device."
8. **Cut spectator verbs and restatements:** "we read", "we wait", "we have".
   Good: "The proof builds for a few seconds."
   Bad: "We wait while the page builds the proof. This device builds it."
9. **A transition names the next place or person, not document order.**
   Good: "With ZEC in the wallet, we go back to Tickets."
   Bad: "We now register an artist or vendor."
10. **Say identifiers one at a time, in screen order.**
    Good: "We paste the ZEC address, then the Penumbra address."
    Bad: "We enter the UM address that starts with penumbra1."
11. **Cut rationale asides.** The viewer needs the action.
    Good: "We set Number of tickets to 1."
    Bad: "We only need one method."
12. **Talk, do not present.** "You open", "your wallet shows", "give it a few
    seconds" all read like a person. "The user opens" does not.
13. **Vary the opener.** Keep any single opener under roughly half the
    sentences; a run of identical openers reads like a metronome.

## Tics to avoid

| Tic | Why it reads badly |
| --- | --- |
| Every sentence starting "We" | monotonous; vary with the actor or object |
| "Let's walk through…" on every guide | three intros sounded identical |
| "This app does not…" as an opener | apologising before showing anything |
| "titled …" | reads a heading instead of doing the task |
| "We read" for "we look at" | implies text the viewer cannot see |
| "We can also…" branch asides | splits the single camera path |
| "flow" | document-speak; say "step" or name the place |
| steps over ~26 words | a mouthful even when each sentence passes |

## Golden sample

1. "You're the guest buying a ticket with ZEC. Let's start on Tickets."
2. "Pick your tier and one ticket. Choose ZEC as the payment method."
3. "The page builds a payment request. Open it in Zafu and confirm."
4. "Back on Tickets, select Check for payment. The page says the payment is on the guest list."
5. "Open the printable ticket and save the QR. That QR is your ticket."
6. "Now you're the usher. The guest holds the QR, and you open Check-in."
7. "Scan it, then approve the door proof in Zafu. The note says admitted."
8. "Select Next guest and the line keeps moving."

## Using this file

`narration-lint.py` enforces length, banned words, development terms, and
openings. It cannot hear rhythm. Before recording, read the transcript aloud
(`docs/guides/narration/transcripts/<guide>.md`) and apply the rules above.
