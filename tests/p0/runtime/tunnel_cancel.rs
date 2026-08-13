// The peer tunnel carries frames both ways. An earlier version read both
// directions in one `tokio::select!`, so it dropped the future of the branch
// that did not complete on every iteration. `fastwebsockets::read_frame` does
// not survive that drop.
//
// `parse_frame_header` consumes bytes from its persistent buffer and then
// awaits for the rest of the frame, while the values it parsed live in local
// variables:
//
// ```ignore
// self.buffer.advance(2);                              // the header leaves the buffer
// while self.buffer.remaining() < extra + masked as usize * 4 {
//   eof!(stream.read_buf(&mut self.buffer).await?);    // the future can be dropped here
// }
// let payload_len = ... self.buffer.get_u16() ...      // two more bytes leave the buffer
// ```
//
// A drop at that await destroys `fin`, `opcode`, `payload_len` and `mask`, and
// it keeps the buffer advanced. The next read therefore treats a payload byte
// as a frame header, and the parser never realigns.
//
// The condition needs a frame that spans more than one read, because the
// function awaits only when the buffer holds too little. These tests create
// that condition with a small transport buffer and a large payload.
//
// `tunnel_forwards_every_frame_in_both_directions` drives the shipped
// `pump_tunnel` itself, not a copy of its shape, so it goes red the moment the
// pump returns to a cancelling loop. `the_same_traffic_survives_without_cancellation`
// is the control: the same transport, payload size and frame count with no
// cancellation anywhere. If the control passes and the pump test fails, the
// cancellation is the cause.
//
// This file holds the canonical description of the defect; `socket_cancel.rs`
// and `presence_cancel.rs` cover the other three call sites and refer back to
// it. The upstream issue denoland/fastwebsockets#113 records the pattern.

use fastwebsockets::{
    FragmentCollectorRead, Frame, OpCode, Payload, Role, WebSocket, WebSocketError, WebSocketRead,
    WebSocketWrite,
};
use tokio::io::{duplex, AsyncRead, AsyncWrite};

/// Large enough that one frame needs several reads of the transport below.
const PAYLOAD_BYTES: usize = 4096;

/// The cancelling shape loses a header inside the first few frames, so a few
/// hundred carry the whole signal. Two thousand cost runtime and proved nothing
/// more.
const FRAMES: usize = 300;

/// Small enough that a frame always spans more than one read, which is the only
/// time the parser awaits inside a frame.
const TRANSPORT_BYTES: usize = 256;

/// Write `count` text frames of `PAYLOAD_BYTES` bytes, then stop.
async fn write_text_frames<W>(mut tx: WebSocketWrite<W>, count: usize)
where
    W: AsyncWrite + Unpin,
{
    let payload = vec![b'x'; PAYLOAD_BYTES];
    for _ in 0..count {
        if tx
            .write_frame(Frame::text(Payload::Owned(payload.clone())))
            .await
            .is_err()
        {
            break;
        }
    }
}

/// Count text frames until `expect` arrive, or report the parse error that
/// stopped the stream.
async fn count_text_frames<R>(rx: WebSocketRead<R>, expect: usize) -> Result<usize, String>
where
    R: AsyncRead + Unpin,
{
    let mut rx = FragmentCollectorRead::new(rx);
    let mut obligated = |_: Frame| async { Ok::<(), WebSocketError>(()) };
    let mut seen = 0usize;
    while seen < expect {
        match rx.read_frame(&mut obligated).await {
            Ok(frame) => {
                if frame.opcode == OpCode::Text {
                    seen += 1;
                }
            }
            Err(error) => return Err(format!("{error:?} after {seen} frames")),
        }
    }
    Ok(seen)
}

