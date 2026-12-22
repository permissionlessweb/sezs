# Overlay: Mobile 390px Viewport

Apply these additional mobile-specific checks to the 390x844 screenshot:
- **overflow**: zero horizontal overflow; verify tables, code/address strings, and button rows wrap or truncate cleanly without widening the page.
- **clipping**: modals, drawers, and bottom sheets must fit within 390px width with visible close/back controls and full primary CTA visibility.
- **overlap**: ensure sticky navigation or bottom bars never cover form submit buttons, inputs, or status banners.
- **parity**: interactive touch targets (buttons, tabs, toggles) should remain comfortably tappable (~44px height) with clear vertical rhythm.
