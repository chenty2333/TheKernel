//! User I/O pin budgets, mapping identities and lineage range helpers.

// The component owns both the ledger implementation and its preparation
// algorithms. This adapter only translates component errors to kernel errno.
pub(super) use tk_linux_mm::topology::{
    MappingIdentityIndex, MappingIdentityMutation, MappingIdentityState,
    commit_mapping_identity_mutations, lineage_exactly_covers_range,
    lineage_is_contained_in_range, range_is_empty, range_is_fully_mapped,
    range_is_owned_by_lineage,
};

use super::*;
#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MappingIdentityEntry {
    pub(super) lineage: MappingLineage,
    pub(super) state: MappingIdentityState,
}
pub(super) fn topology_error(error: tk_linux_mm::topology::TopologyError) -> AxError {
    use tk_linux_mm::topology::TopologyError;
    match error {
        TopologyError::NoMemory => AxError::NoMemory,
        TopologyError::InvalidInput => AxError::InvalidInput,
        TopologyError::BadState => AxError::BadState,
        TopologyError::Policy(error) => mm_error(error),
    }
}
pub(super) fn mapping_identity(
    index: &MappingIdentityIndex,
    lineage: MappingLineage,
) -> AxResult<MappingIdentityState> {
    tk_linux_mm::topology::mapping_identity(index, lineage).map_err(topology_error)
}
pub(super) fn normalize_ranges(ranges: &[VirtAddrRange]) -> AxResult<Vec<VirtAddrRange>> {
    tk_linux_mm::topology::normalize_ranges(ranges).map_err(topology_error)
}
pub(super) fn projected_fragment_count_after_unmaps<
    B: memory_set::MappingBackend<Addr = VirtAddr>,
>(
    areas: &MemorySet<B>,
    ranges: &[VirtAddrRange],
) -> AxResult<usize> {
    tk_linux_mm::topology::projected_fragment_count_after_unmaps(areas, ranges)
        .map_err(topology_error)
}
pub(super) fn admit_staged_fragments_after_unmaps<
    B: memory_set::MappingBackend<Addr = VirtAddr>,
>(
    areas: &MemorySet<B>,
    ranges: &[VirtAddrRange],
    staged: usize,
    limit: usize,
) -> AxResult {
    tk_linux_mm::topology::admit_staged_fragments_after_unmaps(areas, ranges, staged, limit)
        .map_err(topology_error)
}
pub(super) fn prepare_mapping_generation_advances_for_range<
    B: memory_set::MappingBackend<Addr = VirtAddr>,
>(
    areas: &MemorySet<B>,
    identities: &MappingIdentityIndex,
    start: VirtAddr,
    size: usize,
) -> AxResult<Vec<MappingIdentityMutation>> {
    tk_linux_mm::topology::prepare_mapping_generation_advances_for_range(
        areas, identities, start, size,
    )
    .map_err(topology_error)
}
pub(super) fn prepare_unmap_mapping_mutations<B: memory_set::MappingBackend<Addr = VirtAddr>>(
    areas: &MemorySet<B>,
    identities: &MappingIdentityIndex,
    start: VirtAddr,
    size: usize,
) -> AxResult<Vec<MappingIdentityMutation>> {
    tk_linux_mm::topology::prepare_unmap_mapping_mutations(areas, identities, start, size)
        .map_err(topology_error)
}
pub(super) fn prepare_unmap_mapping_mutations_for_ranges<
    B: memory_set::MappingBackend<Addr = VirtAddr>,
>(
    areas: &MemorySet<B>,
    identities: &MappingIdentityIndex,
    ranges: &[VirtAddrRange],
) -> AxResult<Vec<MappingIdentityMutation>> {
    tk_linux_mm::topology::prepare_unmap_mapping_mutations_for_ranges(areas, identities, ranges)
        .map_err(topology_error)
}

pub(super) const USER_IO_PIN_MAX_TOKENS: u64 = 64;
pub(super) const USER_IO_PIN_MAX_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const USER_IO_PIN_MAX_PAGES: u64 = USER_IO_PIN_MAX_BYTES / PAGE_SIZE_4K as u64;
/// One PMD-sized anonymous promotion unit on x86_64.
///
/// Keep the eligibility test separate from the eventual page-table
/// transaction.  The latter may allocate and fail; this predicate must be a
/// side-effect-free proof that no VMA sidecar contract is crossed.
pub(crate) const COLLAPSE_2M_SIZE: usize = 2 * 1024 * 1024;

