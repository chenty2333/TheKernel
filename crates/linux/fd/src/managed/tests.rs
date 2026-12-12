use alloc::sync::Weak;
use core::sync::atomic::{AtomicBool, AtomicUsize};
use std::{sync::mpsc, time::Duration};

use super::*;
use crate::{DescriptorLifetime, DescriptorOwner, DescriptorPublication};

type Table = ManagedFdTable<Resources, 8>;
struct Resources;
struct Description {
    id: usize,
    lifetime: Mutex<DescriptorLifetime<AtomicUsize>>,
    retirements: AtomicUsize,
    opened: AtomicBool,
    flushes: AtomicUsize,
    reject_publication: AtomicBool,
    table: Mutex<Weak<Table>>,
}
type Publication = DescriptorPublication<Description>;

impl DescriptorOwner for Description {
    type Source = AtomicUsize;

    fn ofd_id(&self) -> crate::OfdId {
        crate::OfdId::new(self.id as u64).unwrap()
    }

    fn lock_lifetime(
        &self,
    ) -> impl core::ops::DerefMut<Target = DescriptorLifetime<Self::Source>> + '_ {
        self.lifetime.lock()
    }
    fn pre_close(&self) {
        assert!(self.lifetime.try_lock().is_some());
        if let Some(table) = self.table.lock().upgrade() {
            assert!(table.entries.try_write().is_some());
        }
        self.retirements.fetch_add(1, Ordering::SeqCst);
    }
    fn close_source(source: Arc<AtomicUsize>) {
        source.fetch_add(1, Ordering::SeqCst);
    }
}
impl Description {
    fn new(table: &Arc<Table>, id: usize) -> Arc<Self> {
        Arc::new(Self {
            id,
            lifetime: Mutex::new(DescriptorLifetime::default()),
            retirements: AtomicUsize::new(0),
            opened: AtomicBool::new(false),
            flushes: AtomicUsize::new(0),
            reject_publication: AtomicBool::new(false),
            table: Mutex::new(Arc::downgrade(table)),
        })
    }
    fn references(&self) -> usize {
        self.lifetime.lock().references()
    }
    fn pending(&self) -> usize {
        self.lifetime.lock().pending()
    }
    fn flushes(&self) -> usize {
        self.flushes.load(Ordering::SeqCst)
    }
}
impl FdLifecycle for Resources {
    type Description = Description;
    type DescriptionId = usize;
    type Publication = Publication;
    type Closed = Arc<Description>;
    type Detached = ();
    type TableCleanup = ();
    type File = Arc<Description>;
    type Error = FdTableError;
    fn map_error(error: FdTableError) -> FdTableError {
        error
    }
    fn invariant_error(error: FdTableError) {
        panic!("{error:?}");
    }
    fn new_description(file: Self::File) -> Result<Arc<Description>, FdTableError> {
        Ok(file)
    }
    fn description_id(description: &Arc<Description>) -> usize {
        description.id
    }
    fn begin_publication(description: &Arc<Description>) -> Result<Publication, FdTableError> {
        if description.reject_publication.load(Ordering::SeqCst) {
            return Err(FdTableError::NoMemory);
        }
        Publication::begin(description).map_err(|_| FdTableError::BadDescriptor)
    }
    fn commit_publication(publication: Publication) {
        publication.commit();
    }
    fn mark_open_committed(description: &Arc<Description>) {
        description.opened.store(true, Ordering::SeqCst);
    }
    fn descriptor_closed(description: &Arc<Description>) {
        if let Some(table) = description.table.lock().upgrade() {
            assert!(table.entries.try_write().is_some());
        }
        assert!(DescriptorLifetime::close(description.as_ref()));
    }
    fn flush_on_close(description: &Arc<Description>) {
        // A real callback may acquire file/subsystem locks. The table's write
        // lock must already be gone before any flush on every close path.
        if let Some(table) = description.table.lock().upgrade() {
            assert!(table.entries.try_read().is_some());
        }
        assert!(description.references() > 0);
        description.flushes.fetch_add(1, Ordering::SeqCst);
    }
    fn closed(description: Arc<Description>) -> Arc<Description> {
        description
    }
    fn closed_description(closed: &Arc<Description>) -> &Arc<Description> {
        closed
    }
    fn prepare_table_cleanup(_: FdTableId) -> Result<(), FdTableError> {
        Ok(())
    }
    fn publish_table_cleanup(_: ()) {}
    fn detach_watch(_: FdTableId, _: usize) -> Option<()> {
        None
    }
    fn release_description_locks(_: &Arc<Description>, _: FdTableId) {}
    fn release_table_locks(_: FdTableId) {}
    fn collect_cycles() {}
}

