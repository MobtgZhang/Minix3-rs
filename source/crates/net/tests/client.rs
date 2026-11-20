use net::{DhcpClient, PendingDnsQuery, PendingDnsQueryTable, DHCP_OPTION_REQUESTED_IP, DHCP_OPTION_SERVER_ID};

#[test]
fn dhcp_request_contains_both_address_options_before_end() {
    let requested = [192, 0, 2, 17];
    let server = [192, 0, 2, 254];
    let request = DhcpClient::new().build_request(server, requested);
    assert_eq!(request.get_option(DHCP_OPTION_REQUESTED_IP), Some(requested.as_slice()));
    assert_eq!(request.get_option(DHCP_OPTION_SERVER_ID), Some(server.as_slice()));
    assert_eq!(request.options.last(), Some(&255));
}

#[test]
fn dns_queries_match_the_wire_id_not_the_timestamp() {
    let mut pending = PendingDnsQueryTable::new();
    let query = || PendingDnsQuery {
        name: b"example.test".to_vec(),
        query_type: 1,
        timestamp: 100,
        callback: None,
    };
    assert_eq!(pending.add(42, query()), Some(0));
    assert_eq!(pending.add(42, query()), None);
    assert!(pending.remove(100).is_none());
    assert_eq!(pending.remove(42).unwrap().timestamp, 100);
    assert_eq!(pending.add(42, query()), Some(0));
}
