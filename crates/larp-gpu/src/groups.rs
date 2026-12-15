//! Groups of the title's work by its programs' names (`tic-87ed`): the dev
//! console (`larp_hle::devcon`) turns a group off, runs it every Nth frame
//! or shades its draws at a coarser rate, and the performance panel shows
//! each group's card time (`crate::cardzones`, group timing).
//!
//! A pipeline's group is the first in [`GROUPS`] whose words one of its
//! programs' names holds. The culling chain (`crate::cullfirst`) is never
//! skipped: its draws would read another frame's counts.

use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};

pub struct Group {
    pub key: &'static str,
    pub label: &'static str,
    pub color: [u8; 3],
    words: &'static [&'static str],
    /// Whether the console may turn it off.
    pub switchable: bool,
}

const fn g(
    key: &'static str,
    label: &'static str,
    color: [u8; 3],
    words: &'static [&'static str],
) -> Group {
    Group {
        key,
        label,
        color,
        words,
        switchable: true,
    }
}

pub const COUNT: usize = 17;
/// Culling and the depth pyramid.
pub const CULLING: u8 = 0;
/// The layer's own work (upscaling, structure builds, uploads).
pub const OURS: u8 = 15;
/// What no group's words match.
pub const OTHER: u8 = 16;

pub static GROUPS: [Group; COUNT] = [
    Group {
        key: "culling",
        label: "culling",
        color: [150, 150, 150],
        words: &[
            "DepthPyramid",
            "DownsampleMinDepth",
            "HiZ",
            "Hiz",
            "Cull",
            "CS_Visibility",
        ],
        switchable: false,
    },
    g("shadows", "shadows", [90, 110, 220], &["Shadow"]),
    g(
        "rtgi",
        "ray-traced light",
        [240, 200, 40],
        &[
            "ScreenProbe",
            "Raytrac",
            "RayBin",
            "TraceRay",
            "Irradiance",
            "FinalGather",
            "Gather_Classified",
            "Raymarch",
            "GatherAlpha",
            "Disocclusion",
            "RaytracingResolve",
            "ShaderBin",
            "ScreenSpaceRadiance",
            "BentCone",
            "Primary_Shade",
        ],
    ),
    g(
        "lighting",
        "lighting",
        [250, 140, 60],
        &[
            "TiledLighting",
            "ApplyCombined",
            "light_proxy",
            "Light",
            "MaterialMask",
            "MaterialTiles",
            "GBufFixup",
            "DepthProcessing",
            "Diffusion",
        ],
    ),
    g(
        "water",
        "water",
        [40, 170, 230],
        &["Water", "Ocean", "River", "Wave", "Caustic"],
    ),
    g(
        "sky",
        "sky & fog",
        [140, 200, 255],
        &["Sky", "Cloud", "Fog", "Volum", "InScatter", "Atmos", "Haze"],
    ),
    g(
        "particles",
        "particles",
        [230, 90, 200],
        &[
            "Particle", "Ptfx", "Spark", "Smoke", "Fire", "Rain", "Snow", "Debris",
        ],
    ),
    g(
        "post",
        "post-process",
        [200, 120, 255],
        &[
            "Temporal",
            "DOF",
            "Bloom",
            "Lumin",
            "Tonemap",
            "Composite",
            "Exposure",
            "FXAA",
            "Sharpen",
            "Blur",
            "Motion",
            "screenTransformFSQ",
            "Histogram",
            "Lens",
            "Velocity",
            "Downsample",
            "Upsample",
        ],
    ),
    g(
        "distant",
        "far stand-ins",
        [40, 130, 70],
        &["Octa", "SLOD", "Slod", "Imposter", "Impostor"],
    ),
    g(
        "foliage",
        "foliage",
        [70, 200, 90],
        &[
            "Foliage", "Grass", "Tree", "Leaf", "Leaves", "Bush", "Plant",
        ],
    ),
    g(
        "people",
        "people, animals",
        [240, 110, 110],
        &["Skin", "Ped", "Hair", "Fur", "Strand", "Cloth", "Eye"],
    ),
    g(
        "vehicles",
        "vehicles",
        [220, 220, 220],
        &["Vehicle", "Wheel", "Tyre", "Tire"],
    ),
    g(
        "terrain",
        "terrain",
        [170, 120, 70],
        &["Terrain", "DeepSurface", "Heightmap"],
    ),
    g(
        "decals",
        "decals",
        [190, 160, 110],
        &["Decal", "Weathering", "Puddle", "Disturber"],
    ),
    g(
        "objects",
        "objects",
        [110, 180, 180],
        &[
            "Transform",
            "Deferred",
            "GBuffer",
            "Prop",
            "VBuffer",
            "Glass",
            "Depth",
            "Textured",
        ],
    ),
    Group {
        key: "ours",
        label: "ours (layer)",
        color: [255, 255, 255],
        words: &[],
        switchable: false,
    },
    Group {
        key: "other",
        label: "other",
        color: [100, 100, 120],
        words: &[],
        switchable: true,
    },
];