#[test]
fn reservation_and_prepared_drop_return_exact_slot_and_admission() {
    let table = Arc::new(Table::new().unwrap());
    let description = Description::new(&table, 1);
    let reservation = table.reserve(3, 4, true).unwrap();
    assert_eq!(reservation.fd(), 3);
    assert_eq!(
        table.reserve(3, 4, false).err(),
        Some(FdTableError::TableFull)
    );
    assert!(table.get_description(3).is_err());
    drop(reservation);
    let prepared = table
        .reserve(3, 4, true)
        .unwrap()
        .prepare_publication(description.clone())
        .unwrap();
    assert_eq!((description.pending(), description.references()), (1, 0));
    assert!(table.get_description(3).is_err());
    drop(prepared);
    assert_eq!((description.pending(), description.references()), (0, 0));
    assert_eq!(
        table
            .reserve(3, 4, true)
            .unwrap()
            .publish(description.clone())
            .unwrap(),
        3
    );
    assert!(table.get_cloexec(3).unwrap());
    assert!(description.opened.load(Ordering::SeqCst));
    drop(table.close(3).unwrap());
    assert_eq!((description.references(), description.flushes()), (0, 1));
}

#[test]
fn failed_admission_refunds_reservation_without_visible_descriptor() {
    let table = Arc::new(Table::new().unwrap());
    let description = Description::new(&table, 1);
    description.reject_publication.store(true, Ordering::SeqCst);
    assert_eq!(
        table
            .reserve(0, 1, false)
            .unwrap()
            .publish(description.clone()),
        Err(FdTableError::NoMemory)
    );
    assert_eq!((description.references(), description.pending()), (0, 0));
    assert!(table.try_fd_numbers().unwrap().is_empty());
    assert!(table.reserve(0, 1, false).is_ok());
}

#[test]
fn fork_failure_refunds_committed_prefix_without_flushing_live_parent() {
    let table = Arc::new(Table::new().unwrap());
    let first = Description::new(&table, 1);
    let second = Description::new(&table, 2);
    table.add_at_least(first.clone(), 0, 1, false).unwrap();
    table.add_at_least(second.clone(), 1, 2, false).unwrap();
    second.reject_publication.store(true, Ordering::SeqCst);
    assert_eq!(table.fork_copy().err().unwrap(), FdTableError::NoMemory);
    assert_eq!((first.references(), second.references()), (1, 1));
    assert_eq!((first.flushes(), second.flushes()), (0, 0));
    second.reject_publication.store(false, Ordering::SeqCst);
    let fork = table.fork_copy().unwrap();
    assert_ne!(table.id(), fork.id());
    assert!(Arc::ptr_eq(&fork.get_description(0).unwrap(), &first));
    assert_eq!((first.references(), second.references()), (2, 2));
    drop(fork);
    assert_eq!((first.references(), second.references()), (1, 1));
}

#[test]
fn replacement_and_close_retire_once_outside_table_lock() {
    let table = Arc::new(Table::new().unwrap());
    let first = Description::new(&table, 1);
    let second = Description::new(&table, 2);
    table.add_at_least(first.clone(), 0, 1, false).unwrap();
    table.add_at_least(second.clone(), 1, 2, false).unwrap();
    drop(table.dup_replace(0, 1, true).unwrap());
    assert_eq!(
        (first.references(), second.references(), second.flushes()),
        (2, 0, 1)
    );
    assert!(table.get_cloexec(1).unwrap());
    assert!(table.close_if_same(1, second.id).is_none());
    drop(table.close_if_same(1, first.id).unwrap());
    assert_eq!((first.references(), first.flushes()), (1, 1));
    drop(table.close_all().unwrap());
    assert_eq!((first.references(), first.flushes()), (0, 2));
}

