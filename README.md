# PaperCtrl for Linux phones

[![Tests](https://github.com/VoidedKN0X/PaperCtrl-Linux/actions/workflows/ci.yml/badge.svg?branch=main&event=push)](https://github.com/VoidedKN0X/PaperCtrl-Linux/actions/workflows/ci.yml) [![Latest release](https://img.shields.io/github/v/release/VoidedKN0X/PaperCtrl-Linux?label=release)](https://github.com/VoidedKN0X/PaperCtrl-Linux/releases/latest) [![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue)](LICENSE)

**Scan paper into Paperless-ngx and browse your documents**, as a native GTK4/libadwaita app for Linux
phones (postmarketOS / Alpine on aarch64, Phosh). It is the Linux port of
[PaperCtrl for Android](https://github.com/VoidedKN0X/PaperCtrl), with the same features, the same Ctrl
series design and the same wording, in English, Dutch, French and German.

Part of the Ctrl series by VKNXWorks. PaperCtrl is an independent app and isn't made by or affiliated
with the Paperless-ngx project.

## Screenshots

<p><img src="data/screenshots/1-documents.png" width="200" alt="Your Paperless-ngx documents"> <img src="data/screenshots/2-inbox.png" width="200" alt="The inbox to sort"> <img src="data/screenshots/3-organise.png" width="200" alt="Tags, people and types"></p>

## Features

- **Scanner** with live edge detection, auto-capture once the page holds still, multi-page documents,
  draggable corners to crop and straighten, rotation, and four filters (original, enhanced colour,
  greyscale, black and white). The pages become one PDF that you upload, or just save on the phone
  (Downloads/PaperCtrl) without uploading. **Add from gallery** adds photos you already took. Edge
  detection, straightening and filters are PaperCtrl's own on-device code (no OpenCV, no ML), the same
  algorithms as the Android app. The flashlight works where the phone's LED is available
- **Details before uploading**: title, date, correspondent, document type, storage path, tags and
  archive serial number (ASN), with the next free ASN or an ASN label read by the camera (barcode, QR or
  Data Matrix)
- **Upload queue** that works offline and uploads when your server is reachable, follows Paperless'
  processing and tells you when a document was added or why it wasn't
- **Open with PaperCtrl** (the Linux side of "Share to PaperCtrl", once switched on in Settings) from the file manager or any app for
  PDFs and images, and **Upload files** in the Scan tab for those and the other files Paperless accepts
  (office documents, text, mail); several images can be combined into one PDF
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
  double-tap to zoom, page numbers, a grid of all pages), images and text (an SVG drawing or a JPEG XL picture opens in another app); details with every custom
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
  through your own **ntfy** server (a Paperless workflow webhook). With [NtfyCtrl](https://github.com/VoidedKN0X/NtfyCtrl-Linux) installed and switched on, PaperCtrl doesn't keep running for this: NtfyCtrl's small service wakes it for each push or check. It then only keeps running while uploads wait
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
- **Ctrl Tonal look**, as in PaperCtrl for Android: every screen built from deep tones of one colour
  family (soft light ones in light mode), cards and settings lists as solid rounded blocks one tone above
  the background with row icons in small tiles, open hero numbers, Android-style top bars with a square
  back button, and the floating pill tab bar (see-through in the bar tone over a blur of what scrolls under it; the selected tab on a soft
  accent pill with its name). Follow the system, light, dark or pure black. **Colour from wallpaper**
  (on by default) takes the tones from the phone's accent colour, otherwise from PaperCtrl's violet;
  **Reduce transparency** makes the tab bar solid. The phone's
  own fonts only
- **Short vibrations** when you switch tabs, flip a switch or type your PIN; a firmer one after a wrong
  PIN. They follow the phone's own feedback setting (feedbackd): on silent nothing vibrates. The app has
  no switch of its own for them.
- **A hidden easter egg** while reviewing scans
- **English, Dutch, French and German**: the app follows your phone's language

## Install

**With apk (recommended).** Add the [Ctrl apk repository](https://github.com/VoidedKN0X/ctrl-apk) to the phone once (three commands, in its README), then:

```sh
sudo apk add paperctrl
```

It installs in `/usr` with everything it needs, and updates with the rest of the system (`sudo apk upgrade`, or GNOME Software's updates).

**Or by hand, from a release:**

On the phone (postmarketOS / Alpine edge, aarch64):

```sh
sudo apk add gtk4.0 libadwaita gnome-keyring poppler-glib gst-plugins-good gst-plugins-bad gst-plugin-pipewire
tar xzf PaperCtrl-Linux-<version>-aarch64-alpine.tar.gz && cd PaperCtrl-Linux-<version>-aarch64-alpine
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

## Built by GitHub

**Built by GitHub, not on a personal computer.** Releases are built by [GitHub Actions](.github/workflows/ci.yml)
from the code in this repository, natively on aarch64 in Alpine edge, after the tests pass; the job that
builds has no secrets and the job that publishes runs none of the app's code.

**Check a download.** Compare `sha256sum PaperCtrl-Linux-<version>-aarch64-alpine.tar.gz` with the SHA-256 in
the release notes, and check where it was built with the [GitHub CLI](https://cli.github.com/):
`gh attestation verify PaperCtrl-Linux-<version>-aarch64-alpine.tar.gz -R VoidedKN0X/PaperCtrl-Linux --signer-workflow VoidedKN0X/ctrl-apk/.github/workflows/app-release.yml`
(the release workflow is shared by all Ctrl apps and lives in the Ctrl apk repository).

## Privacy

PaperCtrl has no server of its own and no analytics. It only talks to:

- **the Paperless-ngx servers you add**
- **your ntfy server**, only when you turn on push

The links on the You page and the links you tap open in your browser.

## Security

Found a security problem? Please don't open a public issue: [report it privately](https://github.com/VoidedKN0X/PaperCtrl-Linux/security/advisories/new). [SECURITY.md](SECURITY.md) says what counts, which versions get fixes and how releases are built and protected.

## What works differently on Linux

Some Android features can't exist on Phosh, or work differently: **Hide in screenshots** and **Hide in
recent apps** have no equivalent (Phosh offers apps no way to keep their window out of screenshots or
the overview), so those switches aren't shown, and the sign-in and PIN screens can't be kept out of
screenshots either. Android's share sheet becomes "Open with PaperCtrl" and the **Upload files** button,
and sharing a file from PaperCtrl opens the system's app chooser. Push comes straight from your ntfy
server instead of through the ntfy app (PaperCtrl subscribes to its own topic in the background), the
launcher shortcuts are the actions of the app's menu entry, and background work runs in PaperCtrl's own
process, which keeps running with the window closed and starts at login while uploads wait, the inbox
reminder or push is on. Fingerprint unlock uses fprintd, and resetting a forgotten PIN asks for your phone's password (Phosh has no screen-lock prompt for apps). The ASN reader uses zbar
for QR codes and the common 1D barcodes, and rxing (a port of ZXing) for Data Matrix labels. **Colour from wallpaper**:
Phosh offers apps no wallpaper colours (Material You), so PaperCtrl works its tones out from the accent
colour chosen in the phone's settings (libadwaita's system accent) the same way Android does from its own
colour. **The app icon** is the Android one on its dark tile: a desktop icon can't switch between the
light and dark tile with the theme, and Phosh has no themed (monochrome) icons. **The theme choice**
in Settings has Pure black besides System, Light and Dark.

## Build

Building from source, the tests and the test hooks: see [DEVELOPMENT.md](DEVELOPMENT.md).

## Support the project

PaperCtrl is free and open source. If it's useful to you, you can support development on [GitHub Sponsors](https://github.com/sponsors/VoidedKN0X). Bugs and ideas are welcome in the [issue tracker](https://github.com/VoidedKN0X/PaperCtrl-Linux/issues). Starring the repo helps too.

## The Ctrl series

Native apps for self-hosted services and everyday tools, all with the same design. Most of them exist for Android and for Linux phones (postmarketOS / Phosh). The Android apps install from their Releases page or the [CtrlF-Droid](https://github.com/VoidedKN0X/CtrlF-Droid) F-Droid repo, the Linux apps with apk from the [Ctrl apk repository](https://github.com/VoidedKN0X/ctrl-apk).

| App | What it's for | Android | Linux |
| --- | --- | --- | --- |
| AdCtrl | Control your AdGuard Home DNS server | [AdCtrl](https://github.com/VoidedKN0X/AdCtrl) | [AdCtrl-Linux](https://github.com/VoidedKN0X/AdCtrl-Linux) |
| ArrCtrl | Radarr, Sonarr, Prowlarr, Bazarr, qBittorrent, autobrr and Cleanuparr in one app | [ArrCtrl](https://github.com/VoidedKN0X/ArrCtrl) | [ArrCtrl-Linux](https://github.com/VoidedKN0X/ArrCtrl-Linux) |
| AskCtrl | Chat with Claude, OpenAI and your own AI servers, with your own keys | [AskCtrl](https://github.com/VoidedKN0X/AskCtrl) | [AskCtrl-Linux](https://github.com/VoidedKN0X/AskCtrl-Linux) |
| AuthCtrl | Offline two-factor authenticator with an encrypted vault | [AuthCtrl](https://github.com/VoidedKN0X/AuthCtrl) | [AuthCtrl-Linux](https://github.com/VoidedKN0X/AuthCtrl-Linux) |
| BeamCtrl | TV remote for phones with an IR blaster | [BeamCtrl](https://github.com/VoidedKN0X/BeamCtrl) | – |
| BinCtrl | Waste collection calendar for Belgium, with reminders | [BinCtrl](https://github.com/VoidedKN0X/BinCtrl) | [BinCtrl-Linux](https://github.com/VoidedKN0X/BinCtrl-Linux) |
| CallCtrl | Phone app: dialer, call history and in-call screen | [CallCtrl](https://github.com/VoidedKN0X/CallCtrl) | – |
| CameraCtrl | Private camera with RAW (DNG) on every lens | [CameraCtrl](https://github.com/VoidedKN0X/CameraCtrl) | [CameraCtrl-Linux](https://github.com/VoidedKN0X/CameraCtrl-Linux) |
| ChatCtrl | Matrix chat client for matrix.org and self-hosted Synapse | [ChatCtrl](https://github.com/VoidedKN0X/ChatCtrl) | [ChatCtrl-Linux](https://github.com/VoidedKN0X/ChatCtrl-Linux) |
| ClockCtrl | Alarms, timers, stopwatch and world clock | [ClockCtrl](https://github.com/VoidedKN0X/ClockCtrl) | [ClockCtrl-Linux](https://github.com/VoidedKN0X/ClockCtrl-Linux) |
| ContactCtrl | Contacts: browse, edit, import and export | [ContactCtrl](https://github.com/VoidedKN0X/ContactCtrl) | – |
| CordCtrl | Unofficial, native Discord client | [CordCtrl](https://github.com/VoidedKN0X/CordCtrl) | [CordCtrl-Linux](https://github.com/VoidedKN0X/CordCtrl-Linux) |
| CraftyCtrl | Manage Minecraft servers on Crafty Controller | [CraftyCtrl](https://github.com/VoidedKN0X/CraftyCtrl) | [CraftyCtrl-Linux](https://github.com/VoidedKN0X/CraftyCtrl-Linux) |
| DateCtrl | Calendar for the calendars on your phone and your accounts | [DateCtrl](https://github.com/VoidedKN0X/DateCtrl) | [DateCtrl-Linux](https://github.com/VoidedKN0X/DateCtrl-Linux) |
| DiagCtrl | Offline phone tests and reports | [DiagCtrl](https://github.com/VoidedKN0X/DiagCtrl) | – |
| DocCtrl | Private, offline viewer for PDFs, e-books and comics | [DocCtrl](https://github.com/VoidedKN0X/DocCtrl) | [DocCtrl-Linux](https://github.com/VoidedKN0X/DocCtrl-Linux) |
| FilesCtrl | File manager with NFS, SMB, SFTP, FTP and WebDAV | [FilesCtrl](https://github.com/VoidedKN0X/FilesCtrl) | [FilesCtrl-Linux](https://github.com/VoidedKN0X/FilesCtrl-Linux) |
| FluxCtrl | Native Fluxer chat client with voice and video calls | [FluxCtrl](https://github.com/VoidedKN0X/FluxCtrl) | [FluxCtrl-Linux](https://github.com/VoidedKN0X/FluxCtrl-Linux) |
| FrigateCtrl | Watch and review your Frigate NVR cameras | [FrigateCtrl](https://github.com/VoidedKN0X/FrigateCtrl) | [FrigateCtrl-Linux](https://github.com/VoidedKN0X/FrigateCtrl-Linux) |
| GalleryCtrl | Private, offline gallery with an encrypted vault | [GalleryCtrl](https://github.com/VoidedKN0X/GalleryCtrl) | [GalleryCtrl-Linux](https://github.com/VoidedKN0X/GalleryCtrl-Linux) |
| HomeCtrl | Native app for your Home Assistant | [HomeCtrl](https://github.com/VoidedKN0X/HomeCtrl) | [HomeCtrl-Linux](https://github.com/VoidedKN0X/HomeCtrl-Linux) |
| ImmichCtrl | Photos and backup for your Immich server | [ImmichCtrl](https://github.com/VoidedKN0X/ImmichCtrl) | [ImmichCtrl-Linux](https://github.com/VoidedKN0X/ImmichCtrl-Linux) |
| JellyCtrl | Movies, shows, music and Live TV from Jellyfin | [JellyCtrl](https://github.com/VoidedKN0X/JellyCtrl) | [JellyCtrl-Linux](https://github.com/VoidedKN0X/JellyCtrl-Linux) |
| LijnCtrl | Live De Lijn bus and tram departures | [LijnCtrl](https://github.com/VoidedKN0X/LijnCtrl) | [LijnCtrl-Linux](https://github.com/VoidedKN0X/LijnCtrl-Linux) |
| LinkCtrl | Connect your phone and computer (KDE Connect) | [LinkCtrl](https://github.com/VoidedKN0X/LinkCtrl) | [LinkCtrl-Linux](https://github.com/VoidedKN0X/LinkCtrl-Linux) |
| LumenCtrl | Private, offline photo and video editor | [LumenCtrl](https://github.com/VoidedKN0X/LumenCtrl) | [LumenCtrl-Linux](https://github.com/VoidedKN0X/LumenCtrl-Linux) |
| MailCtrl | Email for Gmail and Proton Mail | [MailCtrl](https://github.com/VoidedKN0X/MailCtrl) | [MailCtrl-Linux](https://github.com/VoidedKN0X/MailCtrl-Linux) |
| MapsCtrl | Private, offline maps and navigation | [MapsCtrl](https://github.com/VoidedKN0X/MapsCtrl) | [MapsCtrl-Linux](https://github.com/VoidedKN0X/MapsCtrl-Linux) |
| MemoCtrl | Notes on your Memos server | [MemoCtrl](https://github.com/VoidedKN0X/MemoCtrl) | [MemoCtrl-Linux](https://github.com/VoidedKN0X/MemoCtrl-Linux) |
| NaviCtrl | Music player for Navidrome servers | [NaviCtrl](https://github.com/VoidedKN0X/NaviCtrl) | [NaviCtrl-Linux](https://github.com/VoidedKN0X/NaviCtrl-Linux) |
| NtfyCtrl | Shared ntfy push service for the Ctrl apps, with topics and history | – | [NtfyCtrl-Linux](https://github.com/VoidedKN0X/NtfyCtrl-Linux) |
| **PaperCtrl** (this app) | Scan and browse documents on Paperless-ngx | [PaperCtrl](https://github.com/VoidedKN0X/PaperCtrl) | [PaperCtrl-Linux](https://github.com/VoidedKN0X/PaperCtrl-Linux) |
| PrintCtrl | Bambu Lab printers through Bambuddy, and Spoolman spools | [PrintCtrl](https://github.com/VoidedKN0X/PrintCtrl) | [PrintCtrl-Linux](https://github.com/VoidedKN0X/PrintCtrl-Linux) |
| ProxCtrl | Manage your Proxmox VE server | [ProxCtrl](https://github.com/VoidedKN0X/ProxCtrl) | [ProxCtrl-Linux](https://github.com/VoidedKN0X/ProxCtrl-Linux) |
| RecorderCtrl | Private, offline voice recorder | [RecorderCtrl](https://github.com/VoidedKN0X/RecorderCtrl) | [RecorderCtrl-Linux](https://github.com/VoidedKN0X/RecorderCtrl-Linux) |
| ReelCtrl | Video and music player for the files on your phone and network streams | [ReelCtrl](https://github.com/VoidedKN0X/ReelCtrl) | [ReelCtrl-Linux](https://github.com/VoidedKN0X/ReelCtrl-Linux) |
| RideCtrl | Offline maintenance, fuel and mod log for your vehicles | [RideCtrl](https://github.com/VoidedKN0X/RideCtrl) | [RideCtrl-Linux](https://github.com/VoidedKN0X/RideCtrl-Linux) |
| SeerrCtrl | Request movies and shows on Seerr / Jellyseerr | [SeerrCtrl](https://github.com/VoidedKN0X/SeerrCtrl) | [SeerrCtrl-Linux](https://github.com/VoidedKN0X/SeerrCtrl-Linux) |
| SendCtrl | Send files and text to nearby devices with LocalSend | [SendCtrl](https://github.com/VoidedKN0X/SendCtrl) | [SendCtrl-Linux](https://github.com/VoidedKN0X/SendCtrl-Linux) |
| ShutterCtrl | Remote control and photo transfer for Canon cameras | [ShutterCtrl](https://github.com/VoidedKN0X/ShutterCtrl) | – |
| SkyCtrl | Weather, air quality, pollen and warnings for your places | [SkyCtrl](https://github.com/VoidedKN0X/SkyCtrl) | [SkyCtrl-Linux](https://github.com/VoidedKN0X/SkyCtrl-Linux) |
| SoundCtrl | JBL headphones and speakers, without the account | [SoundCtrl](https://github.com/VoidedKN0X/SoundCtrl) | – |
| SumCtrl | Offline calculator, unit converter and work tools | [SumCtrl](https://github.com/VoidedKN0X/SumCtrl) | [SumCtrl-Linux](https://github.com/VoidedKN0X/SumCtrl-Linux) |
| SynapseCtrl | Administer your Matrix Synapse server | [SynapseCtrl](https://github.com/VoidedKN0X/SynapseCtrl) | [SynapseCtrl-Linux](https://github.com/VoidedKN0X/SynapseCtrl-Linux) |
| TalkCtrl | Cardo intercom settings, radio and updates | [TalkCtrl](https://github.com/VoidedKN0X/TalkCtrl) | – |
| TapoCtrl | Tapo plugs, bulbs and cameras on your home network | [TapoCtrl](https://github.com/VoidedKN0X/TapoCtrl) | [TapoCtrl-Linux](https://github.com/VoidedKN0X/TapoCtrl-Linux) |
| TextCtrl | Private SMS and MMS messaging | [TextCtrl](https://github.com/VoidedKN0X/TextCtrl) | – |
| TrueCtrl | Monitor and manage your TrueNAS server | [TrueCtrl](https://github.com/VoidedKN0X/TrueCtrl) | [TrueCtrl-Linux](https://github.com/VoidedKN0X/TrueCtrl-Linux) |
| TubeCtrl | YouTube without ads, with SponsorBlock, Return YouTube Dislike and DeArrow | [TubeCtrl](https://github.com/VoidedKN0X/TubeCtrl) | [TubeCtrl-Linux](https://github.com/VoidedKN0X/TubeCtrl-Linux) |
| VaultCtrl | Bitwarden and Vaultwarden password manager | [VaultCtrl](https://github.com/VoidedKN0X/VaultCtrl) | [VaultCtrl-Linux](https://github.com/VoidedKN0X/VaultCtrl-Linux) |
| WakeCtrl | Keep the screen awake, per app or while charging | [WakeCtrl](https://github.com/VoidedKN0X/WakeCtrl) | – |
| WrtCtrl | Manage your OpenWrt router | [WrtCtrl](https://github.com/VoidedKN0X/WrtCtrl) | [WrtCtrl-Linux](https://github.com/VoidedKN0X/WrtCtrl-Linux) |

## License

PaperCtrl is licensed under the [GNU General Public License v3.0](LICENSE). © VKNXWorks