/// The group of a pipeline with programs named `names` (bare names, any order).
pub(crate) fn of_names<'a>(names: impl Iterator<Item = &'a str> + Clone) -> u8 {
    GROUPS
        .iter()
        .position(|group| {
            names
                .clone()
                .any(|name| group.words.iter().any(|w| name.contains(w)))
        })
        .map_or(OTHER, |i| i as u8)
}

/// The group of a pipeline of `shaders`.
pub(crate) fn of_shaders(shaders: &[std::sync::Arc<crate::pipeline::Shader>]) -> u8 {
    if shaders.iter().any(|s| s.cull) {
        return CULLING;
    }
    of_names(shaders.iter().filter_map(|s| s.name.as_deref()))
}

/// The group of host pipeline `p`.
#[inline(always)]
pub(crate) fn of_host(p: &crate::pipeline::host::HostPipeline) -> u8 {
    *p.group.get_or_init(|| {
        let shaders: Vec<_> = p
            .stages
            .iter()
            .map(|s| std::sync::Arc::clone(&s.shader))
            .collect();
        of_shaders(&shaders)
    })
}

/// A group by its key or a prefix of it.
pub fn find(key: &str) -> Option<u8> {
    let key = key.to_ascii_lowercase();
    GROUPS
        .iter()
        .position(|g| g.key == key)
        .or_else(|| GROUPS.iter().position(|g| g.key.starts_with(&key)))
        .map(|i| i as u8)
}

/// Groups turned off, a bit each.
static OFF: AtomicU32 = AtomicU32::new(0);
/// Each group runs once in this many frames (0 and 1: every frame).
static EVERY: [AtomicU8; COUNT] = [const { AtomicU8::new(1) }; COUNT];
/// Each group's draws' shading rate: 0 1x1, 1 1x2, 2 2x1, 3 2x2.
static RATE: [AtomicU8; COUNT] = [const { AtomicU8::new(0) }; COUNT];
/// Name patterns turned off (lower case).
static PATTERNS: RwLock<Vec<String>> = RwLock::new(Vec::new());
/// Changes with every change of [`PATTERNS`]; a pipeline's cached verdict
/// holds the one it was made under.
static GENERATION: AtomicU32 = AtomicU32::new(1);
/// Whether anything is off or thinned: the one load a draw makes otherwise.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Whether a rate other than 1x1 was ever asked for.
static RATES: AtomicBool = AtomicBool::new(false);
static FRAME: AtomicU64 = AtomicU64::new(0);

/// At each frame presented.
pub(crate) fn frame() {
    FRAME.fetch_add(1, Relaxed);
}

fn refresh() {
    let any = OFF.load(Relaxed) != 0
        || EVERY.iter().any(|e| e.load(Relaxed) > 1)
        || !PATTERNS
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty();
    ACTIVE.store(any, Relaxed);
}

#[inline(always)]
pub(crate) fn active() -> bool {
    ACTIVE.load(Relaxed)
}

/// Turns group `group` off or back on; false if it may not be.
pub fn set_off(group: u8, off: bool) -> bool {
    let Some(g) = GROUPS.get(usize::from(group)) else {
        return false;
    };
    if !g.switchable && off {
        return false;
    }
    if off {
        OFF.fetch_or(1 << group, Relaxed);
    } else {
        OFF.fetch_and(!(1 << group), Relaxed);
    }
    refresh();
    true
}

pub fn is_off(group: u8) -> bool {
    OFF.load(Relaxed) & (1 << group) != 0
}

/// Group `group` runs once in `n` frames (1: every frame).
pub fn set_every(group: u8, n: u8) -> bool {
    let Some(g) = GROUPS.get(usize::from(group)) else {
        return false;
    };
    if !g.switchable && n > 1 {
        return false;
    }
    EVERY[usize::from(group)].store(n.max(1), Relaxed);
    refresh();
    true
}

pub fn every(group: u8) -> u8 {
    EVERY
        .get(usize::from(group))
        .map_or(1, |e| e.load(Relaxed).max(1))
}

/// Shading rates by name, in [`RATE`]'s order.
pub const RATE_NAMES: [&str; 4] = ["1x1", "1x2", "2x1", "2x2"];

pub fn set_rate(group: u8, rate: u8) -> bool {
    if usize::from(group) >= COUNT || usize::from(rate) >= RATE_NAMES.len() {
        return false;
    }
    RATE[usize::from(group)].store(rate, Relaxed);
    if rate != 0 {
        RATES.store(true, Relaxed);
    }
    true
}

pub fn rate(group: u8) -> u8 {
    RATE.get(usize::from(group)).map_or(0, |r| r.load(Relaxed))
}

/// Programs whose names hold `pattern` (any case) are off, or back on.
pub fn set_pattern(pattern: &str, off: bool) {
    let pattern = pattern.to_ascii_lowercase();
    let mut p = PATTERNS.write().unwrap_or_else(|e| e.into_inner());
    p.retain(|q| *q != pattern);
    if off {
        p.push(pattern);
    }
    drop(p);
    GENERATION.fetch_add(1, Relaxed);
    refresh();
}

