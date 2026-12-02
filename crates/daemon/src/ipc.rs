//! The service end of the pipe. One thread waits for clients (asleep in the
//! OS while nobody connects); each client gets a reader thread that turns
//! lines into [`Event::Client`] for the main loop, and a writer thread that
//! sends replies and events back. Replies come from whichever thread has the
//! answer (the main loop, or a device worker for reads and writes), so a slow
//! device never blocks the tray.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};

use anyhow::Result;
use openperiph_ipc::{Connection, Reply, Request, ServiceLine, PROTOCOL_VERSION};
use tracing::{debug, info, warn};

use crate::service::{Event, Waker};

const STACK_SIZE: usize = 128 * 1024;

/// Where one request's reply goes.
pub struct Responder {
    id: u64,
    sink: Sender<ServiceLine>,
}

impl Responder {
    pub fn new(id: u64, sink: Sender<ServiceLine>) -> Self {
        Self { id, sink }
    }

    pub fn send(self, result: Result<Reply, String>) {
        // The client may have gone; nothing to do then.
        let _ = self.sink.send(ServiceLine::Reply {
            id: self.id,
            result,
        });
    }

    pub fn ok(self, reply: Reply) {
        self.send(Ok(reply))
    }

    pub fn err(self, e: impl std::fmt::Display) {
        self.send(Err(e.to_string()))
    }

    /// A responder whose reply lands on the returned receiver (tests).
    #[cfg(test)]
    pub fn channel(id: u64) -> (Self, mpsc::Receiver<ServiceLine>) {
        let (tx, rx) = mpsc::channel();
        (Self::new(id, tx), rx)
    }
}

#[derive(Debug)]
pub enum ClientEvent {
    /// A client that wants events finished its handshake.
    Subscribed {
        conn: u64,
        sink: Sender<ServiceLine>,
    },
    Request {
        request: Request,
        reply: ResponderBox,
    },
    Disconnected {
        conn: u64,
    },
}

/// `Responder` with a `Debug` impl, so `Event` stays printable.
pub struct ResponderBox(pub Responder);

impl std::fmt::Debug for ResponderBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Responder({})", self.0.id)
    }
}

/// Start listening. Fails if the pipe can't be created; the service then
/// runs without clients (tray and alerts still work).
pub fn start(events: Sender<Event>, waker: Waker) -> Result<()> {
    let name = openperiph_ipc::socket_name();
    let listener = openperiph_ipc::bind(&name)?;
    info!(%name, "listening for clients");
    std::thread::Builder::new()
        .name("ipc-accept".into())
        .stack_size(STACK_SIZE)
        .spawn(move || {
            static NEXT: AtomicU64 = AtomicU64::new(1);
            loop {
                match listener.accept() {
                    Ok(conn) => {
                        let id = NEXT.fetch_add(1, Ordering::Relaxed);
                        let (events, waker) = (events.clone(), waker.clone());
                        let r = std::thread::Builder::new()
                            .name(format!("ipc-{id}"))
                            .stack_size(STACK_SIZE)
                            .spawn(move || serve(id, conn, events, waker));
                        if let Err(e) = r {
                            warn!("could not start a client thread: {e}");
                        }
                    }
                    Err(e) => {
                        warn!("accepting a client failed: {e}");
                        std::thread::sleep(std::time::Duration::from_millis(200));
                    }
                }
            }
        })?;
    Ok(())
}

fn serve(conn: u64, c: Connection, events: Sender<Event>, waker: Waker) {
    let Connection {
        mut reader,
        mut writer,
    } = c;
    let (sink, outbox) = mpsc::channel::<ServiceLine>();
    let writer_thread = std::thread::Builder::new()
        .name(format!("ipc-{conn}-out"))
        .stack_size(STACK_SIZE)
        .spawn(move || {
            for line in outbox {
                if writer.send(&line).is_err() {
                    break;
                }
            }
        });
    if writer_thread.is_err() {
        return;
    }

    let mut greeted = false;
    let mut subscribed = false;
    while let Some(line) = reader.next() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                Responder::new(0, sink.clone()).err(e);
                continue;
            }
        };
        let reply = Responder::new(line.id, sink.clone());
        match line.request {
            Request::Hello {
                version,
                client,
                subscribe,
            } => {
                if version != PROTOCOL_VERSION {
                    reply.err(format!(
                        "protocol version {version} is not supported (the service speaks {PROTOCOL_VERSION})"
                    ));
                    break;
                }
                debug!(conn, %client, subscribe, "client connected");
                greeted = true;
                reply.ok(Reply::Hello {
                    version: PROTOCOL_VERSION,
                    service: env!("CARGO_PKG_VERSION").into(),
                });
                if subscribe && !subscribed {
                    subscribed = true;
                    let _ = events.send(Event::Client(ClientEvent::Subscribed {
                        conn,
                        sink: sink.clone(),
                    }));
                    waker.wake();
                }
            }
            _ if !greeted => {
                reply.err("send Hello first");
                break;
            }
            request => {
                let _ = events.send(Event::Client(ClientEvent::Request {
                    request,
                    reply: ResponderBox(reply),
                }));
                waker.wake();
            }
        }
    }
    debug!(conn, "client disconnected");
    if subscribed {
        let _ = events.send(Event::Client(ClientEvent::Disconnected { conn }));
        waker.wake();
    }
    // The writer thread ends once every copy of `sink` is gone (the service
    // drops its copy on `Disconnected`, workers after their reply).
}
