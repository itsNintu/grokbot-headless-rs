# Releasing the Arch and Omarchy packages

Both recipes build the Rust CLI from the same Git tag, run its tests, and install
the systemd **user** unit. Enablement is per account. The official app is an
optional package dependency because it can also be installed separately.
Omarchy's [grok-bot recipe](https://github.com/omacom/omarchy-pkgs/tree/master/pkgbuilds/grok-bot)
ships the application at the default location.

Arch packages use the distribution's native Rust target on x86_64 and aarch64.
The CLI uses the system CA store. OpenSSL creates a disposable certificate
during tests. CI also builds a static x86_64 musl executable, checks its ELF
headers, reports its size and exercises that binary against the local fixtures.

## Prepare a release

1. In a clean checkout, run `git switch main && git pull --ff-only`.
   Test this revision on an actual headless host with the official app.
   Confirm the login, policy, remote check, daemon restart, credential renewal
   and lingering user service after reboot. Record the installed app version.
2. Both package builders need anonymous read access to the tagged source.
   Check that the repository URL in both recipes and the Omarchy watch is the
   intended public upstream. If the source is private, hold distribution.
3. Tag the tested commit. For the first release, from this checkout, after
   confirming that `HEAD` is the tested revision, run

   ```sh
   git tag -a v0.1.0 -m "grokbot-headless-rs 0.1.0"
   git push origin refs/tags/v0.1.0
   ```

4. On Arch, build from the tag in a fresh directory as a normal user.
   The in-tree recipes use `SKIP` for the as-yet-unpublished tag. CI substitutes
   the proposed commit in a disposable Git mirror. **Generate and verify the
   actual checksum in the submission copies** once the tag is available.

   ```sh
   sudo pacman -S --needed base-devel git rust pacman-contrib namcap
   project=$PWD
   work=$(mktemp -d)
   cd "$work"
   cp "$project/packaging/aur/PKGBUILD" .
   updpkgsums
   grep -E "^sha256sums=\('[0-9a-f]{64}'\)" PKGBUILD
   test "$(git -C grokbot-headless-rs rev-parse 'v0.1.0^{commit}')" = "$(git -C "$project" rev-parse HEAD)"
   makepkg --printsrcinfo > .SRCINFO
   makepkg --cleanbuild --syncdeps
   namcap PKGBUILD grokbot-headless-rs-[0-9]*.pkg.tar.zst
   sudo pacman -U grokbot-headless-rs-[0-9]*.pkg.tar.zst
   ```

   Check that the downloaded tag resolves to the tested commit, review any
   packaging warnings, and follow the [setup instructions](../README.md).
   Keep `$work` and `$project` in the same shell for the submission steps below.
   These steps do not require submitting to both repositories.

## AUR

Check the AUR for an existing package and review the
[submission guidelines](https://wiki.archlinux.org/title/AUR_submission_guidelines).
With an AUR account and SSH key configured, use the new package repository.
Update the maintainer contact in its PKGBUILD and review changes before pushing.
Push only the recipe and matching metadata.

```sh
cd "$work"
git clone ssh://aur@aur.archlinux.org/grokbot-headless-rs.git aur
cp PKGBUILD .SRCINFO aur/
cd aur
${EDITOR:-vi} PKGBUILD
makepkg --printsrcinfo > .SRCINFO
git add PKGBUILD .SRCINFO
git diff --cached
git commit -m "Package grokbot-headless-rs 0.1.0"
git push origin HEAD:master
```

## Omarchy

Follow the [Omarchy package contributor guide](https://github.com/omacom/omarchy-pkgs#contribute-a-package).
Fork `omacom/omarchy-pkgs`, clone your fork, and run the following from its root
on Arch with the documented Docker or Podman prerequisites installed.

```sh
git switch master
git pull --ff-only
git switch -c add-grokbot-headless-rs
pkg=pkgbuilds/grokbot-headless-rs
install -Dm644 "$project/packaging/omarchy/grokbot-headless-rs/.omarchy/package.json" "$pkg/.omarchy/package.json"
cp "$work/PKGBUILD" "$pkg/"
bin/release-owners grokbot-headless-rs
python helpers/upstream-watch.py validate "$pkg"
python helpers/upstream-watch.py check "$pkg"
python tests/recipe-hygiene.py
tests/pinned-sources.sh
tests/package-metadata.sh
tests/pkgname-unique.sh
tests/pgp-keys-vendored.sh
bin/build --package grokbot-headless-rs
git add "$pkg/PKGBUILD" "$pkg/.omarchy/package.json" release/owners.json
git diff --cached
git commit -m "Add grokbot-headless-rs"
git push -u origin add-grokbot-headless-rs
```

The watch follows stable `vX.Y.Z` tags. Expect `already current` after tagging.
Test the unsigned package under `build-output/edge/x86_64/`. To also build
for Arm, add `--arch aarch64` to the build command. Open a single-package PR
to `omacom/omarchy-pkgs:master` explaining the headless Omarchy use case,
official Grok Bot dependency, app version and tests performed.
