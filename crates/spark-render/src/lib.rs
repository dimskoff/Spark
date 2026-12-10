//! Spark Engine - Rendering: wgpu backend (DX12 / Vulkan / Metal / OpenGL), custom WGSL shaders, screenshots.
//!
//! The renderer is a *view* of [`World`]: it uploads new assets automatically and draws the scene.
//! Games never touch GPU objects. Force a backend with the `WGPU_BACKEND` env var (`dx12`, `vulkan`, `gl`).
//!
//! Frame = scene pass at the internal resolution (surface shaders) -> 2D canvas "scene" layer -> post
//! passes (game shaders, or a plain upscale) -> 2D canvas "ui" layer -> window/screenshot.
//! The engine has no looks of its own; see `spark_core::shader`.
//!
//! Module map:
//! - `renderer`     - the [`Renderer`] type, window surface, device recovery, frame entry points
//! - `init`         - adapter / device selection, building the long-lived GPU resources
//! - `limits`       - the GPU capability profile (desktop vs limited limits and features) chosen from the adapter
//! - `assets`       - mesh / texture / cubemap upload
//! - `scene`        - 3D pass: culling, batching, shadow passes, main color pass
//! - `occlusion`    - culling phase 2: the previous frame's depth as a Hi-Z pyramid, reduced on the GPU and read back
//! - `lighting`     - light collection, sun and point-light shadow maps
//! - `scene_target` - scene color / depth targets, MSAA, sky pipeline
//! - `ibl`          - the scene sky prefiltered into irradiance / specular cubes and the BRDF LUT
//! - `gi_probes`    - diffuse irradiance probe grid (`graphics.gi_probes`): off-screen light bounce
//! - `probes`       - reflection probes: captures of the scene prefiltered into cube-array layers
//! - `pass_graph`   - the frame's passes as data: order, resources, lifetimes and per-pass timings
//! - `post`         - post chain and the final 2D "ui" layer
//! - `clusters`     - clustered lighting: the view-space grid a frame's lights are binned into (ADR 0012)
//! - `canvas`       - 2D canvas drawing
//! - `shaders`      - game / built-in shader modules and pipelines
//! - `capture`      - screenshots and frame readback
//! - `uniforms`, `consts`, `resources`, `stats`, `gpu_util`, `culling` - shared types and helpers
#![forbid(unsafe_code)]

mod assets;
mod canvas;
mod capture;
mod clusters;
mod consts;
mod culling;
mod decals;
mod exposure;
mod gi_probes;
mod gpu_cull;
mod gpu_util;
mod ibl;
mod init;
mod lighting;
mod limits;
mod mips;
mod occlusion;
mod pass_graph;
mod post;
mod probes;
mod renderer;
mod resources;
mod scene;
mod scene_target;
mod shaders;
mod skinning;
mod ssgi;
mod ssr;
mod stats;
mod transmission;
mod uniforms;

#[cfg(test)]
mod tests;

pub use limits::GpuProfile;
pub use renderer::Renderer;
pub use stats::{FrameStats, GpuInfo};
pub use wgpu;
