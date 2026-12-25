# Installing Noted on Linux

Works on **Ubuntu, Debian, Fedora, Arch, Mint, Pop!_OS**, and most modern 64-bit Linux distributions. No compilers or Rust needed.

## Option 1: AppImage (Any Linux Distro — Recommended)

1. Open the **[Latest Release](https://github.com/VickkiMars/noted/releases/latest)**.
2. Download **`noted_0.1.0_amd64.AppImage`**.
3. Make it runnable:
   - **GUI:** Right-click the file → **Properties** → **Permissions** → check **Allow executing file as program** → double-click to open.
   - **Terminal:**
     ```bash
     chmod +x noted_*_amd64.AppImage
     ./noted_*_amd64.AppImage
     ```

## Option 2: `.deb` Package (Ubuntu / Debian / Mint / Pop!_OS)

1. Download **`noted_0.1.0_amd64.deb`** from the **[Latest Release](https://github.com/VickkiMars/noted/releases/latest)**.
2. Double-click to install with your Software Center, or run:
   ```bash
   sudo apt install ./noted_*_amd64.deb
   ```
3. Launch **noted** from your application menu.

## Linux Notes
- **AppImage won't launch on Ubuntu 22.04+?** Install FUSE once: `sudo apt install libfuse2t64` (Ubuntu 24.04) or `sudo apt install libfuse2` (Ubuntu 22.04).
- **Blank window on Wayland (NVIDIA)?** Launch with `WEBKIT_DISABLE_DMABUF_RENDERER=1 ./noted_*_amd64.AppImage`.
- **Where your notes live:** `~/.local/share/app.noted.desktop/`.
