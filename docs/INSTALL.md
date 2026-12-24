# Installing Ferrybox

Get the file for your system from the [releases page](https://github.com/fabwaseem/ferrybox/releases). Do not use copies from
other websites.

## Check the download first

The apps are not signed with a paid certificate, so your system cannot tell you who made them. The checksum tells you
whether your file is the one on the releases page. Each release has a file `SHA256SUMS.txt`. Calculate the checksum of your
download and compare it with the line for that file:

| System | Command |
|---|---|
| Windows, in PowerShell | `Get-FileHash .\Ferrybox_0.1.0_x64-setup.exe` |
| Linux | `sha256sum Ferrybox_0.1.0_amd64.AppImage` |

If they differ, delete the file and download it again. Capital and small letters do not matter.

## Windows

1. Open `Ferrybox_…_x64-setup.exe`.
2. Windows shows **Windows protected your PC**, because the app is not signed. If the checksum matched, choose **More info**,
   then **Run anyway**.
3. Follow the installer. It installs for your account only and needs no administrator.

Ferrybox needs Microsoft's WebView2, which Windows 11 has. If it is missing, the installer downloads it from Microsoft.

To remove Ferrybox, use Settings > Apps > Installed apps.

## Linux

Built and started by machine, not tried by a person yet. macOS is not supported yet.

- **AppImage:** `chmod +x Ferrybox_*.AppImage`, then open it.
- **Debian and Ubuntu:** `sudo apt install ./Ferrybox_*.deb`
- **Fedora and openSUSE:** `sudo dnf install ./Ferrybox-*.rpm` or `sudo zypper install ./Ferrybox-*.rpm`

Saving passwords needs a keyring that offers the Secret Service, such as GNOME Keyring or KWallet. Without one, leave the
password empty and Ferrybox asks each time.

## Where your data is

| System | Folder |
|---|---|
| Windows | `%APPDATA%\com.ferrybox.desktop` |
| Linux | `~/.local/share/com.ferrybox.desktop` |

Removing the app leaves this folder. Delete it if you want everything gone. Saved passwords are in your system's keychain
under "Ferrybox"; deleting a site in the app removes its password too.
