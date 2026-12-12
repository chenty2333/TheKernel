//! The namespace owns the real records and one strong root, not a shadow
//! table of IDs. A snapshot of the records need not keep a detached tree alive.

use alloc::vec::Vec;

use crate::{MountError, NamespaceGeneration, NamespaceId};

/// VFS-specific storage for one mount. Links are immutable while published.
pub trait MountNode {
    type Root;
    fn links(&self) -> (u64, Option<u64>);
    fn retain_root(&self) -> Option<Self::Root>;
}

/// One published generation. The caller serializes access with its namespace
/// lock. Readers borrow records and the root from the same version.
pub struct MountTree<M: MountNode> {
    namespace: NamespaceId,
    generation: NamespaceGeneration,
    mounts: Vec<M>,
    root: M::Root,
}

/// A snapshot of publication authority, not a reference to a VFS object.
/// Preparation does not imply the revision is still current at commit.
#[derive(Clone, Copy)]
pub struct MountRevision {
    namespace: NamespaceId,
    generation: NamespaceGeneration,
}

impl MountRevision {
    pub fn prepare<M: MountNode>(self, mounts: Vec<M>) -> Result<PreparedMountTree<M>, MountError> {
        let mut next = MountTree::new(self.namespace, mounts)?;
        next.generation = self.generation.next()?;
        Ok(PreparedMountTree {
            expected: self.generation,
            next,
        })
    }
}

/// A fully validated replacement. Dropping it aborts without touching the
/// published generation or its root.
#[must_use]
pub struct PreparedMountTree<M: MountNode> {
    expected: NamespaceGeneration,
    next: MountTree<M>,
}

impl<M: MountNode> PreparedMountTree<M> {
    /// Read the validated records while staging the corresponding VFS changes.
    pub fn mounts(&self) -> &[M] {
        self.next.mounts()
    }
}

impl<M: MountNode> MountTree<M> {
    pub fn new(namespace: NamespaceId, mounts: Vec<M>) -> Result<Self, MountError> {
        let root = validate_links(&mounts, M::links)?
            .retain_root()
            .ok_or(MountError::RootRequired)?;
        Ok(Self {
            namespace,
            generation: NamespaceGeneration::initial(),
            mounts,
            root,
        })
    }

    pub fn generation(&self) -> NamespaceGeneration {
        self.generation
    }

    pub fn root(&self) -> &M::Root {
        &self.root
    }

    pub fn mounts(&self) -> &[M] {
        &self.mounts
    }

    /// Capture while copying the records. The namespace lock can be
    /// released before validating the private replacement.
    pub fn revision(&self) -> MountRevision {
        MountRevision {
            namespace: self.namespace,
            generation: self.generation,
        }
    }

    pub fn is_current(&self, prepared: &PreparedMountTree<M>) -> bool {
        self.namespace == prepared.next.namespace && self.generation == prepared.expected
    }

    /// Compare and replace under a single lock acquisition. Both outcomes
    /// return ownership so the caller can release VFS resources after unlock.
    pub fn commit(&mut self, prepared: PreparedMountTree<M>) -> Result<Self, PreparedMountTree<M>> {
        if !self.is_current(&prepared) {
            return Err(prepared);
        }
        Ok(core::mem::replace(self, prepared.next))
    }
}

