use super::Error;
use std::{
    fs::File,
    io::{self, Read, Write},
    time::Duration,
};
use tokio::{
    io::{Interest, unix::AsyncFd},
    time::timeout,
};
pub(crate) async fn send(
    fd: &AsyncFd<File>,
    mut bytes: &[u8],
    limit: Duration,
    label: &str,
) -> Result<(), Error> {
    timeout(limit, async {
        while !bytes.is_empty() {
            let written = fd
                .async_io(Interest::WRITABLE, |mut file| file.write(bytes))
                .await
                .map_err(|e| write_error(label, e))?;
            if written == 0 {
                return Err(write_error(label, io::ErrorKind::WriteZero.into()));
            }
            bytes = &bytes[written..];
        }
        Ok(())
    })
    .await
    .map_err(|_| Error::Timeout)?
}

fn write_error(label: &str, error: io::Error) -> Error {
    Error::Link(crate::diag!(
        "printer.protocol.link.write",
        link = label,
        error = error
    ))
}

/// A single nonblocking attempt. A missing readiness event or EAGAIN submits no bytes.
pub(crate) fn try_send(fd: &AsyncFd<File>, bytes: &[u8], label: &str) -> Result<usize, Error> {
    match fd.try_io(Interest::WRITABLE, |mut file| file.write(bytes)) {
        Ok(0) => Err(write_error(label, io::ErrorKind::WriteZero.into())),
        Ok(n) => Ok(n),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(0),
        Err(e) => Err(write_error(label, e)),
    }
}

pub(crate) async fn recv(
    fd: &AsyncFd<File>,
    wait: Duration,
    label: &str,
) -> Result<Option<Vec<u8>>, Error> {
    let mut data = [0; 1024];
    // A synchronous checkpoint can finish before the reactor has delivered its next
    // readiness event. Sample the nonblocking descriptor itself on the pre-write drain.
    let result = if wait.is_zero() {
        match fd.try_io(Interest::READABLE, |mut file| file.read(&mut data)) {
            // Clear stale reactor readiness, but also catch newly arrived bytes when
            // readiness hasn't reached this task yet.
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => match fd.get_ref().read(&mut data) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                result => result,
            },
            result => result,
        }
    } else {
        match timeout(
            wait,
            fd.async_io(Interest::READABLE, |mut file| file.read(&mut data)),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => return Ok(None),
        }
    };
    match result {
        Ok(0) => Err(Error::Disconnected),
        Ok(n) => Ok(Some(data[..n].to_vec())),
        Err(e) => Err(Error::Link(crate::diag!(
            "printer.protocol.link.read",
            link = label,
            error = e
        ))),
    }
}
