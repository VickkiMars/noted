# noted

Local-first, wake-word audio note-taking app for **Windows, macOS, and Linux**.

Everything stays on your computer — no cloud accounts, no subscriptions, no audio leaving your device.

---

## Download & Install

Grab the installer for your PC from **[Releases](https://github.com/VickkiMars/noted/releases/latest)** — no developer tools or terminal setup needed:

| Operating System | File to Download | How to Install | Full Guide |
| :--- | :--- | :--- | :--- |
| **Windows 10 / 11** | `noted_*_x64_en-US.msi` | Double-click the `.msi` file → **Next** → **Install** → open **noted** from Start Menu. | [Windows Guide](docs/install/WINDOWS.md) |
| **macOS (M1–M4)** | `noted_*_aarch64.dmg` | Double-click the `.dmg` → drag **noted** into **Applications**. | [macOS Guide](docs/install/MACOS.md) |
| **macOS (Intel)** | `noted_*_x64.dmg` | Double-click the `.dmg` → drag **noted** into **Applications**. | [macOS Guide](docs/install/MACOS.md) |
| **Linux (Any Distro)** | `noted_*_amd64.AppImage` | Right-click → **Properties** → enable **Run as program** → double-click to launch. | [Linux Guide](docs/install/LINUX.md) |
| **Ubuntu / Debian** | `noted_*_amd64.deb` | Double-click the `.deb` file to install via Software Center. | [Linux Guide](docs/install/LINUX.md) |

### First Launch: On-Device Speech Models

The installer is lightweight (~15 MB). On first open, click the **Models & Settings** button (top-right) to see exact sizes and download the offline speech models once:

| Model | What it does | Approx. Size |
| :--- | :--- | ---: |
| **Silero VAD** | Detects when you start and finish speaking | ~2.3 MB |
| **Whisper tiny.en** | Transcribes your voice notes offline | ~113 MB |

Raw audio recordings are kept by default so you can replay or re-transcribe later. You can toggle **Keep raw audio** off anytime in Settings to delete audio automatically after transcription.

---

## How It Works

```text
mic (16 kHz, mono, PCM16)
  → 1 s ring buffer (first words never clipped)
  → Silero VAD (start > 0.5 · pauses under 1.75 s stay unbroken · 180 s force-split)
  → WAV recorder (raw audio saved locally)
  → Background worker (crash-safe SQLite queue → Whisper tiny.en)
  → SQLite + FTS5 (scrollable day timeline + instant search)
```

---

<details>
<summary><strong>For Developers: Building from Source & Cutting Releases</strong></summary>

### Automated Releases (GitHub Actions)
Pushing any version tag automatically builds the `.msi`, `.dmg` (Apple Silicon + Intel), `.AppImage`, and `.deb` installers via [`.github/workflows/release.yml`](.github/workflows/release.yml) and publishes them to GitHub Releases:

```bash
git tag v0.1.0
git push origin v0.1.0
```

### Run Core Tests Locally
```bash
git clone git@github.com:VickkiMars/noted.git
cd noted
cargo test -p noted-core
cargo clippy -p noted-core --all-targets -- -D warnings
```

### Build Locally from Source
Install Rust ([rustup.rs](https://rustup.rs)), OS WebView build tools (see the Developer sections in `docs/install/`), and the Tauri v2 CLI (`cargo binstall tauri-cli` or `cargo install tauri-cli --version "^2"`), then:
```bash
cd src-tauri
cargo tauri dev     # run in dev mode
cargo tauri build   # build native installer for your OS
```

</details>
