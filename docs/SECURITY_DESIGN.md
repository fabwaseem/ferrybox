# Security design

What Ferrybox protects, from whom, and how each point was checked. This is the work of its maker. **No outside party has
audited the app.**

## What is worth protecting

Server passwords and keys, the files on both sides, and the promise that a delivery did what the Logbook says.

## Who might attack, and what stops them

| Attack | What stops it | Checked by |
|---|---|---|
| Somebody between you and the server poses as it | An unknown key is shown and asked about before signing in. A changed one stops everything; nothing is sent | `a_changed_host_key_stops_everything`; `more` "a changed server identity" |
| A server names a file `..\..\evil.exe`, `CON` or `a:b` to write elsewhere on this computer | Names with `/` and `..` are ignored by SFTP and FTP. Every name that becomes a local one is cleaned: folder downloads, sync, editing, old versions, drag out | `hostile_names_stay_inside_the_folder`, `names_from_a_server_do_not_steer_where_old_versions_go`, unit tests in `path.rs` |
| A file name or web page with script in it | React writes names as text. The receipt escapes every value, holds no script, and forbids scripts by its own policy. Previews show text as text | unit tests in `receipt.rs` |
| Code that gets into the window tries to reach the computer | Strict content policy (own scripts only, no connections except to the app itself). The window may only listen to events, move and close itself. Files and network go through Ferrybox's own commands, which check their input | `capabilities/main.json`, `tauri.conf.json` |
| A huge or endless answer | Lists of changes stop at 200 findings, pages over 1 MB are not read, the page check reads 512 KB for 20 seconds and follows five redirects, previews are cut, a line holds at most 128 MB unread | limits in `preflight.rs`, `sitecheck.rs`, `pump.rs` |
| Somebody else changes a file while a delivery is under way | The targets are looked at again right before the switch. If one changed, nothing goes live | `tests/logbook.rs` |
| The computer or line fails in the middle of a switch | What was done is written down first; the switch is finished on the next start | `tests/logbook.rs` "closing at random moments" |
| Data from a newer version | It is refused and left untouched | `data_of_a_later_version_is_not_touched` |

## Secrets

Passwords, passphrases and secret keys are only in the system's own keychain: Windows Credential Manager, or the Secret Service on Linux. They are not in the database, the export, the receipt or in messages. An export lists sites
without them. The window never gets a saved password back.

[PRIVACY.md](PRIVACY.md) lists every connection.

## Parts from others

On 24 December 2026 all 772 locked Rust packages were compared with the RustSec advisory list by a script made for this,
because `cargo-audit` is not installed here, and the shipped npm packages with `pnpm audit`.

- Known vulnerabilities: none in either.
- `chrono`, `zbus_names`, `zvariant` and `zvariant_derive` are marked as no longer maintained. The last three are only for
  Linux and are not in the Windows app.
- `lru` 0.16.4 has a soundness note. It comes with the WebDAV server used in tests and is not in the app.

## What is not protected

- **Old versions lie unencrypted** in the data folder. Whoever can use your account can read
  them. Turn them off in Settings > Deliveries for sites with sensitive files.
- **FTP without TLS** sends the password in the open. That is FTP; the form says so.
- **A receipt is your own statement.** The checksums let a client check the files, but nobody independent signed it.
- **Server and Ferrybox must be honest with each other.** Reading files back finds faults, not a server that lies.
- A change by others that keeps the size and falls within two seconds of the old date is not noticed.
- The installers are not signed, so Windows warns about them.
