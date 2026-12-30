//! Runs beside Moomoo's gateway program (OpenD) and passes on market data requests only, over a
//! private socket, so the machine JZ Terminal runs on can read Level 2 and nothing else.
//!
//! OpenD dies when it writes to a connection that has gone (a broken pipe), and then it has to be
//! signed in by hand. So this always keeps reading what OpenD sends, however slow the other end
//! is, and closes gently: it says it is done and reads on until OpenD has closed its own side.
//!
//! jz-moomoo-relay --socket <path> [--gateway 127.0.0.1:11111] [--to <ssh host> --there <path>]

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::os::unix::fs::{FileTypeExt as _, PermissionsExt as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Hello, state, sign of life, subscribe, slots, read a book, pushed book: OpenD's numbers.
const PASS: [u32; 7] = [1001, 1002, 1004, 3001, 3003, 3012, 3013];
const HEAD: usize = 44;
const ASK_MOST: usize = 64 * 1024;
const ANSWER_MOST: usize = 4_000_000;
const BOOK: u32 = 3013;
/// Messages kept for a slow other end; a waiting book is replaced by that symbol's next one.
const WAITING_MOST: usize = 1_000;
/// OpenD silent for this long has gone; in use it answers a sign of life every few seconds.
const SILENT_FOR: Duration = Duration::from_secs(60);
const LINKS_MOST: usize = 8;
const WAIT_FIRST: Duration = Duration::from_secs(3);
const WAIT_MOST: Duration = Duration::from_secs(60);

/// One message, whole. `None` at a clean end.
fn message(from: &mut impl Read, most: usize) -> io::Result<Option<(u32, Vec<u8>)>> {
    let mut m = vec![0u8; HEAD];
    if let Err(e) = from.read_exact(&mut m) {
        return if e.kind() == io::ErrorKind::UnexpectedEof {
            Ok(None)
        } else {
            Err(e)
        };
    }
    let four = |at: usize| u32::from_le_bytes([m[at], m[at + 1], m[at + 2], m[at + 3]]);
    let (id, len) = (four(2), four(12) as usize);
    if &m[..2] != b"FT" || len > most {
        return Err(io::Error::other("not a gateway message"));
    }
    m.resize(HEAD + len, 0);
    from.read_exact(&mut m[HEAD..])?;
    Ok(Some((id, m)))
}

/// Passes requests on; the first that is not on the list ends the link.
fn asks(mut from: impl Read, mut to: impl Write) -> io::Result<()> {
    while let Some((id, m)) = message(&mut from, ASK_MOST)? {
        if !PASS.contains(&id) {
            return Err(io::Error::other(format!("request {id} is not passed on")));
        }
        to.write_all(&m)?;
    }
    Ok(())
}

/// The symbol in a pushed book, as it stands in its text.
fn symbol(m: &[u8]) -> Option<&[u8]> {
    let key = b"\"code\"";
    let at = m.windows(key.len()).position(|w| w == key)? + key.len();
    let mut parts = m[at..].splitn(3, |c| *c == b'"');
    parts.next()?;
    parts.next()
}

#[derive(Default)]
struct Waiting {
    list: VecDeque<(u32, Vec<u8>)>,
    over: bool,
}

/// What OpenD said and the other end has not taken yet.
#[derive(Default)]
struct Out {
    waiting: Mutex<Waiting>,
    news: Condvar,
}

impl Out {
    fn put(&self, id: u32, m: Vec<u8>) {
        let mut w = self.waiting.lock().unwrap_or_else(|p| p.into_inner());
        if w.over {
            return;
        }
        // Every push is the whole book, so only a symbol's newest one matters.
        let older = (id == BOOK).then(|| symbol(&m)).flatten().and_then(|s| {
            w.list
                .iter()
                .position(|(i, o)| *i == BOOK && symbol(o) == Some(s))
        });
        match older {
            Some(at) => w.list[at].1 = m,
            None if w.list.len() >= WAITING_MOST => w.over = true,
            None => w.list.push_back((id, m)),
        }
        self.news.notify_all();
    }

    fn end(&self) {
        let mut w = self.waiting.lock().unwrap_or_else(|p| p.into_inner());
        w.over = true;
        self.news.notify_all();
    }

    fn take(&self) -> Option<Vec<u8>> {
        let mut w = self.waiting.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if w.over {
                return None;
            }
            if let Some((_, m)) = w.list.pop_front() {
                return Some(m);
            }
            w = self.news.wait(w).unwrap_or_else(|p| p.into_inner());
        }
    }
}

