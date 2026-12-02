//! The stand-in's live socket (MP3APK `infra/sync-worker/src/live.js`): `GET /v1/spaces/{sid}/ws`, hello first, then the
//! frames relayed between the members (a computer's `state` to the phones, a phone's `cmd` to the computer it names), checked
//! for the epoch and a due rotation as the Worker checks them, never opened. A removal closes the removed device's socket
//! (`4401`); a rotation tells every socket the new epoch. [`LiveClient`] is a phone's end of it.

use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::protocol::CloseFrame;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::{Message, WebSocket};

use super::{Peer, Standin, presented};

enum Out {
    Text(String),
    Close(u16),
}

struct Sock {
    n: u64,
    sid: String,
    device: String,
    kind: String,
    tx: Sender<Out>,
}

#[derive(Default)]
pub struct Live {
    socks: Mutex<Vec<Sock>>,
    next: AtomicU64,
}

impl Live {
    fn bound(&self, sid: &str) -> Vec<(u64, String, String, Sender<Out>)> {
        self.socks
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.sid == sid)
            .map(|s| (s.n, s.device.clone(), s.kind.clone(), s.tx.clone()))
            .collect()
    }

    /// After a rotation: every socket of the space hears the new epoch.
    pub fn epoch_changed(&self, sid: &str, epoch: i64) {
        let text = json!({ "t": "epoch", "epoch": epoch }).to_string();
        for (_, _, _, tx) in self.bound(sid) {
            let _ = tx.send(Out::Text(text.clone()));
        }
    }

    /// After a device added to the log: every other member's socket hears `changed` with the new head.
    pub fn changed(&self, sid: &str, from: &str, seq: i64) {
        let text = json!({ "t": "changed", "seq": seq }).to_string();
        for (_, device, _, tx) in self.bound(sid) {
            if device != from {
                let _ = tx.send(Out::Text(text.clone()));
            }
        }
    }

    /// After a removal: a socket whose device left is closed at once.
    pub fn sweep_members(&self, sid: &str, members: &[String]) {
        let gone: Vec<u64> = self.bound(sid).into_iter().filter(|(_, d, _, _)| !members.contains(d)).map(|(n, _, _, _)| n).collect();
        for n in gone {
            self.close(n, 4401);
        }
    }

    fn close(&self, n: u64, code: u16) {
        let sock = {
            let mut socks = self.socks.lock().unwrap();
            let Some(i) = socks.iter().position(|s| s.n == n) else { return };
            socks.remove(i)
        };
        let _ = sock.tx.send(Out::Close(code));
        let note = json!({ "t": "peer", "device": sock.device, "type": sock.kind, "on": false }).to_string();
        for (_, d, _, tx) in self.bound(&sock.sid) {
            if d != sock.device {
                let _ = tx.send(Out::Text(note.clone()));
            }
        }
    }

    /// Binds a socket that said hello, in one step (as the Worker's single-threaded object does): a socket of the same device
    /// is replaced (`4409`), the others hear this one came. The peers it is told of.
    fn bind(&self, sock: Sock) -> Vec<Value> {
        let mut socks = self.socks.lock().unwrap();
        let replaced: Vec<Sock> = {
            let (same, rest): (Vec<Sock>, Vec<Sock>) =
                socks.drain(..).partition(|s| s.sid == sock.sid && s.device == sock.device);
            *socks = rest;
            same
        };
        for old in replaced {
            let _ = old.tx.send(Out::Close(4409));
        }
        let note = json!({ "t": "peer", "device": sock.device, "type": sock.kind, "on": true }).to_string();
        let mut peers = Vec::new();
        for o in socks.iter().filter(|o| o.sid == sock.sid) {
            peers.push(json!({ "device": o.device, "type": o.kind }));
            let _ = o.tx.send(Out::Text(note.clone()));
        }
        socks.push(sock);
        peers
    }

    /// How many sockets of `sid` said hello (and are still open).
    pub fn sockets(&self, sid: &str) -> usize {
        self.bound(sid).len()
    }
}

fn idle(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
}

