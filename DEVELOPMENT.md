# PaperCtrl for Linux phones: development

## Build

You need Rust, and for the phone build clang and lld.

```sh
cargo build --release                       # this computer
scripts/make-sysroot.sh                     # once: an Alpine aarch64 sysroot (no root needed)
scripts/build-phone.sh --release            # the phone build
PHONE=user@172.16.42.1 scripts/install-phone.sh
scripts/make-release.sh                     # the release tarball
```

Translations come from the Android app's strings: `python3 -I scripts/i18n.py table . <android-res-dir>`
writes `data/i18n/{nl,fr,de}.json` (with `data/i18n/manual-*.json` for Linux-only text).
The app icon is made from the Android launcher layers: `python3 -I scripts/make-icon.py <android-res-dir>/
data/icons/com.vknxworks.PaperCtrl.png night`.

For checking screens on a device: `PAPERCTRL_TEST=1` runs a test instance with its own app id
(`com.vknxworks.PaperCtrl.Test`) and keyring items, `PAPERCTRL_TAB=inbox|documents|scan|organise` opens a
tab and `PAPERCTRL_PAGE=you|settings|…` a screen; use a temporary `XDG_CONFIG_HOME`/`XDG_DATA_HOME`. There, `PAPERCTRL_TEST_FRAMES=12`
scrolls the visible tab for 4 s after 12 s and prints the frame times (`CTRL_BLUR=0` turns the tab
bar's blur off, `CTRL_BLUR_RADIUS=20` sets its radius).

## Test builds

Everything above that reads `PAPERCTRL_…` or `CTRL_BLUR…` variables (test instances, opening
screens, the frame test, filling in forms) only exists in builds with the `testhooks` cargo feature, which
is off by default and never used by `scripts/make-release.sh`:

```sh
scripts/build-phone.sh --release --features testhooks
cargo test --features testhooks
```

Release builds contain none of it (`strings paperctrl | grep -i PAPERCTRL_` finds nothing).

### Long runs and large text (test builds)

`PAPERCTRL_TEST_SOAK=5` goes back to the first screen and opens the next screen every 5 s, round and round
(`PAPERCTRL_TEST_SOAK_ONLY=a,b` only those steps; `blank` is a plain page to compare with), to watch memory,
threads and file descriptors over 10 minutes. `PAPERCTRL_TEST_FONT=1.25` or `CTRL_FONT_SCALE=1.25` scales text
like the system's text size and prints `TEST overflow` lines for anything wider than the window.
`CTRL_TEST_RELEASE=1` reports whether closed screens are freed (release.rs; `=0` keeps their handlers).
`CTRL_BLUR_TRACK=0` makes the bar blur again on every change (blurbar.rs v5 trackers off).
Run these in a private headless phoc (WLR_BACKENDS=headless, temp HOME/XDG, private D-Bus, throwaway keyring).
`PAPERCTRL_TEST_CLOSE=<secs>` closes the window after that long (to measure the app hidden or quitting).

## Releases

Releases are built by GitHub Actions, not on the PC (`.github/workflows/ci.yml`): bump `version` in
`Cargo.toml`, write the release note as the commit message's body, push to main. The tests run first;
then `scripts/make-release.sh` builds the tarball natively on aarch64 in Alpine edge, and the release is
published with the tarball, its SHA-256 and a build attestation.
