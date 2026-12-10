//! Frame-time accounting for `spark run --bench` and `spark report`: one implementation, so both print the same
//! object with the same numbers.

use std::time::Duration;

use serde_json::{Value, json};
use spark_render::{FrameStats, GpuInfo};

/// Frame times of a run, in milliseconds.
#[derive(Default)]
pub struct Bench {
    update: Vec<f64>,
    record: Vec<f64>,
    gpu: Vec<f64>,
}

impl Bench {
    /// One frame: game update, render recording and GPU time.
    pub fn add(&mut self, update: Duration, record: Duration, gpu: Duration) {
        for (list, d) in [(&mut self.update, update), (&mut self.record, record), (&mut self.gpu, gpu)] {
            list.push(finite(d.as_secs_f64() * 1000.0));
        }
    }

    /// The bench object. The first frames (a tenth, at least five) load things and are not counted in `update_ms` /
    /// `record_ms` / `gpu_ms` / `frame_ms`, while `all_frame_ms` and `all_update_ms` cover every frame.
    pub fn json(&self, gpu: &GpuInfo, stats: FrameStats, size: (u32, u32), objects: usize) -> Value {
        let skip = (self.update.len() / 10).max(5).min(self.update.len().saturating_sub(1));
        let total: Vec<f64> =
            self.update.iter().zip(&self.record).zip(&self.gpu).map(|((update, record), gpu)| finite(update + record + gpu)).collect();
        json!({
            "frames": self.update.len() - skip,
            "width": size.0,
            "height": size.1,
            "objects": objects,
            "draw_calls": stats.draw_calls,
            "culled": stats.culled,
            "instances": stats.instances,
            "occluded": stats.occluded,
            "gpu_culled": stats.gpu_culled,
            "gpu_visible": stats.gpu_visible,
            "lights_dropped": stats.lights_dropped,
            "cluster_overflow": stats.cluster_overflow,
            "clusters": stats.clusters,
            "triangles": stats.triangles,
            "canvas_draw_calls": stats.canvas_draw_calls,
            "canvas_quads": stats.canvas_quads,
            "update_ms": measure(&self.update[skip..]),
            "record_ms": measure(&self.record[skip..]),
            "gpu_ms": measure(&self.gpu[skip..]),
            "frame_ms": measure(&total[skip..]),
            "all_frame_ms": measure(&total),
            "all_update_ms": measure(&self.update),
            "total_frames": total.len(),
            "frames_over_60hz_budget": total.iter().filter(|&&ms| ms > 1000.0 / 60.0).count(),
            "gpu": gpu.to_string(),
        })
    }
}

/// The `stream` member of a bench/report: what `world.stream` did during the run. All zeros for a game that never
/// streamed a world (`active: false`).
pub fn stream_json(stats: &spark_core::StreamStats) -> Value {
    json!({
        "active": stats.active,
        "folder": stats.folder,
        "cell_size": round3(f64::from(stats.cell_size)),
        "radius": stats.radius,
        "budget": stats.budget,
        "cells_loaded": stats.cells_loaded,
        "cells_loading": stats.cells_loading,
        "cells_pending": stats.cells_pending,
        "loads": stats.loads,
        "unloads": stats.unloads,
        "errors": stats.errors,
        "max_cells_per_frame": stats.max_cells_per_frame,
    })
}

/// p50 / p95 / max of `values`: sorted, `at(q)` is `v[round((len-1)*q)]`, rounded to 3 decimals. An empty list is 0
/// (never a NaN).
pub fn percentiles(values: &[f64]) -> (f64, f64, f64) {
    let mut sorted: Vec<f64> = values.iter().map(|&v| finite(v)).collect();
    sorted.sort_by(f64::total_cmp);
    let at = |q: f64| sorted.get(((sorted.len().saturating_sub(1)) as f64 * q).round() as usize).copied().unwrap_or(0.0);
    (round3(at(0.5)), round3(at(0.95)), round3(at(1.0)))
}

fn measure(values: &[f64]) -> Value {
    let (p50, p95, max) = percentiles(values);
    json!({ "p50": number(p50), "p95": number(p95), "max": number(max) })
}

/// A JSON number that cannot be NaN or infinity (which the format cannot represent).
pub fn number(v: f64) -> Value {
    serde_json::Number::from_f64(finite(v)).map_or(Value::Null, Value::Number)
}

/// `v` with NaN and the infinities replaced by 0.
pub fn finite(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

/// `v` rounded to 3 decimals, finite.
pub fn round3(v: f64) -> f64 {
    finite((finite(v) * 1000.0).round() / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bench_skips_the_first_frames() {
        let mut b = Bench::default();
        for i in 0..20 {
            let ms = Duration::from_millis(if i < 5 { 1000 } else { 2 });
            b.add(ms, ms, ms);
        }
        let info = GpuInfo { name: "a\"b".into(), backend: "x".into(), device_type: "y".into(), driver: "z".into() };
        let stats = FrameStats {
            draw_calls: 3,
            culled: 13,
            instances: 41,
            occluded: 7,
            gpu_culled: 11,
            gpu_visible: 30,
            lights_dropped: 5,
            cluster_overflow: 8,
            clusters: 12,
            canvas_draw_calls: 2,
            canvas_quads: 9,
            ..Default::default()
        };
        let json: Value = serde_json::from_str(&b.json(&info, stats, (640, 360), 7).to_string()).unwrap();
        assert_eq!((json["frames"].as_u64(), json["objects"].as_u64()), (Some(15), Some(7)));
        assert_eq!((json["update_ms"]["max"].as_f64(), json["frame_ms"]["p50"].as_f64()), (Some(2.0), Some(6.0)));
        assert_eq!((json["instances"].as_u64(), json["occluded"].as_u64()), (Some(41), Some(7)), "{json}");
        assert_eq!(json["culled"].as_u64(), Some(13), "frustum culling is reported: {json}");
        assert_eq!((json["gpu_culled"].as_u64(), json["gpu_visible"].as_u64()), (Some(11), Some(30)), "{json}");
        assert_eq!(
            (json["lights_dropped"].as_u64(), json["cluster_overflow"].as_u64(), json["clusters"].as_u64()),
            (Some(5), Some(8), Some(12)),
            "{json}"
        );
        assert_eq!((json["canvas_draw_calls"].as_u64(), json["canvas_quads"].as_u64()), (Some(2), Some(9)), "{json}");
        assert!(json["gpu"].as_str().unwrap().contains("a\"b"), "a quote in the driver name is escaped, not dropped");
    }

    #[test]
    fn percentiles_are_finite_and_rounded() {
        assert_eq!(percentiles(&[]), (0.0, 0.0, 0.0));
        assert_eq!(percentiles(&[10.0, 1.0, 5.0]), (5.0, 10.0, 10.0));
        assert_eq!(percentiles(&[0.1234567]), (0.123, 0.123, 0.123));
        assert_eq!(percentiles(&[f64::NAN, 2.0, 4.0]), (2.0, 4.0, 4.0));
        assert_eq!(percentiles(&[f64::INFINITY, 1.0]), (1.0, 1.0, 1.0));
    }
}
