//! What we ask the adb server for. A server that is not running is never started from here.

use std::io::{Error, ErrorKind, Result};
use std::time::Duration;

use agent_mobile_core::adb::{
    SYNC_DATA_MAX, decode_stat_response, encode_command, encode_data_chunk, encode_done,
    encode_recv, encode_send, encode_stat,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, copy, empty, sink};
use tokio::net::TcpStream;
use tokio::time::timeout;

const READABLE: u32 = 0o100_644;
const KIND: u32 = 0o170_000;
const FILE: u32 = 0o100_000;
const FOLDER: u32 = 0o040_000;

/// For one piece of a file.
const STALL: Duration = Duration::from_secs(30);
/// For the reason of a phone that hung up on us.
const LAST_WORDS: Duration = Duration::from_secs(2);
/// The last packet of a command. All others that come from the phone are output.
const EXIT: u8 = 3;

pub(crate) struct Adb<'a> {
    pub server: (&'a str, u16),
    pub serial: &'a str,
}

/// What a command said, on both of its outputs.
#[derive(Debug)]
pub(crate) struct Said {
    pub code: u8,
    pub text: String,
    /// False: the end was left out.
    pub complete: bool,
}

/// The caller limits how long each of these may take. Dropping one closes its connection.
/// An error of the kind `PermissionDenied` is a refusal in the words of the phone.
impl Adb<'_> {
    /// Output of a command that ends by itself. It runs on a terminal of its own. So its shell
    /// gets a hang-up signal when we hang up, and all that is still running gets one when its
    /// shell ends. `trap '' HUP` keeps them alive.
    pub async fn exec(&self, command: &str) -> Result<String> {
        self.feed(command, empty(), 0).await
    }

    /// The same for a command that reads `size` bytes first. Its input stays open until it
    /// ends, so an early end of the input tells a command that ignores the signal that nobody
    /// waits any more.
    pub async fn feed(
        &self,
        command: &str,
        data: impl AsyncRead + Unpin,
        size: u64,
    ) -> Result<String> {
        let mut stream = self.talk(command).await?;
        let (mut output, mut input) = stream.split();
        let mut said = Vec::new();
        let send = async {
            match pour(data.take(size), &mut input, <[u8]>::to_vec).await? {
                sent if sent < size => Err(Error::other("the file became shorter")),
                _ => Ok(()),
            }
        };
        exchange(send, output.read_to_end(&mut said)).await?;
        Ok(String::from_utf8_lossy(&said).into_owned())
    }

    /// The input and output of such a command.
    pub async fn talk(&self, command: &str) -> Result<TcpStream> {
        self.open(&format!("exec:{command}")).await
    }

    /// Runs a command to its end and keeps the first `keep` bytes of what it says. Its shell
    /// gets a hang-up signal when we hang up, but nothing that the shell has started.
    pub async fn run(&self, command: &str, keep: usize) -> Result<Said> {
        let stream = self.open(&format!("shell,v2,raw:{command}")).await?;
        let mut stream = BufReader::new(stream);
        let mut said = Vec::new();
        let mut complete = true;
        loop {
            let kind = stream.read_u8().await?;
            let length = u64::from(stream.read_u32_le().await?);
            if kind == EXIT {
                let code = stream.read_u8().await?;
                let mut text = String::from_utf8_lossy(&said).into_owned();
                // What is no text has become longer.
                complete &= text.len() <= keep;
                text.truncate(text.floor_char_boundary(keep));
                return Ok(Said {
                    code,
                    text,
                    complete,
                });
            }
            let room = length.min((keep - said.len()) as u64);
            (&mut stream).take(room).read_to_end(&mut said).await?;
            copy(&mut (&mut stream).take(length - room), &mut sink()).await?;
            complete &= room == length;
        }
    }

    /// Fails while nobody listens under this name.
    pub async fn connect(&self, socket: &str) -> Result<TcpStream> {
        self.open(&format!("localabstract:{socket}")).await
    }

    /// The phone deletes what it has when the connection ends too early. `modified`: when the
    /// file was changed, in seconds since 1970.
    pub async fn push(
        &self,
        data: impl AsyncRead + Unpin,
        path: &str,
        modified: u32,
    ) -> Result<()> {
        let mut stream = self.open("sync:").await?;
        let (mut answer, mut input) = stream.split();
        let send = async {
            input.write_all(&encode_send(path, READABLE)).await?;
            pour(data, &mut input, encode_data_chunk).await?;
            input.write_all(&encode_done(modified)).await
        };
        exchange(send, stored(&mut answer)).await
    }

    /// Only a regular file of at most `limit` bytes. After an error, `out` may hold a part.
    pub async fn pull(
        &self,
        path: &str,
        mut out: impl AsyncWrite + Unpin,
        limit: u64,
    ) -> Result<()> {
        let mut stream = BufReader::new(self.open("sync:").await?);
        stream.write_all(&encode_stat(path)).await?;
        let mut stat = [0; 16];
        within(STALL, stream.read_exact(&mut stat)).await?;
        let (mode, size, _) = decode_stat_response(&stat).map_err(Error::other)?;
        may_pull(mode)?;
        let too_large = || refused("the file is too large");
        if u64::from(size) > limit {
            return Err(too_large());
        }
        stream.write_all(&encode_recv(path)).await?;
        // The size above has 32 bits, so it can be a lie.
        let mut left = limit;
        while let Some(piece) = within(STALL, piece(&mut stream)).await? {
            left = left.checked_sub(piece.len() as u64).ok_or_else(too_large)?;
            out.write_all(&piece).await?;
        }
        out.flush().await
    }

    async fn open(&self, service: &str) -> Result<TcpStream> {
        let mut stream = TcpStream::connect(self.server).await?;
        stream.set_nodelay(true)?;
        self.request(&mut stream, &format!("host:transport:{}", self.serial))
            .await?;
        self.request(&mut stream, service).await?;
        Ok(stream)
    }

    async fn request(&self, stream: &mut TcpStream, command: &str) -> Result<()> {
        // Its length is sent as four hex digits.
        if command.len() > 0xFFFF {
            return Err(refused("the command is too long"));
        }
        stream.write_all(&encode_command(command)).await?;
        let mut status = [0; 4];
        stream.read_exact(&mut status).await?;
        if &status == b"OKAY" {
            return Ok(());
        }
        let mut length = [0; 4];
        stream.read_exact(&mut length).await?;
        let length = std::str::from_utf8(&length)
            .ok()
            .and_then(|digits| u64::from_str_radix(digits, 16).ok())
            .ok_or(ErrorKind::InvalidData)?;
        let mut reason = String::new();
        stream.take(length).read_to_string(&mut reason).await?;
        // The server likes to name the phone.
        Err(Error::other(reason.replace(self.serial, "X")))
    }
}

