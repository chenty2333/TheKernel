//! The kernel's ambient and token paths share these object-type decisions.
use tk_linux_bpf::*;

#[test]
fn map_creation_obeys_both_the_sysctl_and_map_type() {
    for disabled in [false, true] {
        for kind in [BPF_MAP_TYPE_ARRAY, BPF_MAP_TYPE_PERF_EVENT_ARRAY] {
            assert_eq!(
                ObjectAuthority::Unprivileged.allows_map(kind, disabled),
                !disabled && kind != BPF_MAP_TYPE_PERF_EVENT_ARRAY
            );
            assert!(ObjectAuthority::Bpf.allows_map(kind, disabled));
        }
    }
}

#[test]
fn program_admission_does_not_grant_tracing_to_bpf_alone() {
    for kind in [
        BPF_PROG_TYPE_KPROBE,
        BPF_PROG_TYPE_TRACEPOINT,
        BPF_PROG_TYPE_PERF_EVENT,
        BPF_PROG_TYPE_RAW_TRACEPOINT,
        BPF_PROG_TYPE_TRACING,
        BPF_PROG_TYPE_LSM,
    ] {
        assert!(!ObjectAuthority::Unprivileged.allows_program(kind, false));
        assert!(!ObjectAuthority::Bpf.allows_program(kind, false));
        assert!(ObjectAuthority::BpfAndPerfmon.allows_program(kind, true));
    }
    assert!(ObjectAuthority::Unprivileged.allows_program(BPF_PROG_TYPE_SOCKET_FILTER, false));
    assert!(!ObjectAuthority::Unprivileged.allows_program(BPF_PROG_TYPE_SOCKET_FILTER, true));
}