/// Linux MMF_DISABLE_THP state.  It belongs to the address space: separate
/// CLONE_VM process groups must observe the same setting.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ThpDisableMode {
    #[default]
    Enabled,
    Disabled,
    ExceptAdvised,
}

impl ThpDisableMode {
    pub(crate) const fn prctl_value(self) -> usize {
        match self {
            Self::Enabled => 0,
            Self::Disabled => 1,
            Self::ExceptAdvised => 1 | 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Collapse2MCandidateFacts {
    pub(crate) start: usize,
    pub(crate) length: usize,
    pub(crate) vma_covers_range: bool,
    pub(crate) private_cow: bool,
    /// A write-protect registration changes the permission contract of a
    /// present leaf.  MISSING-only registrations do not: once every source
    /// PTE is resident, promotion can retain their fault-free semantics.
    pub(crate) has_uffd_write_protect: bool,
    pub(crate) has_locked_pages: bool,
    /// This is an exact physical-frame fact, not an address-space-wide pin
    /// count.  An unrelated long-term pin must not prevent promotion.
    pub(crate) has_exact_long_term_cow_pin: bool,
    pub(crate) has_fork_policy: bool,
}

/// Returns whether a single 2 MiB MADV_COLLAPSE unit can be promoted without
/// crossing an address-space policy boundary.
///
/// A page-table implementation still has to prove that its 512 source leaves
/// are present and suitably contiguous.  This deliberately only classifies
/// VMA/sidecar eligibility, so it remains pure and can be checked before any
/// allocation or PTE change.
pub(crate) const fn collapse_2m_candidate_eligible(facts: Collapse2MCandidateFacts) -> bool {
    facts.start & (COLLAPSE_2M_SIZE - 1) == 0
        && facts.length == COLLAPSE_2M_SIZE
        && facts.vma_covers_range
        && facts.private_cow
        && !facts.has_uffd_write_protect
        && !facts.has_locked_pages
        && !facts.has_exact_long_term_cow_pin
        && !facts.has_fork_policy
}
/// Internal live logical-mapping limit. Fragments sharing one lineage count
/// once, so protection splits do not consume additional slots.
pub(super) const MAX_MAPPING_LINEAGES: usize = 65_536;
/// Independent live VMA-fragment limit. One logical lineage may be split by
/// protection, unmap, fork policy, or remap geometry, so bounding only the
/// lineage sidecar does not bound the area tree itself.
pub(super) const MAX_VMA_FRAGMENTS: usize = 65_536;
pub(super) type UserIoPinRegistry = PinRegistry<1, { USER_IO_PIN_MAX_TOKENS as usize }>;
pub(super) type UserIoPinBudget = PinBudget<{ USER_IO_PIN_MAX_TOKENS as usize }>;
pub(super) type UserIoPolicy = (
    AddressSpaceId,
    MappingId,
    MappingGeneration,
    Box<UserIoPinRegistry>,
);

pub(super) static NEXT_ADDRESS_SPACE_ID: AtomicU64 = AtomicU64::new(1);
// MappingLineage reserves raw value 1 for compatibility-only untracked areas.
pub(super) static NEXT_MAPPING_ID: AtomicU64 = AtomicU64::new(2);
pub(super) static USER_IO_PIN_BUDGET: SpinNoIrq<Option<UserIoPinBudget>> = SpinNoIrq::new(None);

/// Exact private-COW frames retained by one active long-term writable pin.
///
/// The physical identity, rather than the registration-time VA, is retained:
/// active long-term pins deliberately allow later remap/unmap operations while
/// their lower owner remains live.  Fork can therefore ask whether the frame
/// currently present at a private-COW leaf is owned by this address
/// space's pin, without conservatively copying unrelated globally pinned
/// frames.
pub(super) struct ActiveLongTermCowPin {
    pub(super) token: PinToken,
    pub(super) frames: Vec<PhysAddr>,
}

pub(super) fn allocate_nonwrapping_id(sequence: &AtomicU64) -> AxResult<u64> {
    sequence
        .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            current.checked_add(1)
        })
        .map_err(|_| AxError::ResourceBusy)
}

pub(super) fn mm_error(error: MmError) -> AxError {
    match error {
        MmError::ZeroLength
        | MmError::Overflow
        | MmError::InvalidPageSize
        | MmError::Unaligned
        | MmError::InvalidIdentity
        | MmError::InvalidRemap => AxError::InvalidInput,
        MmError::RangeNotMapped | MmError::StaleGeneration => AxError::BadAddress,
        MmError::AccessDenied => AxError::PermissionDenied,
        MmError::QuotaExceeded
        | MmError::CapacityExceeded
        | MmError::OwnerBusy
        | MmError::PinOverlap
        | MmError::MappingPinned
        | MmError::IdExhausted
        | MmError::Closing
        | MmError::TearingDown
        | MmError::Closed
        | MmError::Busy => AxError::ResourceBusy,
        MmError::UnsupportedPin
        | MmError::OwnerNotConfigured
        | MmError::UnknownToken
        | MmError::InvalidTokenState
        | MmError::UnknownFault
        | MmError::MemlockDenied => AxError::InvalidInput,
        _ => AxError::InvalidInput,
    }
}

pub(super) fn allocate_mapping_id() -> AxResult<MappingId> {
    MappingId::new(allocate_nonwrapping_id(&NEXT_MAPPING_ID)?).map_err(mm_error)
}

pub(super) fn new_user_io_policy() -> AxResult<UserIoPolicy> {
    let address_space_id =
        AddressSpaceId::new(allocate_nonwrapping_id(&NEXT_ADDRESS_SPACE_ID)?).map_err(mm_error)?;
    let topology_mapping_id = allocate_mapping_id()?;
    let topology_generation = MappingGeneration::new(1).map_err(mm_error)?;
    let pin_quota = PinQuota::new(
        USER_IO_PIN_MAX_PAGES,
        USER_IO_PIN_MAX_BYTES,
        USER_IO_PIN_MAX_TOKENS,
    );
    // Keep the fixed-capacity pin ledger out of `AddrSpace` itself.  The
    // registry is intentionally allocation-free internally, but its 64
    // records are cold policy state and keeping them inline made every
    // address-space value roughly 10 KiB.  Early boot retains one such value
    // across the deep ELF/filesystem loader call chain, which can exhaust the
    // fixed BSP stack.  The one allocation belongs to address-space creation,
    // before the object is published or any pin can exist.
    let mut user_io_pins =
        Box::try_new(UserIoPinRegistry::new(PAGE_SIZE_4K, pin_quota, 1).map_err(mm_error)?)
            .map_err(|_| AxError::NoMemory)?;
    user_io_pins
        .configure_owner(
            PinOwner::new(address_space_id.get()).map_err(mm_error)?,
            pin_quota,
        )
        .map_err(mm_error)?;
    Ok((
        address_space_id,
        topology_mapping_id,
        topology_generation,
        user_io_pins,
    ))
}

/// Derives long-term user-I/O admission from the concrete lower owner that
/// keeps the mapping's pages stable. Device/linear mappings have no such
/// owner. A writable file-backed shared mapping additionally needs an owner
/// that records dirty/writeback state; currently only `FileBackend` provides
/// that contract through `CachedFilePagePin`.
pub(super) fn mapping_user_io_pin_policy(backend: &Backend) -> (bool, bool) {
    match backend {
        Backend::Linear(_) => (false, false),
        Backend::Cow(_) => (true, false),
        // SharedPages has an exact frame owner, but it does not itself carry
        // the dirty/writeback contract required for writable FileShared pins.
        Backend::Shared(_) => (true, false),
        Backend::File(_) => (true, true),
    }
}

pub(super) fn reserve_mapping_identity_slot(
    identities: &mut MappingIdentityIndex,
    limit: usize,
) -> AxResult {
    identities.reserve_slot(limit).map_err(topology_error)
}

/// Recognises the process heap VMA that `brk` owns.
///
/// Linux `SYSCALL_DEFINE1(brk)` never has to name this VMA: the iterator that
/// both the stack-guard-gap probe and `do_brk_flags()` use starts at the old
/// break, so a VMA that ends there is already behind it.  This kernel's heap
/// can also be *entirely* absent (the range was `munmap`ed), which is why the
/// growth path has to look for a mergeable tail separately, and its address
/// space is a flat area list, so the exemption has to be spelled out.  The
/// area is identified by the same three properties the merge path requires:
/// it starts at the heap base, it is private anonymous storage, and it belongs
/// to user space.
pub(super) fn is_brk_heap_area(area: &MemoryArea<Backend>, heap_base: VirtAddr) -> bool {
    area.start() == heap_base
        && area.backend().is_private_anonymous()
        && area.flags().contains(MappingFlags::USER)
}

/// Linux `mm/vma.h:is_data_mapping_vma_flags()` over one installed mapping.
///
/// `VMA_SHARED_BIT` is `VM_SHARED`.  The generic VMA flags of this kernel carry
/// only hardware permission bits, so sharing comes from the backend that owns
/// the pages: anonymous shared storage is `Backend::Shared`, and a file mapping
/// records `FileMappingSharing` on its lease.  A device mapping
/// (`Backend::Linear`) does not record which of `MAP_SHARED`/`MAP_PRIVATE`
/// created it and is treated as shared, so a writable `MAP_PRIVATE` device
/// mapping is the one shape that under-counts.
pub(super) fn is_data_mapping_area(
    flags: MappingFlags,
    backend: &Backend,
    start: VirtAddr,
    growdown_starts: &BTreeSet<VirtAddr>,
) -> bool {
    let shared = match backend {
        Backend::Shared(_) | Backend::Linear(_) => true,
        Backend::Cow(_) | Backend::File(_) => backend
            .file_mapping()
            .is_some_and(|mapping| mapping.sharing() == FileMappingSharing::Shared),
    };
    tk_linux_mm::is_data_mapping(
        flags.contains(MappingFlags::WRITE),
        shared,
        growdown_starts.contains(&start),
    )
}

pub(super) fn allocate_mapping_identity() -> AxResult<(MappingLineage, MappingIdentityState)> {
    let id = allocate_mapping_id()?;
    let raw = id.get();
    let lineage = MappingLineage::new(raw).ok_or(AxError::ResourceBusy)?;
    Ok((
        lineage,
        MappingIdentityState {
            id,
            generation: MappingGeneration::new(1).map_err(mm_error)?,
        },
    ))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct UserIoMappingExpectation {
    pub(super) expected: ExpectedMapping,
    pub(super) covered: PageRange,
    pub(super) needs_frame_registry: bool,
}

impl UserIoMappingExpectation {
    pub(crate) const fn needs_frame_registry(&self) -> bool {
        self.needs_frame_registry
    }
}

/// System-wide accounting ownership held across the complete lower pin
/// transaction. The aggregate charge is refunded only after frame/page-cache
/// ownership has been released.
pub(crate) struct UserIoSystemPinCharge {
    pub(super) charge: Option<PinBudgetCharge>,
}

impl UserIoSystemPinCharge {
    pub(super) fn reserve(request: PinRequest) -> AxResult<Self> {
        let mut budget = USER_IO_PIN_BUDGET.lock();
        if budget.is_none() {
            *budget = Some(
                UserIoPinBudget::new(
                    PAGE_SIZE_4K,
                    PinQuota::new(
                        USER_IO_PIN_MAX_PAGES,
                        USER_IO_PIN_MAX_BYTES,
                        USER_IO_PIN_MAX_TOKENS,
                    ),
                    1,
                )
                .map_err(mm_error)?,
            );
        }
        let charge = budget
            .as_mut()
            .expect("initialized system user-I/O pin budget")
            .reserve(request)
            .map_err(mm_error)?;
        Ok(Self {
            charge: Some(charge),
        })
    }
}

impl Drop for UserIoSystemPinCharge {
    fn drop(&mut self) {
        let Some(charge) = self.charge.take() else {
            return;
        };
        USER_IO_PIN_BUDGET
            .lock()
            .as_mut()
            .expect("initialized system user-I/O pin budget")
            .release(charge)
            .expect("live system user-I/O pin charge disappeared");
    }
}
