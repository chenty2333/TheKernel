//! Linux 7.2.3 non-debug rseq_update_user_cs semantics, not debug diagnostics.
use tk_linux_rseq::{
    ErrnoClass, RestartDecision, RseqArea, RseqCriticalSection, RseqDescriptor, RseqError,
    RseqEventMask, UserAddressLimit, decide_restart,
};

const LIMIT: UserAddressLimit = UserAddressLimit::new(0x8000);
const SIG: u32 = 0x5305_3053;

fn descriptor(cs: RseqCriticalSection) -> RseqDescriptor {
    RseqDescriptor::new(0x4000, cs, LIMIT).unwrap()
}

fn restart(cs: RseqCriticalSection, ip: u64) -> Result<RestartDecision, RseqError> {
    decide_restart(
        RseqArea {
            rseq_cs: 0x4000,
            flags: u32::MAX,
            ..RseqArea::initial()
        },
        Some(descriptor(cs)),
        ip,
        RseqEventMask::PREEMPT,
        SIG,
        SIG,
    )
}

#[test]
fn normal_restart_ignores_descriptor_header_and_area_flags() {
    assert_eq!(
        restart(
            RseqCriticalSection::from_raw(u32::MAX, u32::MAX, 0x1000, 0x20, 0x3000),
            0x1010
        ),
        Ok(RestartDecision::Abort)
    );
}

#[test]
fn outside_window_clears_without_validating_unusable_abort_target() {
    for abort in [0, 1, 3, LIMIT.exclusive(), u64::MAX] {
        for ip in [0x0fff, 0x1020, 0x7000] {
            let cs = RseqCriticalSection::from_raw(99, 99, 0x1000, 0x20, abort);
            assert_eq!(descriptor(cs).restart_signature_address(ip), Ok(None));
            assert_eq!(restart(cs, ip), Ok(RestartDecision::ClearOnly));
        }
    }
}

#[test]
fn normal_interval_test_uses_wrapping_subtraction_not_a_checked_endpoint() {
    let cs = RseqCriticalSection::new(u64::MAX - 15, 32, 0x3000);
    for ip in [0, 15, u64::MAX - 15, u64::MAX] {
        assert_eq!(restart(cs, ip), Ok(RestartDecision::Abort));
    }
    for ip in [16, 0x1000, u64::MAX - 16] {
        assert_eq!(restart(cs, ip), Ok(RestartDecision::ClearOnly));
    }
    let cs = RseqCriticalSection::new(LIMIT.exclusive() + 10, 10, 0x3000);
    assert_eq!(restart(cs, 0x1000), Ok(RestartDecision::ClearOnly));
    assert_eq!(
        restart(RseqCriticalSection::new(0, 0, u64::MAX), 0),
        Ok(RestartDecision::ClearOnly)
    );
}

#[test]
fn normal_restart_allows_abort_inside_window_but_requires_a_user_signature() {
    assert_eq!(
        restart(RseqCriticalSection::new(0x1000, 0x100, 0x1080), 0x1010),
        Ok(RestartDecision::Abort)
    );
    for abort in [0, 1, 3] {
        assert_eq!(
            restart(RseqCriticalSection::new(0x1000, 0x100, abort), 0x1010),
            Err(RseqError::SignatureAddressUnderflow)
        );
    }
    assert_eq!(
        RseqError::SignatureAddressUnderflow.errno(),
        ErrnoClass::InvalidArgument
    );
    assert_eq!(
        restart(
            RseqCriticalSection::new(0x1000, 0x100, LIMIT.exclusive()),
            0x1010
        ),
        Err(RseqError::AddressOutOfRange)
    );
    assert_eq!(
        descriptor(RseqCriticalSection::new(0x1000, 0x100, 4)).restart_signature_address(0x1010),
        Ok(Some(0))
    );
}

#[test]
fn normal_read_plan_skips_an_unmapped_header_at_a_page_boundary() {
    use tk_linux_rseq::{RSEQ_CS_RESTART_SIZE, RseqDescriptorReadPlan};

    // The header occupies the preceding page; only [0x1000, 0x1018) may be
    // read by the normal restart path. A full 32-byte copy would fault.
    let plan = RseqDescriptorReadPlan::new(0x0ff8, LIMIT).unwrap();
    assert_eq!(plan.read_address(), 0x1000);
    assert_eq!(plan.read_len(), 24);
    assert_eq!(RSEQ_CS_RESTART_SIZE, 24);
    let mut fields = [0u8; 24];
    fields[0..8].copy_from_slice(&0x2000u64.to_le_bytes());
    fields[8..16].copy_from_slice(&0x10u64.to_le_bytes());
    fields[16..24].copy_from_slice(&0x3000u64.to_le_bytes());
    let descriptor = plan.decode(&fields).unwrap();
    assert_eq!(descriptor.address(), 0x0ff8);
    assert_eq!(
        descriptor.restart_signature_address(0x2000),
        Ok(Some(0x2ffc))
    );
    assert_eq!(descriptor.restart_signature_address(0x2010), Ok(None));
    assert_eq!(plan.decode(&fields[..23]), Err(RseqError::InvalidLength));
}

#[test]
fn normal_read_plan_checks_pointer_without_reclassifying_copy_span_faults() {
    use tk_linux_rseq::RseqDescriptorReadPlan;

    assert_eq!(
        RseqDescriptorReadPlan::new(LIMIT.exclusive(), LIMIT),
        Err(RseqError::AddressOutOfRange)
    );
    let crossing = RseqDescriptorReadPlan::new(LIMIT.exclusive() - 16, LIMIT).unwrap();
    assert_eq!(crossing.read_address(), LIMIT.exclusive() - 8);
    assert_eq!(crossing.read_len(), 24);
    assert_eq!(
        RseqDescriptorReadPlan::new(u64::MAX - 4, UserAddressLimit::new(u64::MAX)),
        Err(RseqError::DescriptorReadFault)
    );
}
