//! Profiler panel: the frame report of the in-editor game, in the same shape `spark profile --json` exports
//! (W6-PROFILER).
//!
//! The panel never times anything itself: it reads `world.profile.report()`, which the engine fills once per frame.
//! The in-editor game measures its phases only while this tab is the visible one ([`ProfilerPanel::wants_profiling`]),
//! so a closed panel costs the game nothing.
//!
//! A report only covers frames that already ended, so the table never shows a half-filled frame. A paused or stopped
//! game keeps the last report on screen and says so, instead of showing the zeros of a game that is not measuring.

use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use engine::{FrameProfile, FrameReport};

use super::Action;
use crate::i18n::{t, tf};
use crate::theme::{self, icon};

/// The panel's icon (the tab title).
pub const ICON: &str = "📊";

/// How often a running game's report is read. Building one allocates (the report's one allocation), so the panel
/// reads it at a human pace instead of once per editor frame.
const REFRESH: Duration = Duration::from_millis(200);

/// What the in-editor game is doing, from the report's point of view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GameRun {
    /// Play: frames are being measured.
    Playing,
    /// Paused: the last completed frames stay.
    Paused,
    /// Edit mode, stopped or crashed: nothing is measured.
    #[default]
    Stopped,
}

impl GameRun {
    fn badge(self) -> (&'static str, egui::Color32) {
        match self {
            GameRun::Playing => (t("profiler.state_playing"), theme::OK),
            GameRun::Paused => (t("profiler.state_paused"), theme::WARN),
            GameRun::Stopped => (t("profiler.state_stopped"), theme::TEXT_DIM),
        }
    }
}

/// One table row: a phase, formatted. [`rows`] builds the whole table (order and formatting) and is the part that can
/// be tested without a window.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub name: &'static str,
    pub calls: String,
    pub mean_ms: String,
    pub last_ms: String,
    pub share: String,
}

/// The rows of a report, biggest mean first. A tie keeps the report's phase order (`sort_by` is stable), so the
/// table order is deterministic.
pub(crate) fn rows(report: &FrameReport) -> Vec<Row> {
    let mut systems: Vec<_> = report.systems.iter().collect();
    systems.sort_by(|a, b| b.mean.cmp(&a.mean));
    systems
        .into_iter()
        .map(|s| Row {
            name: s.name,
            calls: s.calls.to_string(),
            mean_ms: format!("{:.3}", s.mean_ms()),
            last_ms: format!("{:.3}", s.last_ms()),
            share: format!("{:.1}%", s.share * 100.0),
        })
        .collect()
}

#[derive(Default)]
pub struct ProfilerPanel {
    /// The tab is the visible one: the game times its phases only then.
    visible: bool,
    /// The last report read from the game; kept while the game pauses or stops.
    report: Option<FrameReport>,
    /// The table of that report: formatted once per read, not once per editor frame.
    rows: Vec<Row>,
    /// Frames the cached report covers (a paused game is not read again).
    frames: u64,
    /// When the report was read; `None` = read on the next draw.
    read_at: Option<Instant>,
    run: GameRun,
}

impl ProfilerPanel {
    pub fn new() -> Self {
        Self::default()
    }

    /// The Profiler tab is the visible one this frame.
    pub fn set_visible(&mut self, visible: bool) {
        if visible && !self.visible {
            // Something may have changed while the panel was closed: read one report right away.
            self.read_at = None;
        }
        self.visible = visible;
    }

    /// Whether the in-editor game should time its phases: only while this panel is open.
    pub fn wants_profiling(&self) -> bool {
        self.visible
    }

    pub fn report(&self) -> Option<&FrameReport> {
        self.report.as_ref()
    }

    pub fn run(&self) -> GameRun {
        self.run
    }

    /// Play started: the previous run's numbers are not this run's.
    pub fn on_play(&mut self) {
        self.clear();
        self.run = GameRun::Playing;
    }

    /// The user pressed Reset: the next draw shows the cleared counters, not the old ones.
    pub fn on_reset(&mut self) {
        self.clear();
    }

