# Supervise the daemon

`run` starts the official daemon, keeps it alive and renews its credentials. `status` reports on it. SIGTERM stops both. `logout` removes the credentials.

## Sub-features

- `run` starts the installed daemon and keeps one process alive.
- `status` reports the daemon's PID and liveness as JSON.
- `stop` ends the daemon with its supervisor.
- `logout` deletes local credentials.

## How to get to it (user POV)

- README, "Operations".

## Driving it with drive.mjs

Preconditions: `"$binary" check --local` exits 0.

- **Real daemon.** Run `scripts/drive.mjs "$binary"`. The `run`, `stop` and `logout` lines print in order and the last line is `PASS`. The daemon's own requests include `WatchGrokBotUserComputerRequests`, which shows that it accepted the credentials it was given.
- **Longer run.** Set `HOLD=65` to cover a heartbeat and a credential renewal.
- **Crashes, renewal failures and restarts.** Run `node tests/fixtures/lifecycle.mjs "$binary"` from the repository root. It uses a fake daemon and exits 0 without output.

## Gotchas

- `logout` stops the user service through `systemctl`. Never run it by hand on a machine with a live service.
- The daemon gets HTTP 503 for its own requests here, so this doesn't prove that actions work.
