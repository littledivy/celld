// Both cell socket loops carry frames one way from a socket and the other way
// from the cell's outbound queue. Earlier versions read the socket in the same
// `tokio::select!` as that queue, so every outbound frame that won the race
// dropped the future of a read in progress.
//
// `fastwebsockets::read_frame` does not survive that drop. The defect in
// `parse_frame_header`, and why a frame has to span more than one read to
// provoke it, is written out once in `tunnel_cancel.rs`.
//
// These tests create that condition with a small transport buffer and a large
// payload, and they keep the outbound queue full so the writer competes for
// every iteration.
//
// `every_inbound_frame_reaches_the_cell_while_it_writes` drives the shipped
// `pump_cell_socket` itself, which is the loop of both
// `outbound_websocket_task` and `websocket_task`, so it goes red the moment
// either returns to a cancelling loop. `the_same_traffic_survives_an_idle_cell`
// is the control: the same transport, payload size and frame count with nothing
// to write, therefore nothing to race. If the control passes and the busy test
// fails, the cancellation is the cause.
//
// The remaining tests pin the close semantics that the two callers depend on,
// because a pump that loses them breaks the close code a client observes.
//
// The upstream issue denoland/fastwebsockets#113 records the pattern.

use fastwebsockets::{Frame, OpCode, Payload, Role, WebSocket, WebSocketError};
use tokio::io::duplex;
use tokio::sync::mpsc;

/// Large enough that one frame needs several reads of the transport below.
const PAYLOAD_BYTES: usize = 4096;
/// The cancelling shape loses a header inside the first few frames, so a few
/// hundred carry the whole signal. Two thousand cost runtime and proved nothing
/// more.
const FRAMES: usize = 300;

/// Small enough that a frame always spans more than one read, which is the only
/// time the parser awaits inside a frame.
const TRANSPORT_BYTES: usize = 256;

/// The far end of the socket the pump owns.
///
/// It writes and reads at the same time, and a `WebSocket` owns its whole
/// transport end, so it is split too. It answers nothing automatically, so its
/// reader never has to write.
struct FarEnd {
    writer: tokio::task::JoinHandle<()>,
    reader: tokio::task::JoinHandle<()>,
}

impl FarEnd {
    fn stop(self) {
        self.writer.abort();
        self.reader.abort();
    }
}

/// Start a far end that writes `frames` text frames and then, if `close` is set,
/// a close frame with the code 4321.
fn far_end<S>(transport: S, frames: usize, close: bool) -> FarEnd
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let mut socket = WebSocket::after_handshake(transport, Role::Client);
    socket.set_auto_close(false);
    socket.set_auto_pong(false);
    let (mut rx, mut tx) = socket.split(tokio::io::split);

    let writer = tokio::spawn(async move {
        let payload = vec![b'x'; PAYLOAD_BYTES];
        for _ in 0..frames {
            if tx
                .write_frame(Frame::text(Payload::Owned(payload.clone())))
                .await
                .is_err()
            {
                return;
            }
        }
        // The close follows the last text frame, so the pump ends on its own.
        if close {
            let _ = tx.write_frame(Frame::close(4321, b"bye")).await;
        }
    });
    // Read and discard, so the pump's own writes never fill the transport.
    let reader = tokio::spawn(async move {
        let mut obligated = |_: Frame| async { Ok::<(), WebSocketError>(()) };
        while rx.read_frame(&mut obligated).await.is_ok() {}
    });
    FarEnd { writer, reader }
}

/// Queue small outbound frames without pause, so the writer of the pump is ready
/// on every iteration of the loop and races every read.
fn busy_cell(outbound: mpsc::UnboundedSender<celld::js::WsOut>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while outbound.send(celld::js::WsOut::Text("tick".into())).is_ok() {
            tokio::time::sleep(std::time::Duration::from_micros(200)).await;
        }
    })
}

/// Every frame a client writes must reach the cell, while the cell writes too.
#[tokio::test]
async fn every_inbound_frame_reaches_the_cell_while_it_writes() {
    let (far, near) = duplex(TRANSPORT_BYTES);
    let far = far_end(far, FRAMES, true);
    let (outbound, mut outputs) = mpsc::unbounded_channel();
    let cell = busy_cell(outbound.clone());

    let seen = std::cell::Cell::new(0usize);
    let counted = &seen;
    let pumped = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        super::pump_cell_socket(
            WebSocket::after_handshake(near, Role::Server),
            &mut outputs,
            false,
            move |data| async move {
                if matches!(data, celld::js::WsIn::Text(_)) {
                    counted.set(counted.get() + 1);
                }
                Ok(())
            },
        ),
    )
    .await;

    cell.abort();
    far.stop();

    let Ok((close, _writer)) = pumped else {
        panic!(
            "the pump never reached the close after {} of {FRAMES} frames, so a \
             cancelled read lost a frame header",
            seen.get()
        );
    };
    assert_eq!(
        seen.get(),
        FRAMES,
        "the pump must deliver every frame to the cell; it stopped early, so a \
         cancelled read lost a frame header and the parser never realigned"
    );
    assert_eq!(
        close,
        (4321, "bye".to_string(), true),
        "the pump must report the close the client sent"
    );
}

