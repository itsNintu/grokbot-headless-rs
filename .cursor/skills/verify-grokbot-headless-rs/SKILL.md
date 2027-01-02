---
name: verify-grokbot-headless-rs
description: "Prove that grokbot-headless-rs works for a user: run the README's install commands verbatim on a clean server, drive the real Grok Bot daemon through login, registration, supervision and logout without an account, and check that the service survives the end of the last SSH session and a restart. Use before a release, after a README change, when Grok Bot or Electron updates, or when asked to verify a grokbot-headless-rs binary."
---

# Verify grokbot-headless-rs

grokbot-headless-rs is a Linux CLI and a systemd user service. It supervises the official Grok Bot daemon. `cargo test` covers it with a fake daemon. This skill covers what those tests can't: the published binary, the real daemon, the README's commands, and a service that must keep running with nobody logged in.

## Protect the live service

A developer's machine may run a real `grokbot-headless-rs.service`. Never stop, restart or sign in to it. Both helpers keep away from it. `drive.mjs` uses a temporary home and a fake `systemctl`, and `box.py` works inside a container. Don't run `login`, `policy` or `logout` by hand on the host, because they act on the real account and service.

No step here signs in to Grok Bot. A pass means "works offline with a fake backend". Report a live sign-in only if someone did one.

## Launch

There is no server to start. Get one binary and set `binary` to its path.

- To test your checkout, run `cargo build --locked --release` and use `target/release/grokbot-headless-rs`.
- To test a release, run the README blocks under "Release binary", or unpack an archive from the releases page.

## Doctor

```sh
"$binary" --version
"$binary" check --local
```

The version must match the one you mean to test. `check --local` must exit 0 and print the installed Grok Bot version and the Electron runtime. Exit 78 means that the app or a usable Electron is missing. Fix that before you drive anything.

## Drive

Read the [feature map](features/README.md) first, then follow the file for each feature you changed.

| What changed | Run |
| --- | --- |
| Rust code | `node tests/fixtures/lifecycle.mjs "$binary"`, then `scripts/drive.mjs "$binary"` |
| README commands or the systemd unit | `scripts/box.py`, as the feature files show |
| Lingering, or anything that runs after logout or at boot | `scripts/box.py disconnect NAME` and `scripts/box.py reboot NAME`, as [Start at boot](features/start-at-boot.md) shows |
| A new Grok Bot or Electron version | `scripts/drive.mjs "$binary"` with that version installed |

**Don't log in to check what runs without a login.** A login starts the user manager and the enabled service, so the check passes even when lingering is off. SSH, `box.py run` and `systemctl --user -M alice@` all log in. `disconnect` and `reboot` report without a login. To look around yourself, use `scripts/box.py peek NAME COMMAND`.

Script paths are relative to this directory. To prove that no outside network is used, run the driver in its own network namespace:

```sh
unshare -rn sh -c 'ip link set lo up && exec node scripts/drive.mjs "$1"' sh "$binary"
```

## Evidence

- `drive.mjs` prints one line per stage and ends with `PASS`. Save its output with the binary's `sha256sum`.
- `box.py paste` prints each transcript and appends it to `/tmp/verify-grokbot-headless-rs/NAME/transcript.txt`, with the exit status and every command that failed. One-time links are redacted.
- `box.py disconnect` and `box.py reboot` print one line that starts with `PASS` or `FAIL`, and exit 1 on `FAIL`. Save the output of both with lingering on, and again with it off to show that they can fail.
- State the Grok Bot and Electron versions, the distribution and the CPU with every result.
- `testedVersion: false` is normal. It is `true` only for the version that the Node reference lists.

## Cleanup

Run `scripts/box.py down NAME` for each box you started. Transcripts stay in `/tmp/verify-grokbot-headless-rs/`. `drive.mjs` removes its own home. To free the images, run `podman rmi $(podman images -q 'verify-gbh-*')`.
