// The presence session writes a heartbeat on a timer and reads the Managed
// Control Plane on the same socket. An earlier version ran the timer and the
// read in one `tokio::select!`, so every tick dropped the future of a read in
// progress.
//
// `fastwebsockets::read_frame` does not survive that drop. The defect in
// `parse_frame_header`, and why a frame has to span more than one read to
// provoke it, is written out once in `tunnel_cancel.rs`. Here the parser never
// realigns, so the session reports a protocol error and reconnects, and every
// message the control plane sent in that window is lost.
//
// These tests create that condition with a small transport buffer and a large
// payload, and they set a heartbeat period short enough that a tick lands
// inside almost every frame.
//
// `every_message_arrives_while_the_heartbeat_runs` drives the shipped
// `pump_presence` itself, so it goes red the moment the session returns to a
// cancelling loop. `the_same_traffic_survives_without_cancellation` is the
// control: the same transport, payload size and message count read straight off
// the socket, with no cancellation anywhere. If the control passes and the busy
// test fails, the cancellation is the cause.
//
// A long heartbeat period is not a control here, because `tokio::time::interval`
// ticks once immediately, and under the old shape that single tick was enough to
// corrupt the stream.
//
// The upstream issue denoland/fastwebsockets#113 records the pattern.

use fastwebsockets::{Frame, Payload, Role, WebSocket, WebSocketError};
use std::time::Duration;
use tokio::io::duplex;

/// Large enough that one frame needs several reads of the transport below.
const PAYLOAD_BYTES: usize = 4096;
/// The cancelling shape loses a header inside the first few messages, so a few
/// hundred carry the whole signal. Two thousand cost runtime and proved nothing
/// more.
const MESSAGES: usize = 300;

/// Small enough that a frame always spans more than one read, which is the only
/// time the parser awaits inside a frame.
const TRANSPORT_BYTES: usize = 256;

struct ControlPlane {
    writer: tokio::task::JoinHandle<()>,
    reader: tokio::task::JoinHandle<()>,
}

impl ControlPlane {
    fn stop(self) {
        self.writer.abort();
        self.reader.abort();
    }
}

/// Start a far end that sends `messages` text messages and then closes.
fn control_plane<S>(transport: S, messages: usize) -> ControlPlane
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let mut socket = WebSocket::after_handshake(transport, Role::Server);
    socket.set_auto_close(false);
    socket.set_auto_pong(false);
    let (mut rx, mut tx) = socket.split(tokio::io::split);

    let writer = tokio::spawn(async move {
        let message = format!(
            "{{\"type\":\"noop\",\"pad\":\"{}\"}}",
            "x".repeat(PAYLOAD_BYTES)
        );
        for _ in 0..messages {
            if tx
                .write_frame(Frame::text(Payload::Owned(message.clone().into_bytes())))
                .await
                .is_err()
            {
                return;
            }
        }
        // The close ends the session, so the test does not have to abort it.
        let _ = tx.write_frame(Frame::close(1000, b"done")).await;
    });
    // Read and discard the heartbeats, so they never fill the transport.
    let reader = tokio::spawn(async move {
        let mut obligated = |_: Frame| async { Ok::<(), WebSocketError>(()) };
        while rx.read_frame(&mut obligated).await.is_ok() {}
    });
    ControlPlane { writer, reader }
}

/// Every message the control plane sends must reach the handler, while the
/// heartbeat writes on the same socket.
#[tokio::test]
async fn every_message_arrives_while_the_heartbeat_runs() {
    let (far, near) = duplex(TRANSPORT_BYTES);
    let far = control_plane(far, MESSAGES);

    let seen = std::cell::Cell::new(0usize);
    let counted = &seen;
    let result = tokio::time::timeout(
        Duration::from_secs(30),
        super::pump_presence(
            WebSocket::after_handshake(near, Role::Client),
            Duration::from_millis(1),
            || async { Ok("{\"serving\":true}".to_string()) },
            move |_| async move {
                counted.set(counted.get() + 1);
                Ok(None)
            },
        ),
    )
    .await;

    far.stop();

    let Ok(result) = result else {
        panic!(
            "the session never reached the close after {} of {MESSAGES} \
             messages, so a cancelled read lost a frame header",
            seen.get()
        );
    };
    assert_eq!(
        seen.get(),
        MESSAGES,
        "the session must deliver every message; it stopped early with {result:?}, \
         so a cancelled read lost a frame header and the parser never realigned"
    );
    assert!(
        result.unwrap_err().to_string().contains("closed presence"),
        "a close from the control plane must end the session"
    );
}

/// The same traffic survives when no read is cancelled.
///
/// This is the control case, and it reads the socket directly, so no shape of
/// the session can change it. It proves that the transport, the payload size and
/// the message count are not the cause of a failure above, therefore the race
/// with the heartbeat is.
#[tokio::test]
async fn the_same_traffic_survives_without_cancellation() {
    let (far, near) = duplex(TRANSPORT_BYTES);
    let far = control_plane(far, MESSAGES);

    let mut socket = WebSocket::after_handshake(near, Role::Client);
    socket.set_auto_close(false);

    let mut seen = 0usize;
    while seen < MESSAGES {
        match socket.read_frame().await {
            Ok(frame) => {
                if frame.opcode == fastwebsockets::OpCode::Text {
                    seen += 1;
                }
            }
            Err(error) => panic!("an uncancelled read failed after {seen} messages: {error:?}"),
        }
    }

    far.stop();
    assert_eq!(seen, MESSAGES);
}

/// A reply the handler returns goes back on the same socket, and a handler error
/// ends the session.
#[tokio::test]
async fn a_reply_reaches_the_control_plane_and_an_error_ends_the_session() {
    let (far, near) = duplex(TRANSPORT_BYTES);
    let mut far_socket = WebSocket::after_handshake(far, Role::Server);
    far_socket.set_auto_close(false);
    far_socket.set_auto_pong(false);
    let (mut far_rx, mut far_tx) = far_socket.split(tokio::io::split);

    let session = super::pump_presence(
        WebSocket::after_handshake(near, Role::Client),
        Duration::from_secs(3_600),
        || async { Ok("{\"serving\":true}".to_string()) },
        |message: String| async move {
            if message.contains("stop") {
                anyhow::bail!("handler refused the message");
            }
            Ok(Some(format!("reply to {message}")))
        },
    );

    let exchange = async {
        let mut obligated = |_: Frame| async { Ok::<(), WebSocketError>(()) };
        // The immediate first tick sends a heartbeat before anything else.
        let heartbeat = far_rx.read_frame(&mut obligated).await.unwrap();
        assert_eq!(&heartbeat.payload[..], b"{\"serving\":true}");

        far_tx
            .write_frame(Frame::text(Payload::Owned(b"hello".to_vec())))
            .await
            .unwrap();
        let reply = far_rx.read_frame(&mut obligated).await.unwrap();
        assert_eq!(&reply.payload[..], b"reply to hello");

        far_tx
            .write_frame(Frame::text(Payload::Owned(b"stop".to_vec())))
            .await
            .unwrap();
    };

    let result = tokio::time::timeout(Duration::from_secs(30), async {
        let (session, ()) = tokio::join!(session, exchange);
        session
    })
    .await
    .expect("the session must end on the handler error");

    assert!(result
        .unwrap_err()
        .to_string()
        .contains("handler refused the message"));
}