/// The same traffic survives when the cell has nothing to write.
///
/// This is the control case. It proves that the transport, the payload size and
/// the frame count are not the cause of a failure above, therefore the race with
/// the outbound queue is.
#[tokio::test]
async fn the_same_traffic_survives_an_idle_cell() {
    let (far, near) = duplex(TRANSPORT_BYTES);
    let far = far_end(far, FRAMES, true);
    let (outbound, mut outputs) = mpsc::unbounded_channel::<celld::js::WsOut>();

    let seen = std::cell::Cell::new(0usize);
    let counted = &seen;
    let pumped = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        super::pump_cell_socket(
            WebSocket::after_handshake(near, Role::Server),
            &mut outputs,
            false,
            move |data| async move {
                if matches!(data, celld::js::WsIn::Text(_)) {
                    counted.set(counted.get() + 1);
                }
                Ok(())
            },
        ),
    )
    .await;

    drop(outbound);
    far.stop();

    assert!(
        pumped.is_ok(),
        "an uncancelled pump stopped after {} frames",
        seen.get()
    );
    assert_eq!(seen.get(), FRAMES);
}

/// A close the cell sends ends the pump, and the outbound path decides whether
/// that close is the state of the socket.
///
/// `outbound_websocket_task` reports it, because the far end already has the
/// code. `websocket_task` does not, because it answers with its own echo after
/// the pump returns, and that echo needs the unclean state.
#[tokio::test]
async fn a_close_from_the_cell_is_reported_only_where_the_caller_asks() {
    for (reported, expected) in [
        (true, (4000, "gone".to_string(), true)),
        (false, (1006, String::new(), false)),
    ] {
        let (far, near) = duplex(TRANSPORT_BYTES);
        let far = far_end(far, 0, false);
        let (outbound, mut outputs) = mpsc::unbounded_channel();
        outbound
            .send(celld::js::WsOut::Close(4000, "gone".into()))
            .unwrap();

        let (close, _writer) = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            super::pump_cell_socket(
                WebSocket::after_handshake(near, Role::Server),
                &mut outputs,
                reported,
                |_| async { Ok(()) },
            ),
        )
        .await
        .expect("the pump must end on a close the cell sends");

        far.stop();
        assert_eq!(close, expected, "reported={reported}");
    }
}

/// A ping is answered on the same socket, as the unsplit collector answered it.
#[tokio::test]
async fn a_ping_is_still_answered_automatically() {
    let (far, near) = duplex(TRANSPORT_BYTES);
    let mut far_socket = WebSocket::after_handshake(far, Role::Client);
    far_socket.set_auto_close(false);
    far_socket.set_auto_pong(false);
    let (mut far_rx, mut far_tx) = far_socket.split(tokio::io::split);

    let (outbound, mut outputs) = mpsc::unbounded_channel::<celld::js::WsOut>();
    let pump = super::pump_cell_socket(
        WebSocket::after_handshake(near, Role::Server),
        &mut outputs,
        false,
        |_| async { Ok(()) },
    );

    let exchange = async {
        far_tx
            .write_frame(Frame::new(
                true,
                OpCode::Ping,
                None,
                Payload::Owned(vec![7]),
            ))
            .await
            .unwrap();
        let mut obligated = |_: Frame| async { Ok::<(), WebSocketError>(()) };
        let reply = far_rx.read_frame(&mut obligated).await.unwrap();
        assert_eq!(reply.opcode, OpCode::Pong);
        assert_eq!(&reply.payload[..], &[7]);
        far_tx
            .write_frame(Frame::close(4321, b"bye"))
            .await
            .unwrap();
    };

    let (close, _writer) = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let (pumped, ()) = tokio::join!(pump, exchange);
        pumped
    })
    .await
    .expect("the pump must answer the ping and then end on the close");
    drop(outbound);
    assert_eq!(close, (4321, "bye".to_string(), true));
}
