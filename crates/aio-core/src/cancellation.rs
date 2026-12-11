use anyhow::Result;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Default)]
pub struct Cancellation(Arc<Signal>);

#[derive(Default)]
struct Signal {
    cancelled: AtomicBool,
    parent: Option<Cancellation>,
    linked: Option<Cancellation>,
}

#[derive(Debug, thiserror::Error)]
#[error("İşlem iptal edildi.")]
pub struct Cancelled;

impl Cancellation {
    pub fn child(&self) -> Self {
        Self(Arc::new(Signal {
            cancelled: AtomicBool::new(false),
            parent: Some(self.clone()),
            linked: None,
        }))
    }

    pub fn linked(&self, other: &Self) -> Self {
        Self(Arc::new(Signal {
            cancelled: AtomicBool::new(false),
            parent: Some(self.clone()),
            linked: Some(other.clone()),
        }))
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        let mut signal = self;
        let mut pending = Vec::new();
        loop {
            if signal.0.cancelled.load(Ordering::Acquire) {
                return true;
            }
            if let Some(linked) = signal.0.linked.as_ref() {
                pending.push(linked);
            }
            match signal.0.parent.as_ref().or_else(|| pending.pop()) {
                Some(parent) => signal = parent,
                None => return false,
            }
        }
    }

    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(Cancelled.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_one_login_does_not_cancel_service_or_next_attempt() {
        let parent = Cancellation::default();
        let first = parent.child();
        first.cancel();
        assert!(first.is_cancelled());
        assert!(!parent.is_cancelled());
        assert!(!parent.child().is_cancelled());
    }

    #[test]
    fn service_shutdown_cancels_every_child() {
        let parent = Cancellation::default();
        let first = parent.child();
        let second = parent.child();
        parent.cancel();
        assert!(first.is_cancelled());
        assert!(second.is_cancelled());
        assert!(parent.child().is_cancelled());
    }

    #[test]
    fn linked_request_observes_either_parent_without_cancelling_them() {
        for cancel_service in [true, false] {
            let service = Cancellation::default();
            let request = Cancellation::default();
            let linked = service.linked(&request);
            assert!(!linked.is_cancelled());
            if cancel_service {
                service.cancel();
            } else {
                request.cancel();
            }
            assert!(linked.is_cancelled());
        }
        let service = Cancellation::default();
        let request = Cancellation::default();
        service.linked(&request).cancel();
        assert!(!service.is_cancelled());
        assert!(!request.is_cancelled());
    }
}
