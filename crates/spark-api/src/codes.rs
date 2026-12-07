//! The registry of the `SPK-` codes an AI agent (or a person) sees.
//!
//! This module is the single source of truth for *what a code means* and *what to do about it*. The strings are the
//! ones the engine actually emits; `crates/spark-api/tests/codes.rs` scans the emitter sources and fails when a literal
//! is missing here, when a code is listed twice, or when a code here has no emitter. A code is therefore never
//! invented, duplicated or documented with the wrong fix.
//!
//! ## Range layout
//!
//! Codes are grouped by the surface that emits them. Existing numbers are never renumbered; a new code takes the next
//! free number in its range.
//!
//! | Range | Surface | Emitted by |
//! |---|---|---|
//! | `SPK-10xx` | runtime script | `spark_script::names::classify`, surfaced by `spark check`, `spark test` and object scripts |
//! | `SPK-11xx` | static analysis | `spark check` (syntax, `--types`, asset references and unknown API names) |
//! | `SPK-12xx` | scene load | `spark check` while loading every `.scene` / `.prefab` |
//! | `SPK-13xx` | packages | `spark check` and `spark test` (package health and `spark.lock`) |
//! | `SPK-14xx` | CLI tools | `spark logs` (`1401`), `spark state-diff` (`1402`) and `spark map` (`1403`) |
//! | `SPK-15xx` | render device | `spark_render::init` (the GPU is refused at startup) and `spark_render::resources` (a frame over the instance binding) |
//! | `SPK-<AREA>-<NAME>` | diagnose | `spark diagnose` findings (mnemonic, not numbered) |
//!
//! The runtime block is `10xx` because it is the original one; `11xx` onward were added later. Do not move it to `12xx`
//! just to match a diagram: a code means the same thing in every engine version that knows it.
//!
//! ## Order
//!
//! [`codes`] returns every code in one stable order: the numbered codes first (ascending), then the diagnose mnemonics
//! (alphabetical). [`lookup`] binary-searches that slice, so it allocates nothing.

use serde_json::{Value, json};

/// Where a code is emitted. The value in JSON is the lower-case name used by `spark schema`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Surface {
    /// A Luau error at run time (`SPK-10xx`).
    Runtime,
    /// A static finding of `spark check` (`SPK-11xx`).
    Check,
    /// A `.scene` or `.prefab` that cannot load (`SPK-12xx`).
    SceneLoad,
    /// Package health (`SPK-13xx`).
    Packages,
    /// A finding of `spark diagnose` (`SPK-<AREA>-<NAME>`).
    Diagnose,
    /// `spark logs` (`SPK-14xx`).
    Logs,
    /// `spark state-diff` (`SPK-14xx`).
    StateDiff,
    /// `spark map` (`SPK-14xx`).
    Map,
    /// GPU bring-up and per-frame render limits (`SPK-15xx`).
    Render,
}

impl Surface {
    /// The stable token `spark schema` prints for this surface.
    pub const fn as_str(self) -> &'static str {
        match self {
            Surface::Runtime => "runtime",
            Surface::Check => "check",
            Surface::SceneLoad => "scene-load",
            Surface::Packages => "packages",
            Surface::Diagnose => "diagnose",
            Surface::Logs => "logs",
            Surface::StateDiff => "state-diff",
            Surface::Map => "map",
            Surface::Render => "render",
        }
    }
}

macro_rules! define_codes {
    ($( $variant:ident => $code:literal, $surface:ident, $title:literal, $cause:literal, $fix:literal; )+) => {
        /// One stable Spark error code.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum SpkCode {
            $($variant),+
        }

        impl SpkCode {
            /// The literal an agent branches on, e.g. `SPK-1102`.
            pub const fn code(self) -> &'static str {
                match self {
                    $(Self::$variant => $code),+
                }
            }

            /// The surface that emits this code.
            pub const fn surface(self) -> Surface {
                match self {
                    $(Self::$variant => Surface::$surface),+
                }
            }

            /// A short name for a table or a tooltip.
            pub const fn title(self) -> &'static str {
                match self {
                    $(Self::$variant => $title),+
                }
            }

            /// What went wrong, in the words an agent can use to find the offending line.
            pub const fn cause(self) -> &'static str {
                match self {
                    $(Self::$variant => $cause),+
                }
            }

            /// What to do next. Every code has one; this is the part a caller acts on.
            pub const fn fix(self) -> &'static str {
                match self {
                    $(Self::$variant => $fix),+
                }
            }
        }

        const CODES: &[SpkCode] = &[$(SpkCode::$variant),+];
    };
}

