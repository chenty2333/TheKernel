//! Native OFD bindings for the descriptor component's SCM_RIGHTS graph.

use alloc::{sync::Arc, vec::Vec};

use axerrno::{AxError, AxResult, LinuxError};
use tk_linux_fd::{
    OfdId, ScmCustody, ScmEndpointRegistration, ScmRights, ScmRightsError, ScmRightsGraph,
};

use super::{FileDescription, ScmDescriptorCustody};

// Until the ledger is keyed by real kuid and user namespace, keep the
// existing independent system-wide charge in addition to socket byte quota.
const SCM_RIGHTS_INFLIGHT_LIMIT: usize = 16_384;
static RIGHTS_GRAPH: ScmRightsGraph<ScmDescriptorCustody> =
    ScmRightsGraph::new(SCM_RIGHTS_INFLIGHT_LIMIT);

pub(crate) type KernelScmRights = ScmRights<'static, ScmDescriptorCustody>;
type UnixEndpointOwner = ScmEndpointRegistration<'static, ScmDescriptorCustody>;

impl ScmCustody for ScmDescriptorCustody {
    type Description = FileDescription;

    fn description(&self) -> &Arc<FileDescription> {
        ScmDescriptorCustody::description(self)
    }

    fn identity(description: &FileDescription) -> OfdId {
        description.id().linux_id()
    }

    fn has_live_descriptor(description: &FileDescription) -> bool {
        description.has_live_descriptor_references()
    }

    fn duplicate(&self) -> Self {
        self.description().acquire_scm_custody()
    }
}

pub(crate) fn map_scm_rights_error(error: ScmRightsError) -> AxError {
    match error {
        ScmRightsError::InflightLimit => LinuxError::ENOBUFS.into(),
        ScmRightsError::NoMemory | ScmRightsError::GenerationExhausted => AxError::NoMemory,
        ScmRightsError::MissingEndpoint => AxError::NotConnected,
        ScmRightsError::WrongGraph => AxError::BadState,
    }
}

pub(crate) fn admit_scm_rights(fds: Vec<ScmDescriptorCustody>) -> AxResult<KernelScmRights> {
    let message = RIGHTS_GRAPH.admit(fds).map_err(map_scm_rights_error)?;
    // Match the pre-send collection point; MSG_PEEK has its own narrow
    // preparation, with no graph walk while the Unix receive queue is held.
    RIGHTS_GRAPH.collect();
    Ok(message)
}

pub(super) fn collect_scm_rights_cycles() {
    RIGHTS_GRAPH.collect();
}

pub(crate) fn bind_scm_rights_to_endpoint<'m>(
    endpoint: usize,
    messages: impl IntoIterator<Item = &'m KernelScmRights>,
) -> AxResult<()> {
    RIGHTS_GRAPH
        .bind_messages(endpoint, messages)
        .map_err(map_scm_rights_error)
}

pub(crate) fn register_unix_endpoint_owner(
    endpoint: usize,
    owner: &Arc<FileDescription>,
) -> AxResult<()> {
    RIGHTS_GRAPH
        .register_endpoint(endpoint, owner)
        .map_err(map_scm_rights_error)
}

pub(crate) fn prepare_unix_endpoint_owner(
    endpoint: usize,
    owner: &Arc<FileDescription>,
) -> AxResult<UnixEndpointOwner> {
    RIGHTS_GRAPH
        .prepare_endpoint(endpoint, owner)
        .map_err(map_scm_rights_error)
}

pub(crate) fn register_unix_connection_owners(
    listening: usize,
    connecting: usize,
    accepted: usize,
    client: &Arc<FileDescription>,
) -> AxResult<(UnixEndpointOwner, UnixEndpointOwner)> {
    let listener = RIGHTS_GRAPH
        .endpoint_owner(listening)
        .ok_or(AxError::ConnectionRefused)?;
    let connecting = prepare_unix_endpoint_owner(connecting, client)?;
    let accepted = prepare_unix_endpoint_owner(accepted, &listener)?;
    Ok((connecting, accepted))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestFile;

    impl axpoll::Pollable for TestFile {
        fn poll(&self) -> axpoll::IoEvents {
            axpoll::IoEvents::empty()
        }

        fn register<'a>(
            &'a self,
            _context: &mut core::task::Context<'_>,
            _events: axpoll::IoEvents,
        ) -> Result<axpoll::PollRegistration<'a>, axpoll::PollRegistrationError> {
            axpoll::PollRegistration::empty()
        }
    }

    impl crate::file::FileLike for TestFile {
        fn stat(&self) -> AxResult<crate::file::Kstat> {
            Err(AxError::InvalidInput)
        }

        fn path(&self) -> AxResult<alloc::borrow::Cow<'_, axfs_ng_vfs::FsPath>> {
            Ok(alloc::borrow::Cow::Borrowed(axfs_ng_vfs::FsPath::new(
                b"scm-rights",
            )))
        }

        fn set_nonblocking(&self, _nonblocking: bool) -> AxResult<()> {
            Ok(())
        }
    }

    fn description() -> Arc<FileDescription> {
        let description = FileDescription::new(Arc::new(TestFile)).unwrap();
        description.begin_descriptor_publication().unwrap().commit();
        description
    }

    #[test]
    fn real_scm_custody_survives_sender_close_and_is_republishable_on_receive() {
        let _scheduler = crate::test_support::scheduler_test_context();
        let graph = ScmRightsGraph::new(4);
        let owner = description();
        let target = description();
        let id = target.id();
        graph.register_endpoint(1, &owner).unwrap();
        let rights = graph
            .admit(alloc::vec![target.acquire_scm_custody()])
            .unwrap();
        graph.bind_messages(1, [&rights]).unwrap();

        target.descriptor_closed();
        drop(target);
        graph.collect();
        let peek = rights.try_peek().unwrap();
        peek.with_custodies(|fds| {
            let imported = fds[0].description();
            assert_eq!(imported.id(), id);
            imported.begin_descriptor_publication().unwrap().commit();
            assert!(imported.has_live_descriptor_references());
            imported.descriptor_closed();
        });
        drop(peek);
        assert_eq!(rights.with_custodies(|fds| fds.len()), 1);

        owner.descriptor_closed();
        // An in-flight file handle, despite closing its numeric FD, still
        // roots the queue until that handle retires too.
        graph.collect();
        assert_eq!(rights.with_custodies(|fds| fds.len()), 1);
        drop(owner);
        graph.collect();
        assert_eq!(rights.with_custodies(|fds| fds.len()), 0);
    }

    #[test]
    fn exhausted_scm_inflight_quota_is_enobufs() {
        assert_eq!(
            map_scm_rights_error(ScmRightsError::InflightLimit),
            AxError::from(LinuxError::ENOBUFS)
        );
    }
}
