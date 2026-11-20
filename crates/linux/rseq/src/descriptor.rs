use crate::{
    RSEQ_CS_RESTART_OFFSET, RSEQ_CS_RESTART_SIZE, RseqCriticalSection, RseqError, UserAddressLimit,
    decode_restart_fields,
};

/// Exact descriptor usercopy requested by the normal Linux restart path.
///
/// Pointer admission happens before usercopy. The span deliberately excludes
/// version/flags and is not prevalidated against the user limit: crossing or
/// unmapped spans belong to the adapter's EFAULT result, not policy EINVAL.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RseqDescriptorReadPlan {
    descriptor_address: u64,
    read_address: u64,
    user_limit: UserAddressLimit,
}

impl RseqDescriptorReadPlan {
    /// Admits an active descriptor pointer and computes its first read address.
    pub fn new(address: u64, user_limit: UserAddressLimit) -> Result<Self, RseqError> {
        check_descriptor_pointer(address, user_limit)?;
        let read_address = address
            .checked_add(RSEQ_CS_RESTART_OFFSET as u64)
            .ok_or(RseqError::DescriptorReadFault)?;
        Ok(Self {
            descriptor_address: address,
            read_address,
            user_limit,
        })
    }

    /// First byte to copy from user memory, after the ignored header.
    pub const fn read_address(self) -> u64 {
        self.read_address
    }

    /// Total span of the three 64-bit restart fields, independent of the
    /// full descriptor layout. A nofault adapter may need separate loads.
    pub const fn read_len(self) -> usize {
        RSEQ_CS_RESTART_SIZE
    }

    /// Binds copied restart fields to the pointer admitted by this plan.
    pub fn decode(self, bytes: &[u8]) -> Result<RseqDescriptor, RseqError> {
        RseqDescriptor::new(
            self.descriptor_address,
            decode_restart_fields(bytes)?,
            self.user_limit,
        )
    }
}

fn check_descriptor_pointer(address: u64, user_limit: UserAddressLimit) -> Result<(), RseqError> {
    if address == 0 {
        return Err(RseqError::InvalidDescriptorAddress);
    }
    if !user_limit.contains(address) {
        return Err(RseqError::AddressOutOfRange);
    }
    Ok(())
}

/// A user-space descriptor pointer paired with its copied restart fields.
///
/// Only the descriptor pointer is proved here. Linux 7.2.3's normal path
/// ignores version/flags and classifies the saved IP before checking the
/// abort address. Use `restart_signature_address` for that conditional proof;
/// the adapter owns descriptor/signature usercopy and its fault results.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RseqDescriptor {
    address: u64,
    critical_section: RseqCriticalSection,
    user_limit: UserAddressLimit,
}

impl RseqDescriptor {
    /// Binds copied fields to a checked user-space descriptor pointer.
    /// Does not eagerly reject fields which Linux ignores for a clear-only
    /// observation, nor impose the optional debug kernel's sanity checks.
    pub fn new(
        address: u64,
        critical_section: RseqCriticalSection,
        user_limit: UserAddressLimit,
    ) -> Result<Self, RseqError> {
        check_descriptor_pointer(address, user_limit)?;
        Ok(Self {
            address,
            critical_section,
            user_limit,
        })
    }

    /// Alias documenting that the copied descriptor came from user memory.
    pub fn from_user(
        address: u64,
        critical_section: RseqCriticalSection,
        user_limit: UserAddressLimit,
    ) -> Result<Self, RseqError> {
        Self::new(address, critical_section, user_limit)
    }

    /// Descriptor address as stored in `RseqArea::rseq_cs`.
    pub const fn address(self) -> u64 {
        self.address
    }

    /// Copied ABI descriptor value.
    pub const fn critical_section(self) -> RseqCriticalSection {
        self.critical_section
    }

    /// Exclusive user-limit proof carried by this object.
    pub const fn user_limit(self) -> UserAddressLimit {
        self.user_limit
    }

    /// Checks the abort target is in userspace and can have a preceding
    /// signature word, then returns that word's address. Only call when an
    /// actual abort is required; out-of-window observations skip this proof.
    pub const fn signature_address(self) -> Result<u64, RseqError> {
        if !self.user_limit.contains(self.critical_section.abort_ip) {
            return Err(RseqError::AddressOutOfRange);
        }
        self.critical_section.signature_address()
    }

    /// Signature word needed for an actual abort, not for an out-of-window clear.
    pub fn restart_signature_address(
        self,
        instruction_pointer: u64,
    ) -> Result<Option<u64>, RseqError> {
        if self.contains(instruction_pointer) {
            self.signature_address().map(Some)
        } else {
            Ok(None)
        }
    }

    /// Revalidates a caller-provided signature-word address.
    pub fn validate_signature_address(self, signature_address: u64) -> Result<(), RseqError> {
        if self.signature_address()? == signature_address {
            Ok(())
        } else {
            Err(RseqError::SignatureAddressMismatch)
        }
    }

    /// Classifies the IP with Linux's unsigned wrapping interval predicate.
    pub const fn contains(self, instruction_pointer: u64) -> bool {
        self.critical_section.contains(instruction_pointer)
    }
}

/// Descriptor pointer proof with conditional abort validation on restart.
pub type ValidatedRseqDescriptor = RseqDescriptor;

/// Validates a copied descriptor and its expected signature-word address
/// under an explicit exclusive user-limit proof.
pub fn validate_descriptor(
    address: u64,
    critical_section: RseqCriticalSection,
    signature_address: u64,
    user_limit: UserAddressLimit,
) -> Result<ValidatedRseqDescriptor, RseqError> {
    let descriptor = RseqDescriptor::new(address, critical_section, user_limit)?;
    descriptor.validate_signature_address(signature_address)?;
    Ok(descriptor)
}
