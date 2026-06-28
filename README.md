# batstat

`batstat` is a Rust CLI for detailed battery health and power status on macOS,
with first-class support for USB-connected iPhone and iPad battery diagnostics.

## Requirements

- macOS
- Rust toolchain with Cargo
- Optional for iOS USB support: `libimobiledevice` tools
  (`ideviceinfo`, `idevice_id`, `idevicediagnostics`)
  - Install with Homebrew: `brew install libimobiledevice`

## Installation

```bash
git clone <repository-url>
cd batstat
cargo install --path .
```

For development, run directly from the checkout:

```bash
cargo run --
```

## Usage

```bash
# Show Mac battery, then auto-detected USB iOS devices.
batstat

# From the repo without installing.
cargo run --

# Emit normalized structured JSON.
batstat --json

# Show raw source output for diagnostics.
batstat --raw

# Disable automatic iOS device detection.
batstat --no-ios
```

### iOS Over USB

By default, `batstat` shows the Mac battery first and then any USB-connected iOS
devices it can detect.

```bash
# iOS-only mode.
batstat --ios

# iOS-only mode with raw libimobiledevice payloads.
batstat --ios --raw

# Select a specific device when more than one is connected.
batstat --ios --ios-udid <udid>
```

If multiple devices are connected and no UDID is supplied in `--ios` mode,
`batstat` prints the detected UDIDs and exits with code `2`.

## JSON Output

`-j/--json` emits normalized data only. It intentionally omits raw command
payloads even when `--raw` is also present.

```json
{
  "devices": [
    {
      "kind": "mac",
      "source": "AC Power",
      "status": "charging",
      "time_remaining": "1:04 remaining",
      "battery": {
        "percent": 85,
        "current_capacity_mah": 4042,
        "full_charge_capacity_mah": 4560
      },
      "adapter": {
        "connected": true,
        "watts": 70
      }
    }
  ],
  "warnings": []
}
```

## What It Shows

- Battery status: charge percentage, charging state, and time remaining
- Battery health: health text, health percentage, cycle count, capacities
- Power details: voltage, amperage, live charging power, and temperature
- Adapter details: connection status, rated wattage, manufacturer, serial
- Identity fields: iOS device name and UDID, plus battery serials when exposed
- Raw diagnostics: original source output with `--raw`

## Data Sources

- `pmset -g batt`: live Mac source, charge, status, and time estimate
- `system_profiler SPPowerDataType -json`: Mac health and charger summary
- `ioreg -rd1 -c AppleSmartBattery`: Mac live battery and adapter metrics
- `idevice_id -l`: connected iOS device discovery
- `ideviceinfo -q com.apple.mobile.battery`: basic iOS battery fields
- `idevicediagnostics ioregentry AppleSmartBattery`: richer iOS diagnostics

Collectors are isolated from parsers so tests can use local fixture strings
without calling real macOS or libimobiledevice binaries.

## Development

```bash
# Build and test.
cargo test

# Run the CLI.
cargo run --

# Useful smoke checks.
cargo run -- --help
cargo run -- --no-ios --raw
cargo run -- --json
cargo run -- --ios
```

## Project Structure

```text
batstat/
├── Cargo.toml
├── Cargo.lock
├── src/
│   ├── lib.rs
│   └── main.rs
├── tests/
│   └── cli.rs
├── reference/python/
│   ├── README.md
│   ├── batstat.py
│   ├── batstat.fish
│   ├── pyproject.toml
│   └── uv.lock
└── README.md
```

The previous Python implementation is archived in `reference/python/` for
historical comparison only. Rust is the active runtime path.