/// Every frame that a far end writes must reach the far end on the other side
/// of the tunnel, in both directions, while both directions are busy.
#[tokio::test]
async fn tunnel_forwards_every_frame_in_both_directions() {
    let (client_far, client_pump) = duplex(TRANSPORT_BYTES);
    let (peer_far, peer_pump) = duplex(TRANSPORT_BYTES);

    // A far end must write and read at the same time, and a `WebSocket` owns
    // its whole transport end, so each far end is split too.
    let mut client_far = WebSocket::after_handshake(client_far, Role::Client);
    client_far.set_auto_close(false);
    client_far.set_auto_pong(false);
    let (client_far_rx, client_far_tx) = client_far.split(tokio::io::split);

    let mut peer_far = WebSocket::after_handshake(peer_far, Role::Client);
    peer_far.set_auto_close(false);
    peer_far.set_auto_pong(false);
    let (peer_far_rx, peer_far_tx) = peer_far.split(tokio::io::split);

    let client_writer = tokio::spawn(write_text_frames(client_far_tx, FRAMES));
    let peer_writer = tokio::spawn(write_text_frames(peer_far_tx, FRAMES));

    // The shipped pump, not a copy of its shape.
    let pump = tokio::spawn(super::pump_tunnel(
        WebSocket::after_handshake(client_pump, Role::Server),
        WebSocket::after_handshake(peer_pump, Role::Server),
    ));

    let to_peer = tokio::spawn(count_text_frames(peer_far_rx, FRAMES));
    let to_client = tokio::spawn(count_text_frames(client_far_rx, FRAMES));

    let counted = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        (to_peer.await.unwrap(), to_client.await.unwrap())
    })
    .await;

    client_writer.abort();
    peer_writer.abort();
    pump.abort();

    let Ok((to_peer, to_client)) = counted else {
        panic!(
            "the pump stopped forwarding before {FRAMES} frames crossed each \
             direction, so a read lost a frame header"
        );
    };

    match to_peer {
        Ok(count) => assert_eq!(
            count, FRAMES,
            "the pump must forward every frame to the peer"
        ),
        Err(error) => panic!(
            "the pump corrupted the client-to-peer stream, so a cancelled read \
             lost a frame header: {error}"
        ),
    }
    match to_client {
        Ok(count) => assert_eq!(
            count, FRAMES,
            "the pump must forward every frame to the client"
        ),
        Err(error) => panic!(
            "the pump corrupted the peer-to-client stream, so a cancelled read \
             lost a frame header: {error}"
        ),
    }
}

/// Read one frame from a far end, or fail rather than hang.
async fn next_frame<S>(socket: &mut WebSocket<S>, what: &str) -> (OpCode, Vec<u8>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let frame = tokio::time::timeout(std::time::Duration::from_secs(5), socket.read_frame())
        .await
        .unwrap_or_else(|_| panic!("{what} never arrived"))
        .unwrap_or_else(|error| panic!("{what} failed: {error:?}"));
    (frame.opcode, frame.payload.to_vec())
}

/// The close code a close payload carries.
fn close_code(payload: &[u8]) -> u16 {
    assert!(payload.len() >= 2, "a close payload must carry a code");
    u16::from_be_bytes([payload[0], payload[1]])
}

/// Connect two far ends through the shipped pump.
fn tunnel() -> (
    WebSocket<tokio::io::DuplexStream>,
    WebSocket<tokio::io::DuplexStream>,
    tokio::task::JoinHandle<anyhow::Result<()>>,
) {
    let (client_far, client_pump) = duplex(TRANSPORT_BYTES);
    let (peer_far, peer_pump) = duplex(TRANSPORT_BYTES);

    // A far end answers nothing by itself, so every assertion below observes
    // what the pump did rather than what the local library did.
    let mut client = WebSocket::after_handshake(client_far, Role::Client);
    client.set_auto_close(false);
    client.set_auto_pong(false);
    let mut peer = WebSocket::after_handshake(peer_far, Role::Client);
    peer.set_auto_close(false);
    peer.set_auto_pong(false);

    let pump = tokio::spawn(super::pump_tunnel(
        WebSocket::after_handshake(client_pump, Role::Server),
        WebSocket::after_handshake(peer_pump, Role::Server),
    ));
    (client, peer, pump)
}

/// A close from the client is a half close, so the hop must stay open until the
/// owner answers it.
///
/// The owner's answer carries the close code the client must observe. An
/// earlier version of `pump_tunnel` ended the hop as soon as the client
/// direction finished, which dropped that answer: the client saw an abnormal
/// close instead of the code the cell sent. Only the mode matrix caught that,
/// so this pins it at the unit level, where a change to the terminal `select!`
/// is made.
#[tokio::test]
async fn a_client_close_waits_for_the_owner_answer() {
    let (mut client, mut peer, pump) = tunnel();

    client
        .write_frame(Frame::close(4321, b"client done"))
        .await
        .expect("the client must be able to close");

    let (opcode, payload) = next_frame(&mut peer, "the forwarded client close").await;
    assert_eq!(opcode, OpCode::Close, "the close must reach the owner");
    assert_eq!(close_code(&payload), 4321);

    // The owner answers with its own code. That is the code the client must
    // see, and it only arrives if the hop outlived the client's close.
    peer.write_frame(Frame::close(4444, b"owner done"))
        .await
        .expect("the owner must be able to answer");

    let (opcode, payload) = next_frame(&mut client, "the owner answer").await;
    assert_eq!(opcode, OpCode::Close);
    assert_eq!(
        close_code(&payload),
        4444,
        "the hop ended on the client close, so the owner's close code never \
         crossed it"
    );

    pump.await
        .expect("the pump must not panic")
        .expect("a close from each side ends the hop cleanly");
}

