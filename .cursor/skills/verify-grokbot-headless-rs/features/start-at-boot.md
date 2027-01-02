# Start at boot

With the unit enabled and lingering on, the service keeps running after the last logout, and it starts at boot before anyone logs in. With lingering off, systemd stops it about 10 seconds after the last session closes and starts it again only at the next login.

## Sub-features

- `enable` starts the unit and keeps it across restarts.
- `linger` offers to turn lingering on at the end of `login`, and `status` reports it.
- `disconnect` leaves the service running after the last SSH session closes.
- `boot` brings the service back with no login session.

## How to get to it (user POV)

- README, "First sign-in and boot", first block. `login` asks about lingering.
- README, "First sign-in and boot", third block.

## Driving it with box.py

Preconditions: a box named `boot`, made with `box.py up boot omarchy`. Nothing in it is signed in to a real account.

- **Install the app.** Run `box.py run boot 'sudo pacman -S --noconfirm grok-bot electron'`.
- **Serve a fake backend.** Run `box.py copy boot scripts/drive.mjs` and `box.py copy boot scripts/fake-backend.sh`. Then run `box.py run boot 'bash /tmp/fake-backend.sh "$(ls -d /usr/lib/electron[0-9]*/electron | tail -1)"'`. It prints `fake backend is ready`.
- **Install, sign in and enable.** Run `box.py paste boot "Release binary:1" "Release binary:2" "First sign-in and boot:1" "First sign-in and boot:2" "First sign-in and boot:3"`. All five blocks pass. `paste` answers `Turn lingering on? [Y/n]` with Enter, which accepts. The output includes `Account authorized`, `Lingering is on`, `"authentication": "verified"`, `"lingering": true` and `"serviceState": "active"`.
- **Disconnect.** Run `box.py disconnect boot`. It prints `PASS 15 seconds after logout: active` with the PID that it saw while logged in.
- **Restart.** Run `box.py reboot boot`. It prints `PASS after restart: active` and `0 login sessions`.
- **Proof.** Run `box.py peek boot '~/.local/bin/grokbot-headless-rs status'`. `daemonAlive` is `true`, and still nobody has logged in.
- **Make both checks fail.** Run `box.py run boot 'loginctl disable-linger alice'` and repeat them. Both print `FAIL` and `lingering off`, and exit 1. Turn lingering back on with `enable-linger`.

## Gotchas

- **A check that logs in hides missing lingering.** Any login starts alice's user manager, and with it the enabled service. `box.py run`, `box.py paste` and `systemctl --user -M alice@` all log in. On some distributions, so do `su`, `runuser` and `sudo -i`. Use `box.py peek` to look around without a login.
- While you are logged in, `serviceState` is `active` even with lingering off. Only `disconnect` and `reboot` show that the service stays up.
- Release 0.1.0 doesn't ask about lingering, so both checks fail with it. Run `box.py run boot 'loginctl enable-linger alice'` to make them pass.
- Paste these blocks in one call. Each call opens a new login, and Arch doesn't put `~/.local/bin` on a new shell's PATH. The README's install block only sets it for its own shell.
- `box.py reboot` restarts a container. It doesn't cover firmware, disk encryption or network start-up. Only a real machine does. There, log in as a different user and run `systemctl status user@UID.service` with the service user's UID. That lists the service's processes and starts nothing.
- The unit skips startup without `credentials.json`. That is a skip, not a failure.
