# Install

A user installs grokbot-headless-rs from a release archive, as an Arch package or from source, and ends up with the command and a systemd user unit.

## Sub-features

- `install-release` downloads, verifies and installs the static binary.
- `install-package` builds and installs the Arch package.
- `install-source` builds a static or native binary and installs it the same way.

## How to get to it (user POV)

- README, "Release binary".
- README, "Arch and Omarchy package".
- README, "From source".

## Driving it with box.py

Preconditions: a fresh box for each method.

- **Release binary.** Run `box.py up rel ubuntu`, then `box.py paste rel "Release binary:1" "Release binary:2"`. The checksum line ends in `OK`, and `box.py run rel '~/.local/bin/grokbot-headless-rs --version'` prints the release's version.
- **Arch package.** Run `box.py up pkg omarchy`, then `LIMIT=420 box.py paste pkg "Arch and Omarchy package:1"`. `box.py run pkg 'pacman -Q grokbot-headless-rs'` prints the package version.
- **Native build.** Run `box.py up src omarchy` and `box.py run src 'sudo pacman -S --needed --noconfirm base-devel git ca-certificates rust'`. Then run `LIMIT=420 box.py paste src "From source:1" "From source:3" "Release binary:2"`.
- **Static build.** In an `ubuntu` box, install `build-essential git musl-tools` and rustup, then run `LIMIT=420 box.py paste NAME "From source:1" "From source:2" "Release binary:2"`.
- **Proof.** Run `box.py run NAME 'systemctl --user cat grokbot-headless-rs.service'`. `ExecStart` points at the installed binary.

## Gotchas

- "Release binary" always fetches the latest published release. It does not test your checkout.
- The Arch recipe builds the tag in `pkgver`, not your checkout.
- Ubuntu's `sha256sum` is the uutils version and Arch's is GNU. Test both when you change the checksum command.
- Test the failures too. Block the network with a `127.0.0.1 github.com` line in the box's `/etc/hosts` and repeat both blocks after a good install. Both must fail, and the installed unit must keep its contents. systemd treats an empty unit as masked.
