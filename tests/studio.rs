//! End-to-end checks of `spectra-sim studio` over a real socket.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

struct Studio {
    child: Child,
    address: String,
}

impl Studio {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_spectra-sim"))
            .args(["studio", "--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("studio starts");
        let mut line = String::new();
        BufReader::new(child.stdout.take().expect("piped stdout"))
            .read_line(&mut line)
            .expect("startup line");
        let address = line
            .trim()
            .rsplit_once("http://")
            .expect("address in startup line")
            .1
            .to_string();
        Self { child, address }
    }

    fn send(&self, request: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(&self.address).expect("connect");
        stream.write_all(request.as_bytes()).expect("send");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("receive");
        let status = response[9..12].parse().expect("status code");
        let body = response.split_once("\r\n\r\n").expect("body").1.to_string();
        (status, body)
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn serves_the_page_and_runs_a_scenario() {
    let studio = Studio::start();
    let host = &studio.address;
    assert!(host.starts_with("127.0.0.1:"));

    let (status, page) = studio.send(&format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n"));
    assert_eq!(status, 200);
    assert!(page.contains("Spectra Studio"));

    let scenario = include_str!("../examples/scenarios/sigint_urban.json");
    let (status, body) = studio.send(&format!(
        "POST /api/run HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{scenario}",
        scenario.len()
    ));
    assert_eq!(status, 200, "{body}");
    let result: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert!(result["sigint"]["plots"]["spectrum"]
        .as_str()
        .expect("svg")
        .starts_with("<svg"));

    let (status, _) = studio.send("GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n");
    assert_eq!(status, 403);
}
