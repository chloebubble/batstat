use assert_cmd::Command;
use predicates::prelude::*;

const PMSET: &str = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1234567)\t85%; charging; 1:04 remaining present: true";
const SPPOWER: &str = r#"{
  "SPPowerDataType": [{
    "sppower_battery_charge_info": {
      "sppower_battery_current_capacity": "4042",
      "sppower_battery_max_capacity": "4560",
      "sppower_battery_fully_charged": "FALSE",
      "sppower_battery_is_charging": "TRUE"
    },
    "sppower_battery_health_info": {
      "sppower_battery_cycle_count": "85",
      "sppower_battery_health": "Normal"
    },
    "sppower_battery_model_info": {
      "sppower_battery_serial_number": "ABC123"
    },
    "sppower_current_voltage": "12345",
    "sppower_current_amperage": "1200",
    "sppower_battery_charger_connected": "TRUE",
    "sppower_ac_charger_watts": "70",
    "sppower_ac_charger_name": "USB-C Power Adapter"
  }]
}"#;
const IOREG: &str = r#"
    | |   "AppleRawMaxCapacity" = 4479
    | |   "AppleRawCurrentCapacity" = 2240
    | |   "DesignCapacity" = 5100
    | |   "CycleCount" = 42
    | |   "Voltage" = 12000
    | |   "Amperage" = 2000
    | |   "ExternalConnected" = Yes
    | |   "IsCharging" = Yes
    | |   "Temperature" = 2981
    | |   "AdapterDetails" = {"Watts"=67}
"#;

fn batstat() -> Command {
    let mut cmd = Command::cargo_bin("batstat").expect("batstat binary");
    cmd.env("BATSTAT_TEST_ALLOW_NON_MACOS", "1");
    cmd.env("BATSTAT_TEST_PMSET", PMSET);
    cmd.env("BATSTAT_TEST_SPPOWER_JSON", SPPOWER);
    cmd.env("BATSTAT_TEST_IOREG", IOREG);
    cmd.env("BATSTAT_TEST_IOS_DEVICES", "");
    cmd
}

#[test]
fn help_lists_current_flags() {
    let mut cmd = Command::cargo_bin("batstat").expect("batstat binary");
    cmd.arg("--help").assert().success().stdout(
        predicate::str::contains("--json")
            .and(predicate::str::contains("--raw"))
            .and(predicate::str::contains("--ios"))
            .and(predicate::str::contains("--no-ios"))
            .and(predicate::str::contains("--ios-udid")),
    );
}

#[test]
fn json_emits_normalized_data_without_raw_sources() {
    let mut cmd = batstat();
    cmd.args(["--json", "--no-ios"]).assert().success().stdout(
        predicate::str::contains(r#""kind": "mac""#)
            .and(predicate::str::contains(r#""percent": 85"#))
            .and(predicate::str::contains(
                r#""time_remaining": "1:04 remaining""#,
            ))
            .and(predicate::str::contains(r#""charging_watts": 24.0"#))
            .and(predicate::str::contains("pmset").not()),
    );
}

#[test]
fn raw_output_includes_source_sections() {
    let mut cmd = batstat();
    cmd.args(["--raw", "--no-ios"]).assert().success().stdout(
        predicate::str::contains("Raw output")
            .and(predicate::str::contains("--- pmset ---"))
            .and(predicate::str::contains("Now drawing from 'AC Power'")),
    );
}

#[test]
fn no_ios_does_not_attempt_ios_detection() {
    let mut cmd = batstat();
    cmd.env_remove("BATSTAT_TEST_IOS_DEVICES");
    cmd.env("BATSTAT_TEST_MISSING_IDEVICE_ID", "1");
    cmd.arg("--no-ios")
        .assert()
        .success()
        .stdout(predicate::str::contains("Battery & Power"));
}

#[test]
fn ios_multiple_devices_requires_udid_and_exits_two() {
    let mut cmd = batstat();
    cmd.args(["--ios"])
        .env("BATSTAT_TEST_IOS_DEVICES", "udid-a\nudid-b\n")
        .assert()
        .code(2)
        .stdout(
            predicate::str::contains("Multiple iOS devices detected")
                .and(predicate::str::contains("udid-a"))
                .and(predicate::str::contains("udid-b")),
        );
}

#[test]
fn ios_reports_missing_libimobiledevice_tool() {
    let mut cmd = batstat();
    cmd.args(["--ios", "--ios-udid", "udid-a"])
        .env("BATSTAT_TEST_MISSING_IDEVICEINFO", "1")
        .assert()
        .failure()
        .stderr(
            predicate::str::contains("ideviceinfo not found").and(predicate::str::contains(
                "connected, unlocked, trusted, and paired",
            )),
        );
}

#[test]
fn non_macos_live_collection_fails_after_help_path() {
    let mut cmd = batstat();
    cmd.env("BATSTAT_TEST_FORCE_NON_MACOS", "1")
        .arg("--no-ios")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "batstat is intended to collect live data on macOS",
        ));
}
