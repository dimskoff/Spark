//! Public information types: GPU description and per-frame statistics.

/// GPU / driver info.
#[derive(Clone, Debug)]
pub struct GpuInfo {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
}

impl std::fmt::Display for GpuInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}, {}, driver: {})", self.name, self.backend, self.device_type, self.driver)
    }
}

/// Numbers about the last rendered frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    pub draw_calls: u32,
    /// Objects skipped because they were outside the camera view (culling phase 1). Objects the previous frame's
    /// depth proved hidden are counted in `occluded` instead, never here.
    pub culled: u32,
    /// Objects rejected by culling phase 2: the previous frame's depth shows every tile they cover is nearer than
    /// them, so they were not drawn in the color pass. They keep casting into the sun cascades and the light cubes
    /// exactly as a frustum-culled caster does. 0 on the first frame, after a camera cut and when occlusion is off.
    pub occluded: u32,
    /// Instance records the color pass drew this frame (visible, not occluded, opaque or blended objects). Lower than
    /// the same scene with occlusion culling off is what phase 2 bought; the shadow passes are not counted here.
    pub instances: u32,
    /// Visible lights left out of the frame's light budget (`Light::MAX_VISIBLE`): 0 = all were sent.
    pub lights_dropped: u32,
    pub triangles: u64,
    pub internal_size: (u32, u32),
    /// Post passes run (0 = plain upscale).
    pub post_passes: u32,
}
