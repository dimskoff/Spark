//! A preview of the default export, never a build or a request to save the workspace.

use std::time::Instant;

use eframe::egui::{self, RichText};
use serde::Deserialize;

use crate::i18n::{t, tf};
use crate::process::{Job, JobState};
use crate::theme::icon;

const LIMIT: usize = 100;

#[derive(Deserialize)]
struct Paths {
    count: usize,
    paths: Vec<String>,
}

#[derive(Deserialize)]
struct Selection {
    files: Paths,
    skipped_links: Paths,
}

#[derive(Deserialize)]
struct Finding {
    code: String,
    file: String,
    line: Option<u32>,
    cause: String,
    repair: String,
}

impl Finding {
    fn location(&self) -> String {
        match self.line {
            Some(line) => format!("{} · {}:{line}", self.code, self.file),
            None => format!("{} · {}", self.code, self.file),
        }
    }
}

#[derive(Deserialize)]
struct Report {
    ok: bool,
    exit_code: i32,
    errors: usize,
    findings: usize,
    items: Vec<Finding>,
    export_plan: Selection,
}

impl Report {
    fn parse(stdout: &str, state: JobState) -> Result<Self, String> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Reply {
            Unavailable { error: String },
            Plan(Report),
        }

        // Exit 1 may still contain the full selection and actionable diagnostics.
        // An older CLI, a missing plan or a crashed process must never look like a pass.
        match serde_json::from_str::<Reply>(stdout) {
            Ok(Reply::Unavailable { error }) => Err(error),
            Ok(Reply::Plan(report))
                if state == JobState::Exited(Some(report.exit_code))
                    && report.ok == (report.errors == 0)
                    && matches!((report.ok, report.exit_code), (true, 0) | (false, 1)) =>
            {
                Ok(report)
            }
            _ => Err(t("export.invalid").into()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Files,
    Links,
    Findings,
}

enum State {
    Reading(Job),
    Done(Result<Report, String>),
}

pub(super) struct Preview {
    state: State,
    section: Section,
    drafts: bool,
}

impl Preview {
    pub(super) fn new(job: Result<Job, String>, drafts: bool) -> Self {
        let state = match job {
            Ok(job) => State::Reading(job),
            Err(error) => State::Done(Err(error)),
        };
        Self { state, section: Section::Files, drafts }
    }

    pub(super) fn loading(&self) -> bool {
        matches!(self.state, State::Reading(_))
    }

    /// The job's output stays in this dialog, never in the game log.
    pub(super) fn ui(&mut self, ui: &mut egui::Ui, clock: &Instant) -> bool {
        ui.label(t("export.disk"));
        if self.drafts {
            ui.colored_label(ui.visuals().warn_fg_color, format!("{} {}", icon::WARN, t("export.drafts")));
        }
        let fresh = self.loading();
        if let State::Reading(job) = &mut self.state
            && let (_, Some(status)) = job.poll(clock)
        {
            let report = Report::parse(job.stdout(), status);
            if report.as_ref().is_ok_and(|r| r.findings != 0) {
                self.section = Section::Findings;
            }
            self.state = State::Done(report);
            ui.ctx().request_discard("center the completed export preview");
        }
        let State::Done(result) = &self.state else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t("export.reading"));
            });
            return ui.button(t("common.cancel")).clicked();
        };

        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("export-results")
            .auto_shrink([false, result.is_err()])
            .max_height(ui.ctx().content_rect().height() * 0.44);
        let previous = self.section;
        if let Ok(report) = result {
            let plan = &report.export_plan;
            if report.ok {
                ui.strong(format!("{} {}", icon::CHECK, t("export.valid")));
            } else {
                ui.colored_label(ui.visuals().error_fg_color, tf("export.blocked", &[("count", &report.errors)]));
            }
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.section, Section::Files, tf("export.files", &[("count", &plan.files.count)]));
                ui.selectable_value(&mut self.section, Section::Links, tf("export.links", &[("count", &plan.skipped_links.count)]));
                ui.selectable_value(&mut self.section, Section::Findings, tf("export.findings", &[("count", &report.findings)]));
            });
        }
        if fresh || previous != self.section {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        ui.separator();
        scroll.show(ui, |ui| match result {
            Ok(report) => report.list(ui, self.section),
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, t("export.unavailable"));
                text(ui, error);
            }
        });
        ui.separator();
        ui.button(t("dialog.done")).clicked()
    }
}

fn text(ui: &mut egui::Ui, value: &str) {
    ui.add(egui::Label::new(value).wrap().selectable(true));
}

impl Report {
    fn list(&self, ui: &mut egui::Ui, section: Section) {
        let paths = match section {
            Section::Files => Some(&self.export_plan.files),
            Section::Links => Some(&self.export_plan.skipped_links),
            Section::Findings => None,
        };
        let (count, shown) = paths.map_or((self.findings, self.items.len()), |p| (p.count, p.paths.len()));
        let shown = shown.min(LIMIT);
        if count == 0 {
            ui.label(t("export.empty"));
        } else if count > shown {
            ui.strong(tf("export.truncated", &[("shown", &shown), ("count", &count)]));
        }
        if let Some(paths) = paths {
            for path in paths.paths.iter().take(shown) {
                text(ui, path);
            }
        } else {
            for (index, item) in self.items.iter().take(shown).enumerate() {
                if index > 0 {
                    ui.separator();
                }
                ui.add(egui::Label::new(RichText::new(item.location()).strong()).wrap().selectable(true));
                text(ui, &item.cause);
                text(ui, &tf("export.repair", &[("repair", &item.repair)]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_export_still_shows_why_and_what_was_selected() {
        let reply = serde_json::json!({
            "ok": false, "exit_code": 1, "errors": 1, "findings": 1,
            "items": [{"code":"SPK-1606","file":"main.luau","line":7,"cause":"sprite.png not shipped","repair":"check game.toml"}],
            "export_plan": {
                "files": {"count": 102, "paths": (0..100).map(|i| format!("icons/{i}.png")).collect::<Vec<_>>(), "truncated": true},
                "skipped_links": {"count": 1, "paths": ["assets/link"], "truncated": false}
            }
        })
        .to_string();
        let report = Report::parse(&reply, JobState::Exited(Some(1))).unwrap();
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx, 1.5);
        let clock = Instant::now();
        let mut preview = Preview { state: State::Done(Ok(report)), section: Section::Findings, drafts: true };
        let mut visible = |section| {
            preview.section = section;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0) / 1.5);
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
                ui.set_width(540.0);
                assert!(!preview.ui(ui, &clock));
            });
            out.textures_delta.clear();
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(text) if s.clip_rect.contains_rect(text.visual_bounding_rect()) => Some(text.galley.text()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let details = visible(Section::Findings);
        assert!(details.contains("SPK-1606 · main.luau:7") && details.contains("check game.toml"));
        assert!(details.contains(t("export.drafts")));
        assert!(visible(Section::Files).contains(&tf("export.truncated", &[("shown", &100), ("count", &102)])));
        assert!(visible(Section::Links).contains("assets/link"));
        assert!(Report::parse(&reply, JobState::Exited(Some(0))).is_err());
        let unavailable = r#"{"ok":false,"error":"bad profile","export_plan":null}"#;
        assert_eq!(Report::parse(unavailable, JobState::Exited(Some(1))).err().as_deref(), Some("bad profile"));
    }
}
