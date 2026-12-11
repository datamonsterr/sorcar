//! The managed SO daemon connection (RPC-013).
//!
//! `SoConnection` owns two SO connections, both created lazily:
//!
//! * an **Operator** connection (ADR-0020) for everything except spawning: it also carries the
//!   single subscribe-all event stream;
//! * a plain **session** connection (`hello`, depth 0), because Operator/Inspect connections
//!   cannot `spawn_agent`.
//!
//! While either connection is open the daemon does not idle-exit: `idle_monitor` in
//! `so-supervisor` resets its clock whenever `connected_clients() > 0`, so no keepalive
//! traffic is needed (`tests/rpc_013.rs` proves it).
//!
//! When the daemon goes away a watcher notices the notification channel closing, reconnects
//! in the background (re-sending `hello` and re-creating the subscription) and publishes
//! [`SoEvent::Reconnected`]; calls made in the meantime reconnect on demand.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use so_core::Event;
use so_core::proto::{
    NOTIFICATION_SUBSCRIPTION_EVENT, NOTIFICATION_SUBSCRIPTION_LAGGED, Notification,
    SubscribeParams, SubscriptionEvent, SubscriptionLagged,
};
use so_supervisor::{ClientError, SupervisorClient};
use tokio::sync::{Mutex as AsyncMutex, broadcast, mpsc};
use tokio::task::JoinHandle;

use crate::{SoConfig, SoError};

const EVENT_BUFFER: usize = 1024;
const RECONNECT_MIN: Duration = Duration::from_millis(100);
const RECONNECT_MAX: Duration = Duration::from_secs(3);

/// A live update from SO.
#[derive(Debug, Clone, PartialEq)]
pub enum SoEvent {
    /// An event of some run, from the subscribe-all subscription.
    Run(Event),
    /// The daemon dropped `dropped` events for this slow client: resync with `list_runs`.
    Lagged {
        /// Number of events that were not delivered.
        dropped: u64,
    },
    /// The daemon connection was re-established (and the subscription re-created). Events
    /// emitted while it was down are lost: resync with `list_runs`.
    Reconnected,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Operator,
    Session,
}

struct Conn {
    client: SupervisorClient,
    /// Set by the watcher when the notification channel closes, or by a failed call.
    dead: Arc<AtomicBool>,
    subscribed: AtomicBool,
    watcher: JoinHandle<()>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.watcher.abort();
    }
}

#[derive(Default)]
struct Slot {
    conn: Option<Arc<Conn>>,
    /// A connection existed before: the next successful connect is a reconnect.
    ever_connected: bool,
}

struct Inner {
    cfg: SoConfig,
    operator: AsyncMutex<Slot>,
    session: AsyncMutex<Slot>,
    events: broadcast::Sender<SoEvent>,
    events_wanted: AtomicBool,
    reconnecting: AtomicBool,
    reconnector: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self
            .reconnector
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            h.abort();
        }
    }
}

/// Clone-able handle to the SO daemon. See the [module docs](self).
#[derive(Clone)]
pub struct SoConnection {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for SoConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SoConnection")
            .field("config", &self.inner.cfg)
            .finish_non_exhaustive()
    }
}

impl SoConnection {
    /// A handle that connects on first use. Nothing happens until a method is called.
    pub fn new(cfg: SoConfig) -> Self {
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        Self {
            inner: Arc::new(Inner {
                cfg,
                operator: AsyncMutex::new(Slot::default()),
                session: AsyncMutex::new(Slot::default()),
                events,
                events_wanted: AtomicBool::new(false),
                reconnecting: AtomicBool::new(false),
                reconnector: Mutex::new(None),
            }),
        }
    }

    /// The configuration this handle was created with.
    pub fn config(&self) -> &SoConfig {
        &self.inner.cfg
    }

    /// Connects the Operator connection now (starting the daemon if needed) instead of on the
    /// first call. Fails with [`SoError::Unreachable`] after `connect_timeout`.
    pub async fn connect(&self) -> Result<(), SoError> {
        self.inner.conn(Role::Operator).await.map(|_| ())
    }

