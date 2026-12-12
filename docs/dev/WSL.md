# Linux tests in WSL

The desktop gate supports Linux, but the Windows host cannot run the Linux binary directly. WSL is
the cheapest way to run the actual tests, including the software Vulkan device (lavapipe) and the
ALSA/udev/D-Bus backends. Use it before touching anything in `crates/spark-*` that is gated by
`cfg(unix)` or `cfg(target_os = "linux")`.

## Install

In an elevated PowerShell:

```powershell
wsl --install -d Ubuntu
```

Reboot, finish the Ubuntu account setup, then inside WSL:

```sh
sudo apt-get update
sudo apt-get install -y \
  build-essential cmake pkg-config git curl python3 \
  libasound2-dev libudev-dev libxkbcommon-dev libdbus-1-dev \
  mesa-vulkan-drivers vulkan-tools xvfb xauth

curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
. "$HOME/.cargo/env"
rustup show   # reads rust-toolchain.toml from the checkout
```

Keep the checkout on the Linux filesystem, not on `/mnt/c`: cross-filesystem metadata makes a
workspace build several times slower and breaks executable/permission expectations.

```sh
git clone <spark-remote> ~/spark
cd ~/spark
```

## The gate

`JOBS=2` is not cosmetic. On a 16 GiB machine four cargo jobs make rust-lld fail with
`os error 1455` (out of memory).

```sh
python3 tools/verify.py --quick --jobs 2          # format, Clippy, gate regressions, debug tests
xvfb-run -a python3 tools/verify.py --jobs 2      # full desktop gate
```

`xvfb-run` gives the windowed tests an X display when WSLg is absent. Headless tests do not need it.

## Headless rendering on lavapipe

`mesa-vulkan-drivers` ships `lvp_icd*.json`. Point both loader variables at it and check that the
loader sees the device:

```sh
export VK_DRIVER_FILES="$(find /usr/share/vulkan/icd.d -name 'lvp_icd*.json' -print -quit)"
export VK_ICD_FILENAMES="$VK_DRIVER_FILES"
vulkaninfo --summary

cargo build --locked -p spark-cli
target/debug/spark new /tmp/demo --template 3d
target/debug/spark check /tmp/demo --json       # 60 CPU simulation frames; no GPU or renderer
target/debug/spark screenshot /tmp/demo --out /tmp/demo.png   # exercises the renderer
```

Lavapipe is a CPU device: a frame that takes milliseconds on a real GPU can take a second here.
Do not use it for performance numbers, only for correctness.

WSLg (Windows 11) can run the editor and windowed games. It has no real `/dev/dri`; rendering falls
back to the D3D12/Dozen path or software. If the editor cannot create a surface, run the headless
commands above instead, or test the editor on a native Linux desktop.

## Cross-check from Windows without WSL

`cargo-zigbuild` can cross-link the Linux CLI with Zig and an Ubuntu sysroot, and type-check
the two Apple targets (linking them needs the Xcode SDK, which only the macOS CI runner has).

```powershell
rustup target add x86_64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin
cargo install cargo-zigbuild --locked
# Cross-build via cargo-zigbuild (example):
  -Zig C:\zig\zig.exe `
  -PkgConfig C:\pkgconf\bin\pkg-config.exe `
  -Sysroot C:\linux-sysroot
```

The sysroot is a copy of the Ubuntu development packages laid out as a normal prefix:

```
linux-sysroot/
  usr/include/                    # alsa, libudev and dbus headers
  usr/lib/x86_64-linux-gnu/       # libasound.so, libudev.so, libdbus-1.so and their versioned copies
  pc/alsa.pc  pc/libudev.pc  pc/dbus-1.pc
```

Each `.pc` names absolute `prefix`, `libdir` and `includedir` values (Windows paths are fine) and
`-lasound`, `-ludev` or `-ldbus-1` in `Libs`. On an Ubuntu machine the files can be produced by
copying `/usr/include`, `/usr/lib/x86_64-linux-gnu` and rewriting the system `.pc` files.

Zig must link against glibc 2.39, not its default 2.28: Ubuntu 24.04's `libasound` references
`stat64@GLIBC_2.33`, so the target is `x86_64-unknown-linux-gnu.2.39` (the script's `-Glibc`).
