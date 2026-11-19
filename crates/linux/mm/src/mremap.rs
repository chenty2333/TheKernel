use crate::{MmError, PageRange, PageSize};

/// Decoded `mremap(2)` options, independent of syscall flag encoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MremapOptions {
    may_move: bool,
    fixed: bool,
    dont_unmap: bool,
}

impl MremapOptions {
    /// Validates the common requirement that FIXED and DONTUNMAP each need
    /// MAYMOVE. The adapter rejects unknown raw flag bits before decoding.
    pub const fn new(may_move: bool, fixed: bool, dont_unmap: bool) -> Result<Self, MmError> {
        if (fixed || dont_unmap) && !may_move {
            return Err(MmError::InvalidRemap);
        }
        Ok(Self {
            may_move,
            fixed,
            dont_unmap,
        })
    }
}

/// Which source extent a fixed destination must not overlap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MremapFixedStage {
    /// Before walking the full source extent, use the supplied old size
    /// (including zero for the shared mapping duplication form).
    SealProbe,
    /// After source discovery, use the nonempty extent actually copied.
    Relocation,
}

/// When and how much address space the remap charges against RLIMIT_AS.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MremapAddressSpaceCharge {
    /// Additional bytes to check before publication (zero needs no check).
    Growth(usize),
    /// FIXED + DONTUNMAP vacates the old destination before checking the
    /// full size of the retained-source duplicate. A later failure does not
    /// restore the old destination.
    AfterFixedDestinationUnmap(usize),
}

/// Validated remap options and page-rounded lengths.
///
/// Source lookup, seal and address-space limit checks, backend preparation,
/// and rollback of concrete VMA/PTE mutations stay with the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MremapShape {
    options: MremapOptions,
    page_size: PageSize,
    old_size: usize,
    new_size: usize,
}

impl MremapShape {
    /// Rounds both lengths in the syscall's base page size. Zero old size
    /// remains a distinct shared mapping duplication request; zero new size
    /// is invalid. DONTUNMAP compares the rounded, not original, lengths.
    pub fn new(
        options: MremapOptions,
        old_size: usize,
        new_size: usize,
        page_size: usize,
    ) -> Result<Self, MmError> {
        if new_size == 0 {
            return Err(MmError::ZeroLength);
        }
        let page_size = PageSize::new(page_size)?;
        let old_size = page_size.align_up(old_size)?;
        let new_size = page_size.align_up(new_size)?;
        if options.dont_unmap && old_size != new_size {
            return Err(MmError::InvalidRemap);
        }
        Ok(Self {
            options,
            page_size,
            old_size,
            new_size,
        })
    }

    /// Re-rounds the already validated lengths at the page size found by
    /// the initial source VMA lookup, before checking the fixed destination.
    /// The adapter checks source alignment against that VMA separately.
    pub fn with_source_page_size(self, page_size: usize) -> Result<Self, MmError> {
        Self::new(self.options, self.old_size, self.new_size, page_size)
    }

    /// Page-rounded old length; zero for shared mapping duplication.
    pub const fn old_size(self) -> usize {
        self.old_size
    }

    /// Page-rounded, nonzero new length.
    pub const fn new_size(self) -> usize {
        self.new_size
    }

    /// Actual source extent needed by a move or duplication.
    pub const fn source_size(self) -> usize {
        if self.old_size == 0 {
            self.new_size
        } else {
            self.old_size
        }
    }

    /// Whether MAYMOVE was requested.
    pub const fn may_move(self) -> bool {
        self.options.may_move
    }

    /// Whether the caller selected a fixed destination.
    pub const fn is_fixed(self) -> bool {
        self.options.fixed
    }

    /// Whether the caller requested DONTUNMAP.
    pub const fn dont_unmap(self) -> bool {
        self.options.dont_unmap
    }

    /// Checks fixed destination alignment, checked bounds, and overlap at
    /// the requested stage. Returns `None` for an automatic destination.
    ///
    /// Call the seal probe after the initial source lookup but before
    /// validating the entire source extent. Once that extent is validated,
    /// the relocation check may still reject a zero-old-size request whose
    /// nonempty copied source overlaps the destination. The returned range
    /// still needs bounds and seal checks against the actual address space.
    pub fn fixed_destination(
        self,
        source: usize,
        destination: usize,
        stage: MremapFixedStage,
    ) -> Result<Option<PageRange>, MmError> {
        if !self.is_fixed() {
            return Ok(None);
        }
        let destination = PageRange::with_page_size(destination, self.new_size, self.page_size)?;
        let overlap_size = match stage {
            MremapFixedStage::SealProbe => self.old_size(),
            MremapFixedStage::Relocation => self.source_size(),
        };
        let source_end = source.checked_add(overlap_size).ok_or(MmError::Overflow)?;
        // Preserve the strict endpoint comparison even for old_size == 0:
        // the probe rejects a source start strictly inside the destination.
        if source < destination.end() && destination.start() < source_end {
            return Err(MmError::InvalidRemap);
        }
        Ok(Some(destination))
    }

    /// Selects ordinary growth admission or the special destructive fixed
    /// duplication ordering. The adapter performs the actual accounting.
    pub const fn address_space_charge(self) -> MremapAddressSpaceCharge {
        if self.is_fixed() && self.dont_unmap() {
            MremapAddressSpaceCharge::AfterFixedDestinationUnmap(self.new_size)
        } else if self.old_size == 0 || self.dont_unmap() {
            MremapAddressSpaceCharge::Growth(self.new_size)
        } else {
            MremapAddressSpaceCharge::Growth(self.new_size.saturating_sub(self.old_size))
        }
    }
}