fn refused(why: &str) -> Error {
    Error::new(ErrorKind::PermissionDenied, why)
}

async fn within<T>(limit: Duration, work: impl Future<Output = Result<T>>) -> Result<T> {
    timeout(limit, work)
        .await
        .unwrap_or_else(|_| Err(ErrorKind::TimedOut.into()))
}

/// Copies a file to the phone and says how long it was.
async fn pour(
    mut data: impl AsyncRead + Unpin,
    out: &mut (impl AsyncWrite + Unpin),
    frame: impl Fn(&[u8]) -> Vec<u8>,
) -> Result<u64> {
    let mut piece = vec![0; SYNC_DATA_MAX];
    let mut sent = 0;
    loop {
        let length = data.read(&mut piece).await?;
        if length == 0 {
            return Ok(sent);
        }
        within(STALL, out.write_all(&frame(&piece[..length]))).await?;
        sent += length as u64;
    }
}

/// The phone may answer before it has heard everything, and often hangs up then.
async fn exchange<T>(
    send: impl Future<Output = Result<()>>,
    answer: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::pin!(answer);
    let sent = tokio::select! {
        biased;
        early = &mut answer => return early,
        sent = send => sent,
    };
    let Err(error) = sent else {
        return answer.await;
    };
    let hung_up = matches!(
        error.kind(),
        ErrorKind::BrokenPipe | ErrorKind::ConnectionReset
    );
    if !hung_up {
        return Err(error);
    }
    // What it says is worth more than our broken pipe.
    within(LAST_WORDS, answer).await.map_err(|_| error)
}

async fn stored(answer: &mut (impl AsyncRead + Unpin)) -> Result<()> {
    let mut status = [0; 4];
    answer.read_exact(&mut status).await?;
    match &status {
        b"OKAY" => Ok(()),
        b"FAIL" => {
            let length = answer.read_u32_le().await?;
            Err(reason(answer, length).await)
        }
        _ => Err(ErrorKind::InvalidData.into()),
    }
}

fn may_pull(mode: u32) -> Result<()> {
    match mode & KIND {
        FILE => Ok(()),
        0 => Err(refused("there is no such file, or it may not be read")),
        FOLDER => Err(refused("this is a folder, not a file")),
        _ => Err(refused("this is not a regular file")),
    }
}

/// None at the end of the file.
async fn piece(stream: &mut (impl AsyncRead + Unpin)) -> Result<Option<Vec<u8>>> {
    let mut kind = [0; 4];
    stream.read_exact(&mut kind).await?;
    let length = stream.read_u32_le().await?;
    match &kind {
        b"DATA" if length as usize <= SYNC_DATA_MAX => {}
        b"DONE" => return Ok(None),
        b"FAIL" => return Err(reason(stream, length).await),
        _ => return Err(ErrorKind::InvalidData.into()),
    }
    let mut piece = vec![0; length as usize];
    stream.read_exact(&mut piece).await?;
    Ok(Some(piece))
}

async fn reason(stream: &mut (impl AsyncRead + Unpin), length: u32) -> Error {
    let mut words = Vec::new();
    match stream
        .take(length.into())
        .take(1024)
        .read_to_end(&mut words)
        .await
    {
        Ok(_) => refused(&String::from_utf8_lossy(&words)),
        Err(error) => error,
    }
}
