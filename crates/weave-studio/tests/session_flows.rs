//! Public session-level flows without opening a socket.

use weave_core::{Transaction, TxOp, Value};
use weave_query::QueryKind;
use weave_studio::{Studio, StudioConfig};

fn studio() -> Studio {
    Studio::new(StudioConfig::memory()).unwrap()
}

#[test]
fn session_commit_queries_and_observers() {
    let mut studio = studio();
    assert_eq!(studio.demo().id, "spreadsheet");
    assert_eq!(studio.queries().len(), 3);
    let watcher = studio.subscribe_events().unwrap();
    let tx = Transaction::from_ops(vec![TxOp::set_value("A1", Value::Int(20))]).unwrap();
    let report = studio.commit(&tx).unwrap();
    assert!(report.dirty.len() >= 3);
    assert!(report.changes.iter().any(|change| change.label == "Grand"));

    let events = studio.drain_events(watcher, 64).unwrap();
    assert!(events
        .iter()
        .any(|event| event.label == "Grand" && event.new == Some(Value::Int(51))));
    studio.unsubscribe_events(watcher).unwrap();

    let sum = studio
        .queries()
        .list()
        .into_iter()
        .find(|query| query.name() == "Input sum")
        .unwrap();
    assert_eq!(sum.value(), Some(&Value::Int(51)));
}

#[test]
fn session_query_management_and_cache_entries() {
    let mut studio = studio();
    let a1 = studio.engine().graph().get_by_label("A1").unwrap().id();
    let id = studio
        .add_query("Single A1", QueryKind::Sum, vec![a1])
        .unwrap();
    assert_eq!(studio.queries().len(), 4);
    studio.remove_query(id).unwrap();
    assert_eq!(studio.queries().len(), 3);

    let entries = studio.engine().cache_entries().unwrap();
    assert!(!entries.is_empty());
    let key = entries[0].key.to_hex();
    assert!(studio.remove_cache_entry(&key).unwrap());
    assert!(!studio.remove_cache_entry(&key).unwrap());
    assert!(studio.clear_cache().unwrap() >= 1);
    let verify = studio.verify_cache().unwrap();
    assert_eq!(verify.corrupt, 0);
}

#[test]
fn session_reset_and_failure_atomicity() {
    let mut studio = studio();
    studio.reset("metrics").unwrap();
    assert_eq!(studio.demo().id, "metrics");
    assert!(studio.engine().graph().get_by_label("Status").is_some());
    assert!(studio.engine().graph().get_by_label("A1").is_none());
    assert_eq!(studio.queries().len(), 3);

    let generation = studio.engine().generation();
    let before = studio
        .engine()
        .graph()
        .get_by_label("Requests")
        .unwrap()
        .clone();
    let tx =
        Transaction::from_ops(vec![TxOp::set_value("Requests", Value::Str("bad".into()))]).unwrap();
    assert!(studio.commit(&tx).is_err());
    assert_eq!(studio.engine().generation(), generation);
    assert_eq!(
        studio
            .engine()
            .graph()
            .get_by_label("Requests")
            .unwrap()
            .value(),
        before.value()
    );
    studio.reset("spreadsheet").unwrap();
    assert!(studio.engine().graph().get_by_label("A1").is_some());
}
