//! The remembered USB printer reconnecting by itself at launch, and every other device
//! waiting for Verify.
use super::*;

/// Settings from an earlier session that verified the simulated USB M3.
fn remember_m3(sandbox: &Sandbox) {
    let prefs = serde_json::json!({
        "version": 1, "welcome_seen": true,
        "last_printer": "simulated-usb", "last_printer_name": "M3 LABEL PRINTER",
        "last_usb_printer": {
            "usb": {"ids": [0x3513, 0x0002], "serial": "SIM-M3-0001", "port": "1-2"},
            "model": "M3", "head_dots": printers::named("M3").unwrap().head_dots
        }
    });
    std::fs::write(
        sandbox.config_dir().join("settings.json"),
        prefs.to_string(),
    )
    .unwrap();
}

#[test]
fn a_remembered_usb_printer_connects_at_launch_and_another_waits_for_verify() {
    let t = |key| peelwell::i18n::english(peelwell::i18n::key(key)).to_string();
    for (mode, at, title, action) in [
        (
            "ok",
            3.0,
            t("workflow.printer.summary.connected_title"),
            Some("verify"),
        ),
        (
            "usb-unplugged",
            3.0,
            t("workflow.printer.summary.disconnected_title"),
            None,
        ),
        (
            "usb-replaced",
            3.0,
            t("workflow.printer.summary.new_device_title"),
            Some("verify"),
        ),
        // The printer never answers: quiet retries, then the error once the window passes.
        (
            "asleep",
            1.5,
            "Connecting to USB serial (simulated)…".into(),
            Some("cancel-check"),
        ),
        (
            "asleep",
            9.0,
            t("workflow.printer.problem.not_found.title"),
            Some("verify"),
        ),
    ] {
        let sandbox = Sandbox::new();
        remember_m3(&sandbox);
        let events = format!(
            r#"[{{"t":0.6,"key":"printer-foot"}},{{"t":{at},"type":"mark","name":"settings"}}]"#
        );
        let tree = sandbox.run_mode(&events, "settings", "1240x820", mode);
        assert_eq!(
            text_at(&tree, "settings-printer-status/words/title"),
            title,
            "{mode} at {at} s"
        );
        for key in ["verify", "cancel-check"] {
            assert_eq!(
                element(&tree, &format!("settings-printer-status/actions/{key}")).is_some(),
                action == Some(key),
                "{mode} at {at} s: {key}"
            );
        }
    }
}
