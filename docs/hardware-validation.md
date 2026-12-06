# Hardware validation

- 5 November 2026. A 1,392-byte LED firmware was flashed to an STM32F407VG board over ST-LINK/V2.1. All 16 KiB in the affected sector matched read-back, and the green LED blinked twice after reset.
- 9 November 2026. The original first sector was restored. Independent CLI verification compared the entire 1 MiB of internal flash to the original backup and found a byte-for-byte match. The original firmware was started again. Option bytes were unchanged.

The hardware record covers the ST-Link path. The USB DFU path was exercised with simulated transport and memory. Flash updates are non-atomic if interrupted.
