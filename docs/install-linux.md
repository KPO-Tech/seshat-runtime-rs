# Installing Seshat Studio on Linux

The packages are built by `make studio-bundle` (14.23d). They are not published anywhere yet; this page is what a tester
needs.

## Packages

| Package | How |
|---|---|
| `.deb` (Debian, Ubuntu) | `sudo apt install ./Seshat\ Studio_0.1.0_amd64.deb` (apt fetches the dependencies) |
| `.rpm` (Fedora, openSUSE) | `sudo dnf install ./Seshat\ Studio-0.1.0-1.x86_64.rpm` |
| AppImage (any distribution) | `chmod +x Seshat\ Studio_0.1.0_amd64.AppImage`, then run it; it needs FUSE 2 (`libfuse2`), or run it with `APPIMAGE_EXTRACT_AND_RUN=1` |

The window is WebKitGTK: a machine needs `libwebkit2gtk-4.1` and GTK 3 (the `.deb` and `.rpm` ask for them). The program
and its sandbox (`seshat-sandboxd`) are installed side by side, in `/usr/bin` for the packages, in the AppImage's own
`usr/bin`; Studio looks for the sandbox next to itself.

**The oldest system a package runs on is the one that built it** (the glibc it asks for is that machine's). The CI
builds on Ubuntu 22.04 for that reason; a package built by hand on Ubuntu 24.04 needs glibc 2.39 and does not start on
22.04.

## What it uses on the machine

- **The sandbox** needs Linux 5.13 or later with Landlock on (Ubuntu 22.04 and later, Fedora 35 and later). Without it
  Studio runs the agent's commands on the machine, says so in its log, and Settings shows why. Check with
  `seshat-sandboxd probe`.
- **The keys** go to the desktop's keyring (GNOME Keyring, KWallet) over the Secret Service. Without one reachable (a
  minimal window manager, an SSH session) they stay in `secrets.json`, readable only by you; install `gnome-keyring` to
  change that. The first start may ask to unlock the keyring (or to create one): Studio waits up to ten seconds for the
  keyring before it opens, and when the keyring has not answered by then the keys stay in `secrets.json` for that run, with
  a line on stderr. A keyring that never answers used to keep the window from opening at all (found on 2026-11-26).
- **Notifications** use the desktop's notification service (any freedesktop one). None, no notification.
- **A browser** for the agent's web pages: Chromium, Chrome, Edge, Brave or Firefox on the `PATH` or in `/snap/bin`;
  `SESHAT_BROWSER` names another one. Flatpak browsers are not found (their sandbox hides the profile): name one with
  `SESHAT_BROWSER`.
- **The `PATH`** of your login shell is added to Studio's own when it starts from the launcher, so `git`, `code` or a
  language server in `~/.local/bin` or `~/.cargo/bin` are found. A very slow shell profile can delay the start by up to
  five seconds.
- **A graphics card** for local models: NVIDIA through `nvidia-smi`; AMD and Intel are read from the kernel, and get the
  Vulkan build of llama.cpp.
- **`git`** for the projects' git features (the `.deb` recommends it).

## If the window does not draw

On some graphics drivers (NVIDIA, a virtual machine) WebKitGTK shows a blank window. Start Studio with
`WEBKIT_DISABLE_DMABUF_RENDERER=1` (or `WEBKIT_DISABLE_COMPOSITING_MODE=1`); it is a workaround, not the default.

## Known limits

- The commands the agent runs cannot write the toolchains' caches in your home folder (`~/.cargo`, `~/.npm`): a file
  planted there would run later outside the sandbox. Builds use the project's folder.
- Tried: a package built on Ubuntu 22.04 installs and starts on a clean 22.04, and the packages start on Ubuntu 24.04 (both
  under WSL2, with WSLg). Not tried: Fedora, the `.rpm` on any system, Wayland versus X11, a native 22.04 kernel (5.15,
  Landlock ABI 1: the sandbox should work but its checks ran on WSL's 6.6).
