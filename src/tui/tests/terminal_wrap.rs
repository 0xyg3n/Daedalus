#[test]
fn one_row_terminal_wrap_during_resize_does_not_panic() {
    let mut parser = vt100::Parser::new(4, 8, 0);
    parser.screen_mut().set_size(1, 8);
    parser.process(b"12345678901234567");
    assert!(parser.screen().contents().contains('7'));
}