pub fn patterns() -> Vec<String> {
    PATTERNS.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Everything back on, every frame, at 1x1.
pub fn reset() {
    OFF.store(0, Relaxed);
    EVERY.iter().for_each(|e| e.store(1, Relaxed));
    RATE.iter().for_each(|r| r.store(0, Relaxed));
    PATTERNS.write().unwrap_or_else(|e| e.into_inner()).clear();
    GENERATION.fetch_add(1, Relaxed);
    refresh();
}

/// Whether a draw or dispatch of a pipeline of group `group` and `shaders`
/// is left out this frame; `verdict` is the pipeline's cache of its
/// patterns' verdict (generation << 1 | off). Only while [`active`].
pub(crate) fn skips(
    group: u8,
    verdict: &AtomicU32,
    shaders: &[std::sync::Arc<crate::pipeline::Shader>],
) -> bool {
    if group == CULLING || shaders.iter().any(|s| s.cull) {
        return false;
    }
    if is_off(group) {
        return true;
    }
    let n = u64::from(every(group));
    if n > 1 && FRAME.load(Relaxed) % n != 0 {
        return true;
    }
    let generation = GENERATION.load(Relaxed);
    let cached = verdict.load(Relaxed);
    if cached >> 1 == generation {
        return cached & 1 != 0;
    }
    let patterns = PATTERNS.read().unwrap_or_else(|e| e.into_inner());
    let off = !patterns.is_empty()
        && shaders
            .iter()
            .filter_map(|s| s.name.as_deref())
            .any(|name| {
                let name = name.to_ascii_lowercase();
                patterns.iter().any(|p| name.contains(p.as_str()))
            });
    verdict.store(generation << 1 | u32::from(off), Relaxed);
    off
}

/// Before a draw of a pipeline of group `group` into `list`: the list's
/// shading rate made the group's.
#[inline(always)]
pub(crate) fn shade(list: &crate::host::HostList, group: u8) {
    if !RATES.load(Relaxed) {
        return;
    }
    let want = rate(group);
    if list.rate.swap(want, Relaxed) == want {
        return;
    }
    set_list_rate(&list.list, want);
}

#[cold]
fn set_list_rate(list: &windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList, rate: u8) {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::core::Interface;
    let value = match rate {
        1 => D3D12_SHADING_RATE_1X2,
        2 => D3D12_SHADING_RATE_2X1,
        3 => D3D12_SHADING_RATE_2X2,
        _ => D3D12_SHADING_RATE_1X1,
    };
    if let Ok(list5) = list.cast::<ID3D12GraphicsCommandList5>() {
        // SAFETY: an open list; no combiners (the rate alone).
        unsafe { list5.RSSetShadingRate(value, None) };
    }
}

/// Card time by group from the group timing (`crate::cardzones`), ms a
/// frame, as `f32` bits; and whether it is being measured.
static MS: [AtomicU32; COUNT] = [const { AtomicU32::new(0) }; COUNT];
static MEASURED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn set_times(ms: &[f64; COUNT]) {
    for (slot, v) in MS.iter().zip(ms) {
        slot.store((*v as f32).to_bits(), Relaxed);
    }
    MEASURED.fetch_add(1, Relaxed);
}

/// Each group's card ms a frame by the last group timing, and how many
/// timings there were (0: none yet).
pub fn times() -> ([f32; COUNT], u64) {
    (
        std::array::from_fn(|i| f32::from_bits(MS[i].load(Relaxed))),
        MEASURED.load(Relaxed),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fall_in_the_groups_the_timings_showed() {
        let of = |names: &[&str]| GROUPS[usize::from(of_names(names.iter().copied()))].key;
        assert_eq!(
            of(&[
                "MSNC_VS_PropFoliageSkinDeferred",
                "PS_PropFoliageDeferredTo_GBuffer"
            ]),
            "foliage"
        );
        assert_eq!(
            of(&[
                "MSNC_VS_CascadeShadows_drawskinnedTexture",
                "PS_CascadeShadows_texture"
            ]),
            "shadows"
        );
        assert_eq!(
            of(&["CS_ScreenProbes_TraceRays_RayBinning_BVH_Mixed_ShaderBinning_WithFar"]),
            "rtgi"
        );
        assert_eq!(
            of(&["VS_TiledLighting", "TL_PS_PBR_MATERIAL_STANDARD"]),
            "lighting"
        );
        assert_eq!(of(&["MS_VS_OctaSLODWind", "PS_OctaSLODReZ"]), "distant");
        assert_eq!(
            of(&[
                "MS_VS_TransformTerrainNormalTint",
                "PS_DeferredTexturedStdNC"
            ]),
            "terrain"
        );
        assert_eq!(
            of(&["MSNC_VS_TransformSkinD", "PS_DeferredTextured"]),
            "people"
        );
        assert_eq!(of(&["MS_VS_TransformD", "PS_DeferredTextured"]), "objects");
        assert_eq!(of(&["CS_BatchCullMeshlets"]), "culling");
        assert_eq!(of(&["CS_Something"]), "other");
        assert_eq!(find("fol"), Some(9));
        assert_eq!(GROUPS[usize::from(OURS)].key, "ours");
        assert_eq!(GROUPS[usize::from(OTHER)].key, "other");
    }
}