define_codes! {
    ScriptOther => "SPK-1000", Runtime,
        "Unclassified script error",
        "A script error that matches no more specific code: indexing nil, division by zero, error(), or a failed assertion.",
        "Read the message and the first `file:line` in the traceback and fix that line; `spark check` reruns it headless.";

    UnknownGlobal => "SPK-1001", Runtime,
        "Unknown global",
        "A global is read before it is ever assigned, usually a typo or a missing `local`.",
        "Declare it (`local name = ...`) or assign it before the read; use the suggested name when the message has one.";

    UnknownCallback => "SPK-1002", Runtime,
        "Misspelled callback",
        "A callback uses another engine's spelling (`Update`, `fixedUpdate`, `draw2d`, `on_start`) instead of Spark's lowercase snake_case name.",
        "Rename it to `start`, `update`, `fixed_update`, `late_update` or `render`; object scripts use their own callback names.";

    UnknownEvent => "SPK-1003", Runtime,
        "Unknown built-in event",
        "`on`, `once` or `obj:on` names a near miss of a built-in event (`colision` instead of `collision`).",
        "Use the suggested built-in event; any other name is a custom event and is valid.";

    UnknownField => "SPK-1004", Runtime,
        "Unknown object field",
        "A read or write names a field that does not exist on that object, usually a typo or a field from another component.",
        "Use the suggested field; `spark schema` and `spark api show <field>` list the real fields.";

    ScriptTooLong => "SPK-1005", Runtime,
        "Script ran too long",
        "A callback or task ran for more than 5 seconds without returning, usually an infinite loop.",
        "Break the loop or yield: wrap long work in `task(function() ... end)` and call `wait()` inside it.";

    DestroyedObject => "SPK-1006", Runtime,
        "Destroyed object used",
        "An object handle is used after `destroy()` removed the object.",
        "Check `obj:exists()` before using the handle, and stop holding it after a destroy.";

    ReadonlyTable => "SPK-1007", Runtime,
        "Built-in table modified",
        "A write targets a read-only library or API table (`math.sin = nil`, `Mesh.cube = f`, `setmetatable(string, ...)`).",
        "Keep your data in your own table or local; Spark's libraries and API tables are read-only.";

    ScriptProp => "SPK-1008", Runtime,
        "Bad object-script prop",
        "A script prop is not declared in the module's `props`, has the wrong type, or is named like an Object member.",
        "Declare the prop and its default in `props`, pass the declared type, and rename a prop that collides with an Object field.";

    Syntax => "SPK-1100", Check,
        "Syntax error",
        "A `.luau` file does not compile, whether or not the run reaches it.",
        "Fix the reported file and line; `spark check` compiles every script, not just the ones the game requires.";

    Type => "SPK-1101", Check,
        "Type error",
        "`spark check --types` (luau-lsp against `docs/spark.d.luau`) reports a type mismatch or an undefined name.",
        "Follow the reported type; refresh the game's definitions with `spark docs .` if they are missing or stale.";

    ApiName => "SPK-1102", Check,
        "Unknown API name",
        "A script uses a `Namespace.member` or `:method()` that the API does not define, even in code no frame reaches.",
        "Use the suggested name; `spark api show <name>` and `spark schema` show the real API.";

    MissingAsset => "SPK-1103", Check,
        "Missing asset",
        "A string in a script, scene, prefab or manifest names an asset file that does not exist.",
        "Point it at the real file or use the suggested path; `spark assets --update` refreshes the registry after a rename.";

    SceneLoad => "SPK-1200", SceneLoad,
        "Scene or prefab cannot load",
        "A `.scene` or `.prefab` fails to parse, instantiate or resolve a nested prefab, model or script, even when the game does not use it.",
        "Open the reported file and line (the chain names each instance) and fix the bad value, override or reference.";

    Package => "SPK-1300", Packages,
        "Package out of sync",
        "A declared package is missing or differs from `spark.lock`, or an earlier install was interrupted.",
        "Run `spark install` to restore the locked packages, or `spark install --recover` after an interrupted operation; `spark packages` shows their health.";

    LogsNotGame => "SPK-1401", Logs,
        "Not a game folder (logs)",
        "`spark logs` was given a path without `main.luau` (a wrong path, or the game never ran).",
        "Pass the game folder that contains `main.luau`, then run the game or `spark check .` once so it writes logs.";

    StateDiffInput => "SPK-1402", StateDiff,
        "Bad state-diff input",
        "`spark state-diff` cannot read its input, it is not JSON, or it is not an `inspect --json` report (no `objects` array).",
        "Save both sides with `spark inspect . --json > state.json` at the frames you want and compare those files.";

    MapNotGame => "SPK-1403", Map,
        "Not a game folder (map)",
        "`spark map` was given a folder that does not exist, or one without `main.luau`.",
        "Pass the folder that contains `main.luau`, or create the game with `spark new NAME`.";

    DeviceRefused => "SPK-1501", Render,
        "GPU cannot run Spark",
        "The device grants fewer than 2 storage buffers per shader stage or less than 16 KiB per storage binding; the 3D pass binds the scene instance records and the light list, and Spark 1.0 has no WebGL2 or web fallback.",
        "Update the GPU driver, run on a desktop GPU (Windows with DirectX 12 or Vulkan), or run `spark diagnose` to see what this machine offers.";

    InstanceBudget => "SPK-1502", Render,
        "Frame exceeds the instance binding",
        "One frame needs more instance records (color, shadow cascade and light-cube passes share one buffer) than the single instance storage binding holds, so binding it would be a validation error that draws nothing reliable.",
        "Reduce the visible objects or the shadow casters (fewer shadow cascades or light shadows, a shorter shadow distance), then draw again; the message carries the granted and needed numbers.";

    CameraFov => "SPK-CAM-FOV", Diagnose,
        "Camera field of view is unusable",
        "`camera.fov` is 0, negative, 180 or more, so the projection cannot show the scene.",
        "Set `camera.fov` to a value between 1 and 179 degrees.";

    CameraOutside => "SPK-CAM-OUTSIDE", Diagnose,
        "Outside the camera view",
        "The object is visible and drawable but outside the camera frustum.",
        "Move it in front of the camera, or aim the camera at it (`spark inspect . --json` shows both transforms).";

    DuplicateNode => "SPK-DOC-DUP-NODE", Diagnose,
        "Duplicate persistent node id",
        "Two or more objects share the `node_id` a scene saves by, so edits overwrite each other.",
        "Give every object a unique node id (duplicate the scene through the editor rather than copying nodes by hand).";

    DrawsNothing => "SPK-DRAW-NOTHING", Diagnose,
        "Object draws nothing",
        "A visible object has no mesh, light or script and no children, so it cannot affect the picture.",
        "Give it a mesh or light, attach a script, or delete it.";

    MissingParent => "SPK-HIER-ORPHAN", Diagnose,
        "Parent is missing",
        "An object's `parent` names an id that is not in the scene.",
        "Clear the parent or recreate the missing parent object before relying on its world transform.";

    MeshWithoutBounds => "SPK-MESH-NO-BOUNDS", Diagnose,
        "Mesh has no bounds",
        "A mesh has no bounds, so `in_view` is unknown and frustum culling cannot work.",
        "Re-import the mesh, or use a primitive (`Mesh.cube`, `Mesh.sphere`, ...) that has bounds.";

    PhysicsIdle => "SPK-PHYS-IDLE", Diagnose,
        "Dynamic body never moves",
        "A dynamic body starts with zero velocity and has no script, so it only moves when something hits it.",
        "Add a script that applies force or impulse, or set an initial velocity, if it should move on its own.";

    NonFiniteTransform => "SPK-TRS-NONFINITE", Diagnose,
        "Non-finite transform",
        "`position` or `scale` is NaN or infinite, so the object cannot be saved or rendered.",
        "Reset the transform in the scene or guard the script math (division by zero, `sqrt` of a negative number).";

    ZeroScale => "SPK-TRS-ZERO-SCALE", Diagnose,
        "Zero scale collapses object",
        "At least one scale component is effectively zero, so the object collapses to nothing.",
        "Set every scale component away from zero (use 1.0 for the default size).";

    Hidden => "SPK-VIS-HIDDEN", Diagnose,
        "Object is hidden",
        "The object's `visible` is false; it is an error for a mesh or light and a note for an empty parent.",
        "Set `visible = true`, or remove the code or parent that hides it.";

    ParentHidden => "SPK-VIS-PARENT-HIDDEN", Diagnose,
        "A parent is hidden",
        "The object is visible, but an ancestor has `visible = false`, so it is culled.",
        "Make the hidden parent visible.";
}

/// Every code, in the stable order documented at the top of this module.
pub fn codes() -> &'static [SpkCode] {
    CODES
}

/// The code with this exact literal, or `None`. This never guesses a near miss: an unknown string is not a code.
pub fn lookup(code: &str) -> Option<SpkCode> {
    CODES.binary_search_by(|candidate| candidate.code().cmp(code)).ok().map(|index| CODES[index])
}

/// The `codes` section of `spark schema --json`: one object per code, in [`codes`] order.
///
/// ```text
/// [{"code":"SPK-1000","title":"...","surface":"runtime","cause":"...","fix":"..."}, ...]
/// ```
pub fn codes_json() -> Value {
    Value::Array(
        codes()
            .iter()
            .map(|code| {
                json!({
                    "code": code.code(),
                    "title": code.title(),
                    "surface": code.surface().as_str(),
                    "cause": code.cause(),
                    "fix": code.fix(),
                })
            })
            .collect(),
    )
}
