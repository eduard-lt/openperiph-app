//! A client connection to the service. Blocking, thread-safe (`&self`), with
//! one reader thread that routes replies to their callers and events to the
//! receiver from [`Client::take_events`].

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use interprocess::local_socket::prelude::*;
use interprocess::local_socket::{GenericNamespaced, Stream};

use crate::server::Shared;

use crate::{
    decode, encode, socket_name, ClientLine, Config, DeviceSummary, Event, ModuleInfo, Reply,
    Request, ServiceLine, SettingState, UnknownDevice, Value, PROTOCOL_VERSION,
};

/// Long enough for a DDC/CI monitor to answer every setting.
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);

type Pending = Arc<Mutex<HashMap<u64, Sender<Result<Reply, String>>>>>;

pub struct Client {
    send: Mutex<Shared>,
    next_id: AtomicU64,
    pending: Pending,
    events: Mutex<Option<Receiver<Event>>>,
    service: String,
}

impl Client {
    /// Connect to this user's service. Fails at once if it isn't running.
    pub fn connect(client: &str, subscribe: bool) -> Result<Self> {
        Self::connect_to(&socket_name(), client, subscribe)
    }

    pub fn connect_to(name: &str, client: &str, subscribe: bool) -> Result<Self> {
        let ns = name.to_ns_name::<GenericNamespaced>()?;
        let stream = Stream::connect(ns).with_context(|| format!("connecting to {name}"))?;
        let stream = Arc::new(stream);
        let (recv, send) = (Shared(stream.clone()), Shared(stream));

        let pending: Pending = Arc::default();
        let (events_tx, events_rx) = mpsc::channel();
        {
            let pending = pending.clone();
            std::thread::Builder::new()
                .name("ipc-client".into())
                .stack_size(128 * 1024)
                .spawn(move || read_loop(BufReader::new(recv), pending, events_tx))?;
        }

        let mut c = Self {
            send: Mutex::new(send),
            next_id: AtomicU64::new(1),
            pending,
            events: Mutex::new(subscribe.then_some(events_rx)),
            service: String::new(),
        };
        match c.request(Request::Hello {
            version: PROTOCOL_VERSION,
            client: client.into(),
            subscribe,
        })? {
            Reply::Hello { service, .. } => c.service = service,
            other => bail!("unexpected hello reply: {other:?}"),
        }
        Ok(c)
    }

    /// The service's version, from the handshake.
    pub fn service_version(&self) -> &str {
        &self.service
    }

    /// Events pushed by the service (only if connected with `subscribe`).
    /// The receiver disconnects when the service goes away.
    pub fn take_events(&self) -> Option<Receiver<Event>> {
        self.events.lock().unwrap().take()
    }

    /// Send a request without waiting; the reply arrives on the receiver.
    pub fn send(&self, request: Request) -> Result<Receiver<Result<Reply, String>>> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let line = encode(&ClientLine { id, request });
        let r = self.send.lock().unwrap().write_all(line.as_bytes());
        if let Err(e) = r {
            self.pending.lock().unwrap().remove(&id);
            return Err(e).context("sending to the service");
        }
        Ok(rx)
    }

    /// Send a request and wait for its reply.
    pub fn request(&self, request: Request) -> Result<Reply> {
        let rx = self.send(request)?;
        match rx.recv_timeout(REPLY_TIMEOUT) {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(e)) => Err(anyhow!(e)),
            Err(mpsc::RecvTimeoutError::Timeout) => bail!("the service didn't answer in time"),
            Err(mpsc::RecvTimeoutError::Disconnected) => bail!("the service closed the connection"),
        }
    }

    pub fn list_devices(&self) -> Result<(Vec<DeviceSummary>, Vec<UnknownDevice>)> {
        match self.request(Request::ListDevices)? {
            Reply::Devices { devices, unknown } => Ok((devices, unknown)),
            other => unexpected(other),
        }
    }

    pub fn get_settings(&self, device: &str) -> Result<Vec<SettingState>> {
        match self.request(Request::GetSettings {
            device: device.into(),
        })? {
            Reply::Settings { settings } => Ok(settings),
            other => unexpected(other),
        }
    }

    pub fn get(&self, device: &str, setting: &str) -> Result<Value> {
        match self.request(Request::Get {
            device: device.into(),
            setting: setting.into(),
        })? {
            Reply::Value { value } => Ok(value),
            other => unexpected(other),
        }
    }

    pub fn set(&self, device: &str, setting: &str, value: Value) -> Result<()> {
        match self.request(Request::Set {
            device: device.into(),
            setting: setting.into(),
            value,
        })? {
            Reply::Done => Ok(()),
            other => unexpected(other),
        }
    }

    pub fn list_modules(&self) -> Result<Vec<ModuleInfo>> {
        match self.request(Request::ListModules)? {
            Reply::Modules { modules } => Ok(modules),
            other => unexpected(other),
        }
    }

    pub fn get_config(&self) -> Result<Config> {
        match self.request(Request::GetConfig)? {
            Reply::Config { config } => Ok(config),
            other => unexpected(other),
        }
    }

    pub fn set_config(&self, config: Config) -> Result<()> {
        match self.request(Request::SetConfig { config })? {
            Reply::Done => Ok(()),
            other => unexpected(other),
        }
    }
}

fn unexpected<T>(reply: Reply) -> Result<T> {
    bail!("unexpected reply from the service: {reply:?}")
}

fn read_loop(mut reader: impl BufRead, pending: Pending, events: Sender<Event>) {
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        match decode::<ServiceLine>(&line) {
            Ok(ServiceLine::Reply { id, result }) => {
                if let Some(tx) = pending.lock().unwrap().remove(&id) {
                    let _ = tx.send(result);
                }
            }
            Ok(ServiceLine::Event(e)) => {
                let _ = events.send(e);
            }
            // A newer service may send events this client doesn't know.
            Err(_) => {}
        }
    }
    // Waiting callers see "closed the connection".
    pending.lock().unwrap().clear();
}
