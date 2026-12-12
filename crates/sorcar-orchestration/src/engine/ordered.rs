//! Tokio mutexes with debug-only lock ordering for spawned tasks.
//!
//! Task IDs follow futures across threads and distinguish spawned subtasks. Each guard remembers
//! the acquiring task so it can remove its level on drop. Tokio's `block_on` root future has no
//! task ID, so acquisitions there are untracked.

use tokio::sync::{Mutex, MutexGuard};

#[cfg(debug_assertions)]
use std::collections::{HashMap, hash_map::Entry};
#[cfg(debug_assertions)]
use std::future::poll_fn;
#[cfg(debug_assertions)]
use std::ops::{Deref, DerefMut};
#[cfg(debug_assertions)]
use std::pin::pin;
#[cfg(debug_assertions)]
use std::sync::{LazyLock, Mutex as StdMutex, MutexGuard as StdMutexGuard, PoisonError};
#[cfg(debug_assertions)]
use tokio::task::{self, Id};

/// Lock levels in acquisition order.
#[cfg_attr(
    debug_assertions,
    derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)
)]
pub(super) enum Level {
    Store,
    Sessions,
    Operator,
}

/// Async mutex whose level is checked in debug builds.
#[cfg_attr(not(debug_assertions), repr(transparent))]
pub(super) struct OrderedMutex<T> {
    inner: Mutex<T>,
    #[cfg(debug_assertions)]
    level: Level,
}

impl<T> OrderedMutex<T> {
    /// Creates a mutex at the given level.
    pub(super) fn new(_level: Level, value: T) -> Self {
        Self {
            inner: Mutex::new(value),
            #[cfg(debug_assertions)]
            level: _level,
        }
    }

    /// Waits for the underlying Tokio mutex and tracks the returned guard.
    #[cfg(debug_assertions)]
    pub(super) async fn lock(&self) -> Guard<'_, T> {
        let mut lock = pin!(self.inner.lock());
        poll_fn(|cx| {
            let task = task::try_id();
            if let Some(id) = task {
                // Recheck each poll in case another branch of this task acquired a lock.
                check_order(id, self.level);
            }
            lock.as_mut().poll(cx).map(|inner| {
                if let Some(id) = task {
                    held_locks().entry(id).or_default().push(self.level);
                }
                Guard {
                    inner,
                    task,
                    level: self.level,
                }
            })
        })
        .await
    }

    /// Waits for the underlying Tokio mutex.
    #[cfg(not(debug_assertions))]
    pub(super) fn lock(&self) -> impl Future<Output = MutexGuard<'_, T>> {
        self.inner.lock()
    }
}

#[cfg(debug_assertions)]
fn held_locks() -> StdMutexGuard<'static, HashMap<Id, Vec<Level>>> {
    static HELD: LazyLock<StdMutex<HashMap<Id, Vec<Level>>>> = LazyLock::new(StdMutex::default);
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(debug_assertions)]
#[expect(
    clippy::panic,
    reason = "debug lock-order violations fail before waiting"
)]
fn check_order(task: Id, requested: Level) {
    let highest = held_locks()
        .get(&task)
        .and_then(|levels| levels.last())
        .copied();
    if let Some(held) = highest
        && requested <= held
    {
        panic!("lock order violation: cannot acquire {requested:?} while holding {held:?}");
    }
}

/// Tokio mutex guard registered with the acquiring task.
#[cfg(debug_assertions)]
pub(super) struct Guard<'a, T> {
    inner: MutexGuard<'a, T>,
    task: Option<Id>,
    level: Level,
}

#[cfg(debug_assertions)]
impl<T> Deref for Guard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.inner
    }
}

#[cfg(debug_assertions)]
impl<T> DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.inner
    }
}

#[cfg(debug_assertions)]
impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        if let Some(id) = self.task
            && let Entry::Occupied(mut entry) = held_locks().entry(id)
        {
            let levels = entry.get_mut();
            levels.retain(|level| *level != self.level);
            if levels.is_empty() {
                entry.remove();
            }
        }
    }
}
