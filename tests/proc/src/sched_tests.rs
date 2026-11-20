use common::{error::Error, Endpoint};
use sched::{AlarmTable, ProcessTable};

#[test]
fn scheduling_registration_retains_nice_and_reuses_slots() {
    let mut procs = ProcessTable::new();
    let endpoint = Endpoint::new(1);
    let next = Endpoint::new(65);
    for raw in 1..=64 {
        procs.start(Endpoint::new(raw)).unwrap();
    }
    assert_eq!(procs.start(next), Err(Error::NoSpc));
    procs.set_nice(endpoint, -20).unwrap();
    procs.start(endpoint).unwrap();
    assert_eq!(procs.set_nice(endpoint, 236), Err(Error::Inval));
    assert_eq!(procs.nice(endpoint), Ok(-20));
    procs.stop(endpoint).unwrap();
    assert_eq!(procs.nice(endpoint), Err(Error::Srch));
    procs.start(next).unwrap();
    assert_eq!(procs.nice(next), Ok(0));
}

#[test]
fn alarms_rearm_cancel_and_distinguish_endpoint_zero() {
    let mut alarms = AlarmTable::new();
    let mut events = Vec::new();
    assert!(alarms.set_alarm(0, 5, 5));
    assert!(alarms.set_alarm(7, 6, 0));
    assert!(alarms.set_alarm(7, 10, 0));
    alarms.check_alarms(5, |endpoint| events.push(endpoint));
    alarms.check_alarms(6, |endpoint| events.push(endpoint));
    assert_eq!(events, [0]);
    alarms.cancel_alarm(0);
    alarms.check_alarms(10, |endpoint| events.push(endpoint));
    alarms.check_alarms(20, |endpoint| events.push(endpoint));
    assert_eq!(events, [0, 7]);
}
