#[test]
fn buffered_request_move_locks_the_original_without_disturbing_the_clone() {
    let headers = fetch_response_new_empty();
    http_request_header_set(&headers, &string("X-Name"), &string("original"));
    let body = bytes_from_vec(b"payload".to_vec());
    let original = fetch_request_new(
        &string("https://example.test/"),
        &string("POST"),
        &headers,
        Some(&body),
    );
    let stream = fetch_response_body_stream(&original).unwrap();
    let cloned = fetch_clone_buffered(&original);
    http_request_header_set(&original, &string("x-name"), &string("edited"));
    assert_eq!(http_request_header(&cloned, &string("x-name")), Some(string("original")));
    assert_eq!(http_request_url(&cloned), string("https://example.test/"));
    assert_eq!(http_request_method(&cloned), string("POST"));
    let moved = fetch_take_buffered_body(&original).unwrap();
    assert_eq!(bytes_u8_values(&moved), b"payload");
    assert!(web_stream_locked(&stream));
    assert!(web_stream_disturbed(&stream));
    assert!(http_request_fetch_body_used(&original));
    assert!(!http_request_fetch_body_used(&cloned));
    let copy = fetch_response_text(&cloned);
    run_event_loop();
    assert!(matches!(promise_poll(&copy), Some(Ok(text)) if text == "payload"));
    drop((headers, body, original, stream, cloned, moved, copy));
    finish();
    assert_eq!(live_heap_objects(), 0);
}

#[test]
fn null_and_zero_length_fetch_bodies_have_distinct_transfer_semantics() {
    let none = fetch_response_new_empty();
    let empty = fetch_response_new_text(&empty_string());
    assert!(fetch_take_buffered_body(&none).is_none());
    assert!(!http_request_fetch_body_used(&none));
    assert!(bytes_u8_values(&fetch_take_buffered_body(&empty).unwrap()).is_empty());
    assert!(http_request_fetch_body_used(&empty));
    drop((none, empty));
    finish();
    assert_eq!(live_heap_objects(), 0);
}

#[test]
fn fetch_reader_abandoned_cycle_is_collectable() {
    let request = fetch_response_new_text(&string("unread"));
    let reader = fetch_body_get_reader(&request);
    drop((request, reader));
    finish();
    assert_eq!(live_heap_objects(), 0);
}

#[test]
fn fetch_reader_preserves_demand_and_collects_cycles() {
    let request = fetch_response_new_text(&string("bytes"));
    let reader = fetch_body_get_reader(&request);
    assert!(fetch_body_locked(&request));
    assert!(!http_request_fetch_body_used(&request));
    assert!(request.with(|request| request.paused));
    let first = fetch_reader_read(&reader);
    run_event_loop();
    let Some(Ok(Some(bytes))) = promise_poll(&first) else { panic!("missing chunk"); };
    assert_eq!(bytes_u8_values(&bytes), b"bytes");
    assert!(request.with(|request| request.paused));
    let end = fetch_reader_read(&reader);
    run_event_loop();
    assert!(matches!(promise_poll(&end), Some(Ok(None))));
    fetch_reader_release(&reader);
    assert!(!fetch_body_locked(&request));
    drop((request, reader, first, end, bytes));
    finish();
    assert_eq!(live_heap_objects(), 0);
}

#[test]
fn fetch_reader_cancel_settles_pending_and_replacement_reads() {
    let request = fetch_response_new_text(&string("unread"));
    let reader = fetch_body_get_reader(&request);
    let first = fetch_reader_read(&reader);
    let second = fetch_reader_read(&reader);
    let cancelled = fetch_reader_cancel(&reader);
    assert!(matches!(promise_poll(&cancelled), Some(Ok(()))));
    assert!(matches!(promise_poll(&first), Some(Ok(None))));
    assert!(matches!(promise_poll(&second), Some(Ok(None))));
    assert!(http_request_fetch_body_used(&request));
    fetch_reader_release(&reader);
    let replacement = fetch_body_get_reader(&request);
    let end = fetch_reader_read(&replacement);
    assert!(matches!(promise_poll(&end), Some(Ok(None))));
    fetch_reader_release(&replacement);
    drop((request, reader, first, second, cancelled, replacement, end));
    finish();
    assert_eq!(live_heap_objects(), 0);
}

#[test]
fn fetch_response_body_stream_preserves_identity_and_reads_incrementally() {
    let request = fetch_response_new_text(&string("bytes"));
    let stream = fetch_response_body_stream(&request).expect("response body");
    let alias = fetch_response_body_stream(&request).expect("response body alias");
    assert!(stream.ptr_eq(&alias));
    assert!(!http_request_fetch_body_used(&request));

    let reader = web_stream_get_reader(&stream);
    let first = web_reader_read(&reader);
    run_event_loop();
    let Some(Ok(Some(bytes))) = promise_poll(&first) else { panic!("missing chunk"); };
    assert_eq!(bytes_u8_values(&bytes), b"bytes");
    assert!(http_request_fetch_body_used(&request));

    let end = web_reader_read(&reader);
    run_event_loop();
    assert!(matches!(promise_poll(&end), Some(Ok(None))));
    web_reader_release(&reader);
    drop((request, stream, alias, reader, first, end, bytes));
    finish();
    assert_eq!(live_heap_objects(), 0);
}

#[test]
fn null_fetch_response_has_no_body_stream() {
    let response = fetch_response_new_empty();
    assert!(fetch_response_body_stream(&response).is_none());
    drop(response);
    finish();
    assert_eq!(live_heap_objects(), 0);
}
