# Development

## Set up

- Node 24 and [pnpm](https://pnpm.io/)
- Rust 1.96 or newer
- [What Tauri needs](https://v2.tauri.app/start/prerequisites/) on your system: the Visual C++ build tools on Windows, Xcode's
  command line tools on macOS, WebKitGTK 4.1 and its friends on Linux

```sh
pnpm install
pnpm tauri dev
```

The window alone runs on port 1435.

## Checks

```sh
pnpm lint
pnpm typecheck
pnpm headers        # every source file names its licence
pnpm test
cd src-tauri
cargo clippy --all-targets -- -D warnings
cargo test
```

After changing a dependency, run `python scripts/notices.py`. It rewrites `THIRD-PARTY-NOTICES.txt` for all systems and stops
if a licence does not go with the AGPL-3.0. `cargo` limits itself to your processor; set `CARGO_BUILD_JOBS=1` on a small one.

## Tests in the running app (Windows)

These drive the real debug build through WebView2's debugging port 9335, against servers on 127.0.0.1. Data and server keys
are made fresh in `.fixtures`, which Git ignores.

```powershell
pnpm build
cd src-tauri; cargo build --bin ferrybox --example servers; cd ..
pnpm e2e
node e2e/shots.ts     # every screen in light and dark, with an accessibility check
node e2e/sizes.ts     # window sizes
node e2e/keyboard.ts  # a whole job without a mouse
node e2e/speed.ts     # needs the release build
```

Playwright cannot drive the web views of macOS and Linux this way, so there only the Rust and unit tests can run.

## Settings for tests

`FERRYBOX_DATA_DIR` moves all data to another folder and gives it separate credentials. It works in every build. Debug builds
also read:

| Variable | Does |
|---|---|
| `FERRYBOX_TEST_PICK` | Answers file dialogs with this path |
| `FERRYBOX_TEST_IMPORT` | Folder with the files to import |
| `FERRYBOX_TEST_NO_EDITOR` | Opens no editor |
| `FERRYBOX_TEST_HOME` | First folder on this computer |
| `FERRYBOX_TEST_AGENT` | Pipe of an SSH agent, on Windows |

Never test with real keys, sites or cloud accounts, and use invented files in samples and screenshots.

## Other people's servers (Windows)

`cargo test --test transfers -- --ignored external` repeats the transfer tests against real server programs on 127.0.0.1. Put
each in its own folder under `tools/`, which Git ignores:

| Program | Version tested | From |
|---|---|---|
| Win32-OpenSSH | 10.4.0.0p1-Preview | github.com/PowerShell/Win32-OpenSSH |
| rclone | 1.76.1 | downloads.rclone.org |
| SeaweedFS | 4.59 | github.com/seaweedfs/seaweedfs |

## Installers

`pnpm tauri build` writes to `src-tauri/target/release/bundle`: NSIS on Windows, AppImage, deb and rpm on
Linux. Updates inside the app are off. The button in Settings > About appears only when `plugins.updater` with an address and
a public key is added to `tauri.conf.json`.
