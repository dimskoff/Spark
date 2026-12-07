//! The scene editor: a `.scene` / `.prefab` file open as a document, edited through commands with undo.
//!
//! - [`document`] - the document: a headless world, the history, the selection, file I/O (no egui, fully tested)
//! - [`gizmo`] - move / rotate / scale handles as plain math: hit testing and drags (no egui, fully tested)
//! - [`live`] - the JSON form of applied commands for a running game (devtools protocol 4)
//! - [`hierarchy`], [`inspector`], [`view`] - the three panels (egui)
//!
//! Panels change the document directly (every change is a command with undo) and report everything else as
//! [`SceneEvent`]s, which the workspace handles after drawing.

pub mod document;
pub mod gizmo;
pub mod hierarchy;
pub mod inspector;
pub mod live;
mod prefab_history;
pub mod view;

use std::path::PathBuf;

use engine::NodeId;

/// What a scene panel asks the workspace to do.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneEvent {
    /// Show an error toast (a command was rejected, a file could not be read).
    Error(String),
    /// Show an info toast.
    Info(String),
    /// Move the scene view's camera to look at this node.
    Focus(NodeId),
    /// Open a project file in the editor (a script of a node, a prefab).
    OpenFile(PathBuf),
    /// Ask the workspace for a path, then save this node as a prefab.
    MakePrefab(NodeId),
}

/// Drag-and-drop payload: a project file dragged from the explorer (absolute path). Panels accept it with
/// `Response::dnd_release_payload::<AssetDrag>()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetDrag(pub PathBuf);