impl Standin {
    /// The live socket on a port of its own: the base address the core's socket is pointed at (`http://127.0.0.1:<port>`).
    pub fn serve_live(self: &Arc<Self>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let me = Arc::clone(self);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let me = Arc::clone(&me);
                std::thread::spawn(move || me.socket(stream));
            }
        });
        base
    }

    // tungstenite's handshake callback answers with its own (large) error type.
    #[allow(clippy::result_large_err)]
    fn socket(self: Arc<Self>, stream: TcpStream) {
        let mut path = String::new();
        let accepted = tungstenite::accept_hdr(stream, |req: &tungstenite::handshake::server::Request, res| {
            path = req.uri().path().to_string();
            Ok(res)
        });
        let Ok(mut ws) = accepted else { return };
        let _ = ws.get_ref().set_read_timeout(Some(Duration::from_millis(20)));
        let sid = path.strip_prefix("/v1/spaces/").and_then(|p| p.strip_suffix("/ws")).unwrap_or_default().to_string();
        let n = self.live.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx): (Sender<Out>, Receiver<Out>) = channel();
        let mut me: Option<(String, String)> = None;
        loop {
            while let Ok(out) = rx.try_recv() {
                match out {
                    Out::Text(t) => {
                        let _ = ws.send(Message::text(t));
                    }
                    Out::Close(code) => {
                        let _ = ws.close(Some(CloseFrame { code: CloseCode::from(code), reason: "".into() }));
                        let until = Instant::now() + Duration::from_secs(1);
                        while Instant::now() < until {
                            match ws.read() {
                                Ok(_) => {}
                                Err(e) if idle(&e) => {}
                                Err(_) => break,
                            }
                        }
                        return;
                    }
                }
            }
            let text = match ws.read() {
                Ok(Message::Text(t)) => t.to_string(),
                Ok(Message::Close(_)) | Err(tungstenite::Error::ConnectionClosed) => break,
                Ok(_) => continue,
                Err(e) if idle(&e) => continue,
                Err(_) => break,
            };
            if text == "ping" {
                let _ = ws.send(Message::text("pong"));
                continue;
            }
            let Ok(frame) = serde_json::from_str::<Value>(&text) else { continue };
            match &me {
                None => match self.hello(&sid, &frame) {
                    Some((device, kind, epoch)) => {
                        let peers = self.live.bind(Sock { n, sid: sid.clone(), device: device.clone(), kind: kind.clone(), tx: tx.clone() });
                        let _ = ws.send(Message::text(json!({ "t": "ready", "me": device, "epoch": epoch, "peers": peers }).to_string()));
                        me = Some((device, kind));
                    }
                    None => {
                        let _ = ws.close(Some(CloseFrame { code: CloseCode::from(4401), reason: "revoked".into() }));
                        return;
                    }
                },
                Some((device, kind)) => {
                    if let Some(reply) = self.relay(&sid, device, kind, &frame) {
                        let _ = ws.send(Message::text(reply.to_string()));
                    }
                }
            }
        }
        if me.is_some() {
            self.live.close(n, 1000);
        }
    }

    /// A hello checked like a REST call: `(device, type, epoch)`.
    fn hello(&self, sid: &str, f: &Value) -> Option<(String, String, i64)> {
        if f["t"] != "hello" {
            return None;
        }
        let auth = format!("Stash-Device {}:{}", f["device"].as_str()?, f["token"].as_str()?);
        let (id, hash) = presented(Some(&auth))?;
        let w = self.world();
        let sp = w.spaces.get(sid)?;
        let d = sp.device(&id).filter(|d| d.token_hash == hash)?;
        Some((d.id.clone(), d.kind.clone(), sp.epoch))
    }

    /// A bound socket's frame: a computer's `state` goes to the phones, a phone's `cmd` to the one it names. The answer to
    /// the sender, when there is one (an error).
    fn relay(&self, sid: &str, device: &str, kind: &str, f: &Value) -> Option<Value> {
        let t = f["t"].as_str().unwrap_or_default();
        let to = match (t, kind) {
            ("state", "web" | "desktop") => None,
            ("cmd", "phone") => Some(f["to"].as_str().unwrap_or_default().to_string()),
            _ => return Some(json!({ "t": "error", "code": "forbidden" })),
        };
        {
            let w = self.world();
            let sp = w.spaces.get(sid)?;
            if sp.rotation_due {
                return Some(json!({ "t": "error", "code": "rotation_due" }));
            }
            if f["env"]["e"].as_i64() != Some(sp.epoch) {
                return Some(json!({ "t": "error", "code": "epoch", "epoch": sp.epoch }));
            }
        }
        let others = self.live.bound(sid);
        match to {
            None => {
                let text = json!({ "t": "state", "from": device, "env": f["env"] }).to_string();
                for (_, _, k, tx) in others.iter().filter(|(_, d, _, _)| d != device) {
                    if k == "phone" {
                        let _ = tx.send(Out::Text(text.clone()));
                    }
                }
                None
            }
            Some(to) => match others.iter().find(|(_, d, _, _)| *d == to) {
                Some((_, _, _, tx)) => {
                    let _ = tx.send(Out::Text(json!({ "t": "cmd", "from": device, "env": f["env"] }).to_string()));
                    None
                }
                None => Some(json!({ "t": "error", "code": "offline", "to": to })),
            },
        }
    }
}

/// A phone's live socket.
pub struct LiveClient {
    ws: WebSocket<TcpStream>,
    /// Frames read and not yet taken.
    pub seen: Vec<Value>,
}

impl LiveClient {
    pub fn connect(base: &str, sid: &str, peer: &Peer) -> LiveClient {
        let address = base.trim_start_matches("http://");
        let tcp = TcpStream::connect(address).unwrap();
        let url = format!("ws://{address}/v1/spaces/{sid}/ws");
        let (mut ws, _) = tungstenite::client::client(url.as_str(), tcp).unwrap();
        ws.get_ref().set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        ws.send(Message::text(json!({ "t": "hello", "device": peer.id, "token": peer.token }).to_string())).unwrap();
        LiveClient { ws, seen: Vec::new() }
    }

    pub fn send(&mut self, frame: &Value) {
        self.ws.send(Message::text(frame.to_string())).unwrap();
    }

    /// The next frame `want` takes, within `within`; frames before it are dropped. None on a timeout or a close.
    pub fn wait_for(&mut self, within: Duration, want: impl Fn(&Value) -> bool) -> Option<Value> {
        let until = Instant::now() + within;
        while Instant::now() < until {
            match self.ws.read() {
                Ok(Message::Text(t)) => {
                    if let Ok(v) = serde_json::from_str::<Value>(t.as_str()) {
                        if want(&v) {
                            return Some(v);
                        }
                        self.seen.push(v);
                    }
                }
                Ok(Message::Close(c)) => {
                    self.seen.push(json!({ "t": "closed", "code": c.map(|c| u16::from(c.code)).unwrap_or(1000) }));
                    return None;
                }
                Ok(_) => {}
                Err(e) if idle(&e) => {}
                Err(_) => return None,
            }
        }
        None
    }
}