/// Takes everything OpenD says until OpenD closes; what is not on the list is dropped.
fn answers(mut from: impl Read, out: &Out) -> io::Result<()> {
    while let Some((id, m)) = message(&mut from, ANSWER_MOST)? {
        if PASS.contains(&id) {
            out.put(id, m);
        }
    }
    Ok(())
}

fn link(near: UnixStream, gateway: SocketAddr) -> io::Result<()> {
    let far = TcpStream::connect_timeout(&gateway, Duration::from_secs(5))?;
    far.set_nodelay(true)?;
    far.set_read_timeout(Some(SILENT_FOR))?;
    let out = Arc::new(Out::default());
    let hear = {
        let (from, near, out) = (far.try_clone()?, near.try_clone()?, out.clone());
        std::thread::spawn(move || {
            let r = answers(&from, &out);
            // Something unreadable: still take the rest, so OpenD never writes to nobody.
            let _ = io::copy(&mut &from, &mut io::sink());
            out.end();
            let _ = near.shutdown(Shutdown::Both);
            r
        })
    };
    let tell = {
        let (mut to, out) = (near.try_clone()?, out.clone());
        std::thread::spawn(move || {
            while let Some(m) = out.take() {
                if to.write_all(&m).is_err() {
                    break;
                }
            }
            let _ = to.shutdown(Shutdown::Both);
        })
    };
    let r = asks(&near, &far);
    out.end();
    let _ = near.shutdown(Shutdown::Both);
    let _ = far.shutdown(Shutdown::Write);
    let _ = tell.join();
    let _ = hear.join();
    r
}

/// The socket, open to this user only. A socket left from an earlier run is replaced; anything
/// else at that path is left alone.
fn listen(path: &Path) -> io::Result<UnixListener> {
    if let Ok(m) = std::fs::symlink_metadata(path) {
        if !m.file_type().is_socket() {
            return Err(io::Error::other(format!(
                "{} is not a socket",
                path.display()
            )));
        }
        std::fs::remove_file(path)?;
    }
    let l = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(l)
}

