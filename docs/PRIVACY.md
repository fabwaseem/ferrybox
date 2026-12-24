# Privacy

Ferrybox has no telemetry, no account, no advertising and no server of its own. Nothing about you or your files goes to its
maker.

## What it connects to

| Where | When |
|---|---|
| The servers you add | When you browse, transfer, edit or compare |
| The address under "Page to check" | One ordinary page request before and one after a delivery, if you filled it in. No cookies, no sign-in |
| The SSH agent on your computer | For sites set to use it |
| GitHub and `https://fabwaseem.com/`, in your browser | When you click those links in Settings > About |

Ferrybox does not look for updates by itself. On Windows the installer downloads Microsoft's WebView2 if your PC does not
have it.

## What it keeps on your computer

- **Settings, sites, routes, the list of transfers and the Logbook**, in a small database.
- **Fingerprints** of servers you accepted.
- **Old versions** of files that Ferrybox replaced or deleted. They are **not encrypted**. They go when their date comes, or
  when they pass 5 GB. The list of what was delivered stays a year longer. Settings > Deliveries turns them off.
- **A log of faults**, started anew each time Ferrybox opens. It can contain server names and file names, never passwords.
- **Copies of files you are editing**, until you are done with them.

[INSTALL.md](INSTALL.md#where-your-data-is) says where this folder is. Settings > Your data shows it, and exports everything
except passwords as one JSON file.

## Passwords

Passwords, passphrases and secret keys are only in your system's own keychain: Windows Credential Manager, or the
Secret Service on Linux. They are not in the database, the export, receipts or messages. Leave a password
empty to be asked each time.