    fn clear(&mut self) {
        self.report = None;
        self.rows.clear();
        self.frames = 0;
        self.read_at = None;
    }

    /// Reads the report of the last completed frames when one is due. `profile` is the game's own profile.
    ///
    /// A new report is read when there are new frames and the last read is [`REFRESH`] old, so a running game costs one
    /// report per interval instead of one per editor frame.
    pub fn observe(&mut self, profile: Option<&FrameProfile>, run: GameRun, now: Instant) {
        self.run = run;
        if run == GameRun::Stopped {
            // Nothing is measured now: the last report of the run stays on screen.
            return;
        }
        let Some(profile) = profile else { return };
        let frames = profile.frames();
        let due = self.report.is_none()
            || (frames != self.frames && self.read_at.is_none_or(|t| now.saturating_duration_since(t) >= REFRESH));
        if !due {
            return;
        }
        // `FrameProfile::report` only counts frames that ended: a partially filled frame is never shown.
        let report = profile.report();
        self.rows = rows(&report);
        self.report = Some(report);
        self.frames = frames;
        self.read_at = Some(now);
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, profile: Option<&FrameProfile>, run: GameRun, actions: &mut Vec<Action>) {
        self.observe(profile, run, Instant::now());
        ui.horizontal(|ui| {
            let (label, color) = self.run().badge();
            ui.label(RichText::new(format!("{} {label}", icon::DOT)).color(color).strong());
            if let Some(report) = self.report() {
                let header = tf("profiler.frames", &[("frames", &report.frames), ("mean", &format!("{:.3}", report.mean_ms()))]);
                ui.label(RichText::new(header).monospace().small().color(theme::TEXT_DIM));
            }
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let ready = self.report().is_some();
            if ui
                .add_enabled(ready, egui::Button::new(format!("{} {}", icon::RELOAD, t("profiler.reset"))))
                .on_hover_text(t("profiler.reset_hint"))
                .clicked()
            {
                actions.push(Action::ResetProfile);
            }
            if ui
                .add_enabled(ready, egui::Button::new(t("profiler.copy_json")))
                .on_hover_text(t("profiler.copy_hint"))
                .clicked()
                && let Some(report) = self.report()
            {
                // The same string `spark profile --json` prints: an agent or a bug report gets the identical shape.
                ui.ctx().copy_text(report.to_json());
            }
        });

        let Some(report) = self.report() else {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| ui.label(RichText::new(t("profiler.no_data")).color(theme::TEXT_DIM)));
            return;
        };
        if report.frames == 0 {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| ui.label(RichText::new(t("profiler.no_frames")).color(theme::TEXT_DIM)));
            return;
        }
        if report.timer_overhead > Duration::ZERO {
            let ms = report.timer_overhead_per_frame().as_secs_f64() * 1000.0;
            ui.label(RichText::new(tf("profiler.overhead", &[("ms", &format!("{:.4}", ms))])).small().color(theme::TEXT_DIM));
        }
        ui.add_space(4.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("profiler-table").num_columns(5).spacing([14.0, 3.0]).striped(true).show(ui, |ui| {
                for head in ["profiler.system", "profiler.calls", "profiler.mean", "profiler.last", "profiler.share"] {
                    ui.label(RichText::new(t(head)).small().color(theme::TEXT_DIM));
                }
                ui.end_row();
                for row in &self.rows {
                    ui.label(RichText::new(row.name).monospace());
                    ui.label(RichText::new(&row.calls).monospace());
                    ui.label(RichText::new(&row.mean_ms).monospace());
                    ui.label(RichText::new(&row.last_ms).monospace());
                    ui.label(RichText::new(&row.share).monospace());
                    ui.end_row();
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::Phase;

    /// Two 10 ms frames (the mean frame time is 10 ms), with three phases that ran.
    fn profile() -> FrameProfile {
        let mut profile = FrameProfile::new();
        profile.set_enabled(true);
        profile.record_frame(Duration::from_millis(12));
        profile.record_frame(Duration::from_millis(8));
        profile.record_duration(Phase::Physics, Duration::from_millis(3));
        profile.record_duration(Phase::Scripts, Duration::from_millis(5));
        profile.record_duration(Phase::Input, Duration::from_millis(1));
        profile
    }

    #[test]
    fn rows_are_sorted_by_mean_and_formatted_like_the_cli() {
        let report = profile().report();
        let table = rows(&report);
        assert_eq!(table.len(), Phase::COUNT, "one row per phase, including the ones that did not run");
        assert_eq!(table[0].name, "scripts");
        assert_eq!(table[1].name, "physics");
        assert_eq!(table[2].name, "input");
        assert_eq!(table[0].calls, "1");
        assert_eq!(table[0].mean_ms, "5.000");
        assert_eq!(table[0].last_ms, "5.000");
        assert_eq!(table[0].share, "50.0%", "5 ms of a 10 ms mean frame");
        assert_eq!(table[1].share, "30.0%");
        assert_eq!(table[2].share, "10.0%");
        assert_eq!(table[3].share, "0.0%");

        // The panel sorts whatever order the report holds, so a different report order still shows the heaviest first.
        let mut reversed = report.clone();
        reversed.systems.reverse();
        assert_eq!(rows(&reversed)[0].name, "scripts");
    }

    #[test]
    fn the_panel_turns_timing_on_when_opened_and_a_new_play_drops_the_old_report() {
        let mut panel = ProfilerPanel::new();
        assert!(!panel.wants_profiling(), "a closed panel costs the game nothing");
        panel.set_visible(true);
        assert!(panel.wants_profiling());

        let profile = profile();
        let now = Instant::now();
        panel.observe(Some(&profile), GameRun::Playing, now);
        assert_eq!(panel.report().expect("a report").frames, 2);

        // Play starts another run: the numbers of the previous one are gone, the open panel keeps timing.
        panel.on_play();
        assert!(panel.report().is_none());
        assert!(panel.wants_profiling());
        panel.set_visible(false);
        assert!(!panel.wants_profiling());
    }

    #[test]
    fn a_stopped_game_keeps_the_last_report() {
        let mut panel = ProfilerPanel::new();
        panel.set_visible(true);
        let profile = profile();
        let now = Instant::now();
        panel.observe(Some(&profile), GameRun::Playing, now);
        assert_eq!(panel.report().expect("a report").frames, 2);

        // Paused: no completed frame since the read, so the last one stays.
        panel.observe(Some(&profile), GameRun::Paused, now + REFRESH);
        assert_eq!(panel.run(), GameRun::Paused);
        assert_eq!(panel.report().expect("a report").frames, 2);

        // Stopped: the world is replaced by the edit preview, which measures nothing.
        panel.observe(None, GameRun::Stopped, now + REFRESH);
        assert_eq!(panel.run(), GameRun::Stopped);
        let report = panel.report().expect("the last report stays instead of zeros");
        assert_eq!(report.frames, 2);
        assert_eq!(report.systems[0].name, "scripts");
    }

    #[test]
    fn reports_are_read_at_a_human_pace_not_once_per_editor_frame() {
        let mut panel = ProfilerPanel::new();
        panel.set_visible(true);
        let start = Instant::now();
        let mut profile = FrameProfile::new();
        profile.set_enabled(true);
        profile.record_frame(Duration::from_millis(10));
        panel.observe(Some(&profile), GameRun::Playing, start);
        assert_eq!(panel.report().expect("a report").frames, 1);

        // A new frame arrived, but the last report is young: no second allocation.
        profile.record_frame(Duration::from_millis(10));
        panel.observe(Some(&profile), GameRun::Playing, start + REFRESH / 2);
        assert_eq!(panel.report().expect("a report").frames, 1);

        panel.observe(Some(&profile), GameRun::Playing, start + REFRESH);
        assert_eq!(panel.report().expect("a report").frames, 2);
    }
}
