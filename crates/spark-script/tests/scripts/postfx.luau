-- Built-in post effects on `graphics`: nil/false = off, true = defaults, table = settings.
local function fails(f, needle)
    local ok, err = pcall(f)
    assert(not ok, "expected an error")
    if needle then
        assert(string.find(tostring(err), needle, 1, true), tostring(err))
    end
end

function start()
    -- everything off by default, tonemapping included (no change to existing games)
    assert(graphics.tonemap == "off")
    assert(graphics.bloom == nil and graphics.vignette == nil and graphics.fxaa == false)

    graphics.tonemap = "aces"
    assert(graphics.tonemap == "aces")
    fails(function() graphics.tonemap = "acse" end, "unknown 'acse'")

    -- debug views of the default surface shader; ssr and clear coat values are clamped
    assert(graphics.debug_view == "off")
    graphics.debug_view = "normals"
    assert(graphics.debug_view == "normals")
    fails(function() graphics.debug_view = "normal" end, "unknown 'normal'")
    graphics.debug_view = "off"

    -- decals: add, remove, the oldest goes at the limit, unknown options are errors
    local d = decals.add({ position = vec3(0, 0, 0), size = 2, color = "red" })
    assert(d.alive and decals.count() == 1)
    assert(d:remove() and not d.alive and not d:remove(), "removing twice is not an error")
    fails(function() decals.add({ position = vec3(0, 0, 0), colour = "red" }) end, "unknown option 'colour'")
    fails(function() decals.add({ size = 1 }) end, "`position` is required")
    fails(function() decals.add({ position = vec3(0, 0, 0), normal = vec3(0, 0, 0) }) end, "must not be zero")
    local first = decals.add({ position = vec3(0, 0, 0) })
    for _ = 1, decals.max do
        decals.add({ position = vec3(1, 0, 0) })
    end
    assert(decals.count() == decals.max and not first.alive, "the oldest decal made room")
    decals.clear()
    assert(decals.count() == 0)
    graphics.ssr = 3
    assert(graphics.ssr == 1)
    graphics.fog_falloff = -3
    assert(graphics.fog_falloff == 0, "a negative falloff is no height fog")
    graphics.contact_shadows = 2
    assert(graphics.contact_shadows == 1, "contact shadows are clamped")
    graphics.ssgi = -1
    graphics.ssgi_distance = 0
    assert(graphics.ssgi == 0 and math.abs(graphics.ssgi_distance - 0.1) < 1e-6, "ssgi values are clamped")
    -- irradiance probes: off by default, `true` gives the documented defaults, a table overrides keys
    assert(graphics.gi_probes == nil)
    graphics.gi_probes = true
    local gp = graphics.gi_probes
    assert(type(gp) == "table" and gp.spacing == 2 and gp.strength == 1 and gp.auto == false)
    assert(gp.min.x == -16 and gp.max.y == 16, "default volume")
    graphics.gi_probes = { auto = true, spacing = 3, strength = 0.5, min = vec3(-2, 0, -2) }
    gp = graphics.gi_probes
    assert(gp.auto == true and gp.spacing == 3 and gp.strength == 0.5 and gp.min.z == -2)
    fails(function() graphics.gi_probes = { spacing = "big" } end, "graphics.gi_probes.spacing")
    fails(function() graphics.gi_probes = { spacing = 0 } end, "graphics.gi_probes.spacing")
    fails(function() graphics.gi_probes = { spacing = 100 } end, "graphics.gi_probes.spacing")
    fails(function() graphics.gi_probes = { strength = -1 } end, "graphics.gi_probes.strength")
    fails(function() graphics.gi_probes = { strength = 2 } end, "graphics.gi_probes.strength")
    fails(function() graphics.gi_probes = { min = vec3(4, 6, 4), max = vec3(-4, -1, -4) } end, "graphics.gi_probes: min")
    assert(graphics.gi_probes.auto == true, "a rejected setting leaves the old one in place")
    graphics.gi_probes = false
    assert(graphics.gi_probes == nil)
    local coat = Material.pbr("red"):with_clearcoat(2)
    local cloth = Material.pbr("blue"):with_sheen(3)
    assert(cloth.sheen == 1 and math.abs(cloth.sheen_roughness - 0.5) < 1e-6 and cloth.pbr)
    assert(coat.clearcoat == 1 and math.abs(coat.clearcoat_roughness - 0.05) < 1e-6)

    graphics.bloom = true
    local b = graphics.bloom
    assert(type(b) == "table" and b.strength > 0 and b.threshold > 0, "true gives defaults")

    graphics.bloom = { strength = 2 }
    assert(graphics.bloom.strength == 2, "key set")
    assert(graphics.bloom.threshold == b.threshold, "missing keys keep defaults")

    graphics.ssao = { samples = 1000.4 }
    assert(graphics.ssao.samples == 64, "sample counts are clamped")

    graphics.color_grading = { gain = vec3(1, 0.9, 0.8), lift = { 0, 0, 0.05 } }
    local cg = graphics.color_grading
    assert(cg.gain.y > 0.89 and cg.gain.y < 0.91 and cg.lift.z > 0.04, "vec3 settings")
    assert(cg.exposure == 1 and cg.saturation == 1, "neutral defaults")

    graphics.vignette = { color = Color.RED, strength = 0.7 }
    assert(graphics.vignette.color == Color.RED)

    graphics.chromatic_aberration = { radial = false }
    assert(graphics.chromatic_aberration.radial == false)

    graphics.fxaa = true
    assert(graphics.fxaa == true)

    -- mistakes are errors instead of silently ignored settings
    fails(function() graphics.bloom = { strenght = 1 } end, "unknown setting 'strenght'")
    fails(function() graphics.bloom = { strength = "big" } end, "graphics.bloom.strength")
    fails(function() graphics.dof = 5 end, "expected a table")
    fails(function() graphics.vignette = { color = true } end, "graphics.vignette.color")

    graphics.bloom = false
    assert(graphics.bloom == nil)
    graphics.vignette = nil
    assert(graphics.vignette == nil)
    quit()
end
