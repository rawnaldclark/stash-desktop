//! Every connection to Stash's own server is answered, also when several arrive at the same moment.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Barrier};
use std::time::Duration;

/// Asks over a new connection, which stays open like the window's. `None`: no answer came.
fn ask(port: u16) -> Option<TcpStream> {
    let mut connection = TcpStream::connect(("127.0.0.1", port)).expect("a connection");
    connection
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    connection
        .write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        .unwrap();
    let mut answer = [0; 512];
    match connection.read(&mut answer) {
        Ok(read) if read > 0 => Some(connection),
        _ => None,
    }
}

/// The library that answers them gives each open connection one of its threads. As published, it counted a thread as
/// free that had just been given a connection: the second of two that arrived together was left alone until another
/// one closed (a song that did not start, a picture that stayed empty). `vendor/tiny_http` has that put right.
/// With the published library this fails within a few rounds on Linux, and in one run of three on Windows.
#[test]
fn two_connections_that_arrive_together_are_both_answered() {
    for round in 1..=120 {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let port = server.server_addr().to_ip().unwrap().port();
        let answering = server.clone();
        let answers = std::thread::spawn(move || {
            for request in answering.incoming_requests() {
                let _ = request.respond(tiny_http::Response::from_string("here"));
            }
        });
        // Three stay open, so one of the server's four threads waits when the two arrive.
        let open: Vec<_> = (0..3)
            .map(|_| ask(port).expect("an answer, one at a time"))
            .collect();
        let together = Arc::new(Barrier::new(2));
        let two: Vec<_> = (0..2)
            .map(|_| {
                let together = together.clone();
                std::thread::spawn(move || {
                    together.wait();
                    ask(port).is_some()
                })
            })
            .collect();
        let answered = two
            .into_iter()
            .map(|one| one.join().unwrap())
            .filter(|answered| *answered)
            .count();
        assert_eq!(answered, 2, "in round {round}");
        drop(open);
        server.unblock();
        answers.join().unwrap();
    }
}

/// A body that gives a little of what was told, and then fails.
struct BreaksOff(bool);

impl Read for BreaksOff {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if std::mem::replace(&mut self.0, true) {
            return Err(std::io::Error::other("the stream is gone"));
        }
        buf[..4].copy_from_slice(b"some");
        Ok(4)
    }
}

/// An answer that breaks off ends its connection. As published, the library left it open: a client that keeps its
/// connections, as the engine on Windows does, waited for the rest for good, and the song stood still.
#[test]
fn an_answer_that_breaks_off_ends_its_connection() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let _ = request.respond(
                tiny_http::Response::new(tiny_http::StatusCode(200), Vec::new(), BreaksOff(false), Some(100_000), None)
                    .with_chunked_threshold(usize::MAX),
            );
        }
    });
    let mut connection = TcpStream::connect(("127.0.0.1", port)).unwrap();
    connection.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    connection.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut answer = Vec::new();
    connection.read_to_end(&mut answer).expect("the connection to end, not to stay silent");
    assert!(answer.ends_with(b"\r\n\r\nsome"), "{:?}", String::from_utf8_lossy(&answer));
}
