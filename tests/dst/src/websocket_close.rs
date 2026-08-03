use celld_logic::schedule::websocket_echo_close;

#[test]
fn a_handler_selected_close_suppresses_the_protocol_echo() {
    assert_eq!(websocket_echo_close(1000, true, true), None);
}

#[test]
fn a_clean_peer_close_is_echoed_when_the_handler_stays_open() {
    assert_eq!(websocket_echo_close(1001, true, false), Some(1001));
}

#[test]
fn a_statusless_clean_close_uses_a_legal_wire_code() {
    assert_eq!(websocket_echo_close(1005, true, false), Some(1000));
}

#[test]
fn an_abnormal_transport_end_is_not_answered_with_a_close_frame() {
    assert_eq!(websocket_echo_close(1006, false, false), None);
}
