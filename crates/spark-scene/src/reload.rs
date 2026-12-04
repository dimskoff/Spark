//! Prefab reload: a prefab file that changed on disk updates every live instance that uses it, directly or through other
//! prefabs (a nested prefab is a dependency of every prefab that contains it, and of every scene that contains those).
//!
//! The files are watched by the [`FsLoader`] (it knows which files were read and their modification times). When one
//! changed, [`reload_prefabs`] finds the live instances whose prefab depends on it and replaces each one in place:
//!
//! 1. the instance and everything below it (children added to the instance included) is captured and collapsed against
//!    the *previous* versions of the files, which gives the instance node with exactly what differs from its prefab
//!    (overrides written in the scene and values changed at run time);
//! 2. that is expanded again against the new versions, so a nested prefab's new values show up and the overrides are
//!    applied on top of them;
//! 3. the old objects are deleted and the new ones created at the same place of the hierarchy, in one all-or-nothing
//!    step: an instance that cannot be rebuilt (an override names a node the new prefab no longer has, the new file is
//!    broken) keeps running as it was and the problem is reported.
//!
//! The objects of the instance are new objects (script handles to the old ones are dead, object scripts start again);
//! the node ids of the instance are the same.

use std::collections::{HashMap, HashSet};

use spark_core::doc::{FileKind, SceneFile, capture, instantiate_replacing_at};
use spark_core::{NodeId, World};

use crate::prefab::{FsLoader, PrefabSource, collapse, expand, normalize_path};

/// What [`reload_prefabs`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReloadReport {
    /// The prefab files that changed on disk and were read again.
    pub files: Vec<String>,
    /// The roots (node ids) of the live instances that were rebuilt.
    pub instances: Vec<NodeId>,
    /// Changes the files cannot hold, found while collapsing the old instances (see [`crate::Collapsed`]).
    pub warnings: Vec<String>,
    /// Files that cannot be read and instances that could not be rebuilt. The previous version keeps running.
    pub errors: Vec<String>,
}

impl ReloadReport {
    /// Nothing changed and nothing went wrong.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.errors.is_empty()
    }
}

/// Every prefab path `path` uses, directly or through other prefabs (normalized, `path` itself included). Files that
/// cannot be read end the walk there.
fn closure(source: &mut dyn PrefabSource, path: &str) -> HashSet<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut todo = vec![path.to_string()];
    while let Some(p) = todo.pop() {
        if !seen.insert(normalize_path(&p)) {
            continue;
        }
        if let Ok(file) = source.prefab(&p) {
            todo.extend(file.nodes.iter().filter_map(|n| n.prefab.clone()));
        }
    }
    seen
}

/// Looks for prefab files that changed since they were read; when there are some, rebuilds every live instance of
/// `world` that depends on them. Cheap when nothing changed (a `stat` per file read so far). See the module
/// documentation.
pub fn reload_prefabs(world: &mut World, loader: &mut FsLoader) -> ReloadReport {
    let mut report = ReloadReport::default();
    let refreshed = loader.refresh();
    report.errors.extend(refreshed.errors.iter().map(|(p, e)| format!("{p}: {e} (the previous version keeps running)")));
    if refreshed.changed.is_empty() {
        return report;
    }
    report.files = refreshed.changed.clone();
    let changed: HashSet<String> = refreshed.changed.iter().map(|p| normalize_path(p)).collect();

    // The live instances that use a changed file, in the version they were made from or in the new one.
    let live: Vec<(NodeId, String)> = world.prefab_instances().into_iter().map(|(r, i)| (r.clone(), i.path.clone())).collect();
    let mut affected: Vec<(NodeId, usize)> = Vec::new();
    for (root, path) in &live {
        let uses_new = closure(loader, path);
        let uses_old = closure(&mut loader.previous(), path);
        if uses_new.iter().chain(&uses_old).any(|p| changed.contains(p)) {
            let mut depth = 0;
            let mut cur = world.find_node(root);
            while let Some(o) = cur {
                depth += 1;
                cur = world.scene[o].parent();
            }
            affected.push((root.clone(), depth));
        }
    }
    // Outer instances first: rebuilding one rebuilds the instances added below it.
    affected.sort_by_key(|(_, depth)| *depth);

    let mut done: HashSet<NodeId> = HashSet::new();
    for (root, _) in affected {
        if done.contains(&root) {
            continue;
        }
        match rebuild(world, loader, &root) {
            Ok((below, warnings)) => {
                report.warnings.extend(warnings);
                report.instances.push(root);
                done.extend(below);
            }
            Err(e) => report.errors.push(format!("instance '{root}': {e} (it keeps running as it was)")),
        }
    }
    loader.forget_previous();
    report
}

/// Replaces the instance `root` and its subtree. Returns the node ids that were in the subtree.
fn rebuild(world: &mut World, loader: &mut FsLoader, root: &NodeId) -> Result<(Vec<NodeId>, Vec<String>), String> {
    let oid = world.find_node(root).ok_or_else(|| "it no longer exists".to_string())?;
    let index = match world.scene[oid].parent() {
        Some(p) => world.scene[p].child_ids().iter().position(|c| *c == oid),
        None => world.scene.root_index(oid),
    };

    // The subtree of the instance as a document, the instance's own parent cut off.
    let captured = capture(world);
    let mut children: HashMap<&NodeId, Vec<usize>> = HashMap::new();
    for (i, n) in captured.nodes.iter().enumerate() {
        if let Some(p) = &n.parent {
            children.entry(p).or_default().push(i);
        }
    }
    let start = captured.nodes.iter().position(|n| n.id == *root).ok_or_else(|| "it cannot be captured".to_string())?;
    let mut order = Vec::new();
    let mut stack = vec![start];
    while let Some(i) = stack.pop() {
        order.push(i);
        if let Some(kids) = children.get(&captured.nodes[i].id) {
            stack.extend(kids.iter().rev());
        }
    }
    let parent = captured.nodes[start].parent.clone();
    let mut sub = SceneFile::new(FileKind::Scene);
    sub.nodes = order.iter().map(|&i| captured.nodes[i].clone()).collect();
    sub.nodes[0].parent = None;
    let subtree: Vec<NodeId> = sub.nodes.iter().map(|n| n.id.clone()).collect();
    let gone: HashSet<&NodeId> = subtree.iter().collect();

    // What differs from the old prefab, then the same differences on the new one.
    let collapsed = collapse(&sub, &mut loader.previous()).map_err(|e| e.to_string())?;
    let expanded = {
        let w: &World = world;
        expand(&collapsed.file, loader, &|id| w.find_node(id).is_some() && !gone.contains(id)).map_err(|e| e.to_string())?
    };
    instantiate_replacing_at(&expanded, world, std::slice::from_ref(root), parent.as_ref(), index).map_err(|e| e.to_string())?;
    Ok((subtree, collapsed.warnings))
}
