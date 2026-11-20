//! Live task UTS namespace observations and updates for uname and procfs.

use alloc::{format, string::String, vec::Vec};
use core::ffi::c_char;

use axerrno::AxResult;
use axtask::current;
use linux_raw_sys::system::new_utsname;

use super::{AsThread, ns_capable};

/// `UTS_RELEASE` (include/generated/utsrelease.h): the release token every
/// `uname(2)` field is built from, and the first token of `VERMAGIC_STRING`
/// (include/linux/vermagic.h:41-46).  Module admission reads the same constant
/// so the release a module must name cannot drift from the release `uname(2)`
/// reports.
pub(crate) const UTS_RELEASE: &str = "6.12.103";
const UTS_VERSION: &str = "#1 SMP PREEMPT_DYNAMIC 2026-08-10T00:00:00Z";

const fn pad_str(info: &str) -> [c_char; 65] {
    let mut data: [c_char; 65] = [0; 65];
    let bytes = info.as_bytes();
    // Indexing bounds the copy: a string longer than the 65-byte field is a
    // compile-time panic in these const initializers, not an overflow.
    let mut index = 0;
    while index < bytes.len() {
        data[index] = bytes[index] as c_char;
        index += 1;
    }
    data
}

fn fill_uts_field(dst: &mut [c_char; 65], src: &[u8]) {
    for (dst, byte) in dst.iter_mut().zip(src.iter()) {
        *dst = *byte as c_char;
    }
}

pub(crate) fn current_utsname() -> AxResult<new_utsname> {
    let mut utsname = new_utsname {
        sysname: pad_str("Linux"),
        nodename: [0; 65],
        release: pad_str(UTS_RELEASE),
        version: pad_str(UTS_VERSION),
        machine: pad_str("x86_64"),
        domainname: [0; 65],
    };
    let curr = current();
    // UTS attachment is task-local: setns(CLONE_NEWUTS) changes this
    // thread's NamespaceProxy without replacing the process creation
    // snapshot retained by ProcessData.  uname and /proc/version must read
    // the live task attachment, exactly like hostname/domainname below.
    let uts_ns = curr.as_thread().uts_ns();
    let (nodename, domainname) = uts_ns.names_snapshot();
    fill_uts_field(&mut utsname.nodename, &nodename);
    fill_uts_field(&mut utsname.domainname, &domainname);
    Ok(utsname)
}

pub(crate) fn proc_version_string() -> AxResult<String> {
    let utsname = current_utsname()?;
    let sysname = cstr_field_to_string(&utsname.sysname);
    let release = cstr_field_to_string(&utsname.release);
    let version = cstr_field_to_string(&utsname.version);
    let machine = cstr_field_to_string(&utsname.machine);
    Ok(format!(
        "{sysname} version {release} ({machine}) {version}\n"
    ))
}

pub(crate) fn current_sysname_string() -> AxResult<String> {
    let utsname = current_utsname()?;
    Ok(cstr_field_to_string(&utsname.sysname))
}

pub(crate) fn current_release_string() -> AxResult<String> {
    let utsname = current_utsname()?;
    Ok(cstr_field_to_string(&utsname.release))
}

pub(crate) fn current_version_string() -> AxResult<String> {
    let utsname = current_utsname()?;
    Ok(cstr_field_to_string(&utsname.version))
}

pub(crate) fn current_machine_string() -> AxResult<String> {
    let utsname = current_utsname()?;
    Ok(cstr_field_to_string(&utsname.machine))
}

/// Return the bytes visible through `/proc/sys/kernel/hostname`.
///
/// UTS names are byte arrays rather than UTF-8 strings.  The proc projection
/// ends at the first NUL but otherwise preserves every byte.
pub(crate) fn current_hostname_bytes() -> AxResult<Vec<u8>> {
    current()
        .as_thread()
        .uts_ns()
        .nodename()
        .map(|value| uts_bytes_before_nul(&value).to_vec())
}

/// Return the bytes visible through `/proc/sys/kernel/domainname`.
pub(crate) fn current_domainname_bytes() -> AxResult<Vec<u8>> {
    current()
        .as_thread()
        .uts_ns()
        .domainname()
        .map(|value| uts_bytes_before_nul(&value).to_vec())
}

pub(crate) fn set_hostname_bytes(hostname: &[u8]) -> AxResult<()> {
    current().as_thread().uts_ns().set_nodename(hostname)
}

pub(crate) fn set_domainname_bytes(domainname: &[u8]) -> AxResult<()> {
    current().as_thread().uts_ns().set_domainname(domainname)
}

pub(crate) fn current_can_administer_uts() -> bool {
    let current = current();
    let thread = current.as_thread();
    let cred = thread.current_cred();
    let uts_ns = thread.uts_ns();
    ns_capable(
        &cred,
        uts_ns.owner_user_ns(),
        linux_raw_sys::general::CAP_SYS_ADMIN,
    )
}

fn cstr_field_to_string(field: &[c_char; 65]) -> String {
    let len = field.iter().position(|&ch| ch == 0).unwrap_or(field.len());
    // `c_char` is signed on the host test target and unsigned on the kernel
    // targets, so normalize before widening to `char`.
    #[allow(clippy::unnecessary_cast)]
    return field[..len]
        .iter()
        .map(|&ch| char::from(ch as u8))
        .collect();
}

fn uts_bytes_before_nul(value: &[u8]) -> &[u8] {
    &value[..value
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(value.len())]
}

#[cfg(test)]
mod tests {
    use super::uts_bytes_before_nul;

    #[test]
    fn uts_bytes_before_nul_preserves_non_utf8_bytes() {
        assert_eq!(uts_bytes_before_nul(b"node\0suffix"), b"node");
        assert_eq!(
            uts_bytes_before_nul(&[b'n', 0xff, b'e']),
            &[b'n', 0xff, b'e']
        );
    }
}
