//! Production `Rpc` adapter: forwards collection calls to the shared gateway.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use eltdx_tools::gateway::GatewayHandle;
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::collect::{Rpc, RpcFuture};

impl Rpc for GatewayHandle {
    fn call(&self, method: &str, params: Value) -> RpcFuture<'_> {
        let handle = self.clone();
        let method = method.to_owned();
        Box::pin(async move {
            GatewayHandle::call(&handle, &method, params)
                .await
                .map_err(|error| error.to_string())
        })
    }
}

/// Caps how many collection requests are in flight **across every run in this
/// process**, at the gateway's connection count.
///
/// The gateway serialises requests on its connections, so a task's `concurrency`
/// only helps up to `pool_size`. Beyond that the surplus does not wait politely:
/// it queues inside the client *after* the 8 s wire deadline has already started
/// and comes back as `operation deadline elapsed`. Two tasks each running at
/// concurrency 8 against a pool of 8 that way lost 6 of 8 shards.
///
/// Acquiring a permit here moves that waiting to the console, before the request
/// exists and therefore before any deadline starts. The cost is latency, the
/// failure mode becomes "slow" instead of "failed", and the ceiling matches the
/// hardware rather than the sum of what the tasks asked for.
#[derive(Clone)]
pub struct ThrottledRpc {
    inner: GatewayHandle,
    /// Replaced, never mutated, so a capacity change applies to requests that
    /// start after it while in-flight ones keep the permit they already hold.
    permits: Arc<RwLock<Arc<Semaphore>>>,
    capacity: Arc<AtomicUsize>,
}

impl ThrottledRpc {
    pub fn new(inner: GatewayHandle, pool_size: usize) -> Self {
        let capacity = pool_size.max(1);
        Self {
            inner,
            permits: Arc::new(RwLock::new(Arc::new(Semaphore::new(capacity)))),
            capacity: Arc::new(AtomicUsize::new(capacity)),
        }
    }

    fn current(&self) -> Arc<Semaphore> {
        match self.permits.read() {
            Ok(guard) => Arc::clone(&guard),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    /// Permits currently available — surfaced by the health endpoint so an
    /// operator can tell "waiting on the gate" from "gateway is slow".
    pub fn available(&self) -> usize {
        self.current().available_permits()
    }

    /// Total permits, i.e. the concurrency ceiling for the whole process.
    pub fn capacity(&self) -> usize {
        self.capacity.load(Ordering::Relaxed)
    }

    /// Changes the ceiling for requests admitted from now on.
    ///
    /// Used when the live-quote endpoint is toggled: with it off its reserved
    /// sockets belong to collection again, and leaving the old, smaller
    /// semaphore in place would keep collection slow for no reason. Shrinking
    /// is gradual — in-flight requests are not cancelled.
    pub fn set_capacity(&self, capacity: usize) {
        let capacity = capacity.max(1);
        if capacity == self.capacity() {
            return;
        }
        let fresh = Arc::new(Semaphore::new(capacity));
        match self.permits.write() {
            Ok(mut guard) => *guard = fresh,
            Err(poisoned) => *poisoned.into_inner() = fresh,
        }
        self.capacity.store(capacity, Ordering::Relaxed);
    }
}

impl Rpc for ThrottledRpc {
    fn call(&self, method: &str, params: Value) -> RpcFuture<'_> {
        let inner = self.inner.clone();
        let permits = self.current();
        let method = method.to_owned();
        Box::pin(async move {
            // Held for exactly one request; dropping the future returns it, so a
            // cancelled run cannot leak the pool. `acquire_owned` only fails if
            // the semaphore is closed, which never happens here.
            let permit = permits
                .acquire_owned()
                .await
                .map_err(|error| error.to_string())?;
            let result = GatewayHandle::call(&inner, &method, params)
                .await
                .map_err(|error| error.to_string());
            drop(permit);
            result
        })
    }
}
