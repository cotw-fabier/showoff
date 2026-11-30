//! Surface tokens: how pixels reach Swift without crossing as bytes.
//!
//! An op that produces an IOSurface (`capture.snapshot`) parks it here and
//! replies with a token. The front-end redeems the token once, through
//! `so_surface_take`, within [`SURFACE_TTL`]. A surface nobody collects is
//! dropped, which releases it.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

/// How long a token can be redeemed.
pub const SURFACE_TTL: Duration = Duration::from_secs(10);

/// An owned, retained platform surface (an `IOSurfaceRef` on macOS).
///
/// Dropping it releases the surface. `showoff-core` holds these without
/// looking inside, so it needs no `unsafe`.
pub trait RetainedSurface: Send + 'static {
    /// Give up ownership: the pointer returned carries the +1 retain, and
    /// whoever receives it must release it.
    fn into_raw(self: Box<Self>) -> *mut c_void;
}

struct Parked {
    surface: Box<dyn RetainedSurface>,
    expires: Instant,
}

struct Inner {
    next_token: u64,
    parked: HashMap<u64, Parked>,
}

/// The table of surfaces waiting to be collected. Cloning shares the table.
#[derive(Clone)]
pub struct SurfaceRegistry {
    ttl: Duration,
    inner: Arc<Mutex<Inner>>,
}

impl std::fmt::Debug for SurfaceRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SurfaceRegistry")
            .field("ttl", &self.ttl)
            .field("parked", &self.inner.lock().parked.len())
            .finish()
    }
}

impl Default for SurfaceRegistry {
    fn default() -> Self {
        Self::with_ttl(SURFACE_TTL)
    }
}

impl SurfaceRegistry {
    /// A registry whose tokens live for `ttl`.
    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            ttl,
            inner: Arc::new(Mutex::new(Inner {
                next_token: 1,
                parked: HashMap::new(),
            })),
        }
    }

    /// Park a surface and return its token. Tokens are never 0 and never
    /// reused within a process.
    ///
    /// Inside a tokio runtime this also schedules the surface's release at
    /// expiry; outside one, expired surfaces are released by the next
    /// [`insert`](Self::insert) or [`take`](Self::take).
    pub fn insert(&self, surface: Box<dyn RetainedSurface>) -> u64 {
        let token = {
            let mut inner = self.inner.lock();
            let expired = Self::remove_expired(&mut inner);
            let token = inner.next_token;
            inner.next_token += 1;
            inner.parked.insert(
                token,
                Parked {
                    surface,
                    expires: Instant::now() + self.ttl,
                },
            );
            drop(inner);
            // Released outside the lock.
            drop(expired);
            token
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            // Weak, so a pending timer does not keep parked surfaces alive
            // after the registry is gone.
            let inner = Arc::downgrade(&self.inner);
            let ttl = self.ttl;
            runtime.spawn(async move {
                tokio::time::sleep(ttl).await;
                if let Some(inner) = inner.upgrade() {
                    let expired = Self::remove_expired(&mut inner.lock());
                    drop(expired);
                }
            });
        }
        token
    }

    /// Redeem a token: the surface, or `None` if the token is unknown, was
    /// already redeemed, or expired.
    pub fn take(&self, token: u64) -> Option<Box<dyn RetainedSurface>> {
        let (found, expired) = {
            let mut inner = self.inner.lock();
            let expired = Self::remove_expired(&mut inner);
            (inner.parked.remove(&token), expired)
        };
        drop(expired);
        found.map(|parked| parked.surface)
    }

    /// Release every expired surface.
    pub fn purge(&self) {
        let expired = Self::remove_expired(&mut self.inner.lock());
        drop(expired);
    }

    /// How many surfaces are parked, expired ones included.
    pub fn len(&self) -> usize {
        self.inner.lock().parked.len()
    }

    /// Whether nothing is parked.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn remove_expired(inner: &mut Inner) -> Vec<Parked> {
        let now = Instant::now();
        let tokens: Vec<u64> = inner
            .parked
            .iter()
            .filter(|(_, parked)| parked.expires <= now)
            .map(|(token, _)| *token)
            .collect();
        tokens
            .into_iter()
            .filter_map(|token| inner.parked.remove(&token))
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A stand-in surface that counts its releases.
    pub(crate) struct FakeSurface {
        pub(crate) address: usize,
        pub(crate) released: Arc<AtomicUsize>,
    }

    impl RetainedSurface for FakeSurface {
        fn into_raw(self: Box<Self>) -> *mut c_void {
            self.address as *mut c_void
        }
    }

    impl Drop for FakeSurface {
        fn drop(&mut self) {
            self.released.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn fake(released: &Arc<AtomicUsize>) -> Box<FakeSurface> {
        Box::new(FakeSurface {
            address: 0x1000,
            released: released.clone(),
        })
    }

    #[test]
    fn a_token_is_single_use() {
        let released = Arc::new(AtomicUsize::new(0));
        let registry = SurfaceRegistry::default();
        let token = registry.insert(fake(&released));
        assert_ne!(token, 0);
        let surface = registry.take(token).unwrap();
        assert_eq!(surface.into_raw() as usize, 0x1000);
        assert!(registry.take(token).is_none());
        assert!(registry.take(token + 1).is_none());
        assert!(registry.is_empty());
    }

    #[test]
    fn tokens_are_distinct() {
        let released = Arc::new(AtomicUsize::new(0));
        let registry = SurfaceRegistry::default();
        let a = registry.insert(fake(&released));
        let b = registry.insert(fake(&released));
        assert_ne!(a, b);
        assert_eq!(registry.len(), 2);
    }

    #[test]
    fn an_expired_token_gives_nothing_and_the_surface_is_released() {
        let released = Arc::new(AtomicUsize::new(0));
        let registry = SurfaceRegistry::with_ttl(Duration::from_millis(20));
        let token = registry.insert(fake(&released));
        std::thread::sleep(Duration::from_millis(40));
        assert!(registry.take(token).is_none());
        assert_eq!(released.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn inside_a_runtime_expiry_releases_without_another_call() {
        let released = Arc::new(AtomicUsize::new(0));
        let registry = SurfaceRegistry::with_ttl(Duration::from_millis(20));
        registry.insert(fake(&released));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(released.load(Ordering::SeqCst), 1);
        assert!(registry.is_empty());
    }
}
