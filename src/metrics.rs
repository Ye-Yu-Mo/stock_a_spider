//! Optional Prometheus-compatible metrics endpoint for WS delivery health.

use crate::push::PushClient;
use std::fmt::Write as _;
use std::io;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// Background HTTP server exposing push health metrics.
pub struct MetricsServer {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl MetricsServer {
    /// Bind an endpoint and start serving metrics.
    pub async fn bind(bind: &str, client: PushClient) -> io::Result<Self> {
        let listener = TcpListener::bind(bind).await?;
        let addr = listener.local_addr()?;
        let task = tokio::spawn(serve(listener, client));
        Ok(Self { addr, task })
    }

    /// Bound endpoint address.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stop the background server.
    pub fn abort(self) {
        self.task.abort();
    }
}

async fn serve(listener: TcpListener, client: PushClient) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            break;
        };
        let client = client.clone();
        tokio::spawn(async move {
            if let Err(err) = handle_connection(stream, client).await {
                tracing::debug!(error = %err, "metrics HTTP 请求失败");
            }
        });
    }
}

async fn handle_connection(mut stream: TcpStream, client: PushClient) -> io::Result<()> {
    let mut request = [0_u8; 4096];
    let size = stream.read(&mut request).await?;
    let request = String::from_utf8_lossy(&request[..size]).into_owned();
    let first_line = request.lines().next().unwrap_or_default();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();

    if method == "GET" && path == "/metrics" {
        let body = render_prometheus(&client.health_snapshot());
        write_response(&mut stream, "200 OK", "text/plain; version=0.0.4", &body).await
    } else {
        write_response(
            &mut stream,
            "404 Not Found",
            "text/plain; charset=utf-8",
            "not found\n",
        )
        .await
    }
}

async fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &str,
) -> io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await
}

/// Render a push health snapshot in Prometheus text format.
pub fn render_prometheus(snapshot: &crate::push::PushHealthSnapshot) -> String {
    let mut output = String::new();
    metric_counter(
        &mut output,
        "spider_push_enqueued_total",
        "Messages accepted into the bounded in-memory queue.",
        snapshot.enqueued,
    );
    metric_counter(
        &mut output,
        "spider_push_sent_total",
        "Messages written successfully to the WebSocket socket; not an ACK.",
        snapshot.sent,
    );
    metric_counter(
        &mut output,
        "spider_push_dropped_total",
        "Messages rejected before entering the queue.",
        snapshot.dropped,
    );
    metric_counter(
        &mut output,
        "spider_push_failed_total",
        "Queued messages that failed during serialization or socket write.",
        snapshot.failed,
    );
    metric_counter(
        &mut output,
        "spider_push_connect_failures_total",
        "WebSocket connection attempts that failed.",
        snapshot.connect_failures,
    );
    metric_counter(
        &mut output,
        "spider_push_read_failures_total",
        "WebSocket read errors or peer disconnects.",
        snapshot.read_failures,
    );
    metric_counter(
        &mut output,
        "spider_push_reconnects_total",
        "Successful WebSocket connections, including the initial connection.",
        snapshot.reconnects,
    );
    metric_gauge(
        &mut output,
        "spider_push_queue_capacity",
        "Configured bounded queue capacity.",
        snapshot.queue_capacity,
    );
    metric_gauge(
        &mut output,
        "spider_push_queue_depth",
        "Current queued message count sampled from the sender.",
        snapshot.queue_depth,
    );
    metric_gauge(
        &mut output,
        "spider_push_connected",
        "Whether the writer currently has a WebSocket connection.",
        usize::from(snapshot.connected),
    );
    output
}

fn metric_counter(output: &mut String, name: &str, help: &str, value: u64) {
    let _ = writeln!(
        output,
        "# HELP {name} {help}\n# TYPE {name} counter\n{name} {value}"
    );
}

fn metric_gauge(output: &mut String, name: &str, help: &str, value: usize) {
    let _ = writeln!(
        output,
        "# HELP {name} {help}\n# TYPE {name} gauge\n{name} {value}"
    );
}
