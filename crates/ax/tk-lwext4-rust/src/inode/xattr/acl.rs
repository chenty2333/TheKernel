//! Linux POSIX ACL xattr API v2 ↔ native ext4 ACL v1.
//!
//! The formats are not interchangeable: ext4 omits IDs on its four base
//! tags. See Linux fs/ext4/acl.{c,h} and fs/posix_acl.c. Only the native
//! version is accepted on disk; old API-formatted disk values are corrupt.

use alloc::vec::Vec;

use crate::{
    Ext4Error, Ext4Result,
    ffi::{EINVAL, ENOMEM},
};

const USER_OBJ: u16 = 0x01;
const USER: u16 = 0x02;
const GROUP_OBJ: u16 = 0x04;
const GROUP: u16 = 0x08;
const MASK: u16 = 0x10;
const OTHER: u16 = 0x20;

pub(super) fn is_acl(name: &[u8]) -> bool {
    matches!(
        name,
        b"system.posix_acl_access" | b"system.posix_acl_default"
    )
}

pub(super) fn from_disk(value: &[u8]) -> Ext4Result<Option<Vec<u8>>> {
    convert(value, true)
}

pub(super) fn to_disk(value: &[u8]) -> Ext4Result<Option<Vec<u8>>> {
    convert(value, false)
}

fn invalid() -> Ext4Error {
    Ext4Error::new(EINVAL as _, "invalid POSIX ACL encoding")
}

fn convert(value: &[u8], from_disk: bool) -> Ext4Result<Option<Vec<u8>>> {
    let input_version: u32 = if from_disk { 1 } else { 2 };
    if value.get(..4) != Some(input_version.to_le_bytes().as_slice()) {
        return Err(invalid());
    }
    let body = &value[4..];
    let count = if from_disk {
        // ext4_acl_count(): at most four short entries, then long entries.
        if body.len() < 16 {
            if body.len() % 4 != 0 {
                return Err(invalid());
            }
            body.len() / 4
        } else {
            if (body.len() - 16) % 8 != 0 {
                return Err(invalid());
            }
            4 + (body.len() - 16) / 8
        }
    } else {
        if body.len() % 8 != 0 {
            return Err(invalid());
        }
        body.len() / 8
    };
    if count == 0 {
        return Ok(None);
    }
    let capacity = count
        .checked_mul(8)
        .and_then(|n| n.checked_add(4))
        .ok_or_else(invalid)?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(capacity)
        .map_err(|_| Ext4Error::new(ENOMEM as _, "POSIX ACL allocation failed"))?;
    let output_version: u32 = if from_disk { 2 } else { 1 };
    output.extend_from_slice(&output_version.to_le_bytes());
    let mut input = body;
    let mut state = USER_OBJ;
    let mut needs_mask = false;
    for _ in 0..count {
        let entry = input.get(..4).ok_or_else(invalid)?;
        let tag = u16::from_le_bytes([entry[0], entry[1]]);
        let perm = u16::from_le_bytes([entry[2], entry[3]]);
        if perm & !7 != 0 {
            return Err(invalid());
        }
        let named = matches!(tag, USER | GROUP);
        let width = if from_disk && !named { 4 } else { 8 };
        let entry = input.get(..width).ok_or_else(invalid)?;
        let id = if named {
            let id = u32::from_le_bytes(entry[4..8].try_into().unwrap());
            if id == u32::MAX {
                return Err(invalid());
            }
            id
        } else {
            // Linux ignores base-tag IDs on input and returns UNDEFINED_ID.
            u32::MAX
        };
        // posix_acl_valid(): complete tag ordering, permission and ID checks.
        // Linux does not require numeric sorting or uniqueness of named IDs.
        match tag {
            USER_OBJ if state == USER_OBJ => state = USER,
            USER if state == USER => needs_mask = true,
            GROUP_OBJ if state == USER => state = GROUP,
            GROUP if state == GROUP => needs_mask = true,
            MASK if state == GROUP => state = OTHER,
            OTHER if state == OTHER || (state == GROUP && !needs_mask) => state = 0,
            _ => return Err(invalid()),
        }
        output.extend_from_slice(&entry[..4]);
        if from_disk || named {
            output.extend_from_slice(&id.to_le_bytes());
        }
        input = &input[width..];
    }
    if !input.is_empty() || state != 0 {
        return Err(invalid());
    }
    Ok(Some(output))
}
