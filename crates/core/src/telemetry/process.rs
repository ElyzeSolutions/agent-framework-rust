//! What all clients and agents of one process share.

use std::collections::BTreeSet;
use std::sync::Mutex;

use super::FeatureMask;

#[derive(Debug, Default)]
pub(super) struct Process {
    pub(super) features: FeatureMask,
    /// The names that go before the one of the framework.
    pub(super) prefixes: Mutex<BTreeSet<String>>,
}

static PROCESS: Process = Process {
    features: FeatureMask::new(),
    prefixes: Mutex::new(BTreeSet::new()),
};

pub(super) const fn whole() -> &'static Process {
    &PROCESS
}

#[cfg(not(feature = "testkit"))]
pub(super) fn current<R>(work: impl FnOnce(&Process) -> R) -> R {
    work(whole())
}

#[cfg(feature = "testkit")]
pub(super) use own::current;

/// Tests of one program run at the same time, and what the process shares would mix them.
#[cfg(feature = "testkit")]
pub(super) mod own {
    use std::cell::RefCell;
    use std::marker::PhantomData;
    use std::rc::Rc;

    use super::Process;
    use crate::telemetry::FeatureMask;

    thread_local! {
        static OWN: RefCell<Option<Rc<Process>>> = const { RefCell::new(None) };
    }

    /// While it lives, this thread behaves as a new process: no feature was used, and no host gave its name.
    #[derive(Debug)]
    pub struct FreshProcess(PhantomData<Rc<()>>);

    impl FreshProcess {
        /// Starts to look.
        #[must_use]
        pub fn start() -> Self {
            OWN.set(Some(Rc::default()));
            Self(PhantomData)
        }

        /// The token of the features so far.
        #[must_use]
        pub fn token(&self) -> Option<String> {
            current(|process| FeatureMask::token(&process.features))
        }

        /// Forgets the features so far.
        pub fn reset(&self) {
            OWN.set(Some(Rc::default()));
        }
    }

    impl Drop for FreshProcess {
        fn drop(&mut self) {
            OWN.set(None);
        }
    }

    pub(in crate::telemetry) fn current<R>(work: impl FnOnce(&Process) -> R) -> R {
        let own = OWN.with_borrow(Clone::clone);
        work(own.as_deref().unwrap_or(super::whole()))
    }
}
