# PaperCtrl for Linux phones

**Scan paper into Paperless-ngx and browse your documents**, as a native GTK4/libadwaita app for Linux
phones (postmarketOS / Alpine on aarch64, Phosh). It is the Linux port of
[PaperCtrl for Android](https://github.com/VoidedKN0X/PaperCtrl), with the same features, the same Ctrl
series design and the same wording, in English, Dutch, French and German.

Part of the Ctrl series by VKNXWorks. PaperCtrl is an independent app and isn't made by or affiliated
with the Paperless-ngx project.

## Features

- **Scanner** with live edge detection, auto-capture once the page holds still, multi-page documents,
  draggable corners to crop and straighten, rotation, and four filters (original, enhanced colour,
  greyscale, black and white). The pages become one PDF that you upload, or just save on the phone
  (Downloads/PaperCtrl) without uploading. **Add from gallery** adds photos you already took. Edge
  detection, straightening and filters are PaperCtrl's own on-device code (no OpenCV, no ML), the same
  algorithms as the Android app. The flashlight works where the phone's LED is available
- **Details before uploading**: title, date, correspondent, document type, storage path, tags and
  archive serial number (ASN), with the next free ASN or an ASN label read by the camera (barcode or QR)
- **Upload queue** that works offline and uploads when your server is reachable, follows Paperless'
  processing and tells you when a document was added or why it wasn't
- **Open with PaperCtrl** (the Linux side of "Share to PaperCtrl") from the file manager or any app, and
  **Upload files** in the Scan tab, for PDFs, images and the other files Paperless accepts; several
  images can be combined into one PDF
- **Inbox** to sort new documents: swipe right when done (with undo), swipe left to edit with
  Paperless' own suggestions one tap away, long-press to select several
- **Documents** with search as you type (title and text, title, full text or ASN), Paperless'
  autocomplete and global search (labels, saved views and titles that match), filters including tags
  (any/all/none), correspondents, types, storage paths, custom fields, owners, dates, inbox only,
  duplicates and barcode contents, sort orders, saved views, list or grid, and bulk editing (tags,
  correspondent, type, storage path, download as ZIP, rotate, merge, share as one link, delete). The
  first page of your list and inbox stays visible offline
- **Keep documents on the phone** to read them without a connection: chosen per document, stored
  encrypted, listed under Organise, saved again when the document changed on the server
- **Live updates**: the Inbox, the Documents list and an open document check your server every 30
  seconds while they're on screen (a switch in Settings)
- **Document viewer** for the searchable PDF and the original, drawn natively with poppler (pinch or
  double-tap to zoom, page numbers, a grid of all pages), images and text; details with every custom
  field type; the OCR text with find; notes; history; share links with an expiry; save to Downloads,
  share or open with another app, open in the browser, more like this, reprocess, permissions, delete
- **Versions** of a document's file: look at an older one, label or delete one, upload a new one; and
  **Remove password** from a protected PDF (both need Paperless-ngx 3)
- **Share-link bundles**: one public link to a zip of several documents, with a screen to copy, rebuild
  or revoke them (Paperless-ngx 3)
- **E-mail a document** from your Paperless server's own mail account
- **Failed imports**: the files Paperless couldn't add and why, to dismiss when you've seen them
- **Page manager**: delete, reorder (long-press and drag), rotate and split a document's pages on your
  server, from page thumbnails drawn on the phone (what's offered follows your Paperless version)
- **Organise** tags, correspondents, document types, storage paths (with matching rules and colours),
  custom fields and saved views, and restore documents from the trash, with your library's
  statistics at the top
- **Notifications** when uploads finish or fail, a daily inbox reminder, and push from Paperless
  through your own **ntfy** server (a Paperless workflow webhook)
- **App shortcuts** (Scan, Inbox, Search) as actions of the app's launcher entry
- **Several servers and accounts**, two-factor sign-in, API tokens for single sign-on, self-signed
  certificates you confirm by fingerprint, and an optional home-network address you switch to yourself
  (PaperCtrl never changes addresses on its own)
- **Privacy**: your password is never saved (only an API token, encrypted with a key in your keyring),
  an optional **app lock** with its own PIN (at least 6 digits, PBKDF2 with 600,000 rounds, wrong-PIN
  waits) and optional fingerprint unlock through fprintd. While locked your server logins stay
  encrypted with the PIN, viewed documents are deleted and notifications only show their title
- **Encrypted at rest**: the upload queue, scanned pages, the offline lists and kept documents are
  sealed with AES-256-GCM under a key held in your keyring
- **Back up and restore** PaperCtrl's own settings to a file (never servers, logins, tokens,
  certificates or the app lock)
- **Ctrl Tonal look**, as in PaperCtrl 0.20 for Android: every screen built from deep tones of one colour
  family (soft light ones in light mode), cards and settings lists as solid rounded blocks one tone above
  the background with row icons in small tiles, open hero numbers, Android-style top bars with a square
  back button, and the floating pill tab bar (see-through in the bar tone over a blur of what scrolls under it; the selected tab on a soft
  accent pill with its name). Follow the system, light, dark or pure black. **Colour from wallpaper**
  (on by default) takes the tones from the phone's accent colour, otherwise from PaperCtrl's violet;
  **Reduce transparency** makes the tab bar solid. Switches and tabs tick through feedbackd. The phone's
  own fonts only
- **A hidden easter egg** while reviewing scans
- **English, Dutch, French and German**: the app follows your phone's language

## Install

On the phone (postmarketOS / Alpine edge, aarch64):

```sh
sudo apk add gtk4.0 libadwaita gnome-keyring poppler-glib gst-plugins-good gst-plugins-bad gst-plugin-pipewire
tar xzf PaperCtrl-Linux-1.0.0-aarch64-alpine.tar.gz && cd PaperCtrl-Linux-1.0.0-aarch64-alpine
sh install.sh
```

`install.sh` puts PaperCtrl in `~/.local` (no root needed). poppler-glib draws PDFs, GStreamer with
PipeWire runs the camera, and gst-plugins-bad brings zbar for ASN labels; all of them are already on a
standard postmarketOS Phosh install.

Then open PaperCtrl, enter your **Server address** (include a sub-path if Paperless runs under one),
and sign in with your username and password (or switch to **API token**). Settings, more servers and
accounts are under the profile picture at the top right.

**Push from Paperless**: open Settings → Push from Paperless (ntfy), enter your ntfy server and turn it
on. PaperCtrl shows its push address; add a Paperless workflow (Trigger: Document Added; Action:
Webhook to that address, Send as JSON) with the body shown there.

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

## Licence

PaperCtrl is licensed under the [GNU General Public License v3.0](LICENSE). © VKNXWorks

## What works differently on Linux

Some Android features can't exist on Phosh, or work differently: **Hide in screenshots** and **Hide in
recent apps** have no equivalent (Phosh offers apps no way to keep their window out of screenshots or
the overview), so those switches aren't shown, and the sign-in and PIN screens can't be kept out of
screenshots either. Android's share sheet becomes "Open with PaperCtrl" and the **Upload files** button,
and sharing a file from PaperCtrl opens the system's app chooser. Push comes straight from your ntfy
server instead of through the ntfy app (PaperCtrl subscribes to its own topic in the background), the
launcher shortcuts are the actions of the app's menu entry, and background work runs in PaperCtrl's own
process, which keeps running with the window closed and starts at login while uploads wait, the inbox
reminder or push is on. Fingerprint unlock uses fprintd, and resetting a forgotten PIN asks for the
fingerprint when one is enrolled (Phosh has no screen-lock prompt for apps). The ASN reader uses zbar,
which reads QR codes and the common 1D barcodes but not Data Matrix labels. **Colour from wallpaper**:
Phosh offers apps no wallpaper colours (Material You), so PaperCtrl works its tones out from the accent
colour chosen in the phone's settings (libadwaita's system accent) the same way Android does from its own
colour. **The app icon** is the Android one on its dark tile: a desktop icon can't switch between the
light and dark tile with the theme, and Phosh has no themed (monochrome) icons. **The theme choice**
(System, Light, Dark, Pure black) stays in Settings, while Android 0.20 only follows the phone: Phosh
apps can be asked for their own.
