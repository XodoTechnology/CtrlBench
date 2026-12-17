# Installing CtrlBench

CtrlBench is a Rust desktop app (eframe/egui). It needs a C toolchain, a few
X11/Wayland/GL development libraries to compile, and the matching runtime
libraries to run. An install script covers all of this on the major distros.

## Quick start (Debian / Ubuntu)

```bash
git clone <repo> ctrlbench && cd ctrlbench
sudo ./scripts/install-deps.sh --with-rust   # OS deps + Rust toolchain
cargo build --release
./target/release/ctrlbench
```

The script is idempotent; re-running it is safe.

## What the script installs

`scripts/install-deps.sh` detects your package manager and installs:

| Mode | Flag | Packages |
|------|------|----------|
| build + runtime (default) | | C toolchain, pkg-config, udev/EGL/GL/XKB/Wayland/fontconfig dev libs |
| build only | `--build` | the `-dev` packages needed to compile |
| runtime only | `--runtime` | shared libs needed to run a prebuilt binary |
| plus Rust | `--with-rust` | rustup stable toolchain (minimal profile) |

Supported package managers: `apt` (Debian/Ubuntu, **verified in Docker**),
`dnf` (Fedora/RHEL), `zypper` (openSUSE), `pacman` (Arch). The non-Debian
lists are best-effort; if a package name is wrong on your distro, install the
equivalent `-devel`/`-dev` packages manually (see below).

## Manual install (any distro)

If you would rather not run the script, you need:

**Build time** (compiling from source):

- a C compiler (`gcc`/`cc`) and `make` -- hidapi compiles a bundled C file
- `pkg-config`
- `libudev` dev package (hidapi links it)
- EGL, OpenGL, xkbcommon, Wayland, fontconfig dev packages -- probed by
  winit/glutin/egui build scripts

**Runtime** (running the app):

- `libudev`, `libGL`/`libEGL` + a GL driver (mesa recommended),
  `libxkbcommon` **and `libxkbcommon-x11`** (the X11 variant is dlopen'd and
  its absence panics at startup), `wayland-client`, `fontconfig`,
  and the usual X11 libs (`libX11`, `libXi`, `libXtst`, `libXcursor`,
  `libXrandr`, `libXinerama`, `libXext`, `libXrender`)

### Debian / Ubuntu package names

```bash
sudo apt install build-essential pkg-config \
    libudev-dev libegl-dev libgl1-mesa-dev libxkbcommon-dev \
    libwayland-dev libfontconfig-dev \
    libgl1 libegl1 libglx-mesa0 libegl-mesa0 \
    libxkbcommon0 libxkbcommon-x11-0 \
    libwayland-client0 libwayland-cursor0 libwayland-egl1 libfontconfig1 \
    libudev1 libx11-6 libxcb1 libxi6 libxtst6 libxcursor1 \
    libxrandr2 libxinerama1 libxext6 libxrender1
```

### Fedora / RHEL

```bash
sudo dnf install gcc pkgconf-pkg-config systemd-devel \
    mesa-libEGL-devel mesa-libGL-devel libxkbcommon-devel \
    wayland-devel fontconfig-devel \
    mesa-libGL libglvnd-egl mesa-dri-drivers libxkbcommon wayland \
    fontconfig libudev libX11 libxcb libXi libXtst libXcursor \
    libXrandr libXinerama libXext libXrender
```

### Arch

```bash
sudo pacman -S base-devel pkgconf systemd mesa libxkbcommon wayland \
    fontconfig libx11 libxcb libxi libxtst libxrandr libxinerama \
    libxcursor libxext libxrender
```

## Rust toolchain

Any recent stable Rust works (edition 2024 requires >= 1.85). Recommended:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
```

Or your distro's `rustc`/`cargo` packages if they are new enough.

## Build

```bash
cargo build --release      # or: cargo build  (debug, faster to compile)
cargo test                 # unit tests for the HID parsers and analyzers
```

## Run

```bash
./target/release/ctrlbench          # GUI
./target/release/ctrlbench --selftest   # headless detection check, ~8 s
```

## Docker

A `Dockerfile` is included. It uses `scripts/install-deps.sh` for system deps,
so it tests the same package list end users get.

```bash
# lean runtime image; `docker run` executes --selftest
docker build -t ctrlbench .
docker run --rm ctrlbench

# image that proves the GUI starts under Xvfb (build-time smoke test)
docker build --target gui-test -t ctrlbench-gui .
```

The `runtime` image has no Rust toolchain; `--target builder` keeps the
compile stage if you want a reusable build environment.

## Permissions (real hardware)

- **Input devices**: gilrs reads `/dev/input/event*`. On most desktop
  distros the `input` group has access; add your user if pads are not
  detected: `sudo usermod -aG input $USER` (re-login after).
- **HID feature reports**: battery/firmware queries open `/dev/hidraw*`.
  Debian/Ubuntu ship udev rules granting access to known controllers;
  otherwise add your user to the `plugdev` group or adjust the hidraw node
  permissions. Without access the app still works -- only the HID info
  fields (firmware, MAC, HID battery) are missing.
- **Bluetooth**: pair the pad in your OS Bluetooth settings first; HID
  access works the same as USB.

## Troubleshooting

- **`libxkbcommon-x11.so.0: cannot open shared object file`** -- install
  `libxkbcommon-x11-0` (the X11 companion lib, easy to miss).
- **Build fails in a `build.rs` with "Unable to find <lib>"** -- a
  pkg-config probe failed; install the matching `-dev` package (see lists
  above).
- **Pad not detected** -- check `ls /dev/input/by-id/` and group
  membership; some USB Bluetooth dongles need a power-cycle after pairing.
- **HID fields show an error** -- hidraw permissions (above), or the pad
  firmware refuses feature reports; the app degrades gracefully.

## Verifying a build

```bash
cargo test          # 23 unit tests: report parsers + analyzers
./target/release/ctrlbench --selftest
```

For a full GUI check without hardware, create a virtual pad with
`/dev/uinput` (python-evdev works well) and run the app normally.