/// A close from the owner ends the hop on its own, with no answer from the
/// client. The owner is the authority on the cell, so nothing is left to carry.
#[tokio::test]
async fn an_owner_close_ends_the_hop() {
    let (mut client, mut peer, pump) = tunnel();

    peer.write_frame(Frame::close(4500, b"owner done"))
        .await
        .expect("the owner must be able to close");

    let (opcode, payload) = next_frame(&mut client, "the owner close").await;
    assert_eq!(opcode, OpCode::Close);
    assert_eq!(close_code(&payload), 4500);

    tokio::time::timeout(std::time::Duration::from_secs(5), pump)
        .await
        .expect("the hop must end when the owner closes")
        .expect("the pump must not panic")
        .expect("an owner close ends the hop cleanly");
}

/// The pump forwards a ping and a pong instead of answering either one.
///
/// `pump_tunnel` turns the automatic pong off on both halves, so a keepalive
/// crosses the hop and the owner node answers it. The answer comes from the
/// automatic pong of `pump_cell_socket` there, not from the cell itself, because
/// a ping never reaches handler code. Before this, the ingress node answered a
/// ping itself and forwarded it as well, so a client received two pongs and its
/// keepalive proved only that the ingress node was alive. Now the keepalive
/// proves the owner node is alive, which is what a client asking about its cell
/// wants to know.
#[tokio::test]
async fn a_keepalive_crosses_the_hop_instead_of_stopping_at_the_ingress() {
    let (mut client, mut peer, pump) = tunnel();

    client
        .write_frame(Frame::new(true, OpCode::Ping, None, Payload::Owned(b"ka".to_vec())))
        .await
        .expect("the client must be able to ping");

    let (opcode, payload) = next_frame(&mut peer, "the forwarded ping").await;
    assert_eq!(
        opcode,
        OpCode::Ping,
        "the ingress answered the ping itself instead of forwarding it, so the \
         keepalive says nothing about the owner"
    );
    assert_eq!(payload, b"ka");

    peer.write_frame(Frame::new(
        true,
        OpCode::Pong,
        None,
        Payload::Owned(b"ka".to_vec()),
    ))
    .await
    .expect("the owner must be able to answer");

    let (opcode, payload) = next_frame(&mut client, "the owner pong").await;
    assert_eq!(opcode, OpCode::Pong);
    assert_eq!(payload, b"ka");

    // Exactly one pong: a second would mean the ingress answered as well.
    client
        .write_frame(Frame::close(1000, b"done"))
        .await
        .expect("the client must be able to close");
    let (opcode, _) = next_frame(&mut peer, "the forwarded close").await;
    assert_eq!(
        opcode,
        OpCode::Close,
        "a second pong crossed the hop, so the ingress answered the ping too"
    );

    peer.write_frame(Frame::close(1000, b"done")).await.ok();
    pump.await.expect("the pump must not panic").ok();
}

/// The same traffic survives when no read is cancelled.
///
/// This is the control case. It proves that the transport, the payload size and
/// the frame count are not the cause of a failure above, therefore the
/// cancellation is.
#[tokio::test]
async fn the_same_traffic_survives_without_cancellation() {
    let (writer_side, reader_side) = duplex(TRANSPORT_BYTES);

    let mut writer = WebSocket::after_handshake(writer_side, Role::Client);
    writer.set_auto_close(false);
    let (_, writer_tx) = writer.split(tokio::io::split);
    let writer_task = tokio::spawn(write_text_frames(writer_tx, FRAMES));

    let mut reader = WebSocket::after_handshake(reader_side, Role::Server);
    reader.set_auto_close(false);

    let mut delivered = 0usize;
    while delivered < FRAMES {
        match reader.read_frame().await {
            Ok(frame) => {
                if frame.opcode == OpCode::Text {
                    delivered += 1;
                }
            }
            Err(error) => panic!("an uncancelled read failed after {delivered} frames: {error:?}"),
        }
    }

    writer_task.abort();
    assert_eq!(delivered, FRAMES);
}
