# Sign in and register

A user signs in through a one-time browser link, registers the computer by setting its policy, and confirms that the service can get its credentials.

## Sub-features

- `login` shows a one-time link and waits for authorization. If lingering is off, it then prints the command that turns it on.
- `policy` registers the computer and sets approvals.
- `check` proves that runtime credentials can be issued.

## How to get to it (user POV)

- README, "First sign-in and boot", first and second blocks.

## Driving it with drive.mjs

Preconditions: `"$binary" check --local` exits 0.

- **All three.** Run `scripts/drive.mjs "$binary"`. It prints `login     authorized by the fake backend` and then a `check` line with the installed Grok Bot and Electron versions.
- **Real network path, no sign-in.** In a box with the release binary, run `grokbot-headless-rs login` in a terminal (`ssh -tt`), wait ten seconds and press Ctrl-C. It keeps waiting without an error, which proves DNS, TLS and the CA store against the real backend. Compare with `CURSOR_API_BASE_URL=https://backend.invalid`, which must fail at once.

## Gotchas

- `login` refuses redirected output. Use a terminal.
- `drive.mjs` hides `loginctl`, so `login` doesn't mention lingering there. [Start at boot](start-at-boot.md) covers it.
- The link is private. Never save it. `box.py` redacts it.
- `login` needs neither Grok Bot nor Electron. `policy` and `check` need both.
