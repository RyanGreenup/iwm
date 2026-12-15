//! End-to-end tests that run the compiled `iwm` binary.

use std::process::{Command, Output};

/// Name of the binary under test.
const NAME: &str = "iwm";

/// Path to the binary, which cargo builds before integration tests run.
const BIN: &str = env!("CARGO_BIN_EXE_iwm");

fn cli(arguments: &[&str]) -> Output {
    Command::new(BIN).args(arguments).output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn bindings_include_every_configured_action_in_order() {
    let output = cli(&["bindings", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let bindings: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let config = cli(&["config", "default"]);
    let default: serde_json::Value = serde_json::from_slice(&config.stdout).unwrap();
    assert_eq!(bindings, default["bindings"]);

    let listing = stdout(&cli(&["bindings"]));
    for (line, binding) in listing.lines().skip(1).zip(iwm::config::BINDINGS) {
        let shortcut = line
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<iwm::Shortcut>()
            .unwrap();
        assert_eq!(
            (shortcut.key, shortcut.modifiers),
            (binding.key, binding.modifiers)
        );
    }
    assert_eq!(
        listing.lines().count(),
        bindings.as_array().unwrap().len() + 1
    );
}

#[test]
fn simulation_tracks_modes_and_applies_each_step_to_the_previous_frame() {
    let output = cli(&[
        "simulate",
        "--frame",
        "-10,20,100,200",
        "capslock",
        "ctrl+option+m",
        "h",
        "j",
        "escape",
        "h",
        "cmd+r",
        "l",
        "shift+h",
        "escape",
        "ctrl+option+k",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    let steps: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(steps[0]["action"]["Press"], "Escape");
    assert_eq!(steps[1]["mode"], "Move");
    assert_eq!(steps[2]["frame"]["x"], -50.0);
    assert_eq!(steps[3]["frame"]["y"], 70.0);
    assert_eq!(steps[4]["mode"], "Normal");
    assert!(steps[5]["action"].is_null());
    assert_eq!(steps[5]["frame"], steps[3]["frame"]);
    assert_eq!(steps[6]["mode"], "Resize");
    assert_eq!(steps[7]["frame"]["width"], 120.0);
    assert_eq!(steps[8]["frame"]["width"], 80.0);
    assert_eq!(steps[9]["mode"], "Normal");
    assert_eq!(steps[10]["action"]["Send"], "MoveUp");
    assert_eq!(
        steps[10]["frame"],
        serde_json::json!({
            "x": -50.0, "y": 20.0, "width": 80.0, "height": 200.0
        })
    );
}

#[test]
fn invalid_commands_fail_before_any_desktop_access() {
    for args in [
        &["move", "left", "10"][..],
        &["move", "10", "left"],
        &["move", "10", "20", "left"],
        &["resize", "up"],
        &["minimize", "left"],
        &["maximize", "--large"],
        &["layout"],
        &["layout", "spiral"],
        &["simulate", "unknown"],
        &["simulate", "ctrl+control+m"],
        &["simulate", "--frame", "0,0,0,100", "h"],
        &["simulate", "--frame", "0,0,100,inf", "h"],
        &["simulate", "--frame", "0,0,100", "h"],
    ] {
        let output = cli(args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty());
    }
}

#[cfg(not(target_os = "macos"))]
#[test]
fn one_shot_commands_require_macos() {
    for args in [
        &["move", "up"][..],
        &["resize", "right", "--large"],
        &["minimize"],
        &["maximize"],
        &["layout", "fibonacci"],
        &["layout", "next"],
        &["layout", "random"],
    ] {
        let output = cli(args);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains(&format!("iwm {} requires macOS", args[0])));
    }
}

#[test]
fn move_rejects_nonfinite_or_missing_coordinates_before_desktop_access() {
    for args in [["move", "NaN", "10"], ["move", "0", "inf"]] {
        let output = cli(&args);
        assert_eq!(output.status.code(), Some(2));
        assert!(stderr(&output).contains("expected a finite coordinate"));
    }
    let output = cli(&["move", "0"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("<Y>"));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn move_accepts_negative_coordinates_before_the_platform_check() {
    let output = cli(&["move", "-12.5", "-30"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("iwm move requires macOS"));
}

#[test]
fn no_arguments_prints_help_and_fails() {
    let output = cli(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains(&format!("Usage: {NAME}")));
}

#[test]
fn completions_name_the_binary() {
    let output = cli(&["completions", "bash"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(NAME));
}

/// Open a small `TextEdit` document titled `iwm-size-test` and leave the desktop idle.
/// Both the test process and `iwm` need Accessibility access.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "focuses, maximizes and minimizes a TextEdit window"]
fn minimize_and_maximize_live() -> Result<(), Box<dyn std::error::Error>> {
    let mut manager = iwm::Manager::default();
    manager.refresh()?;
    let mut documents = manager.windows.values().filter(|window| {
        manager.applications[&window.pid].bundle_id.as_deref() == Some("com.apple.TextEdit")
            && window
                .title
                .as_deref()
                .is_some_and(|t| t.contains("iwm-size-test"))
    });
    let document = documents.next().expect("missing iwm-size-test document");
    assert!(documents.next().is_none(), "ambiguous test document");
    let id = document.id;
    let original = document.frame.unwrap();
    manager.focus_window(id, iwm::FocusPulse::Off)?;

    let run = |command| {
        let output = cli(&[command]);
        assert!(output.status.success(), "{}", stderr(&output));
    };
    run("maximize");
    manager.refresh()?;
    let maximized = manager.windows[&id].frame.unwrap();
    assert!(maximized.width > original.width && maximized.height > original.height);
    run("maximize");
    manager.refresh()?;
    assert_eq!(manager.windows[&id].frame, Some(maximized));
    run("minimize");
    manager.refresh()?;
    assert_eq!(manager.windows[&id].minimized, Some(true));
    manager.minimize_window(id)?;
    assert_eq!(manager.windows[&id].minimized, Some(true));
    manager.focus_window(id, iwm::FocusPulse::Off)?;
    assert_eq!(manager.windows[&id].minimized, Some(false));
    Ok(())
}
