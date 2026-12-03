//! Design workspace.

use super::*;

pub(super) fn workspace_page(s: &Studio, p: Pal) -> Vec<El> {
    let st = &s.prefs.settings;
    let steps = SIZE_STEPS
        .iter()
        .zip(["step-fine", "step-standard", "step-coarse"])
        .map(|(&v, k)| {
            (
                k,
                format!(
                    "{} mm",
                    if v < 1.0 {
                        format!("{v:.1}")
                    } else {
                        format!("{v:.0}")
                    }
                ),
                v,
            )
        })
        .collect::<Vec<_>>();
    vec![
        setting(
            p,
            "scope",
            t!("settings.workspace.scope.title"),
            t!("settings.workspace.scope.detail"),
            choice(
                p,
                "scope-choice",
                t!("settings.workspace.scope.label"),
                st.open_scope,
                vec![
                    (
                        "scope-variant",
                        t!("settings.workspace.scope.variant").into(),
                        Scope::Variant,
                    ),
                    (
                        "scope-master",
                        t!("settings.workspace.scope.master").into(),
                        Scope::Master,
                    ),
                ],
                |s, v| s.open_scope = v,
            ),
        ),
        setting(
            p,
            "step",
            t!("settings.workspace.size_step.title"),
            t!("settings.workspace.size_step.detail"),
            choice(
                p,
                "step-choice",
                t!("settings.workspace.size_step.title"),
                st.size_step_mm,
                steps,
                |s, v| s.size_step_mm = v,
            ),
        ),
    ]
}