/// Validate the stored graph directly, without allocating a parallel array of
/// planning entries. The planner uses the same rules for borrowed snapshots.
pub(super) fn validate_links<M>(
    mounts: &[M],
    links: impl Fn(&M) -> (u64, Option<u64>),
) -> Result<&M, MountError> {
    let mut root = None;
    let mut parent_first = true;
    for (index, mount) in mounts.iter().enumerate() {
        let (id, parent) = links(mount);
        if id == 0 || mounts[..index].iter().any(|m| links(m).0 == id) {
            return Err(MountError::InvalidTopology);
        }
        if let Some(parent) = parent {
            let position = mounts.iter().position(|m| links(m).0 == parent);
            let Some(position) = position.filter(|&p| p != index) else {
                return Err(MountError::InvalidTopology);
            };
            parent_first &= position < index;
        } else if root.replace(mount).is_some() {
            return Err(MountError::InvalidTopology);
        }
    }
    let root = root.ok_or(MountError::InvalidTopology)?;
    // When every link points backwards, the index strictly decreases at
    // each hop. No cycle is possible. Avoid walking every ancestor chain
    // again on ordinary parent-first snapshots.
    if parent_first {
        return Ok(root);
    }
    for mount in mounts {
        let mut cursor = links(mount).1;
        for _ in 0..mounts.len() {
            let Some(parent) = cursor else { break };
            let ancestor = mounts
                .iter()
                .find(|m| links(m).0 == parent)
                .ok_or(MountError::InvalidTopology)?;
            cursor = links(ancestor).1;
        }
        if cursor.is_some() {
            return Err(MountError::TopologyCycle);
        }
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use alloc::{
        sync::{Arc, Weak},
        vec,
    };

    use super::*;

    struct Node(u64, Option<u64>, Weak<u64>);

    impl MountNode for Node {
        type Root = Arc<u64>;
        fn links(&self) -> (u64, Option<u64>) {
            (self.0, self.1)
        }
        fn retain_root(&self) -> Option<Self::Root> {
            self.2.upgrade()
        }
    }

    fn tree(namespace: u64) -> MountTree<Node> {
        let root = Arc::new(1);
        MountTree::new(
            NamespaceId::new(namespace).unwrap(),
            vec![Node(1, None, Arc::downgrade(&root))],
        )
        .unwrap()
    }

    #[test]
    fn root_and_records_change_together_and_retired_root_outlives_swap() {
        let mut tree = tree(41);
        let old = Arc::downgrade(tree.root());
        let replacement = Arc::new(2);
        let next = tree
            .revision()
            .prepare(vec![
                Node(1, Some(2), old.clone()),
                Node(2, None, Arc::downgrade(&replacement)),
            ])
            .unwrap();
        drop(replacement);
        assert_eq!(**tree.root(), 1);
        assert_eq!(tree.mounts().len(), 1);
        let retired = tree.commit(next).ok().unwrap();
        assert_eq!(tree.generation().get(), 2);
        assert_eq!(**tree.root(), 2);
        assert_eq!(tree.mounts()[0].1, Some(2));
        assert!(old.upgrade().is_some());
        drop(retired);
        assert!(old.upgrade().is_none());
    }

    #[test]
    fn foreign_or_stale_publication_cannot_replace_live_root() {
        let mut first = tree(11);
        let mut other = tree(12);
        let candidate = Arc::new(3);
        let weak = Arc::downgrade(&candidate);
        let captured = first.revision();
        let receipt = captured.prepare(vec![Node(3, None, weak.clone())]).unwrap();
        drop(candidate);
        let receipt = other.commit(receipt).err().unwrap();
        assert_eq!(other.generation().get(), 1);
        let winner = first
            .revision()
            .prepare(vec![Node(1, None, Arc::downgrade(first.root()))])
            .unwrap();
        assert!(first.commit(winner).is_ok());
        // A writer can commit while an editor is still working on a
        // private snapshot. Late validation cannot refresh its authority.
        let late = captured
            .prepare(vec![Node(1, None, Arc::downgrade(first.root()))])
            .unwrap();
        assert!(first.commit(late).is_err());
        assert!(!first.is_current(&receipt));
        assert!(first.commit(receipt).is_err());
        assert!(weak.upgrade().is_none());
        assert_eq!(first.generation().get(), 2);
        assert_eq!(**first.root(), 1);
    }

    #[test]
    fn failed_preparation_preserves_generation_and_root() {
        let mut tree = tree(17);
        let root = || Node(1, None, Arc::downgrade(tree.root()));
        for invalid in [
            vec![],
            vec![root(), Node(2, None, Weak::new())],
            vec![root(), Node(1, Some(1), Weak::new())],
            vec![root(), Node(2, Some(3), Weak::new())],
            vec![root(), Node(0, Some(1), Weak::new())],
        ] {
            assert_eq!(
                tree.revision().prepare(invalid).err(),
                Some(MountError::InvalidTopology)
            );
        }
        assert_eq!(
            tree.revision()
                .prepare(vec![
                    root(),
                    Node(2, Some(3), Weak::new()),
                    Node(3, Some(2), Weak::new())
                ])
                .err(),
            Some(MountError::TopologyCycle)
        );
        assert_eq!(
            tree.revision()
                .prepare(vec![Node(2, None, Weak::new())])
                .err(),
            Some(MountError::RootRequired)
        );
        assert_eq!(tree.generation().get(), 1);
        tree.generation = NamespaceGeneration::from_raw(u64::MAX).unwrap();
        assert_eq!(
            tree.revision()
                .prepare(vec![Node(1, None, Arc::downgrade(tree.root()))])
                .err(),
            Some(MountError::GenerationExhausted)
        );
        assert_eq!(tree.generation().get(), u64::MAX);
        assert_eq!(**tree.root(), 1);
    }
}
