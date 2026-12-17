# CtrlBench

All-in-one desktop test suite for console game controllers, written in Rust.

CtrlBench connects to your controllers through the OS input stack (gilrs) for
real-time stick, trigger, and button analysis, and talks raw HID (hidapi) for
everything the input layer does not expose: battery state, firmware and
hardware versions, MAC address, IMU motion data, touchpad contacts, factory
sensor calibration, report-rate stats, and rumble output.

## Features

- **Live dashboard**: per-pad view of both sticks (with trail and a
  recommended-deadzone ring), analog triggers, all face/shoulder/system
  buttons, battery and connection state, plus a touchpad viewer on pads
  that report contacts.
- **Stick drift test**: records all six analog axes (both sticks plus L2/R2)
  at ~250 Hz while idle, computes per-axis mean, max deviation, and drift
  score, with pass/warn/fail verdicts.
- **Deadzone test**: records sticks at rest and measures the noise floor per
  axis, then recommends a deadzone with a safety margin.
- **Sweep / coverage test**: rotate a stick through full circles and scores
  angular coverage, radius utilization, and smoothness of each stick.
- **Buttons test**: interactive grid that lights up every button as it is
  pressed, with a press counter per button, coverage scoped to the inputs
  the pad actually exposes, and chatter (switch bounce) detection.
- **Motion / IMU test**: live accelerometer and gyroscope graphs plus a
  stillness test that flags noisy sensors, bad gravity scale, and drift.
- **Trigger curve test**: sweep L2/R2 and scores histogram coverage, dead
  spots, direction reversals, and jitter.
- **Rumble test**: fires the vibration motors with adjustable intensity and
  pulse length; pulses auto-stop.
- **Pad comparison**: pick any two persisted results and diff their key
  metrics side by side.
- **Device info**: name, VID/PID, bus type (USB vs Bluetooth), battery
  percentage and charge state, firmware / hardware / update versions, MAC
  address, HID report rate and jitter, touchpad presence, factory IMU
  calibration data, and detected input capabilities.
- **Reports**: every test produces a structured result; export a single
  run to CSV, or the whole session to JSON / a self-contained HTML report.
  Results persist to `~/.local/share/ctrlbench/history.jsonl` and feed a
  per-pad health score on the Results page. Test settings (durations,
  thresholds) persist to `~/.config/ctrlbench/settings.json`.

## Supported controllers

Input works with anything gilrs supports (essentially every gamepad the OS
recognizes). HID extras (battery, firmware, IMU, touchpad, calibration,
rumble) are implemented for:

| Controller            | VID:PID                                | Battery | Firmware | MAC | IMU | Touch | Cal | Rumble |
|-----------------------|----------------------------------------|---------|----------|-----|-----|-------|-----|--------|
| DualSense / Edge      | 054C:0CE6, 054C:0DF2                   | yes     | yes      | yes | yes | yes   | yes | yes    |
| DualShock 4           | 054C:05C4, 054C:09CC                   | yes     | yes      | yes | yes | yes   | yes | yes    |
| Xbox Wireless (BT)    | 045E:02E0/02FD/0B05/0B0C/0B13/0B20-22  | yes     | n/a      | n/a | n/a | n/a   | n/a | n/a    |
| Nintendo Pro / Joy-Con | 057E:2009 (Pro), 057E:2006/2007/200E (Joy-Con) | yes | n/a  | n/a | yes | n/a   | n/a | yes    |

Other pads still get full input testing; only the HID info panel is limited.
Rumble over Bluetooth uses the signed output-report format (CRC32) the pads
expect; Nintendo pads get the kernel-style subcommand init sequence
(handshake, IMU enable, full report mode, rumble enable).

## Building

One command installs everything on Debian/Ubuntu (other distros supported
too -- see [docs/INSTALL.md](docs/INSTALL.md) for the full guide):

```bash
sudo ./scripts/install-deps.sh --with-rust   # deps + Rust toolchain
cargo build --release
```

Or install manually: a C toolchain, `pkg-config`, and the X11/Wayland/GL/EGL/
udev/fontconfig dev libraries. Exact package lists per distro are in
[docs/INSTALL.md](docs/INSTALL.md).

## Docker

```bash
docker build -t ctrlbench .     # lean runtime image
docker run --rm ctrlbench       # runs --selftest headlessly
```

`docker build --target gui-test .` additionally proves the GUI launches
under Xvfb at image build time.

## Running

```bash
cargo run --release
# or
./target/release/ctrlbench
```

Plug in (or pair) a controller and pick it in the top bar. The left sidebar
switches between Dashboard, Stick Drift, Deadzone, Stick Sweep, Buttons,
Motion / IMU, Trigger Curve, Rumble, Compare, Device Info, and Results.
`./target/release/ctrlbench --selftest` runs an 8-second headless detection
check that prints every pad it finds -- useful on machines without a
display or in CI. See [docs/INSTALL.md](docs/INSTALL.md) for permissions
setup and troubleshooting.

## How it works

- `src/monitor.rs` owns a gilrs context on a dedicated thread, samples every
  pad at 250 Hz into a shared history buffer (~128 s per pad, sized to cover
  the 120 s test cap), and reconciles connect/disconnect events.
- `src/hid/` runs a second thread that matches HID devices to pads by
  VID/PID + bus type, drains every queued input report (so high-rate IMU
  data is not dropped), and issues the vendor-specific output/feature
  reports needed for battery, firmware, MAC, IMU, touchpad, calibration,
  and rumble data. Report layouts live in `src/hid/reports.rs` as pure
  functions so they are unit tested; Bluetooth output reports are CRC32
  signed the same way the kernel drivers do it.
- `src/tests/` contains the analysis engines. They consume the frame and
  IMU history and produce `TestResult`s with verdicts; the UI only renders
  them. Live previews run on a throttled cache so analyzers never block
  the render loop.
- `src/ui/` is the egui frontend (eframe 0.38 `App::ui` API).

## Tests

```bash
cargo test
```

Unit tests cover the HID report parsers (synthetic DualSense/DS4/Xbox/
Nintendo report blobs, including IMU layouts, touchpad decode, calibration
field order, rumble report construction, and edge cases like invalid
battery levels and wired-but-not-charging states) and every analysis
engine. The input pipeline was also verified end-to-end against virtual
uinput gamepads, and the GUI was smoke-tested under Xvfb.

## Notes and limitations

- Firmware version reporting requires the pad to accept feature reports;
  some firmware revisions or dongles refuse them, in which case the field
  shows an error instead of a version.
- IMU data on Nintendo pads is raw (factory calibration is not applied);
  stillness and noise metrics are unaffected, absolute accuracy is not
  guaranteed.
- Rumble is not implemented for Xbox pads: their output path is the GIP
  vendor protocol, not plain output reports.
- DualSense / DS4 Bluetooth input reports carry a CRC32 the kernel
  validates; CtrlBench parses them without checking it (a corrupt report
  just shows bad samples for one frame).
- Windows and macOS builds should compile (gilrs/hidapi are cross-platform)
  but only Linux has been verified.