#[test]
fn prepared_close_on_exec_covers_later_flags_and_descriptors() {
    let table = Arc::new(Table::new().unwrap());
    let first = Description::new(&table, 1);
    let second = Description::new(&table, 2);
    table.add_at_least(first.clone(), 0, 1, false).unwrap();
    let prepared = table.prepare_cloexec().unwrap();
    table.set_cloexec(0, true).unwrap();
    table.add_at_least(second.clone(), 1, 2, true).unwrap();
    prepared.commit();
    assert!(table.try_fd_numbers().unwrap().is_empty());
    assert_eq!((first.references(), second.references()), (0, 0));
    assert_eq!((first.flushes(), second.flushes()), (1, 1));
}

#[test]
fn prepared_commit_linearizes_after_inflight_cloexec_scan() {
    let table = Arc::new(Table::new().unwrap());
    let description = Description::new(&table, 1);
    let prepared = table
        .reserve(3, 4, true)
        .unwrap()
        .prepare_publication(description.clone())
        .unwrap();
    let mut entries = table.entries.write();
    let (started_tx, started_rx) = mpsc::channel();
    let (finished_tx, finished_rx) = mpsc::channel();
    let committer = std::thread::spawn(move || {
        started_tx.send(()).unwrap();
        finished_tx.send(prepared.commit()).unwrap();
    });
    started_rx.recv().unwrap();
    assert!(matches!(
        finished_rx.recv_timeout(Duration::from_millis(20)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    let mut removed = LinuxCloseBatch::try_with_capacity(1).unwrap();
    entries.close_on_exec(&mut removed).unwrap();
    assert!(removed.entries().is_empty());
    drop(entries);
    assert_eq!(finished_rx.recv().unwrap(), 3);
    committer.join().unwrap();
    assert!(Arc::ptr_eq(
        &table.get_description(3).unwrap(),
        &description
    ));
}

#[test]
fn prepared_commit_linearizes_after_inflight_fork_snapshot() {
    let table = Arc::new(Table::new().unwrap());
    let description = Description::new(&table, 1);
    let prepared = table
        .reserve(3, 4, true)
        .unwrap()
        .prepare_publication(description.clone())
        .unwrap();
    let entries = table.entries.read();
    let (started_tx, started_rx) = mpsc::channel();
    let (finished_tx, finished_rx) = mpsc::channel();
    let committer = std::thread::spawn(move || {
        started_tx.send(()).unwrap();
        finished_tx.send(prepared.commit()).unwrap();
    });
    started_rx.recv().unwrap();
    assert!(matches!(
        finished_rx.recv_timeout(Duration::from_millis(20)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    let fork = entries.fork_copy(allocate_fd_table_id().unwrap()).unwrap();
    assert!(fork.get(FdNumber::new(3)).is_err());
    drop(entries);
    assert_eq!(finished_rx.recv().unwrap(), 3);
    committer.join().unwrap();
    assert!(Arc::ptr_eq(
        &table.get_description(3).unwrap(),
        &description
    ));
}

#[test]
fn range_close_skips_pending_publications_and_outside_descriptors() {
    let table = Arc::new(Table::new().unwrap());
    let a = Description::new(&table, 1);
    let b = Description::new(&table, 2);
    let c = Description::new(&table, 3);
    table.add_at_least(a.clone(), 0, 8, false).unwrap();
    let pending = table.reserve(1, 8, false).unwrap();
    table.add_at_least(b.clone(), 2, 8, false).unwrap();
    table.add_at_least(c.clone(), 7, 8, true).unwrap();
    let pending = pending.prepare_publication(b.clone()).unwrap();
    table.close_range(1, 6);
    assert_eq!(b.flushes.load(Ordering::SeqCst), 1);
    assert_eq!(a.flushes.load(Ordering::SeqCst), 0);
    assert_eq!(c.flushes.load(Ordering::SeqCst), 0);
    assert_eq!(pending.commit(), 1);
    table.close_range(1, u32::MAX);
    assert_eq!(b.flushes.load(Ordering::SeqCst), 2);
    assert_eq!(c.flushes.load(Ordering::SeqCst), 1);
    assert_eq!(table.try_fd_numbers().unwrap(), [0]);
}

#[test]
fn prepared_rollback_retires_after_last_close_without_a_second_flush() {
    let table = Arc::new(Table::new().unwrap());
    let d = Description::new(&table, 1);
    table.add_at_least(d.clone(), 0, 1, false).unwrap();
    let pending = table
        .reserve(1, 2, false)
        .unwrap()
        .prepare_publication(d.clone())
        .unwrap();
    let source =
        DescriptorLifetime::try_close_source(d.as_ref(), (), || Ok(Arc::new(AtomicUsize::new(0))))
            .unwrap();
    drop(table.close(0).unwrap());
    assert_eq!(d.retirements.load(Ordering::SeqCst), 0);
    assert_eq!(source.load(Ordering::SeqCst), 0);
    drop(pending);
    assert_eq!(d.retirements.load(Ordering::SeqCst), 1);
    assert_eq!(d.flushes(), 1);
    assert_eq!(source.load(Ordering::SeqCst), 1);
    assert!(table.add_at_least(d.clone(), 0, 1, false).is_err());
    assert!(d.lifetime.lock().finish().is_none());
}

#[test]
fn rights_and_peek_outlive_sender_but_not_last_custody() {
    let table = Arc::new(Table::new().unwrap());
    let d = Description::new(&table, 1);
    table.add_at_least(d.clone(), 0, 1, false).unwrap();
    let graph = crate::ScmRightsGraph::new(2);
    let right = graph
        .admit(alloc::vec![table.get_description_for_scm(0).unwrap()])
        .unwrap();
    drop(table.close(0).unwrap());
    let peek = right.try_peek().unwrap();
    assert_eq!(d.references(), 0);
    peek.with_custodies(|rights| {
        table
            .add_at_least(rights[0].description().clone(), 1, 2, false)
            .unwrap();
    });
    drop(peek);
    drop(table.close(1).unwrap());
    assert_eq!(d.retirements.load(Ordering::SeqCst), 0);
    drop(right);
    assert_eq!(d.retirements.load(Ordering::SeqCst), 1);
    assert!(Publication::begin(&d).is_err());
}

#[test]
fn custody_is_bound_to_the_original_ofd_across_fd_reuse() {
    let table = Arc::new(Table::new().unwrap());
    let first = Description::new(&table, 1);
    let second = Description::new(&table, 2);
    let pending = table
        .reserve(0, 1, false)
        .unwrap()
        .prepare_publication(first.clone())
        .unwrap();
    assert!(table.get_description_for_scm(0).is_err());
    pending.commit();
    let old = table.get_description_for_scm(0).unwrap();
    drop(table.close(0).unwrap());
    assert!(table.get_description_for_scm(0).is_err());
    table.add_at_least(second.clone(), 0, 1, false).unwrap();
    let new = table.get_description_for_scm(0).unwrap();
    drop(table.close(0).unwrap());
    assert!(Arc::ptr_eq(old.description(), &first));
    assert!(Arc::ptr_eq(new.description(), &second));
    assert_eq!(
        (Arc::strong_count(&first), Arc::strong_count(&second)),
        (2, 2)
    );
    drop(old);
    assert_eq!(first.retirements.load(Ordering::SeqCst), 1);
    assert_eq!(second.retirements.load(Ordering::SeqCst), 0);
    drop(new);
    assert_eq!(second.retirements.load(Ordering::SeqCst), 1);
}

#[test]
fn close_and_competing_registration_during_source_allocation() {
    let table = Arc::new(Table::new().unwrap());
    let d = Description::new(&table, 1);
    table.add_at_least(d.clone(), 0, 1, false).unwrap();
    let winner = Arc::new(AtomicUsize::new(0));
    let source = DescriptorLifetime::try_close_source(d.as_ref(), (), || {
        DescriptorLifetime::try_close_source(d.as_ref(), (), || Ok(winner.clone()))?;
        Ok(Arc::new(AtomicUsize::new(0)))
    })
    .unwrap();
    assert!(Arc::ptr_eq(&source, &winner));
    drop(table.close(0).unwrap());
    assert_eq!(winner.load(Ordering::SeqCst), 1);

    let d = Description::new(&table, 2);
    table.add_at_least(d.clone(), 0, 1, false).unwrap();
    assert!(
        DescriptorLifetime::try_close_source(d.as_ref(), (), || {
            drop(table.close(0).unwrap());
            Ok(Arc::new(AtomicUsize::new(0)))
        })
        .is_err()
    );
    assert!(DescriptorLifetime::try_close_source(d.as_ref(), (), || unreachable!()).is_err());
    assert_eq!(d.retirements.load(Ordering::SeqCst), 1);
}

#[test]
fn failed_injection_defers_last_publication_refund_until_gate_release() {
    for target in [
        InstallTarget::Lowest {
            minimum: 0,
            limit: 1,
        },
        InstallTarget::Exact(FdNumber::new(0)),
    ] {
        let source = Arc::new(Table::new().unwrap());
        let target_files = Arc::new(Table::new().unwrap());
        let reserved = target_files.reserve(0, 1, false).unwrap();
        let description = Description::new(&source, 1);
        source
            .add_at_least(description.clone(), 0, 1, false)
            .unwrap();
        let (result, cleanup) = target_files.install_description(&description, target, false);
        assert!(matches!(
            result,
            Err(FdTableError::TableFull | FdTableError::Busy)
        ));
        drop(source.close(0).unwrap());
        assert_eq!((description.references(), description.pending()), (0, 1));
        assert_eq!(description.retirements.load(Ordering::SeqCst), 0);
        drop(cleanup);
        assert_eq!(description.pending(), 0);
        assert_eq!(description.retirements.load(Ordering::SeqCst), 1);
        assert_eq!(reserved.fd(), 0);
        assert!(target_files.get_description(0).is_err());
    }
}

#[test]
fn exact_injection_is_visible_before_displaced_listener_retires() {
    let table = Arc::new(Table::new().unwrap());
    let listener = Description::new(&table, 1);
    let source = Description::new(&table, 2);
    table.add_at_least(listener.clone(), 0, 1, false).unwrap();
    table.add_at_least(source.clone(), 1, 2, false).unwrap();

    let (result, cleanup) =
        table.install_description(&source, InstallTarget::Exact(FdNumber::new(0)), true);
    assert_eq!(result, Ok(0));
    assert!(Arc::ptr_eq(&table.get_description(0).unwrap(), &source));
    assert!(table.get_cloexec(0).unwrap());
    assert_eq!(source.references(), 2);
    assert_eq!(listener.flushes(), 0);
    assert_eq!(listener.retirements.load(Ordering::SeqCst), 0);
    drop(cleanup);
    assert_eq!(listener.flushes(), 1);
    assert_eq!(listener.retirements.load(Ordering::SeqCst), 1);
}

#[test]
fn exact_install_commits_a_fresh_open_only_on_success() {
    let table = Arc::new(Table::new().unwrap());
    let description = Description::new(&table, 1);
    let target = InstallTarget::Exact(FdNumber::new(3));
    let reservation = table.reserve(3, 4, false).unwrap();
    let (result, cleanup) = table.install_description(&description, target, false);
    assert_eq!(result, Err(FdTableError::Busy));
    drop(cleanup);
    assert!(!description.opened.load(Ordering::SeqCst));
    assert_eq!((description.pending(), description.references()), (0, 0));

    drop(reservation);
    let (result, cleanup) = table.install_description(&description, target, false);
    assert_eq!(result, Ok(3));
    assert!(description.opened.load(Ordering::SeqCst));
    assert_eq!((description.pending(), description.references()), (0, 1));
    assert!(Arc::ptr_eq(&table.get_description(3).unwrap(), &description));
    drop(cleanup);
    drop(table.close(3).unwrap());
    assert_eq!(description.retirements.load(Ordering::SeqCst), 1);
}
