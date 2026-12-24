//! `studio` subcommand: a local web page to edit, run and inspect scenarios.

mod api;
mod http;

use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use spectra_sim::{Result, SimError};

/// Connections served at the same time; further ones get `503`.
const MAX_CONNECTIONS: usize = 8;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// Serves the studio on the loopback interface until the process is stopped.
pub fn run(port: u16) -> Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(SimError::Io)?;
    let port = listener.local_addr().map_err(SimError::Io)?.port();
    println!("spectra-sim studio listening on http://127.0.0.1:{port}");
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        // A failed accept concerns that connection only.
        let Ok(stream) = stream else { continue };
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::SeqCst);
            respond(&stream, &api::error_response(503, "too many requests"));
            continue;
        }
        let active = Arc::clone(&active);
        std::thread::spawn(move || {
            serve(&stream, port);
            active.fetch_sub(1, Ordering::SeqCst);
        });
    }
    Ok(())
}

fn serve(stream: &TcpStream, port: u16) {
    if stream.set_read_timeout(Some(IO_TIMEOUT)).is_err()
        || stream.set_write_timeout(Some(IO_TIMEOUT)).is_err()
    {
        return;
    }
    let response = match http::read_request(stream) {
        Ok(request) => api::handle(&request, port),
        Err(error) => api::error_response(error.status(), "invalid request"),
    };
    respond(stream, &response);
}

/// A client that went away is not an error for the server.
fn respond(stream: &TcpStream, response: &api::Response) {
    let _ = http::write_response(
        stream,
        response.status,
        response.content_type,
        &response.body,
    );
}
