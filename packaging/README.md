# Releasing the Omarchy package

[omacom/omarchy-pkgs](https://github.com/omacom/omarchy-pkgs) is the only
package repository for this project. The
[recipe](omarchy/grokbot-headless-rs) builds the Rust CLI from a Git tag, runs
its tests, and installs the systemd **user** unit. It needs only packages from
Arch and Omarchy. The official app is an optional dependency because it can
also be installed separately. Omarchy's
[grok-bot recipe](https://github.com/omacom/omarchy-pkgs/tree/master/pkgbuilds/grok-bot)
ships the application at the default location.

Every user enables the service and lingering for their own account. The package
changes neither setting. Its `.install` file prints the commands to run.

The package is for x86_64 only. The daemon needs an Electron with Node mode.
Arch Linux ARM has none, and the one inside the official app has Node mode
switched off.

The CLI uses the system CA store. OpenSSL creates a disposable certificate
during tests. CI also builds static musl executables for x86_64 and aarch64,
checks their ELF headers, reports their sizes and exercises each binary against
the local fixtures.

## Stage the recipe before tagging

From the project root, use a new directory outside the checkout. The script
copies the committed recipe and fills in the SHA-256 that makepkg computes for
the Git archive of `HEAD`. It creates no Git refs. The recipe in this repository
uses `SKIP` because committing the checksum would itself change the archive.
Never submit that copy directly.

```sh
candidate=$(mktemp -d)
packaging/stage-recipe.sh "$candidate/grokbot-headless-rs"
```

CI checks this digest against makepkg using the same commit in a disposable
source mirror, then builds and tests the package. Stage the recipe again
whenever the commit changes, including after a squash or merge.

## Prepare a release

1. Set the new version in `Cargo.toml`, `Cargo.lock` and `pkgver` in the recipe.
   Write the tag's message in `packaging/vX.Y.Z.md`. Its first line becomes the
   release title. Leave a blank line after it. The rest becomes the notes. GitHub
   keeps line breaks in notes, so write each paragraph and list item on one line.
2. Test this revision on an actual headless host with the official app. Confirm
   the login, policy, remote check, daemon restart and credential renewal. Close
   the last SSH session and confirm that the service keeps running, then reboot
   and confirm that it starts before anyone logs in. Record the installed app
   version.
3. From a clean checkout of the tested commit, tag it and push the tag.

   ```sh
   version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
   git tag -a "v$version" -F "packaging/v$version.md"
   git push origin "refs/tags/v$version"
   ```

   Once every CI job passes on the tag, the `release` job publishes the GitHub
   release with both static binaries and `SHA256SUMS`. It fails if the tag
   differs from the version in `Cargo.toml`. A tag with a hyphen, such as
   `v0.2.0-rc.1`, becomes a prerelease. If the notes have headings, add
   `--cleanup=whitespace` to `git tag`. Without it, Git drops every line that
   starts with `#`.

4. On Arch, build from the public tag in a fresh directory as a normal user.

   ```sh
   sudo pacman -S --needed base-devel git rust namcap
   project=$PWD
   work=$(mktemp -d)/grokbot-headless-rs
   packaging/stage-recipe.sh "$work"
   cd "$work"
   version=$(sed -n 's/^pkgver=//p' PKGBUILD)
   makepkg --verifysource
   test "$(git -C grokbot-headless-rs rev-parse "v$version^{commit}")" = "$(git -C "$project" rev-parse HEAD)"
   makepkg --cleanbuild --syncdeps
   namcap PKGBUILD grokbot-headless-rs-[0-9]*.pkg.tar.zst
   sudo pacman -U grokbot-headless-rs-[0-9]*.pkg.tar.zst
   ```

   `--verifysource` checks the staged checksum against the tag. The `test`
   command confirms that the tag resolves to the tested commit. Review any
   packaging warnings, and follow the [setup instructions](../README.md).
   Keep `$work` in the same shell for the next step.

## Update Omarchy

Once the package is in Omarchy, its sync follows this repository's stable
`vX.Y.Z` tags and opens the pull request for a new version and checksum itself.
Open one by hand for the first submission, or to change anything else in the
recipe, such as a dependency or the `.install` file. Keep the copy in this
repository the same apart from the checksum.

Follow the [Omarchy package contributor guide](https://github.com/omacom/omarchy-pkgs#contribute-a-package).
Fork `omacom/omarchy-pkgs`, clone your fork, and run the following from its root
on Arch with the documented Docker or Podman prerequisites installed.

```sh
git switch master
git pull --ff-only
git switch -c update-grokbot-headless-rs
pkg=pkgbuilds/grokbot-headless-rs
install -Dm644 "$work/.omarchy/package.json" "$pkg/.omarchy/package.json"
cp "$work/PKGBUILD" "$work/grokbot-headless-rs.install" "$pkg/"
bin/release-owners grokbot-headless-rs
python helpers/upstream-watch.py validate "$pkg"
python helpers/upstream-watch.py check "$pkg"
python tests/recipe-hygiene.py
tests/pinned-sources.sh
tests/package-metadata.sh
tests/pkgname-unique.sh
tests/pgp-keys-vendored.sh
bin/build --package grokbot-headless-rs
git add "$pkg" release/owners.json
git diff --cached
git commit -m "Update grokbot-headless-rs"
git push -u origin update-grokbot-headless-rs
```

Expect `already current` from the watch after tagging. Test the unsigned package
under `build-output/edge/x86_64/`. Open a single-package PR to
`omacom/omarchy-pkgs:master` with the headless Omarchy use case, the Grok Bot
version and the tests you ran.
