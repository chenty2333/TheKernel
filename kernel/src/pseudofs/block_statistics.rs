//! One real block-counter source for diskstats and block stat attributes.
use alloc::{string::String, sync::Arc};

use axdriver::block_statistics::Snapshot;
use axfs_ng_vfs::{VfsError, VfsResult};
use tk_linux_pseudofs::inventory::{BlockStat, push_diskstats_row, render_block_stat};

use super::{DirMapping, SimpleFile, SimpleFs};

fn required(snapshot: Option<Snapshot>) -> VfsResult<BlockStat> {
    snapshot
        .map(|snapshot| BlockStat {
            fields: snapshot.fields,
        })
        .ok_or(VfsError::OperationNotSupported)
}

pub(super) fn augment_device(dir: &mut DirMapping, fs: &Arc<SimpleFs>, name: &str) {
    let name = String::from(name);
    dir.add(
        "stat",
        SimpleFile::new_regular(fs.clone(), move || {
            required(axfs::block_device_statistics(&name)).map(render_block_stat)
        }),
    );
}

pub(super) fn augment_loop(dir: &mut DirMapping, fs: &Arc<SimpleFs>, number: u32) {
    dir.add(
        "stat",
        SimpleFile::new_regular(fs.clone(), move || {
            required(super::dev::r#loop::io_statistics(number)).map(render_block_stat)
        }),
    );
}

fn diskstats() -> VfsResult<String> {
    let mut out = String::new();
    for entry in axfs::block_inventory() {
        let Some(id) = super::block_inventory::device_id(&entry.name) else {
            continue;
        };
        let stat = required(axfs::block_device_statistics(&entry.name))?;
        push_diskstats_row(&mut out, id.major(), id.minor(), &entry.name, stat);
    }
    for number in 0..super::dev::r#loop::LOOP_COUNT as u32 {
        let stat = required(super::dev::r#loop::io_statistics(number))?;
        push_diskstats_row(&mut out, 7, number, &alloc::format!("loop{number}"), stat);
    }
    Ok(out)
}

pub(super) fn register_proc(root: &mut DirMapping, fs: &Arc<SimpleFs>) {
    root.add("diskstats", SimpleFile::new_regular(fs.clone(), diskstats));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_block_counters_are_not_rendered_as_zeroes() {
        assert!(matches!(
            required(None),
            Err(VfsError::OperationNotSupported)
        ));
    }
}
