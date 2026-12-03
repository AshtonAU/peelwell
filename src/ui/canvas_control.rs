use super::Studio;
use peelwell::control::CanvasAction;
use std::path::Path;

impl Studio {
    pub(super) fn apply_canvas_request(
        &mut self,
        path: &Path,
        digest: &str,
        action: CanvasAction,
    ) -> Result<(), String> {
        if !self.may_reload()
            || self.queue.pending_segment.is_some()
            || self.dirty()
            || self.menu.is_some()
            || self.canvas.inline.is_some()
            || self.canvas.edit_template
            || self.canvas.active_edit()
            || self.gallery.open
            || self.properties.fonts.open
            || self.label_fonts.open
        {
            return Err("Save the design and finish the current edit, dialog or run first.".into());
        }
        if !self.is_open_file(path)
            || self
                .project
                .saved_digest()
                .is_none_or(|hash| hash.to_string() != digest)
        {
            return Err("Open the saved design and wait for its latest changes to appear.".into());
        }
        match action {
            CanvasAction::Undo => self.save_history_step(path, false),
            CanvasAction::Redo => self.save_history_step(path, true),
            CanvasAction::Select { layers } => {
                if layers
                    .iter()
                    .any(|&i| i >= self.project.master.layers.len())
                {
                    return Err("Choose existing zero-based layer indices.".into());
                }
                self.open_tab(super::Tab::Artwork);
                self.canvas.selected.clear();
                self.canvas.cells = None;
                self.canvas.template = None;
                for index in layers {
                    if !self.canvas.selected.contains(&index) {
                        self.canvas.select(index, true);
                    }
                }
                self.layer_panel = true;
                self.master_inspector = true;
                self.sync_layer_fields();
                Ok(())
            }
            CanvasAction::Set {
                zoom,
                fit,
                pan,
                grid_mm,
                rulers,
            } => {
                if zoom.is_some_and(|z| !(1..=800).contains(&z)) || (fit && zoom.is_some()) {
                    return Err("Use fit or a zoom percent from 1 to 800.".into());
                }
                let level = if fit { None } else { zoom.or(self.canvas.zoom) };
                let pan = pan
                    .map(|pan| {
                        let percent = level.ok_or("Choose a fixed zoom before panning.")?;
                        if pan.iter().any(|n| !n.is_finite() || n.abs() > 1.) {
                            return Err("Pan fractions must be between -1 and 1.".to_owned());
                        }
                        let (w, h) = self.project.master.size_dots()?;
                        let scale = percent as f32 / 100. / self.canvas.device_scale.get().max(1.);
                        Ok([
                            pan[0] * w as f32 * scale / 2.,
                            pan[1] * h as f32 * scale / 2.,
                        ])
                    })
                    .transpose()?;
                let step = grid_mm
                    .filter(|n| *n != 0)
                    .map(|n| {
                        crate::canvas::GRID_MM
                            .iter()
                            .position(|&mm| mm == n as f32)
                            .ok_or("Use grid spacing 1, 2 or 5 mm, or 0 to hide it.")
                    })
                    .transpose()?;
                self.open_tab(super::Tab::Artwork);
                if fit || zoom.is_some() {
                    self.canvas.set_zoom(level);
                }
                if let Some(pan) = pan {
                    self.canvas.pan = pan;
                }
                if let Some(i) = step {
                    self.canvas.grid_step = i;
                }
                if grid_mm.is_some() {
                    self.canvas.grid_visible = step.is_some();
                }
                if let Some(on) = rulers {
                    self.canvas.rulers = on;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use peelwell::{Layer, LayerKind, Project};

    #[test]
    fn view_controls_and_history_follow_the_exact_open_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("art.peelwell");
        let mut p = Project::demo();
        p.master.layers.push(Layer {
            name: "Frame".into(),
            x: 8.,
            y: 8.,
            width: 40.,
            height: 20.,
            rotation: 0.,
            group: None,
            locked: false,
            hidden: false,
            kind: LayerKind::shape("rect", 1.),
        });
        p.approve(0).unwrap();
        p.save(&path).unwrap();
        if !crate::ui::in_studio_sandbox() {
            return;
        }
        let mut s = Studio::boot();
        s.replace_project(Project::load(&path).unwrap(), Some(path.clone()), false);
        let digest = s.project.saved_digest().unwrap().to_string();
        let select = CanvasAction::Select { layers: vec![0] };
        assert!(
            s.apply_canvas_request(&path, "stale", select.clone())
                .is_err()
        );
        s.apply_canvas_request(&path, &digest, select).unwrap();
        assert_eq!(s.canvas.selected, vec![0]);
        s.apply_canvas_request(
            &path,
            &digest,
            CanvasAction::Set {
                zoom: Some(200),
                fit: false,
                pan: Some([0.5, 0.]),
                grid_mm: Some(2),
                rulers: Some(true),
            },
        )
        .unwrap();
        assert_eq!(s.canvas.zoom, Some(200));
        assert_eq!(s.canvas.grid_mm(), 2.);
        assert!(s.canvas.rulers && s.canvas.pan[0] > 0.);
        s.project.title = "Edited".into();
        s.touch();
        peelwell::agent::save_window_order(&s.project, &path).unwrap();
        s.saved_rev = s.history.id();
        for (step, title) in [
            (CanvasAction::Undo, p.title.as_str()),
            (CanvasAction::Redo, "Edited"),
        ] {
            let digest = s.project.saved_digest().unwrap().to_string();
            s.apply_canvas_request(&path, &digest, step).unwrap();
            let saved = Project::load(&path).unwrap();
            assert_eq!(saved.title, title);
            assert_eq!(saved.approvals, p.approvals);
            assert!(!s.dirty());
        }
    }
}
