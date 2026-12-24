<p align="center">
  <img src="assets/logo.svg" width="112" alt="Ferrybox logo: a small boat carrying a container between two quays">
</p>

<h1 align="center">Ferrybox</h1>

<p align="center">A free desktop app that moves files to SFTP, FTP, S3 and WebDAV servers, and can take a whole website update back.</p>

<p align="center">
  <a href="https://github.com/fabwaseem/ferrybox/actions/workflows/ci.yml"><img src="https://github.com/fabwaseem/ferrybox/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
  <a href="https://github.com/fabwaseem/ferrybox/releases"><img src="https://img.shields.io/github/v/release/fabwaseem/ferrybox?include_prereleases" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/fabwaseem/ferrybox" alt="Licence: AGPL-3.0"></a>
</p>

![Ferrybox with a folder of this computer on the left and a web server on the right, after a delivery went live](docs/screenshots/delivered.png)

## Why it exists

Updating a website on ordinary hosting usually means dragging files over and hoping. Visitors see half an update while it
runs, a change the client made on the server gets overwritten, and there is no way back.

Ferrybox treats an update as one **delivery**. Files go up out of sight, each one is read back and compared, and then
they go live together. If something is wrong, the Logbook puts the old files back.

## What it does

**Compare before anything happens.** Every change is listed, and you can alter each one. Broken links, wrong capital letters
and private files such as `.env` are pointed out first.

![The Compare window lists files to copy and delete, with three warnings above the list](docs/screenshots/compare.png)

**See and undo what changed.** The Logbook keeps old versions, shows differences line by line, checks whether a delivery is
still as you left it, and saves a receipt with checksums.

![The Logbook with a delivery selected, and a button to undo it](docs/screenshots/logbook.png)

**Watch files cross.** Transfers run side by side. They can pause, continue after a lost connection, and survive a restart
or a crash.

![Two files on their way from the left side to the right](docs/screenshots/transfers.png)

**Connect with care.** The first visit to a server shows its fingerprint. If a known server suddenly looks different,
nothing is sent until you decide.

![The question Ferrybox asks on the first visit to a server](docs/screenshots/first-visit.png)

Also included:

- SFTP with password, key file or SSH agent; FTP and FTPS; S3-compatible storage; WebDAV
- Saved routes that notice what somebody else changed on the server since last time
- Editing a remote file in your own editor, uploaded on each save, with a warning if the server copy changed
- Previews of images, video, text and code; permissions; S3 share links, metadata and storage class
- Import from FileZilla, WinSCP and `~/.ssh/config`, only when you choose it
- Full keyboard use, light and dark appearance

The [user guide](docs/USER_GUIDE.md) explains all of it.

## Download

Get it from the [releases page](https://github.com/fabwaseem/ferrybox/releases).

| System | File to choose |
|---|---|
| Windows 10 and 11, 64-bit | `Ferrybox_…_x64-setup.exe` |
| Linux, 64-bit | `.AppImage`, `.deb` or `.rpm` |

The apps are **not signed**, so Windows warns you the first time. [INSTALL.md](docs/INSTALL.md) shows what you will
see, and how to check that your download is genuine.

## First steps

1. Open the **practice site** from the start screen. It is a folder of sample files that behaves like a server.
2. Choose **New site**, fill in your server, and compare the fingerprint before you accept it.
3. Open your folder on the left and the server folder on the right, then choose **Compare**.
4. Look through the list and choose **Deliver**. **Logbook** takes it back.

## Which system can do what

Version 0.1.0 is a first release. Nobody outside the project has tried it yet.

| | Windows | Linux |
|---|---|---|
| How it was tested | Used in the running app, plus automated tests | Built and started by machine, some tests run; not tried by a person |
| Transfers, compare, deliveries, undo | Yes | Yes, but hardly tested |
| Where passwords are kept | Credential Manager | Secret Service, such as GNOME Keyring or KWallet |
| Dropping files into the window | Yes | Yes |
| Dragging files out to other programs | Yes | Not yet |
| WinSCP sessions | Read directly, or from a file | From a file |

**macOS is not supported yet.** Code for it is there but has never been compiled. Contributions are welcome.

AWS, Cloudflare R2, Backblaze B2 and Wasabi have presets, but were **never tried against the real services**. S3 was tested
with rclone and SeaweedFS, SFTP with OpenSSH and rclone, FTP and WebDAV with rclone, all on one computer. Dragging files to
and from other programs, and reading WinSCP sessions directly, are tested in code only and not yet by hand.

## Known limits

- A delivery reads every file back, so it moves about twice the data.
- S3 cannot switch files together. They go live one by one, pages last.
- Files over 50 MB (a setting) are changed without keeping an old version, and the app says so.
- SSH has no one-time codes and no jump hosts yet.
- Interrupted WebDAV uploads start again. FTP uploads do too, unless the server supports `REST`.
- S3 and WebDAV over HTTPS trust the certificates your system trusts, so a self-signed one has to be added there first.

## Privacy

No telemetry, no account, no advertising. Ferrybox connects only to the servers you add and to the page you ask it to
check. Passwords stay in your system's own keychain. Old versions of files are kept unencrypted on your computer until
their date comes. [PRIVACY.md](docs/PRIVACY.md) has the full list.

## Build it yourself

You need Node 24, pnpm, Rust 1.96 or newer, and what
[Tauri needs on your system](https://v2.tauri.app/start/prerequisites/).

```sh
pnpm install
pnpm tauri dev      # run it
pnpm tauri build    # make an installer
```

[DEVELOPMENT.md](docs/DEVELOPMENT.md) covers the tests, and [ARCHITECTURE.md](docs/ARCHITECTURE.md) how it works inside.

## Contributing

Bug reports, ideas and code are welcome, and so is a report that it simply works on your Linux computer. Start with
[CONTRIBUTING.md](CONTRIBUTING.md); [ROADMAP.md](ROADMAP.md) lists what is missing. Please report security problems
[privately](SECURITY.md).

## Licence

Copyright © 2026 [Waseem Anjum](https://fabwaseem.com/). Ferrybox is free software under the
[GNU Affero General Public License, version 3 only](LICENSE). Software and fonts by others are listed in
[THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).