fn serve(l: UnixListener, gateway: SocketAddr) {
    let open = Arc::new(AtomicUsize::new(0));
    for near in l.incoming() {
        let Ok(near) = near else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        if open.fetch_add(1, Ordering::SeqCst) >= LINKS_MOST {
            open.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let open = open.clone();
        std::thread::spawn(move || {
            if let Err(e) = link(near, gateway) {
                eprintln!("link closed: {e}");
            }
            open.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

fn plain(path: &str) -> bool {
    path.starts_with('/')
        && !path.contains("..")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
}

/// Keeps the socket open on the other machine too, through ssh with this user's own key.
fn carry(here: &Path, to: &str, there: &str) -> ! {
    let ssh = || {
        let mut c = Command::new("/usr/bin/ssh");
        c.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10"])
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        c
    };
    let mut wait = WAIT_FIRST;
    loop {
        // ssh leaves the old socket behind, and will not open over it.
        let _ = ssh().args(["--", to, "rm", "-f", there]).status();
        let t0 = Instant::now();
        let r = ssh()
            .args(["-N", "-C", "-o", "ExitOnForwardFailure=yes"])
            .args([
                "-o",
                "ServerAliveInterval=10",
                "-o",
                "ServerAliveCountMax=2",
            ])
            .arg("-R")
            .arg(format!("{there}:{}", here.display()))
            .args(["--", to])
            .status();
        eprintln!("carried for {}s, then {r:?}", t0.elapsed().as_secs());
        if t0.elapsed() > WAIT_MOST {
            wait = WAIT_FIRST;
        }
        std::thread::sleep(wait);
        wait = (wait * 2).min(WAIT_MOST);
    }
}

fn main() {
    let mut socket: Option<PathBuf> = None;
    let mut gateway = "127.0.0.1:11111".to_string();
    let (mut to, mut there) = (None, None);
    let mut args = std::env::args().skip(1);
    let stop = |w: &str| -> ! {
        eprintln!("{w}");
        std::process::exit(2)
    };
    while let Some(a) = args.next() {
        let Some(v) = args.next() else {
            stop(&format!("{a} needs a value"))
        };
        match a.as_str() {
            "--socket" => socket = Some(v.into()),
            "--gateway" => gateway = v,
            "--to" => to = Some(v),
            "--there" => there = Some(v),
            _ => stop(&format!("{a} is not known")),
        }
    }
    let Some(socket) = socket else {
        stop("--socket is needed")
    };
    let gateway: SocketAddr = match gateway.parse::<SocketAddr>() {
        Ok(g) if g.ip().is_loopback() => g,
        _ => stop("--gateway has to be an address on this machine"),
    };
    let l = match listen(&socket) {
        Ok(l) => l,
        Err(e) => stop(&format!("{}: {e}", socket.display())),
    };
    match (to, there) {
        (None, None) => serve(l, gateway),
        (Some(to), Some(there)) if !to.starts_with('-') && plain(&there) => {
            std::thread::spawn(move || serve(l, gateway));
            carry(&socket, &to, &there)
        }
        _ => stop("--to and --there go together; --there is a plain full path"),
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn frame(id: u32, body: &[u8]) -> Vec<u8> {
        let mut f = b"FT".to_vec();
        f.extend_from_slice(&id.to_le_bytes());
        f.extend_from_slice(&[1, 0, 1, 0, 0, 0]);
        f.extend_from_slice(&(body.len() as u32).to_le_bytes());
        f.extend_from_slice(&[0; 28]);
        f.extend_from_slice(body);
        f
    }

    #[test]
    fn market_data_requests_pass_and_the_first_other_one_ends_the_link() {
        // 2001 lists accounts, 2005 unlocks trading, 2202 places an order.
        for bad in [2001, 2005, 2202, 2205, 1003, 3213, 0] {
            let mut all = frame(3001, b"{}");
            all.extend(frame(bad, b"{}"));
            all.extend(frame(1004, b"{}"));
            let mut out = vec![];
            assert!(asks(&all[..], &mut out).is_err(), "{bad}");
            assert_eq!(out, frame(3001, b"{}"), "{bad}");
        }
        assert!(PASS.iter().all(|p| !(2000..3000).contains(p)));
    }

    #[test]
    fn an_answer_off_the_list_is_dropped_and_the_rest_go_on() {
        let mut all = frame(1003, b"note");
        all.extend(frame(3013, b"book"));
        let out = Out::default();
        answers(&all[..], &out).unwrap();
        assert_eq!(out.take().unwrap(), frame(3013, b"book"));
        assert!(out.waiting.lock().unwrap().list.is_empty());
    }

    #[test]
    fn what_is_not_a_gateway_message_or_is_too_long_ends_the_link() {
        assert!(asks(&[b'x'; 60][..], &mut vec![]).is_err());
        let long = frame(3001, &vec![b'x'; ASK_MOST + 1]);
        assert!(asks(&long[..], &mut vec![]).is_err());
        assert!(asks(&frame(3001, b"{}")[..50 - 5], &mut vec![]).is_err());
    }

    #[test]
    fn a_link_carries_both_ways_and_the_socket_is_this_users_only() {
        let dir = std::env::temp_dir().join(format!("jzr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("r.sock");
        drop(UnixListener::bind(&path).unwrap());
        let gw = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = gw.local_addr().unwrap();
        let l = listen(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::thread::spawn(move || serve(l, at));
        std::thread::spawn(move || {
            let (mut s, _) = gw.accept().unwrap();
            let (id, _) = message(&mut s, ASK_MOST).unwrap().unwrap();
            assert_eq!(id, 1001);
            s.write_all(&frame(1001, b"hello")).unwrap();
            let _ = message(&mut s, ASK_MOST);
        });
        let mut near = UnixStream::connect(&path).unwrap();
        near.write_all(&frame(1001, b"{}")).unwrap();
        let (id, m) = message(&mut near, ANSWER_MOST).unwrap().unwrap();
        assert_eq!((id, &m[HEAD..]), (1001, &b"hello"[..]));
        near.write_all(&frame(2202, b"{}")).unwrap();
        assert!(matches!(message(&mut near, ANSWER_MOST), Ok(None) | Err(_)));
        std::fs::write(dir.join("file"), "x").unwrap();
        assert!(listen(&dir.join("file")).is_err());
        std::fs::remove_file(dir.join("file")).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    fn book(symbol: &str, n: usize) -> Vec<u8> {
        let mut b =
            format!("{{\"s2c\": {{\"security\": {{\"code\": \"{symbol}\"}}, \"n\": {n}}}}}");
        b.push_str(&" ".repeat(20_000));
        frame(BOOK, b.as_bytes())
    }

    #[test]
    fn a_waiting_book_is_replaced_by_its_symbols_next_one_only() {
        let out = Out::default();
        out.put(3001, frame(3001, b"ok"));
        for n in 0..3 {
            out.put(BOOK, book("ABCD", n));
            out.put(BOOK, book("WXYZ", n));
        }
        out.put(3001, frame(3001, b"ok2"));
        assert_eq!(symbol(&book("ABCD", 1)), Some(&b"ABCD"[..]));
        let got: Vec<_> = (0..4).map(|_| out.take().unwrap()).collect();
        assert_eq!(got[0], frame(3001, b"ok"));
        assert_eq!(got[1], book("ABCD", 2));
        assert_eq!(got[2], book("WXYZ", 2));
        assert_eq!(got[3], frame(3001, b"ok2"));
        out.end();
        assert!(out.take().is_none());
    }

    #[test]
    fn a_stuck_other_end_never_holds_up_or_breaks_the_gateways_writing() {
        let dir = std::env::temp_dir().join(format!("jzs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock");
        let gw = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = gw.local_addr().unwrap();
        let l = listen(&path).unwrap();
        std::thread::spawn(move || serve(l, at));
        let (done, wrote) = std::sync::mpsc::channel();
        let gateway = std::thread::spawn(move || {
            let (mut s, _) = gw.accept().unwrap();
            s.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
            message(&mut s, ASK_MOST).unwrap().unwrap();
            // 60 MB while nobody reads: far more than any buffer on the way holds.
            for n in 0..3_000 {
                s.write_all(&book("ABCD", n))
                    .expect("the gateway was held up");
            }
            done.send(()).unwrap();
            // Writes on until it hears the other end is done, as OpenD does.
            s.set_nonblocking(true).unwrap();
            let mut b = [0u8; 1];
            loop {
                match s.read(&mut b) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        match s.write_all(&book("ABCD", 9_999)[..100]) {
                            Ok(()) => {}
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                            Err(e) => panic!("broken pipe: {e}"),
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(e) => panic!("{e}"),
                }
            }
            // Still talking after the goodbye: this must reach somebody too.
            for _ in 0..50 {
                match s.write_all(&[b'x'; 1000]) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => panic!("broken pipe after the goodbye: {e}"),
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let mut near = UnixStream::connect(&path).unwrap();
        near.write_all(&frame(1001, b"{}")).unwrap();
        wrote
            .recv_timeout(Duration::from_secs(20))
            .expect("the gateway was held up");
        drop(near);
        gateway.join().unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn only_a_plain_full_path_goes_to_the_other_machine() {
        assert!(plain("/run/user/1000/jz-moomoo-l2.sock"));
        for p in ["run/x", "/run/../x", "/run/x; ls", "/run/$HOME", "/a b", ""] {
            assert!(!plain(p), "{p}");
        }
    }
}
