# Changelog

What changed in each release of PaperCtrl for Linux, newest first. Every release on the [Releases page](https://github.com/VoidedKN0X/PaperCtrl-Linux/releases) has the same notes, with the download and its SHA-256.

This file follows the release list in the app's AppStream metadata (`data/com.vknxworks.PaperCtrl.metainfo.xml`), which is what GNOME Software shows.

## v1.0.38 (2027-01-02)

**Fixed**

- The search inside the filters stays in sight with the phone on its side and the keyboard open
- The page counter shows the page in the middle of the screen. At the end of a long document it said one page too few
- With the phone on its side and the keyboard open there is only a low strip left for the app. The field you type in now stays in sight there in more cases, also with very large text
- When an ntfy server sends the app on to another server, that one is no longer told the address the app came from
- A newer library for the connection with the phone's keyring, where the app keeps its keys

Tested on a PC with the phone's system and made-up documents: documents of 2 and of 120 pages, the page counter, a scan, the filters; 400 starts with and without a PIN. On a Fairphone 6: the update from 1.0.37 with a PIN, the sign-in kept, a wrong and the right PIN, five starts while locked. Not tried: a real Paperless server.

## v1.0.37 (2027-01-01)

**Fixed:** **A custom field with choices can be renamed.** Paperless refuses every change of such a field that comes without its choices, so the app could only change the name and the choices together. Now the choices go along unchanged; they and the values in your documents stay as they are.

- In "Manage pages" and on the page of a new scan the list scrolls along while you drag a page to its upper or lower end, so a page can go to any place.
- Long messages are no longer cut off at the top and bottom in a narrow window or with very large text, also the one with "Undo".

Tested with Paperless-ngx's own programs 2.20.3 and 3.6.3 on a PC: a field renamed alone, together with its choices, and after a choice was added elsewhere; the choices, their IDs and a document's value read back; the other kinds of fields. Dragging pages on a PC in the phone's system, with a mouse and not with a finger.

## v1.0.36 (2027-01-01)

**Fixed:** **Titles and pages are easier to read with very large text.** A long title at the top of a page is no longer cut off after two lines, and rows that don't fit side by side stand below each other from the start. A document with a single page says "1 page".

- A file read at the very moment it is saved for the first time no longer counts as damaged.

Tested on a PC with the phone's system and a made-up server: all pages in German with large and very large text; a missing and a damaged lock file. On a Fairphone 6: the update from 1.0.35 with a PIN, a wrong and the right PIN, and locking again. Not tried: a real server.

## v1.0.35 (2026-12-31)

**Fixed:** **The label camera stops when you leave.** While you scanned a serial number label (ASN), the camera went on behind another app and behind the app lock. Now it stops there, as it already did when scanning pages, and films again when you come back.

**Numbers in custom fields.** A number typed wrong in a custom field, like 1.5 in a field for whole numbers, was saved as empty, so the old number was lost. This was so in every version from 1.0.0 to 1.0.34. Now such a text is marked in red, and nothing is saved until it's right. In an amount of money a comma is the decimal point as well. If you changed number fields in PaperCtrl, look at them once.

After a window to save a file, the app could now and then close by itself; that is fixed. When you turn push off or change its address, the connection to your ntfy server closes at once.

Tested on a PC with the phone's system and a made-up server: the label camera with a test picture instead of the camera, behind another app and behind the lock, and a label read after coming back; numbers typed key by key, emptied and mistyped, with what the server got read back; 400 starts with and without a PIN. The ntfy connection only in an automatic test. On a Fairphone 6: the update from 1.0.34 with a PIN, a wrong and the right PIN. Not tried: the phone's own camera with this version, and a real server.

## v1.0.34 (2026-12-31)

**Fixed:** **The panel that chooses a date can be used with the phone on its side.** It was higher than the screen there, and its last part stood below the edge with no way to it. Now its content scrolls; with the phone upright it looks as before. The fingerprint of a server's certificate stands in groups of four pairs, so that a line never ends inside one and it is easier to compare. In very large text a message at the bottom no longer breaks a word where the whole word has room. After turning the phone back upright the window no longer stays wider than the screen because of a large number. Tested on a PC with the phone's system and a made-up server: the pages at 360 pixels wide in German and French, in normal and larger text, and the panel and the fingerprint also on its side and in very large text. On a Fairphone 6: the panel in English and German, and the update from 1.0.33 with a PIN, a wrong and the right one, and the lock when the app is covered. Not tried: a real server.

## v1.0.33 (2026-12-31)

**Fixed: "Forgot PIN?" asks the keyring first.** When the keyring's password question was closed or not answered, your sign-in and settings could already be deleted although the app lock stayed on. Now nothing is erased until the keyring is open.

**Fixed: "Start empty" right after opening.** When it was tapped while the saved upload queue was still being read, the old queue could come back.

**Better: narrow screens and large text.** The words beside the big number at the top and longer notes under a setting are no longer cut.

Tested on a Fairphone 6: updating over 1.0.32 with an app PIN, a wrong and a right PIN, and five starts from the lock page. "Forgot PIN?" with the keyring's question closed, unanswered and answered late was tested on a PC with the phone's system. Not tried: turning the phone itself and a real finger on the screen.

## v1.0.32 (2026-12-30)

**Turning the app lock off:** a sign-in that was saved at that very moment could be saved in the locked form and be lost, so the app asked to sign in again. What is saved while the lock goes off now stays readable, and if the lock stays on after all, everything is locked up again. (Seen in JellyCtrl on a PC with the phone's system; PaperCtrl worked the same way, but it wasn't seen there.)

**Pictures among the documents** open beside the window: a large one no longer keeps the app from answering while it is read.

**Very large text:** the lines of the menus go on in the next line, the hints in empty fields get smaller letters instead of being cut off, and of tabs and filters the chosen one is always in view.

**Screen readers:** the fields for searching, signing in and editing are read out with their name.

**German dates** are written with their dot ("29. Dez. 2026").

Tested on a PC with the phone's system and a made-up server: 32 pages, menus and sheets, light and dark, in normal and in very large text, in English, German and French, upright and on its side; a sign-in saved while the app lock was being turned off, and with the lock staying on; the keyring shut, refused, and opened later, with and without a PIN, and with the newer keyring service oo7, new and moved over; the PIN page with a keyboard and by touch, "Forgot PIN?" refused and agreed to; 400 starts, half of them locked. On a Fairphone 6, with the same made-up server: the update from 1.0.31 with a PIN, a wrong and the right PIN, "Forgot PIN?" refused, five starts while locked. Not tried: a real Paperless server, the camera, the phone's own password prompt and fingerprint reader.

## v1.0.31 (2026-12-30)

**Fixed: uploads that came back without their name.** If you added a scan or a document before PaperCtrl could read its upload queue and then closed the app, the file came back as "Its details were lost", without its name, and wasn't sent. It keeps its name and details now and is uploaded as soon as the queue can be read.

**Fixed: a keyring that answers late.** After a late password PaperCtrl kept offering "Start empty", although your scanned pages and your upload queue were fine. It opens them by itself now. The lock page says "Waiting for the keyring" and PaperCtrl opens as soon as the password is given; before, you had to type your PIN again.

**Very large text:** the names of the tabs, headings and the details of documents go on in the next line instead of ending in "…".

Tested on a Fairphone 6: updating over 1.0.30 with an app PIN, a wrong and a right PIN, five starts from the lock page, and the lock page in large text. The rest was seen in the same system on a PC, with a made-up Paperless server; the start was repeated 200 times there. Turning the phone itself and a finger on the screen were not tried.

## v1.0.30 (2026-12-30)

**Fixed: buttons that were off the screen.** With long names of tags or correspondents among the suggestions, "Save" in the Edit sheet was out of reach, also at normal text size. In very large text "Empty trash", "Dismiss all" and the button that closes the upload sheet of a scan were too: words that don't fit beside a title stand under it now, and "Add pages" and "Upload" under each other. Titles of sheets, such as "Upload this document", and "Save and mark done" are no longer cut off.

**Damaged JPEG XL pictures no longer keep the phone busy.** They could make the system's picture reader run without end. PaperCtrl says that it can't show JPEG XL pictures, with "Open with…" as always; previews in lists show the usual sign. Drawings (SVG) can do the same to their reader, so documents that are drawings are no longer shown inside PaperCtrl either: "Open with…" hands them to another app.

**The lock page on its side.** It starts at its top and goes back there after a wrong PIN, so "Wrong PIN" is in sight.

Tested on a PC with the phone's system and a made-up server: damaged JPEG XL files, a drawing made to never end and a picture of 60,000 by 60,000 pixels as documents and previews, beside good ones; 15 pages in German and French in very large text and with long names; the PIN page with a keyboard and by touch, upright and on its side, "Forgot PIN?" refused and agreed to; 400 starts, half of them locked. On a Fairphone 6, with the same made-up server: the update from 1.0.29 with a PIN, a wrong and the right PIN, "Forgot PIN?" refused, five starts while locked. Not tried: a real Paperless-ngx server, the phone's own password prompt and fingerprint reader.

## v1.0.29 (2026-12-29)

**Fixed: long names stay on the screen.** A long name without spaces, of a correspondent, a document type or a file, made some pages wider than the screen in normal or very large text. Such names now go on in the next line. The title of a page may use two lines.

**The app lock.** With a keyboard, Enter gives your PIN also when a digit button has the focus; before, it typed that digit. After "Forgot PIN?" and Cancel you can type at once. And "Forgot PIN?" erases nothing any more if you opened the app with your finger while your phone was still asking for its password.

Tested on a PC with the phone's system and a made-up server: every page with long names in normal and very large text, every page in German and French in very large text, the PIN page with a keyboard, the PIN page and its questions in German and French in very large text upright and on its side, "Forgot PIN?" refused, agreed to, and agreed to after the app was opened by a made-up fingerprint. On a Fairphone 6: the update from 1.0.28 with a PIN, a wrong and the right PIN, "Forgot PIN?" refused, five starts while locked. Not tried: a real Paperless server, the phone's own password prompt and fingerprint reader.

## v1.0.28 (2026-12-29)

**Fixed: a document's notes scroll when your finger is on the text of a long note.** Before, the page stood still there and the text was marked instead, and in very large text a tap could make the page jump. A tap by finger no longer marks anything; with a mouse you can still mark and copy the text. Tested on a PC with the phone's system, a finger on its screen and a made-up server, in normal and in very large text; also zooming in and out with two fingers in a PDF and in a photo, which was already right. On a Fairphone 6: the update from 1.0.27 with an app PIN, a wrong PIN, long notes, locking and unlocking, and a restart. Not tried: a real Paperless server, a real finger on the phone.

## v1.0.27 (2026-12-29)

**Fixed: selected documents have their bar for themselves.** Until now the tabs lay over the middle of it, so the number of selected documents and some of its buttons were hidden. While documents are selected the tabs make place, and they come back when you clear the selection, after an action and when you change to another tab. Esc on a keyboard also ends the selection. In very large text the bar fits on the screen, with the number in sight, also in German and French. Tested on a PC with the phone's system and a made-up server: the Inbox, the list and the grid at normal and twice the text size, a selection on its side and back, the last document in sight above the bar, a selection you leave open for your profile and come back to, and 100 starts in a row. On a Fairphone 6: the update from 1.0.26 with a PIN, lock and unlock, and a selection that made place for its bar, used to choose a tag, and ended with Esc. Not tried: a real Paperless server, a real finger, and turning the phone itself.

## v1.0.26 (2026-12-29)

**Fixed: moving a page by holding and dragging works.** In "Manage pages" and in a scan, a page you hold and drag goes to the place where you let go. The app no longer closes by itself when you leave "Permissions" before the server has answered. Closed pages leave the memory: after opening a document's details 24 times the app held about 40 MB instead of 60, measured on a PC. With the phone on its side, the field you type in stays in sight above the keyboard, the PIN page can be scrolled, and long menus scroll to their last line. Tested on a PC with the phone's system and a made-up server: moving, turning and saving pages, deleting a tag and a share link, answers that come six seconds late, every page upright and on its side, also in large text, and 100 starts in a row. On a Fairphone 6: the update from 1.0.25 with a PIN, lock and unlock, a moved page saved in its new place, a tag deleted, and "Permissions" opened and closed. Not tried: a real Paperless server, a real finger, and turning the phone itself.

## v1.0.25 (2026-12-28)

**Fixed: your app lock's PIN is only changed when the new one was really saved.** The app lock's PIN is kept more carefully: when the phone's storage is full or its keyring doesn't take a new PIN, PaperCtrl says so and your old PIN keeps working, and your PIN and sign-in stay when the phone's keyring service, gnome-keyring, is replaced by its successor oo7. A rare case in which the app wouldn't have opened is gone; it was found in another Ctrl app and never seen in PaperCtrl. In large text the answers of a question, such as "Trust this certificate", and long lines are whole. Tested on a PC with the phone's system and a made-up server: a full storage, the change of keyring service, "Forgot PIN?" and 100 starts in a row. On a Fairphone 6: the update from 1.0.24 with a PIN. Not tried: a real Paperless server, a real finger, and turning the phone itself.

## v1.0.24 (2026-12-27)

**Fixed: saving a document no longer undoes what was changed elsewhere.** Before, all its tags and custom fields were sent as they were when you opened it, so a tag that a workflow had added since was taken off again; the same for its permissions. Now PaperCtrl reads the document right before it saves and sends only what you changed; when it can't read it, nothing is saved and it says why. The choices of a "Choice" field each have a row of their own. Before, they were one text split at commas: a choice with a comma in it became two new ones when you saved the field, and Paperless then emptied that value in your documents; a renamed choice did the same. Now a renamed choice stays the same choice. Messages about a refused action show on the open sheet; before, they were hidden behind it. "Create and share link" can be used again after a refusal, and when a link can't be revoked, PaperCtrl says that it still works. A refused "Undo" in the inbox says so. The message with "Undo" shows the whole title of the document; before, a long one was cut off. Tried on a PC with the phone's system and a made-up server, and the update on a Fairphone 6; not with a real Paperless server.

## v1.0.23 (2026-12-27)

**Fixed:** An upload that got no answer is looked for on the server first: when it is there, PaperCtrl follows it, and when it surely isn't, it is sent again. When neither can be told, it stays in the list with "It isn't known whether this arrived. Check Paperless first." and "Send again". Before, it could arrive twice. The page of a proxy or of a Wi-Fi that wants a sign-in no longer makes an upload fail for good (found by reading the code). A sign-in that your server refused is no longer sent again by itself, also not by the checks in the background: you are told once, and "Retry" or opening the app sends it once more; only Paperless's own answer counts as a refusal. A damaged saved sign-in is named as such, with a way to sign in again. "Try now" in the upload list works at once. A tap while a list refreshes still counts, and an open menu stays open. A day is picked in a new calendar, and dates follow the phone's language. When the app locks while you are changing your PIN and a finger opens it again, the current PIN is asked first once more; before, a new PIN could be set without it. When the app lock comes on while Settings checks your PIN, that page asks for it again after you unlock. Unlocking with your fingerprint: the app asks for your finger on every lock while it is in front, stops asking when you leave it, and tries once more when another program has the reader. When you leave Settings while it asks for your finger to turn this on, it stays off. Before, the reader could stay busy after you left, so that nothing else could use it (found by reading the code). A picture with very many pixels no longer takes all of the memory, which could end the app: PaperCtrl says that it is too large, and another app can still open it. HEIC, WebP and GIF pictures now show; in 1.0.22 their page stayed empty (seen on a Fairphone 6). In a PDF with several pages, the pages no longer stay white after scrolling, and the page number at the top is right (seen in 1.0.22 on a Fairphone 6). When the window gets wider or narrower, the same page stays in view. "All pages" goes to the page you tap, also after scrolling, and takes much less memory with a long PDF. A double tap on a picture or a PDF zooms in on the spot you tapped; before, it always showed the top left corner. A photo that was taken with the phone turned no longer lies on its side. A picture that is damaged, or of a kind that can't be read here, gets a sentence instead of an empty page. The account button and the delete key of the PIN page have names for screen readers. Short messages at the bottom are no longer broken inside a word, and long ones stay inside their frame. With very large text, pages are no longer wider than the screen. Checked with a stand-in server on a Fairphone 6 and on a PC with the phone's system; the largest pictures and a changed window width only on the PC, and the fingerprint only with a stand-in reader, not with a real finger. Zooming with two fingers hasn't been tried. A real Paperless server hasn't been tried.

## v1.0.22 (2026-12-26)

**Fixed:** When this phone's keyring is slow to answer, PaperCtrl's window comes first and says what it waits for; it goes on by itself as soon as the keyring answers. Before, no window came until then. Files you share to PaperCtrl are copied into the app first: these copies are now deleted as soon as you leave the upload page. Before, they stayed until the next start (found by reading the code). Sharing the same file twice while PaperCtrl is locked keeps its place in the list. A setting you change now counts everywhere in the app at once, and saving your settings to a file that exists already no longer leaves a cut-off file when the phone's storage is full. When the app lock came on while "Turn off app lock" was still waiting for this phone's keyring, the lock could go off anyway; now it stays on (found by reading the code). Checked with a stand-in server on a Fairphone 6 and on a PC with the phone's system; full storage was tried on the PC only, and a real Paperless server hasn't been tried.

## v1.0.21 (2026-12-26)

**Fixed:** Another app could bring up the page that sets a new PIN while the app lock was on; it can't any more (found by reading the code). Of the pages asked for while PaperCtrl is locked, only the last one opens after unlocking; files you share meanwhile wait together on the upload page. When a change went out and no answer came, PaperCtrl no longer says that it couldn't reach the server, but that it isn't known whether it was done, so check first before you do it again. A note that couldn't be sent goes back into its field; before, its text was lost. When something can't be saved, for example because the phone's storage is full, PaperCtrl says so, also for the upload queue and the pages of a scan. Turning on "Unlock with fingerprint" asks for your PIN first. The PIN pages in Settings have a back button, and leaving one while the PIN is being checked no longer turns anything on or off afterwards. Checked with a stand-in server and a stand-in fingerprint reader on the phone; a real Paperless server and a real finger haven't been tried.

## v1.0.20 (2026-12-25)

The keys of the PIN page stay in place while its text changes; at large text, taps could miss. New: short vibrations on tabs, switches and PIN keys, and a firmer one for a wrong PIN, in the same places as on Android. They follow the phone's own feedback setting. Fingerprint not tried.

## v1.0.19 (2026-12-25)

A document that waits in the upload queue is only removed from the phone when it was sent. A file or folder of the queue that can't be read stays where it is and comes back into the list when it can be read again. When the server sends an upload or another change on to another address, PaperCtrl no longer takes that for done: it says that the change wasn't carried out and to check the server address. An upload refused like that keeps its document, isn't sent again by itself, and has a Retry button. A document kept offline is no longer written over when the older one couldn't be set aside. The tick in a finished row of the upload queue has a square box again. Seen on a Fairphone 6 with made-up files and a test server: the unreadable file and folder staying and coming back, the refused upload with its message, and Retry sending it. The offline document was only tried in an automatic test, and the box around the tick was not looked at on the phone yet.

## v1.0.18 (2026-12-25)

Documents waiting to be uploaded are no longer lost when their list is damaged: they come back in the upload queue, and nothing is sent before you say so. Damaged settings, lock and server files no longer count as empty: they are kept under another name, you are told once, and the app lock stays on. A server that couldn't be removed because nothing could be saved stays, and PaperCtrl says so. A document that had arrived although the answer got lost is no longer called failed. The app lock now covers open menus and dialogs too, and the scanner's camera stops behind it.

## v1.0.17 (2026-12-24)

**Fixed:** Turning off the app lock while your phone's keyring doesn't answer now leaves the lock on and says so. Before, PaperCtrl could come back locked with no PIN that opened it, and you had to connect to your server again. A keyring that doesn't answer no longer counts as a wrong PIN either. After wrong PINs, a wait that is over no longer starts again when you open PaperCtrl again.

## v1.0.16 (2026-12-23)

The 9:00 inbox reminder is no longer lost when NtfyCtrl (1.0.9 or older) wakes PaperCtrl just before nine.

## v1.0.15 (2026-12-23)

When you split or rearrange a document's pages, the tools' names are now under their icons, so at large text they are no longer cut to dots. The tick box in the split dialog goes on in a second line instead of making the dialog wider than the screen.

## v1.0.14 (2026-12-23)

"Forgot PIN?" now asks twice, removes the servers, the upload queue and the saved lists first and takes the lock off last. If the app is stopped halfway, the reset is finished at the next start, before anything is shown. The sign-in page and the filters no longer run off the screen with large text.

## v1.0.13 (2026-12-22)

**New:** scan archive serial number labels with a Data Matrix code, not only QR codes.

## v1.0.12 (2026-12-22)

PaperCtrl opens with about half the processor work: a document thumbnail is now loaded when its row comes near the screen instead of all of them at once.

## v1.0.11 (2026-12-22)

The Inbox now says when your Paperless server cannot be reached and offers Retry, instead of staying empty. Tapping the tab you are already on scrolls its list back to the top. Messages at the bottom wrap, and no longer cover the Add button on the Organise lists.

## v1.0.10 (2026-12-16)

App lock hardening: the lock survives a deleted lock file, "Forgot PIN?" asks for the phone password, and the app locks when the screen locks. Plain HTTP is only accepted for new servers on your own network.

## v1.0.9 (2026-12-16)

Final review on a real phone: layout and text fixes (labels no longer cut off, in all four languages), lower idle CPU use where found, and screenshots for GNOME Software. Details in the commits.

## v1.0.8 (2026-12-15)

The floating tab bar sits lower: 12 px above the bottom edge instead of higher up, with lists, mini player, buttons and toasts moved along.

## v1.0.7 (2026-12-15)

Full review: memory leaks fixed, lower idle battery use, smoother scrolling with the Android blur, text grows with the system text size, no keyboard popping up on page open, a "Run in the background" switch where the app can run in the background, translations and dates in your language, and many smaller look and stability fixes.

## v1.0.6 (2026-12-14)

Can hand its notifications to NtfyCtrl, the shared ntfy service: one small background process for all Ctrl apps instead of each app staying resident. Notifications look exactly the same. Without NtfyCtrl the app works on its own as before.

## v1.0.5 (2026-12-14)

Screens line up with the Android app: content and top bars 20 px from both edges, no doubled top bar padding.

## v1.0.4 (2026-12-14)

The Ctrl Tonal look of the Android app: colours from one tone (colour from the system accent by default), floating tab bar, new cards and top bars, new app icon, system fonts.

## v1.0.3 (2026-12-14)

Filter sheet and the searchable PDF switch fit the screen; short values no longer break over lines; Source code and Report a bug link to this repo.

## v1.0.2 (2026-12-13)

The app could make two encryption keys at once and lose data sealed with the first; background checks could hang the first time they needed the keyring.

## v1.0.1 (2026-12-13)

Background checks could hang the first time they needed the keyring.

## v1.0.0 (2026-12-13)

First release.
