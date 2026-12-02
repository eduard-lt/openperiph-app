//! The service's side: listen on the pipe / socket and read and write lines.
//! Threading and request handling live in the service.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::Arc;

use anyhow::{Context, Result};
use interprocess::local_socket::prelude::*;
use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Stream};

use crate::{decode, encode, ClientLine, ServiceLine};

/// Lines longer than this are refused: no request comes close, and a stuck
/// or hostile client can't make the service buffer without limit.
const MAX_LINE: usize = 64 * 1024;

pub struct Listener(interprocess::local_socket::Listener);

pub fn bind(name: &str) -> Result<Listener> {
    let ns = name.to_ns_name::<GenericNamespaced>()?;
    let l = ListenerOptions::new()
        .name(ns)
        .create_sync()
        .with_context(|| format!("listening on {name}"))?;
    Ok(Listener(l))
}

impl Listener {
    /// Block until a client connects.
    pub fn accept(&self) -> io::Result<Connection> {
        let stream = Arc::new(self.0.accept()?);
        Ok(Connection {
            reader: Reader(BufReader::new(Shared(stream.clone()))),
            writer: Writer(Shared(stream)),
        })
    }
}

pub struct Connection {
    pub reader: Reader,
    pub writer: Writer,
}

pub struct Reader(BufReader<Shared>);

impl Reader {
    /// The next request. `None` when the client hung up (or broke the
    /// framing); `Some(Err)` for a line that isn't a valid request.
    pub fn next(&mut self) -> Option<Result<ClientLine, String>> {
        let mut line = String::new();
        let n = (&mut self.0)
            .take(MAX_LINE as u64 + 1)
            .read_line(&mut line)
            .ok()?;
        if n == 0 || (n > MAX_LINE && !line.ends_with('\n')) {
            return None;
        }
        Some(decode(&line).map_err(|e| format!("bad request: {e}")))
    }
}

pub struct Writer(Shared);

impl Writer {
    pub fn send(&mut self, line: &ServiceLine) -> io::Result<()> {
        self.0.write_all(encode(line).as_bytes())
    }
}

/// One stream used from two threads: named pipes and Unix sockets both allow
/// a read and a write at the same time.
pub(crate) struct Shared(pub(crate) Arc<Stream>);

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.0).write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}
