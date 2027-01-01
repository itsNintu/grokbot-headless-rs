# Start at boot

With the unit enabled and lingering on, the service starts at boot and the daemon comes back without anyone logging in.

## Sub-features

- `enable` starts the unit and keeps it across restarts.
- `boot` brings the service back with no login session.

## How to get to it (user POV)

- README, "First sign-in and boot", third block.

## Driving it with box.py

Preconditions: a box named `boot`, made with `box.py up boot omarchy`. Nothing in it is signed in to a real account.

- **Install the app.** Run `box.py run boot 'sudo pacman -S --noconfirm grok-bot electron'`.
- **Serve a fake backend.** Run `box.py copy boot scripts/drive.mjs` and `box.py copy boot scripts/fake-backend.sh`. Then run `box.py run boot 'bash /tmp/fake-backend.sh "$(ls -d /usr/lib/electron[0-9]*/electron | tail -1)"'`. It prints `fake backend is ready`.
- **Install, sign in and enable.** Run `box.py paste boot "Release binary:1" "Release binary:2" "First sign-in and boot:1" "First sign-in and boot:2" "First sign-in and boot:3"`. All five blocks pass. The output includes `Account authorized`, `"authentication": "verified"`, `Linger=yes` and a `serviceState` of `active`.
- **Restart.** Run `box.py reboot boot`. It prints `after restart: active` with a new PID and `0 login sessions`.
- **Proof.** Run `box.py run boot '~/.local/bin/grokbot-headless-rs status'`. `daemonAlive` is `true`.

## Gotchas

- Paste these blocks in one call. Each call opens a new login, and Arch doesn't put `~/.local/bin` on a new shell's PATH. The README's install block only sets it for its own shell.
- `box.py reboot` restarts a container. It doesn't cover firmware, disk encryption or network start-up. Only a real machine does.
- Don't open an SSH session before you read the result. A login would start the user manager and hide a missing `enable-linger`.
- The unit skips startup without `credentials.json`. That is a skip, not a failure.
