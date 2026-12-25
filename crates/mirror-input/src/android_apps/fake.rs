//! A phone for the tests: an adb server on this machine that really runs what it is asked
//! to, with small scripts in the place of `am`, `cmd` and the others. So a shell reads every
//! command line, as on a phone.

use std::fs::File;
use std::future::pending;
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream as Pair;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use tokio::io::{AsyncReadExt, AsyncWriteExt, copy, sink};
use tokio::net::unix::pipe;
use tokio::net::{TcpListener, TcpStream, UnixStream};

use super::{AndroidApps, pty};

const SERIAL: &str = "DEMO-1";

/// That of a phone compares seconds: `+0` days is anything older than now, `+1` older than 24 h.
const FIND: &str = r#"for word; do shift
  case $word in +[0-9]*) word=+$((${word#+} * 86400))s ;; esac
  set -- "$@" "$word"
done
exec /usr/bin/find "$@""#;

pub struct Phone {
    pub apps: AndroidApps,
    disk: Arc<Disk>,
}

struct Disk {
    root: PathBuf,
}

impl Phone {
    pub async fn new() -> Self {
        let name = format!("agent-mobile-test-{}", super::files::temporary());
        // The usual one is behind a link.
        let root = std::env::temp_dir().canonicalize().unwrap().join(name);
        for folder in ["bin", "tmp"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let disk = Arc::new(Disk { root });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(serve(listener, Arc::downgrade(&disk)));
        let mut apps = AndroidApps::new(SERIAL);
        apps.port = port;
        let phone = Self { apps, disk };
        phone.program("find", FIND);
        phone
    }

    /// A program of the phone. Each of its words is noted down first, one per line.
    pub fn has(&self, program: &str, script: &str) -> &Self {
        let noted = format!("printf '%s\\n' {program} \"$@\" >> \"$DISK/said\"\n{script}");
        self.program(program, &noted);
        self
    }

    fn program(&self, name: &str, script: &str) {
        let path = self.path("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
    }

    /// A place that this Mac and the phone share.
    pub fn path(&self, name: &str) -> PathBuf {
        self.disk.root.join(name)
    }

    pub fn write(&self, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(name);
        std::fs::write(&path, data).unwrap();
        path
    }

    /// Large, but takes no room.
    pub fn sparse(&self, name: &str, size: u64) -> PathBuf {
        let path = self.path(name);
        File::create(&path).unwrap().set_len(size).unwrap();
        path
    }

    pub fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    /// What the programs were asked, word by word.
    pub fn said(&self) -> Vec<String> {
        self.read("said").lines().map(Into::into).collect()
    }

    /// The names in its own `/data/local/tmp`.
    pub fn temporary(&self) -> Vec<String> {
        self.names("tmp")
    }

    pub async fn until(&self, there: impl Fn(&Self) -> bool) {
        for _ in 0..2000 {
            if there(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("it never happened. There is {:?}", self.files());
    }

    /// The names in its folder, without those of the tests themselves.
    pub fn files(&self) -> Vec<String> {
        let mut names = self.names("");
        names.retain(|name| !["bin", "said", "tmp"].contains(&name.as_str()));
        names
    }

    fn names(&self, folder: &str) -> Vec<String> {
        let entries = std::fs::read_dir(self.path(folder)).unwrap();
        let mut names: Vec<_> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Disk {
    /// Every phone has this folder, and here it is one of ours.
    fn at_home(&self, words: &str) -> String {
        let folder = self.root.join("tmp");
        words.replace("/data/local/tmp", folder.to_str().unwrap())
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn serve(listener: TcpListener, disk: std::sync::Weak<Disk>) {
    while let Ok((host, _)) = listener.accept().await {
        let Some(disk) = disk.upgrade() else { return };
        tokio::spawn(async move {
            let _ = answer(host, &disk).await;
        });
    }
}

async fn answer(mut host: TcpStream, disk: &Disk) -> std::io::Result<()> {
    assert_eq!(
        service(&mut host).await?,
        format!("host:transport:{SERIAL}")
    );
    host.write_all(b"OKAY").await?;
    let service = disk.at_home(&service(&mut host).await?);
    host.write_all(b"OKAY").await?;
    if let Some(command) = service.strip_prefix("shell,v2,raw:") {
        shell(host, command, disk).await
    } else if let Some(command) = service.strip_prefix("exec:") {
        exec(host, command, disk).await
    } else {
        assert_eq!(service, "sync:");
        sync(host, disk).await
    }
}

pub async fn service(host: &mut TcpStream) -> std::io::Result<String> {
    let mut length = [0; 4];
    host.read_exact(&mut length).await?;
    let length = usize::from_str_radix(std::str::from_utf8(&length).unwrap(), 16).unwrap();
    let mut service = vec![0; length];
    host.read_exact(&mut service).await?;
    Ok(String::from_utf8(service).unwrap())
}

fn sh(command: &str, disk: &Disk) -> Command {
    let path = format!("{}/bin:/usr/bin:/bin", disk.root.display());
    let mut shell = Command::new("/bin/sh");
    shell
        .args(["-c", command])
        .env_clear()
        .env("PATH", path)
        .env("DISK", &disk.root);
    shell
}

fn pair() -> (UnixStream, Pair) {
    let (near, far) = Pair::pair().unwrap();
    near.set_nonblocking(true).unwrap();
    (UnixStream::from_std(near).unwrap(), far)
}

/// In a group of its own, with one socket for its input and output, as adbd does it.
async fn shell(mut host: TcpStream, command: &str, disk: &Disk) -> std::io::Result<()> {
    let (mut near, far) = pair();
    let (mut errors, far_errors) = pair();
    let mut child = sh(command, disk);
    child
        .process_group(0)
        .stdin(Stdio::from(OwnedFd::from(far.try_clone()?)))
        .stdout(Stdio::from(OwnedFd::from(far)))
        .stderr(Stdio::from(OwnedFd::from(far_errors)));
    let mut child = tokio::process::Command::from(child).spawn()?;
    let (mut from_host, mut to_host) = host.split();
    let (mut out, mut err, mut ignored) = ([0; 4096], [0; 4096], [0; 64]);
    let (mut out_open, mut err_open) = (true, true);
    while out_open || err_open {
        let (kind, length, data) = tokio::select! {
            length = near.read(&mut out), if out_open => (1, length?, &out),
            length = errors.read(&mut err), if err_open => (2, length?, &err),
            _ = from_host.read(&mut ignored) => {
                let pid = child.id().unwrap_or_default().to_string();
                let _ = Command::new("kill").args(["-HUP", &pid]).status();
                return Ok(());
            }
        };
        match kind {
            1 => out_open = length > 0,
            _ => err_open = length > 0,
        }
        if length > 0 {
            to_host.write_all(&packet(kind, &data[..length])).await?;
        }
    }
    let code = child.wait().await?.code().unwrap_or(255) as u8;
    to_host.write_all(&packet(3, &[code])).await
}

pub fn packet(kind: u8, data: &[u8]) -> Vec<u8> {
    let length = (data.len() as u32).to_le_bytes();
    [&[kind][..], &length, data].concat()
}

/// On a terminal. When the host is gone, it is closed, and that is all the command hears of it.
async fn exec(mut host: TcpStream, command: &str, disk: &Disk) -> std::io::Result<()> {
    let (near, far) = pty::open()?;
    let mut child = sh(command, disk);
    pty::attach(&mut child, far);
    let _child = tokio::process::Command::from(child).spawn()?;
    let mut from_command = pipe::Receiver::from_file_unchecked(near.try_clone()?)?;
    let mut to_command = pipe::Sender::from_file_unchecked(near)?;
    let (mut from_host, mut to_host) = host.split();
    let up = async {
        if copy(&mut from_host, &mut to_command).await.is_err() {
            // It has stopped reading, but may still have something to say.
            pending::<()>().await;
        }
    };
    tokio::select! {
        () = up => return Ok(()),
        _ = copy(&mut from_command, &mut to_host) => {}
    }
    // As the adb server does it: whoever still writes must be able to read the last words.
    to_host.shutdown().await?;
    copy(&mut from_host, &mut sink()).await.map(drop)
}

async fn sync(mut host: TcpStream, disk: &Disk) -> std::io::Result<()> {
    loop {
        let (kind, length) = head(&mut host).await?;
        let mut path = vec![0; length];
        host.read_exact(&mut path).await?;
        let path = disk.at_home(std::str::from_utf8(&path).unwrap());
        match &kind {
            b"STAT" => host.write_all(&stat(Path::new(&path))).await?,
            b"RECV" => recv(&mut host, Path::new(&path)).await?,
            b"SEND" => {
                let (path, mode) = path.rsplit_once(',').unwrap();
                assert_eq!(mode, "33188");
                store(&mut host, path, disk).await?;
            }
            other => panic!("{other:?}"),
        }
    }
}

async fn head(host: &mut TcpStream) -> std::io::Result<([u8; 4], usize)> {
    let mut kind = [0; 4];
    host.read_exact(&mut kind).await?;
    Ok((kind, host.read_u32_le().await? as usize))
}

fn stat(path: &Path) -> Vec<u8> {
    use std::os::unix::fs::MetadataExt;
    let about = std::fs::symlink_metadata(path);
    let (mode, size) = about.map_or((0, 0), |about| (about.mode(), about.size() as u32));
    let parts = [mode, size, 0].map(u32::to_le_bytes).concat();
    [&b"STAT"[..], &parts].concat()
}

async fn recv(host: &mut TcpStream, path: &Path) -> std::io::Result<()> {
    let data = match std::fs::read(path) {
        Ok(data) => data,
        Err(_) => return fail(host, "Permission denied").await,
    };
    for piece in data.chunks(64 * 1024) {
        host.write_all(&sync_packet(b"DATA", piece)).await?;
    }
    host.write_all(&sync_packet(b"DONE", &[])).await
}

fn sync_packet(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    [&kind[..], &(data.len() as u32).to_le_bytes(), data].concat()
}

async fn fail(host: &mut TcpStream, why: &str) -> std::io::Result<()> {
    host.write_all(&sync_packet(b"FAIL", why.as_bytes())).await
}

/// Written as it comes, and deleted when the end does not come. Folders that are missing are
/// made. A file `hold` on the phone keeps the answer back.
async fn store(host: &mut TcpStream, path: &str, disk: &Disk) -> std::io::Result<()> {
    assert!(Path::new(path).starts_with(&disk.root), "{path}");
    let _ = Path::new(path).parent().map(std::fs::create_dir_all);
    let mut file = match File::create(path) {
        Ok(file) => file,
        Err(_) => return fail(host, "couldn't create file: Read-only file system").await,
    };
    let stored = pieces(host, &mut file).await;
    if stored.is_err() {
        std::fs::remove_file(path)?;
    }
    file.set_modified(UNIX_EPOCH + Duration::from_secs(stored?))?;
    while disk.root.join("hold").exists() {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    host.write_all(&sync_packet(b"OKAY", &[])).await
}

/// With the end comes the time when the file was changed, in the place of a length.
async fn pieces(host: &mut TcpStream, file: &mut File) -> std::io::Result<u64> {
    use std::io::Write;
    loop {
        let (kind, length) = head(host).await?;
        if &kind == b"DONE" {
            return Ok(length as u64);
        }
        let mut piece = vec![0; length];
        host.read_exact(&mut piece).await?;
        file.write_all(&piece)?;
    }
}
