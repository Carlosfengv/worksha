//! Only one routing worker per gateway waits for SQLite's single writer.
//! Other turns queue asynchronously, outside the shared blocking pool.
use crate::{AppState, blocking};
use local_agent_core::{Store, StoreWriter, providers::ConfigError};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Mutex, time::Instant};

pub(crate) struct RouteStore {
    writer: StoreWriter,
    readers: blocking::StoreReaders,
    queue: Arc<Mutex<()>>,
    read_capacity: Arc<tokio::sync::Semaphore>,
}

impl AppState {
    pub(crate) fn route_store(&self) -> RouteStore {
        RouteStore {
            writer: self.store.clone(),
            readers: self.store_readers.clone(),
            queue: self.observation.route_writer.clone(),
            read_capacity: self.observation.route_readers.clone(),
        }
    }
}

fn busy() -> ConfigError {
    ConfigError::new("route_writer_busy", "动态路由存储繁忙，请稍后再试")
}

impl RouteStore {
    // The entry-point credential checks also use this pool. Acquire a slot
    // before dispatching blocking work, including for migrated bindings.
    pub(crate) async fn with_read_slot<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, blocking::Error> {
        let permit = tokio::time::timeout(
            Duration::from_secs(3),
            self.read_capacity.clone().acquire_owned(),
        )
        .await
        .map_err(|_| blocking::Error::Busy)?
        .map_err(|_| blocking::Error::Unavailable)?;
        blocking::run(move || {
            let _permit = permit;
            work()
        })
        .await
    }

    pub(super) async fn read<T: Send + 'static>(
        self,
        work: impl FnOnce(&Store) -> Result<T, ConfigError> + Send + 'static,
    ) -> Result<T, ConfigError> {
        let readers = self.readers.clone();
        let snapshot = move |store: &Store| store.read_snapshot(work);
        match self
            .with_read_slot(move || readers.try_read(snapshot))
            .await
            .map_err(blocking::config_error)?
        {
            Ok(result) => result,
            // A busy reader pool must not turn a burst into immediate 503s.
            Err(unstarted) => self.write(unstarted).await,
        }
    }

    pub(super) async fn write<T: Send + 'static>(
        self,
        work: impl FnOnce(&Store) -> Result<T, ConfigError> + Send + 'static,
    ) -> Result<T, ConfigError> {
        let deadline = Instant::now() + Duration::from_secs(6);
        let turn = tokio::time::timeout_at(deadline, self.queue.lock_owned())
            .await
            .map_err(|_| busy())?;
        // A cancelled caller cannot release the turn while its synchronous
        // operation is in progress. No HTTP request runs under this guard.
        tokio::task::spawn_blocking(move || {
            let _turn = turn;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(busy());
            }
            let guard = self
                .writer
                .try_lock_for(remaining)
                .map_err(|_| ConfigError::new("routing_unavailable", "动态路由存储已变化"))?
                .ok_or_else(busy)?;
            work(&guard)
        })
        .await
        .map_err(|_| blocking::config_error(blocking::Error::Unavailable))?
    }
}
