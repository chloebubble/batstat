from batstat import apply_ios_smart_battery_diagnostics, parse_ios_diagnostics_plist


SMART_BATTERY_PLIST = """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>IORegistry</key>
  <dict>
    <key>AdapterDetails</key>
    <dict>
      <key>Description</key>
      <string>pd charger</string>
      <key>Watts</key>
      <integer>15</integer>
    </dict>
    <key>AppleRawBatteryVoltage</key>
    <integer>3915</integer>
    <key>AppleRawCurrentCapacity</key>
    <integer>520</integer>
    <key>AppleRawExternalConnected</key>
    <true/>
    <key>AppleRawMaxCapacity</key>
    <integer>3710</integer>
    <key>BatteryData</key>
    <dict>
      <key>CycleCount</key>
      <integer>155</integer>
      <key>DesignCapacity</key>
      <integer>3652</integer>
      <key>Serial</key>
      <string>FQ1HKB004TP000150Y</string>
    </dict>
    <key>CurrentCapacity</key>
    <integer>14</integer>
    <key>ExternalConnected</key>
    <true/>
    <key>FullyCharged</key>
    <false/>
    <key>InstantAmperage</key>
    <integer>2973</integer>
    <key>IsCharging</key>
    <true/>
    <key>MaxCapacity</key>
    <integer>100</integer>
    <key>Temperature</key>
    <integer>2959</integer>
    <key>TimeRemaining</key>
    <integer>94</integer>
    <key>Voltage</key>
    <integer>3915</integer>
  </dict>
</dict>
</plist>
"""


def test_parse_ios_diagnostics_plist_returns_ioregistry() -> None:
    registry = parse_ios_diagnostics_plist(SMART_BATTERY_PLIST)

    assert registry is not None
    assert registry["CurrentCapacity"] == 14
    assert registry["BatteryData"]["CycleCount"] == 155


def test_apply_ios_smart_battery_diagnostics_uses_mah_capacity_fields() -> None:
    registry = parse_ios_diagnostics_plist(SMART_BATTERY_PLIST)
    assert registry is not None
    pmset_info = {
        "raw": "BatteryCurrentCapacity: 14",
        "source": "USB (iOS)",
        "percent": "14",
        "status": "charging",
        "time_remaining": None,
    }
    detail = {
        "is_charging": True,
        "charger_connected": True,
        "charger_is_charging": True,
    }

    apply_ios_smart_battery_diagnostics(pmset_info, detail, registry)

    assert pmset_info["percent"] == "14"
    assert pmset_info["time_remaining"] == "1:34 until full"
    assert detail["current_capacity"] == 520
    assert detail["max_capacity"] == 3710
    assert detail["design_capacity"] == 3652
    assert detail["health_pct"] == 100
    assert detail["cycle_count"] == 155
    assert detail["voltage_mV"] == 3915
    assert detail["amperage_mA"] == 2973
    assert detail["temperature_c"] == 22.8
    assert detail["charger_watts"] == 15
    assert detail["charging_watts"] == 11.6
    assert detail["charger_name"] == "pd charger"
