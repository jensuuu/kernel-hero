# Kernel Hero

# About

Kernel Hero is an free linux system tool that allows linux users to manipulate between any kernels that linux systems can use by default. Easy to manage and control.


# Warnings

I recommend to restart system for any changes you made with this tool.

# Info


App: `sh install.sh`, then open "Kernel Hero".
Terminal: `sh build.sh`, then `./target/release/kernel-hero`.

Needs a recent Rust (rustup.rs), gcc, curl and pkexec. Logs: `~/.kernel-hero.log`.


# Packages

Run `sh package.sh` (needs podman or docker). The packages appear in `dist/`.

| System | Install |
|---|---|
| Debian, Ubuntu, Mint | `sudo apt install ./dist/*.deb` |
| Fedora | `sudo dnf install ./dist/*.rpm` |
| openSUSE | `sudo zypper install ./dist/*.rpm` |
| Arch, Manjaro | `sudo pacman -U ./dist/*.pkg.tar.zst` |
| Any distro | `chmod +x dist/*.AppImage && ./dist/*.AppImage` |
