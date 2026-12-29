use std::process::{Command, Output};

fn client(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ferrite-client"))
        .args(args)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .output()
        .unwrap()
}

#[test]
fn help_lists_window_and_resource_modes_without_a_display() {
    let output = client(&["--help"]);
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    for mode in [
        "--window",
        "--backend",
        "--atlas",
        "--tint-probe",
        "--tint-preview",
    ] {
        assert!(help.contains(mode), "missing {mode}");
    }
}

#[test]
fn window_rejects_resource_arguments_before_startup() {
    let output = client(&["--window", "--base", "client.jar"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--window only accepts --backend"));
}

#[cfg(target_os = "linux")]
#[test]
fn both_window_entry_points_report_a_missing_display() {
    for args in [&[][..], &["--window"][..]] {
        let output = client(args);
        assert_eq!(output.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("Cannot start the window event loop")
        );
    }
}

#[test]
fn rejects_invalid_backend_before_creating_a_window() {
    for (args, reason) in [
        (&["--backend"][..], "Missing backend"),
        (
            &["--window", "--backend", "bogus"][..],
            "Expected --backend",
        ),
        (&["--backend", "auto", "extra"][..], "Unexpected arguments"),
    ] {
        let output = client(args);
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains(reason));
    }
}
