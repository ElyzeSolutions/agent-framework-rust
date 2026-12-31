//! Reads the outputs of a program until it ends.

use std::io;
use std::pin::pin;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::time::timeout;

use super::buffer::{OutputBuffer, OutputLimits};
use crate::process::{GRACE, Process};

/// How many bytes one read can give.
pub(super) const CHUNK: usize = 64 * 1024;

/// What a program wrote until it ended or was ended.
#[derive(Debug)]
#[non_exhaustive]
pub struct Captured {
    /// The normal output.
    pub stdout: OutputBuffer,
    /// The error output.
    pub stderr: OutputBuffer,
    /// Whether the program was ended after its time.
    pub timed_out: bool,
}

/// How long a program can run, and what is kept of its outputs.
#[derive(Debug, Clone, Copy)]
pub struct CaptureOptions {
    /// The time for the program. Without one it can run for ever.
    pub timeout: Option<Duration>,
    /// How much of each output is kept.
    pub limits: OutputLimits,
    /// How long an output can stay open after the end of the tree. A program that left the tree can hold it.
    pub drain: Duration,
}

impl Default for CaptureOptions {
    /// No timeout, 64 KiB for each output, and 2 seconds after the end.
    fn default() -> Self {
        Self {
            timeout: None,
            limits: OutputLimits::default(),
            drain: GRACE,
        }
    }
}

/// Reads both outputs until they close and the program ended. After its time it ends the whole tree of the program.
///
/// The outputs close at the end in every case. When this future is dropped, drop the process too: that ends its tree.
///
/// # Errors
///
/// An output cannot be read. The tree of the program is ended then.
pub async fn capture(
    process: &Process,
    stdout: Option<impl AsyncRead>,
    stderr: Option<impl AsyncRead>,
    options: CaptureOptions,
) -> io::Result<Captured> {
    capture_until(process, stdout, stderr, options, process.kill(GRACE)).await
}

/// The same with another way to end the program.
pub(super) async fn capture_until(
    process: &Process,
    stdout: Option<impl AsyncRead>,
    stderr: Option<impl AsyncRead>,
    options: CaptureOptions,
    stop: impl Future<Output = ()>,
) -> io::Result<Captured> {
    let mut out = OutputBuffer::new(options.limits.stdout);
    let mut err = OutputBuffer::new(options.limits.stderr);
    let exit = async {
        process.wait().await;
        Ok(())
    };
    let read = async {
        let stdout = read(stdout, &mut out);
        let stderr = read(stderr, &mut err);
        tokio::try_join!(stdout, stderr, exit).map(drop)
    };
    let timed_out = wait(read, options, stop).await?;
    Ok(Captured {
        stdout: out,
        stderr: err,
        timed_out,
    })
}

/// Waits for the end of the outputs. After its time or an error it ends the program. The answer is `true` after its time.
async fn wait(
    read: impl Future<Output = io::Result<()>>,
    options: CaptureOptions,
    stop: impl Future<Output = ()>,
) -> io::Result<bool> {
    let mut read = pin!(read);
    let mut stop = pin!(stop);
    if let Some(result) = within(options.timeout, &mut read).await {
        if result.is_err() {
            stop.await;
        }
        return result.map(|()| false);
    }
    // The outputs are read during the end too: a program that cannot write cannot end in order.
    let early = tokio::select! {
        result = &mut read => Some(result),
        () = &mut stop => None,
    };
    if let Some(result) = early {
        stop.await;
        return result.map(|()| true);
    }
    if let Ok(result) = timeout(options.drain, read).await {
        return result.map(|()| true);
    }
    tracing::warn!("subprocess output did not close after termination; stopping pipe readers");
    Ok(true)
}

/// The value, or `None` after this time.
pub(crate) async fn within<T>(time: Option<Duration>, work: impl Future<Output = T>) -> Option<T> {
    match time {
        Some(time) => timeout(time, work).await.ok(),
        None => Some(work.await),
    }
}

/// Reads everything into the buffer.
pub(crate) async fn read(
    stream: Option<impl AsyncRead>,
    buffer: &mut OutputBuffer,
) -> io::Result<()> {
    let Some(stream) = stream else {
        return Ok(());
    };
    let mut stream = pin!(stream);
    let mut chunk = vec![0; CHUNK];
    loop {
        let length = stream.read(&mut chunk).await?;
        if length == 0 {
            return Ok(());
        }
        buffer.append(chunk.get(..length).unwrap_or_default());
    }
}
