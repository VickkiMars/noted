# Installing Noted on macOS

Works on **macOS 13 Ventura, 14 Sonoma, and 15 Sequoia+** (Apple Silicon and Intel). No Xcode or terminal needed.

## Install (`.dmg`)

1. Open the **[Latest Release](https://github.com/VickkiMars/noted/releases/latest)**.
2. Download the `.dmg` matching your Mac:
   - **Apple Silicon (M1 / M2 / M3 / M4):** `noted_0.1.0_aarch64.dmg`
   - **Intel Mac:** `noted_0.1.0_x64.dmg`
   *(Not sure? Click the Apple menu  → **About This Mac**.)*
3. Double-click the downloaded `.dmg` file.
4. Drag **noted** into the **Applications** folder, then open it from Applications or Spotlight.

## First-Run Notes
- **Gatekeeper prompt (unsigned build):** On first launch, if macOS says *"noted cannot be verified"*, right-click **noted** in **Applications** → choose **Open** → click **Open** (or allow it once under **System Settings → Privacy & Security → Open Anyway**).
- **Microphone permission:** Click **Allow** when macOS asks for microphone access. You can change this anytime in **System Settings → Privacy & Security → Microphone**.
- **Where your notes live:** `~/Library/Application Support/app.noted.desktop/`.
