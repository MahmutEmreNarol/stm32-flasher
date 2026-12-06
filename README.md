# STM32 Flasher

A Linux desktop and command-line firmware programmer for the STM32F407VG. The GTK4 application and CLI share a Rust core with ST-Link/SWD and native USB DFU backends. The tool accepts raw `.bin` firmware for the 1 MiB internal flash layout.


## Programming workflow

1. Select the target and firmware and review the affected sectors.
2. Read and write affected sectors to a backup before erasing flash.
3. Preserve the bytes outside the firmware range, then write and read back each affected sector.

The ST-Link path checks the chip family and flash capacity. Check the exact chip marking when selecting hardware. The CLI includes `list`, `inspect`, `plan`, `flash`, and `verify`. `plan` and `flash --dry-run` work without USB. Flash updates can be interrupted and may require restoring a backup. See the [hardware validation record](docs/hardware-validation.md) for the physical write, read-back, and restore checks.

## Build and test

Linux with Rust 1.92+, a C compiler, `pkg-config`, GTK4 development headers (4.10+), and libudev development headers is required.

```sh
cargo build --locked --release
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

Run the desktop application from the project directory. For the optional desktop launcher and menu entry, copy the two built executables first.

```sh
install -Dm755 target/release/stm32-flasher bin/stm32-flasher
install -Dm755 target/release/stm32-flasher-desktop bin/stm32-flasher-desktop
./"STM32 Flasher"
```

The supplied `udev/70-stm32-flasher.rules` grants local USB access for the supported STM32 DFU and ST-LINK/V2.1 identifiers. The application can request its installation through Polkit. For offline builds, see [Third-party dependencies](THIRD-PARTY-NOTICES.md).

## Contributions

The project used Codex and Gemini for code generation, integration, and review. Hardware testing and development history are recorded in the [test report](docs/TEST-RAPORU.md). Source code is available under the [MIT license](LICENSE).
