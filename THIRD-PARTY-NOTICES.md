# Third-party dependencies

Application code is MIT licensed. Cargo resolves the exact dependency versions recorded in `Cargo.lock`. Each dependency keeps its own license, including libusb (LGPL-2.1-or-later) compiled by `libusb1-sys`. GTK4 links to system libraries. The ST-Link implementation uses `probe-rs`; DFU uses `rusb` and libusb. For an offline source copy and dependency license notices, run `cargo vendor` and use the source replacement configuration it prints.
