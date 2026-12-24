<div align="center">

# Lumen

**Fast, open-source desktop backup client for Google Photos.**

<p align="center">
  <a href="https://github.com/Reiux/Lumen/releases/latest"><img src="https://img.shields.io/badge/version-2.2.1-blue.svg" height="20" alt="Version" /></a>
  <a href="https://github.com/Reiux/Lumen/releases"><img src="https://img.shields.io/github/downloads/Reiux/Lumen/total.svg" height="20" alt="Downloads" /></a>
  <a href="#benchmarks"><img src="https://img.shields.io/badge/backend-Rust%20%2B%20Tauri%202-orange.svg" height="20" alt="Backend" /></a>
  <a href="#download"><img src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-informational.svg" height="20" alt="Platforms" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/Reiux/Lumen.svg" height="20" alt="License" /></a>
</p>

[Features](#features) · [Screenshots](#screenshots) · [Benchmarks](#benchmarks) · [Download](#download) · [Sign In](#sign-in) · [CLI](#cli-usage) · [Build](#building-from-source) · [Contributors](#contributors)

<br />

<img src="readme_assets/screenshot_upload.png" alt="Lumen Upload View" width="880" />

</div>

---

> [!NOTE]
> **Disclaimer:** Lumen is an independent open-source project and is not affiliated with, endorsed by, or supported by Google LLC. Google Photos is a trademark of Google LLC.
>
> - **Android app:** [Lumen for Android](https://github.com/Reiux/lumen-android)
> - **Archived Go version:** [legacy-go branch](https://github.com/Reiux/Lumen/tree/legacy-go)
> - **Website & gallery:** [reiux.github.io/lumen-site](https://reiux.github.io/lumen-site/)

Lumen 2.0 is a desktop client for Google Photos rewritten in **Rust** with **Tauri 2** and **Vue 3**. It replaces the earlier Go implementation with a smaller core engine (`lumen-core`), cutting binary sizes roughly in half, lowering idle memory usage, and bringing Material 3 theming to Linux, Windows, and macOS.

### How it works

Lumen uploads photos and videos straight from your computer to Google Photos using mobile upload endpoints and device profile headers. Media can be backed up in full original quality without counting against your Google storage quota, or you can switch to Storage Saver or standard quota mode in settings. Everything runs locally on your machine with no relay servers, extra accounts, ads, or telemetry.

---

## Features

| Feature | Details |
| :--- | :--- |
| **Original quality uploads** | Back up photos and videos at full resolution without eating into your Google storage, or switch to Storage Saver / standard quota mode anytime. |
| **Rust 2.0 core** | Stripped GUI binary is under 16 MB (48% smaller than Go) and the standalone CLI is 5.3 MB (81% smaller), with up to 41% lower engine RAM usage. |
| **Linux dynamic theming** | Native Material 3 color extraction via Matugen, synced live from your wallpaper, Quickshell, or system theme. |
| **Material 3 interface** | Light and dark modes, responsive navigation rail, and live per-thread upload cards. |
| **Automatic sign-in** | Opens your Chromium browser (Chrome, Brave, Edge, Chromium, or Flatpak builds), captures the sign-in cookie, and closes the temporary browser automatically. Manual token entry is also supported. |
| **Albums** | Upload into an existing album by key or link, assign a nickname, or auto-create albums from folder names. |
| **Folder watcher** | Monitors folders in the background and uploads new media automatically, with recursive subfolder support and path priority matching. |
| **Duplicate skipping** | Caches SHA-1 hashes of uploaded files locally in SQLite so previously backed-up media is skipped immediately. |
| **Apple Live Photos** | Pairs `.heic` / `.jpg` photos with matching `.mov` clips using embedded Apple MakerNote metadata or filename heuristics. |
| **Bandwidth limiter** | Cap upload speed anywhere from 0.5 MB/s to 50 MB/s, or leave it unlimited. |
| **Multiple accounts** | Add, switch, and isolate credentials across multiple Google accounts. |
| **Drag & drop + tray** | Drop files or folders directly into the window, and keep Lumen running quietly in the system tray with desktop notifications. |
| **Standalone CLI** | Headless `lumen-cli` binary for servers, scripts, and cron jobs. |

---

## Screenshots

| Upload & Progress | Live Activity & Logs |
| :---: | :---: |
| <img src="readme_assets/screenshot_upload.png" width="100%" alt="Upload View" /> | <img src="readme_assets/screenshot_activity.png" width="100%" alt="Activity View" /> |

| Watched Folders | Multi-Account Switching |
| :---: | :---: |
| <img src="readme_assets/screenshot_folders.png" width="100%" alt="Watched Folders" /> | <img src="readme_assets/screenshot_accounts.png" width="100%" alt="Accounts Manager" /> |

| Material 3 Expressive Settings | About & Updates |
| :---: | :---: |
| <img src="readme_assets/screenshot_settings.png" width="100%" alt="Settings View" /> | <img src="readme_assets/screenshot_about.png" width="100%" alt="About View" /> |

---

## Benchmarks

Measured on the same Linux x86_64 machine against identical photo batches and settings:

| Metric | Legacy Go (v1.1.0) | Rust (v2.0.0) | Difference |
| :--- | :--- | :--- | :--- |
| **GUI Binary (stripped)** | 30.7 MB | **15.9 MB** | **48.4% smaller** |
| **CLI Binary (stripped)** | 29.2 MB | **5.3 MB** | **81.8% smaller** |
| **Linux Package** | 17.3 MB | **10.0 MB** | **42.2% smaller** |
| **Idle Memory (Process Tree)** | 644.9 MB RSS | **503.9 MB RSS** | **21.9% less RAM** |
| **Main Engine Memory** | 285.0 MB RSS | **168.5 MB RSS** | **40.9% less RAM** |
| **CLI Execution (`creds list`)** | 5.5 ms ± 1.1 ms | **2.9 ms ± 0.4 ms** | **1.9x faster** |
| **CLI Peak Memory** | 20.1 MiB | **5.5 MiB** | **3.6x less RAM** |

---

## Security & Privacy

- **No passwords stored:** Lumen never asks for or stores your Google password; it only uses OAuth tokens.
- **OS keyring storage:** Credentials are stored in Windows Credential Manager, macOS Keychain, or Linux Secret Service (D-Bus), with `0600` encrypted local storage as a fallback.
- **Direct transfers:** All uploads and API calls go directly between your machine and Google Photos, with no proxy or relay servers.
- **Bounded streaming & HTTPS checks:** Streaming uploads use bounded buffers, update checks enforce HTTPS and origin validation, and Windows installers use protected temp handling.
- **Zero telemetry:** No analytics, usage stats, or crash reporters. Update checks only contact `github.com` when enabled in **Settings > About**.

---

## Requirements

- Windows 10/11, macOS 11+, or modern Linux (`x86_64` / `arm64`)
- A Google account
- A Chromium-based browser (Chrome, Brave, Edge, Chromium, or Flatpak builds) for automatic sign-in, or any browser for manual token entry
- An active internet connection

---

## Download

Grab the latest release for your platform from the [Releases](https://github.com/Reiux/Lumen/releases/latest) page:

| System | Format |
| :--- | :--- |
| **Windows** | Setup `.exe` / Standalone |
| **macOS** | `.dmg` (Universal Intel & Apple Silicon) |
| **Linux** | `.deb` / `.AppImage` / tarball |
| **Headless / Server** | `lumen-cli` standalone binary |

Need a build between releases? Download CI artifacts from the latest passing [GitHub Actions run](https://github.com/Reiux/Lumen/actions/workflows/ci.yml) *(requires a GitHub login)*.

> [!TIP]
> **First launch on Windows & macOS:** Because Lumen is unsigned, your OS may show a standard warning:
> - **Windows (SmartScreen):** Click **More info** -> **Run anyway**.
> - **macOS (Gatekeeper):** Right-click `Lumen.app` -> **Open** -> **Open**, or run:
>   ```shell
>   xattr -d com.apple.quarantine /Applications/Lumen.app
>   ```

---

## Sign In

### Option 1: Automatic sign-in (recommended)

1. Open Lumen and click **Connect Account**.
2. Lumen launches a temporary Chromium browser profile (Chrome, Brave, Chromium, or Edge, including Flatpak). Sign in and accept the prompt.
3. Lumen captures the OAuth credentials, closes the browser, and cleans up the temporary profile.

*Firefox, Zen, and Safari are not supported for automatic interception; use Option 2 instead.*

### Option 2: Manual token

1. Open Lumen, click **Connect Account**, and choose manual entry.
2. Sign in on the Google Embedded Setup page in any browser and click **I agree**.
3. Open DevTools (`F12`) -> **Application** (or **Storage**) -> **Cookies** -> `https://accounts.google.com`.
4. Copy the `oauth_token` cookie value and paste it into Lumen.

From the CLI:

```shell
lumen-cli creds add "<oauth_token value>"
```

### Option 3: ReVanced (No root required)

<details>
  <summary><strong>View instructions</strong></summary>

1. Install Google Photos ReVanced on your Android device or emulator:
   - Install [GmsCore](https://github.com/ReVanced/GmsCore/releases).
   - Install a patched Google Photos APK (via [Morphe-AutoBuilds](https://github.com/RookieEnough/Morphe-AutoBuilds/releases) or patch it yourself with ReVanced Manager).
2. Enable USB debugging and connect your device to your PC over ADB.
3. Run in a terminal:

   **Linux / macOS:**
   ```shell
   adb logcat | grep "auth%2Fphotos.native"
   ```

   **Windows (Command Prompt):**
   ```cmd
   adb logcat | FINDSTR "auth%2Fphotos.native"
   ```

4. If an account is already logged in, remove it from GmsCore first.
5. Open Google Photos ReVanced and sign in.
6. Copy the string starting from `androidId=` through the end of the matching log line.
7. Paste it into Lumen or run `lumen-cli creds add "androidId=..."`.

</details>

### Option 4: Official APK (Root required)

<details>
  <summary><strong>View instructions</strong></summary>

1. Connect a rooted Android device or emulator with ADB root enabled.
2. Install [HTTP Toolkit](https://httptoolkit.com) and select **Android Device via ADB**.
3. Filter traffic with:
   ```text
   contains(https://www.googleapis.com/auth/photos.native)
   ```
4. Open the official Google Photos app and sign in.
5. Copy the matching request body and paste it into Lumen.
6. If prompted for a token binding key, keep ADB root connected and click **Read from ADB** so Lumen can read `lstBindingKeyAlias` from Android AccountManager.

</details>

---

## CLI Usage

`lumen-cli` runs headless with no GUI dependencies:

```shell
# Upload photos recursively using 5 threads
lumen-cli upload /path/to/photos --recursive --threads 5

# Upload to an album (by name, creating it if needed; key or link also works)
lumen-cli upload /path/to/trip --album "Tokyo 2026"

# Pair Apple Live Photos automatically
lumen-cli upload /path/to/camera --pair-live-photos

# Use Storage Saver quality instead of original quality
lumen-cli upload /path/to/photos --saver

# Add credentials (verifies token against Google /auth before saving)
lumen-cli creds add "<oauth_token cookie value>"
lumen-cli creds add "androidId=..."

# List and switch active account
lumen-cli creds list
lumen-cli creds set user@gmail.com
```

Run `lumen-cli --help` or `lumen-cli upload --help` for all options.

---

## Building from Source

See **[BUILDING.md](BUILDING.md)** for full platform instructions (Windows installers, ARM64 cross-compilation, macOS universal bundles, and Linux packages).

```shell
git clone https://github.com/Reiux/Lumen.git
cd Lumen

# 1. Build frontend assets
cd frontend && npm install && npm run build && cd ..

# 2. Build Tauri 2 desktop app (target/release/lumen)
cargo build -p lumen-tauri --release

# 3. Build standalone CLI (target/release/lumen-cli)
cargo build -p lumen-cli --release
```

---

## Account Safety & Risks

Lumen is unofficial and talks to mobile endpoints that are not part of a public Google API:

- **Terms of Service:** Unofficial clients may violate Google's Terms of Service. Google can sign you out, rate-limit, or restrict your account at any time.
- **Linked Google services:** Account restrictions can affect Gmail, Drive, and other services on the same email.
- **Use a secondary account:** Avoid using your primary personal, school, work, or banking Google account.
- **Keep local copies:** Never rely on Google Photos as your only backup until you have verified your uploads.
- **Avoid repeated sign-ins:** If Google logs you out or asks for verification, do not spam sign-in retries. Lumen pauses automatically on auth errors.

---

## Configuration

Settings and saved accounts are stored in:

- **Linux:** `~/.config/lumen/lumen.config`
- **macOS:** `~/Library/Application Support/lumen/lumen.config`
- **Windows:** `%APPDATA%\lumen\lumen.config`

For portable mode, place an empty `lumen.config` file next to the executable.

---

## Contributors

<a href="https://github.com/Reiux/Lumen/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=Reiux/Lumen" alt="Contributors" />
</a>

---

## Credits & License

- Original project and upload logic: [gotohp](https://github.com/xob0t/gotohp) by [xob0t](https://github.com/xob0t).
- Rust architecture, Tauri 2 implementation, and UI redesign: [Reiux](https://github.com/Reiux).
- Licensed under the [MIT License](LICENSE).
