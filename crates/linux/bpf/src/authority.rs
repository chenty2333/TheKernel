//! Object-type authorization shared by ambient and namespace-validated token
//! operations. Passing this check does not validate the object type, flags,
//! verifier constraints, attach target or token namespace.
use crate::uapi::*;

/// A caller's BPF authority once credentials have been resolved by the host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObjectAuthority {
    /// No BPF capability; any access depends on the unprivileged policy.
    Unprivileged,
    /// BPF capability without the separate performance-monitor capability.
    Bpf,
    /// Both capabilities, including the host's administrator override.
    BpfAndPerfmon,
}

impl ObjectAuthority {
    /// May perform operations requiring BPF capability.
    pub fn bpf_capable(self) -> bool {
        self != Self::Unprivileged
    }

    /// May additionally observe privileged execution.
    pub fn perfmon_capable(self) -> bool {
        self == Self::BpfAndPerfmon
    }

    /// Decide only the authority part of map creation, before type-specific validation.
    pub fn allows_map(self, kind: u32, unprivileged_disabled: bool) -> bool {
        self.bpf_capable() || (!unprivileged_disabled && kind != BPF_MAP_TYPE_PERF_EVENT_ARRAY)
    }

    /// Decide the object-type gate at program load, independent of attachment checks.
    pub fn allows_program(self, kind: u32, unprivileged_disabled: bool) -> bool {
        match self {
            Self::Unprivileged => !unprivileged_disabled && kind == BPF_PROG_TYPE_SOCKET_FILTER,
            Self::Bpf => !matches!(
                kind,
                BPF_PROG_TYPE_KPROBE
                    | BPF_PROG_TYPE_TRACEPOINT
                    | BPF_PROG_TYPE_PERF_EVENT
                    | BPF_PROG_TYPE_RAW_TRACEPOINT
                    | BPF_PROG_TYPE_TRACING
                    | BPF_PROG_TYPE_LSM
            ),
            Self::BpfAndPerfmon => true,
        }
    }
}
