#!/usr/bin/env bash
# CtrlBench dependency installer.
#
# Installs the system libraries needed to build and/or run the app.
# The Debian package list was verified inside Docker (bookworm); the
# dnf/zypper/pacman branches are best-effort translations.
#
# Usage:
#   install-deps.sh                  # build + runtime deps (default)
#   install-deps.sh --build          # build deps only
#   install-deps.sh --runtime        # runtime libs only (prebuilt binary)
#   install-deps.sh --with-rust      # also install Rust via rustup
#
# Must be run as root (or with sudo).
set -euo pipefail

MODE="all"
WITH_RUST=0
for arg in "$@"; do
    case "$arg" in
        --build)     MODE="build" ;;
        --runtime)   MODE="runtime" ;;
        --with-rust) WITH_RUST=1 ;;
        -h|--help)
            sed -n '2,14p' "$0"; exit 0 ;;
        *) echo "unknown argument: $arg" >&2; exit 2 ;;
    esac
done

# ---------------------------------------------------------------------------
# Package lists
#
# Debian notes (verified in docker build):
#   - hidapi vendors a C file and compiles it  -> needs gcc + libudev-dev
#   - khronos-egl probes egl.pc                -> libegl-dev
#   - smithay-client-toolkit probes xkbcommon  -> libxkbcommon-dev
#   - wayland-sys probes wayland-*.pc          -> libwayland-dev
#   - yeslogic-fontconfig-sys probes fontconfig-> libfontconfig-dev
#   - libGL is linked at build time            -> libgl1-mesa-dev
#
# Runtime notes:
#   - libxkbcommon-x11-0 is dlopen'd by winit's X11 backend; without it the
#     app panics at startup ("libxkbcommon-x11.so.0 not found").
#   - x11rb speaks X11 over the socket itself, but Xcursor/Xrandr/
#     Xinerama/XInput are dlopen'd, so keep the X runtime libs installed.
#   - libegl-mesa0 / libglx-mesa0 provide software rendering (llvmpipe)
#     for headless or GPU-less machines.
# ---------------------------------------------------------------------------

DEBIAN_BUILD_PKGS="
build-essential
pkg-config
libudev-dev
libegl-dev
libgl1-mesa-dev
libxkbcommon-dev
libwayland-dev
libfontconfig-dev
"

DEBIAN_RUNTIME_PKGS="
libgl1
libegl1
libglx-mesa0
libegl-mesa0
libxkbcommon0
libxkbcommon-x11-0
libwayland-client0
libwayland-cursor0
libwayland-egl1
libfontconfig1
libudev1
libx11-6
libxcb1
libxi6
libxtst6
libxcursor1
libxrandr2
libxinerama1
libxext6
libxrender1
"

DNF_BUILD_PKGS="
gcc pkgconf-pkg-config systemd-devel mesa-libEGL-devel mesa-libGL-devel
libxkbcommon-devel wayland-devel fontconfig-devel
libX11-devel libxcb-devel libXi-devel libXrandr-devel libXinerama-devel
libXcursor-devel libXtst-devel libXext-devel libXrender-devel
"

DNF_RUNTIME_PKGS="
mesa-libGL libglvnd-egl mesa-dri-drivers
libxkbcommon wayland fontconfig libudev
libX11 libxcb libXi libXtst libXcursor libXrandr libXinerama libXext libXrender
"

ZYPPER_BUILD_PKGS="
gcc pkg-config libudev-devel libEGL-devel libGL-devel libxkbcommon-devel
wayland-devel fontconfig-devel
libX11-devel libXi-devel libXtst-devel libXrandr-devel libXinerama-devel
libXcursor-devel libXext-devel libXrender-devel
"

ZYPPER_RUNTIME_PKGS="
libudev1 libxkbcommon1 wayland-client libfontconfig1 libGL1 libEGL1
libX11-6 libxcb1 libXi6 libXtst6 libXcursor1 libXrandr2 libXinerama1 libXext6 libXrender1
"

PACMAN_BUILD_PKGS="
base-devel pkgconf systemd mesa libxkbcommon wayland fontconfig
libx11 libxcb libxi libxtst libxrandr libxinerama libxcursor libxext libxrender
"

PACMAN_RUNTIME_PKGS="
mesa libxkbcommon wayland fontconfig systemd-libs
libx11 libxcb libxi libxtst libxrandr libxinerama libxcursor libxext libxrender
"

if [ "$(id -u)" -ne 0 ]; then
    echo "warning: not running as root; package installation will likely fail" >&2
    echo "         re-run with sudo if it does." >&2
fi

if command -v apt-get >/dev/null 2>&1; then
    PM=apt
    BUILD="$DEBIAN_BUILD_PKGS"; RUNTIME="$DEBIAN_RUNTIME_PKGS"
elif command -v dnf >/dev/null 2>&1; then
    PM=dnf
    BUILD="$DNF_BUILD_PKGS"; RUNTIME="$DNF_RUNTIME_PKGS"
elif command -v zypper >/dev/null 2>&1; then
    PM=zypper
    BUILD="$ZYPPER_BUILD_PKGS"; RUNTIME="$ZYPPER_RUNTIME_PKGS"
elif command -v pacman >/dev/null 2>&1; then
    PM=pacman
    BUILD="$PACMAN_BUILD_PKGS"; RUNTIME="$PACMAN_RUNTIME_PKGS"
else
    echo "unsupported distro: no apt-get/dnf/zypper/pacman found" >&2
    exit 1
fi

case "$MODE" in
    build)   PKGS="$BUILD" ;;
    runtime) PKGS="$RUNTIME" ;;
    all)     PKGS="$BUILD $RUNTIME" ;;
esac

echo "package manager: $PM"
echo "installing: $PKGS"

case "$PM" in
    apt)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update
        # shellcheck disable=SC2086
        apt-get install -y --no-install-recommends $PKGS
        apt-get clean
        rm -rf /var/lib/apt/lists/*
        ;;
    dnf)
        # shellcheck disable=SC2086
        dnf install -y $PKGS
        ;;
    zypper)
        # shellcheck disable=SC2086
        zypper --non-interactive install -y $PKGS
        ;;
    pacman)
        # shellcheck disable=SC2086
        pacman -Sy --needed --noconfirm $PKGS
        ;;
esac

if [ "$WITH_RUST" = "1" ]; then
    if command -v rustc >/dev/null 2>&1 && command -v cargo >/dev/null 2>&1; then
        echo "rust toolchain already installed: $(rustc --version)"
    else
        echo "installing Rust toolchain via rustup..."
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
            | sh -s -- -y --default-toolchain stable --profile minimal
        # shellcheck disable=SC1091
        . "${CARGO_HOME:-$HOME/.cargo}/env"
        rustc --version
    fi
fi

echo "done."