    /// Live events. The subscribe-all subscription starts in the background on the first
    /// call (and survives reconnects); use [`SoConnection::subscribe_events`] to wait until it
    /// is established. Must be called inside a tokio runtime to start the subscription.
    pub fn events(&self) -> broadcast::Receiver<SoEvent> {
        let rx = self.inner.events.subscribe();
        if !self.inner.events_wanted.swap(true, Ordering::SeqCst)
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            let inner = self.inner.clone();
            rt.spawn(async move {
                if inner.conn(Role::Operator).await.is_err() {
                    inner.kick_reconnect();
                }
            });
        }
        rx
    }

    /// Like [`SoConnection::events`], but returns only once the subscription is live, so events
    /// of runs started afterwards cannot be missed.
    pub async fn subscribe_events(&self) -> Result<broadcast::Receiver<SoEvent>, SoError> {
        let rx = self.inner.events.subscribe();
        self.inner.events_wanted.store(true, Ordering::SeqCst);
        self.inner.conn(Role::Operator).await?;
        Ok(rx)
    }

    /// Calls `method` on the connection for `role`. After a lost connection the call
    /// reconnects first; idempotent calls are also retried once if the connection died
    /// mid-call, others report [`SoError::Disconnected`] (they may have reached the daemon).
    pub(crate) async fn rpc<P, R>(
        &self,
        role: Role,
        method: &str,
        params: &P,
        idempotent: bool,
    ) -> Result<R, SoError>
    where
        P: Serialize + ?Sized,
        R: DeserializeOwned,
    {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let conn = self.inner.conn(role).await?;
            match conn.client.call::<&P, R>(method, params).await {
                Ok(r) => return Ok(r),
                Err(ClientError::Disconnected) => {
                    conn.dead.store(true, Ordering::SeqCst);
                    if idempotent && attempt < 2 {
                        continue;
                    }
                    return Err(SoError::Disconnected);
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl Inner {
    /// The live connection for `role`, (re)connecting when there is none.
    async fn conn(self: &Arc<Self>, role: Role) -> Result<Arc<Conn>, SoError> {
        let slot_lock = match role {
            Role::Operator => &self.operator,
            Role::Session => &self.session,
        };
        let mut slot = slot_lock.lock().await;
        if let Some(c) = &slot.conn
            && !c.dead.load(Ordering::SeqCst)
        {
            let c = c.clone();
            if role == Role::Operator && self.wants_subscription(&c) {
                subscribe(&c).await?;
            }
            return Ok(c);
        }
        slot.conn = None;

        let client = self.connect_client(role).await?;
        let Some(rx) = client.notifications() else {
            return Err(SoError::Other("notification channel already taken".into()));
        };
        let dead = Arc::new(AtomicBool::new(false));
        let watcher = tokio::spawn(watch(
            Arc::downgrade(self),
            role,
            dead.clone(),
            rx,
            self.events.clone(),
        ));
        let conn = Arc::new(Conn {
            client,
            dead,
            subscribed: AtomicBool::new(false),
            watcher,
        });
        if role == Role::Operator && self.wants_subscription(&conn) {
            subscribe(&conn).await?;
        }
        let reconnected = slot.ever_connected;
        slot.ever_connected = true;
        slot.conn = Some(conn.clone());
        drop(slot);
        if reconnected && role == Role::Operator {
            // Nobody listening is fine.
            let _ = self.events.send(SoEvent::Reconnected);
        }
        Ok(conn)
    }

    fn wants_subscription(&self, conn: &Conn) -> bool {
        self.events_wanted.load(Ordering::SeqCst) && !conn.subscribed.load(Ordering::SeqCst)
    }

    async fn connect_client(&self, role: Role) -> Result<SupervisorClient, SoError> {
        let cfg = &self.cfg;
        let socket = cfg.socket_display();
        let cwd = cfg.cwd.to_string_lossy().into_owned();
        let sock = cfg.endpoint.as_path();
        let attempt = async {
            match role {
                Role::Operator => SupervisorClient::connect_or_spawn_operator(
                    sock,
                    &cfg.paths,
                    || cfg.spawn(),
                    &cfg.client_name,
                    &cwd,
                )
                .await
                .map(|(c, _)| c),
                Role::Session => SupervisorClient::connect_or_spawn_hello(
                    sock,
                    || cfg.spawn(),
                    &cfg.client_name,
                    &cwd,
                    None,
                    Some(std::process::id()),
                )
                .await
                .map(|(c, _)| c),
            }
        };
        match tokio::time::timeout(cfg.connect_timeout, attempt).await {
            Err(_) => Err(SoError::unreachable(
                &socket,
                format!("no hello answer within {:?}", cfg.connect_timeout),
            )),
            Ok(Err(e)) => Err(SoError::from_connect(e, &socket)),
            Ok(Ok(client)) => Ok(client),
        }
    }

    /// Starts the background reconnect loop unless one is already running.
    fn kick_reconnect(self: &Arc<Self>) {
        if self.reconnecting.swap(true, Ordering::SeqCst) {
            return;
        }
        let handle = tokio::spawn(reconnect_loop(Arc::downgrade(self)));
        *self.reconnector.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
    }

    async fn operator_is_dead(&self) -> bool {
        match &self.operator.lock().await.conn {
            Some(c) => c.dead.load(Ordering::SeqCst),
            None => true,
        }
    }
}

async fn subscribe(conn: &Conn) -> Result<(), SoError> {
    match conn.client.subscribe(&SubscribeParams::default()).await {
        Ok(_) => {
            conn.subscribed.store(true, Ordering::SeqCst);
            Ok(())
        }
        Err(e) => {
            if matches!(e, ClientError::Disconnected) {
                conn.dead.store(true, Ordering::SeqCst);
            }
            Err(e.into())
        }
    }
}

/// Forwards subscription notifications (Operator) and detects the connection closing.
async fn watch(
    weak: Weak<Inner>,
    role: Role,
    dead: Arc<AtomicBool>,
    mut rx: mpsc::UnboundedReceiver<Notification>,
    events: broadcast::Sender<SoEvent>,
) {
    while let Some(note) = rx.recv().await {
        if role != Role::Operator {
            continue;
        }
        let event = match note.method.as_str() {
            NOTIFICATION_SUBSCRIPTION_EVENT => {
                serde_json::from_value::<SubscriptionEvent>(note.params)
                    .ok()
                    .map(|e| SoEvent::Run(e.event))
            }
            NOTIFICATION_SUBSCRIPTION_LAGGED => {
                serde_json::from_value::<SubscriptionLagged>(note.params)
                    .ok()
                    .map(|l| SoEvent::Lagged { dropped: l.dropped })
            }
            _ => None,
        };
        if let Some(event) = event {
            // No receivers is fine.
            let _ = events.send(event);
        }
    }
    dead.store(true, Ordering::SeqCst);
    if role == Role::Operator
        && let Some(inner) = weak.upgrade()
    {
        inner.kick_reconnect();
    }
}

/// Retries `conn(Operator)` with backoff until it holds a live connection again, or every
/// `SoConnection` handle is gone.
async fn reconnect_loop(weak: Weak<Inner>) {
    let mut delay = RECONNECT_MIN;
    loop {
        {
            let Some(inner) = weak.upgrade() else { return };
            if inner.conn(Role::Operator).await.is_ok() {
                inner.reconnecting.store(false, Ordering::SeqCst);
                // The new connection may already have died again, before a watcher could kick.
                if !inner.operator_is_dead().await
                    || inner.reconnecting.swap(true, Ordering::SeqCst)
                {
                    return;
                }
                delay = RECONNECT_MIN;
            }
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(RECONNECT_MAX);
    }
}
