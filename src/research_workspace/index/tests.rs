use super::*;
use crate::research_workspace::manifest::{self, LocateOptions};
use std::{fs, sync::mpsc, time::Duration};

fn setup() -> (tempfile::TempDir, Arc<Located>) {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("research-manifest.json"), r#"{"manifest_version":1,"research_id":"test","research_version":"1","title":"T","settings":{},"versions":{},"artifacts":[{"id":"inventory","role":"inventory","path":"a.csv","format":"csv","columns":{"path":"name"}},{"id":"aliases","role":"aliases","path":"aliases.csv","format":"csv"},{"id":"other","role":"other","path":"other.jsonl","format":"jsonl"},{"id":"text","role":"other","path":"x.txt","format":"text"},{"id":"missing","role":"other","path":"missing.csv","format":"csv"},{"id":"pinned","role":"other","path":"pin.csv","format":"csv","sha256":"wrong"}]}"#).unwrap();
    fs::write(
        d.path().join("a.csv"),
        "name,value\na,10\nb,2\nc,\nd,Apple\ne,apple\n",
    )
    .unwrap();
    fs::write(d.path().join("pin.csv"), "x\n1\n").unwrap();
    fs::write(d.path().join("aliases.csv"), "category,alias\nu,x\nu,x\n").unwrap();
    fs::write(d.path().join("other.jsonl"), "{\"x\":1}\n{\"y\":2}\n").unwrap();
    let l = Arc::new(manifest::locate(d.path(), &LocateOptions::default()).unwrap());
    (d, l)
}
fn build(l: Arc<Located>) -> Index {
    Index::build(
        l,
        Limits {
            max_page_rows: 2,
            ..Default::default()
        },
        &|_, _| {},
    )
    .unwrap()
}
fn q(op: Op, col: &str) -> Query {
    Query {
        artifact: "inventory".into(),
        filters: vec![Filter {
            column: col.into(),
            op,
        }],
        ..Default::default()
    }
}
#[test]
fn fixture_keys_and_statuses() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/research/rram/project");
    let l = Arc::new(manifest::locate(&root, &LocateOptions::default()).unwrap());
    let i = build(l.clone());
    for artifact in &l.manifest.artifacts {
        if matches!(artifact.format, Format::Csv | Format::Jsonl) {
            assert!(
                matches!(i.status(&artifact.id), ArtifactStatus::Ready(_)),
                "{}: {:?}",
                artifact.id,
                i.status(&artifact.id)
            );
        }
    }
    let row = i.row("inventory", 0).unwrap();
    assert_eq!(row.key(), row.get("path"));
    assert_eq!(i.find("inventory", row.get("path")), Some(0));
    let a = i.row("aliases", 0).unwrap();
    assert_eq!(a.key(), format!("{}|{}", a.get("category"), a.get("alias")));
    assert_eq!(a.record_id(), format!("aliases:{}", a.key()));
    assert_eq!(i.find("aliases", a.key()), Some(0));
    assert_eq!(a.number(), 1);
    let (_d, l) = setup();
    let i = build(l);
    assert_eq!(i.status("missing"), ArtifactStatus::Missing);
    assert!(matches!(i.status("pinned"), ArtifactStatus::Corrupt(_)));
    assert_eq!(i.status("text"), ArtifactStatus::NotTabular);
    assert_eq!(i.find("aliases", "u|x"), Some(0));
    assert_eq!(i.row("other", 1).unwrap().get("x"), "");
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/research/rawonly");
    let raw = build(Arc::new(
        manifest::locate(&root, &LocateOptions::default()).unwrap(),
    ));
    assert!(matches!(raw.status("run_b"), ArtifactStatus::Ready(_)));
}
#[test]
fn filters_sort_and_paging() {
    let (_d, l) = setup();
    let i = build(l);
    for (op, col, n) in [
        (Op::Eq("2".into()), "value", 1),
        (Op::Contains("APP".into()), "value", 2),
        (Op::In(vec!["2".into(), "10".into()]), "value", 2),
        (Op::Empty, "value", 1),
        (Op::NotEmpty, "value", 4),
        (Op::Empty, "unknown", 5),
        (Op::NotEmpty, "unknown", 0),
        (Op::Eq("".into()), "unknown", 0),
        (Op::Contains("".into()), "unknown", 0),
        (Op::In(vec!["".into()]), "unknown", 0),
    ] {
        assert_eq!(i.query(&q(op, col)).unwrap().total, n);
    }
    let mut both = q(Op::Contains("app".into()), "value");
    both.filters.push(Filter {
        column: "path".into(),
        op: Op::Eq("d".into()),
    });
    assert_eq!(i.query(&both).unwrap().rows, vec![3]);
    let mut query = Query {
        artifact: "inventory".into(),
        sort: Some(Sort {
            column: "value".into(),
            descending: false,
        }),
        ..Default::default()
    };
    let page = i.query(&query).unwrap();
    assert_eq!(page.rows, vec![1, 0, 3, 4, 2]);
    query.sort.as_mut().unwrap().descending = true;
    assert_eq!(i.query(&query).unwrap().rows, vec![3, 4, 0, 1, 2]);
    query.sort = None;
    query.offset = 2;
    query.limit = 2;
    assert_eq!(i.query(&query).unwrap().rows, vec![2, 3]);
    query.limit = 0;
    assert_eq!(i.query(&query).unwrap().total, 5);
    assert!(i.query(&query).unwrap().rows.is_empty());
    assert_eq!(i.column_values("inventory", "value", 2)[0], ("".into(), 1));
    assert_eq!(
        i.query(&Query {
            artifact: "missing".into(),
            ..Default::default()
        })
        .unwrap_err()
        .kind,
        "unavailable"
    );
    assert_eq!(
        i.query(&Query {
            artifact: "none".into(),
            ..Default::default()
        })
        .unwrap_err()
        .kind,
        "missing_artifact"
    );
}
#[test]
fn duplicate_and_refresh() {
    let (d, l) = setup();
    let i = build(l);
    fs::write(d.path().join("a.csv"), "name,value\ndupkey,1\ndupkey,2\n").unwrap();
    let (j, r) = i.refresh().unwrap();
    assert!(r.reparsed.contains(&"inventory".into()));
    assert!(matches!(j.status("inventory"),ArtifactStatus::Corrupt(s) if s.contains("dupkey")));
    assert!(matches!(j.status("aliases"), ArtifactStatus::Ready(_)));
    assert!(Arc::ptr_eq(
        &i.entries["aliases"].table.as_ref().unwrap(),
        &j.entries["aliases"].table.as_ref().unwrap()
    ));
    fs::write(d.path().join("a.csv"), "name,value\nz,3\n").unwrap();
    let (k, r) = j.refresh().unwrap();
    assert!(r.reparsed.contains(&"inventory".into()));
    assert_eq!(k.find("inventory", "z"), Some(0));
    assert_eq!(
        k.query(&q(Op::Eq("z".into()), "path")).unwrap().rows,
        vec![0]
    );
    let (m, r) = k.refresh().unwrap();
    assert_eq!(m.generation(), k.generation());
    assert!(r.reused.contains(&"inventory".into()));
    fs::write(d.path().join("a.csv"), "name,value\nz,3\n").unwrap();
    let f = fs::OpenOptions::new()
        .write(true)
        .open(d.path().join("a.csv"))
        .unwrap();
    let old = match m.status("inventory") {
        ArtifactStatus::Ready(v) => v,
        _ => panic!(),
    };
    let t = std::time::UNIX_EPOCH + Duration::from_nanos((old.modified_ns as u64) + 2_000_000_000);
    f.set_times(fs::FileTimes::new().set_modified(t)).unwrap();
    let new_mtime = read::version(&d.path().join("a.csv")).unwrap().modified_ns;
    let (n, r) = m.refresh().unwrap();
    assert!(r.reused.contains(&"inventory".into()));
    let new = match n.status("inventory") {
        ArtifactStatus::Ready(v) => v,
        _ => panic!(),
    };
    assert_ne!(old.modified_ns, new_mtime);
    assert_eq!(new.modified_ns, new_mtime);
    assert_eq!(new.sha256, old.sha256);
    assert_eq!(n.generation(), m.generation());
    assert!(Arc::ptr_eq(
        m.entries["inventory"].table.as_ref().unwrap(),
        n.entries["inventory"].table.as_ref().unwrap()
    ));
}
#[test]
fn sort_mixed_column_is_total() {
    let (d, l) = setup();
    let values = [
        "10", "2", "apple", "NaN", "inf", "", "Apple", "-1", " ", "-0", "0",
    ];
    let write_rows = |count: usize| {
        let mut csv = String::from("name,value\n");
        for n in 0..count {
            csv.push_str(&format!("row{n},{}\n", values[n % values.len()]));
        }
        fs::write(d.path().join("a.csv"), csv).unwrap();
    };
    write_rows(values.len());
    let i = build(l.clone());
    let mut query = Query {
        artifact: "inventory".into(),
        sort: Some(Sort {
            column: "value".into(),
            descending: false,
        }),
        ..Default::default()
    };
    assert_eq!(
        i.query(&query).unwrap().rows,
        vec![7, 9, 10, 1, 0, 2, 6, 4, 3, 5, 8]
    );
    query.sort.as_mut().unwrap().descending = true;
    assert_eq!(
        i.query(&query).unwrap().rows,
        vec![3, 4, 2, 6, 0, 1, 10, 9, 7, 5, 8]
    );

    write_rows(2000);
    let i = build(l);
    for (descending, groups) in [
        (false, vec![7, 9, 10, 1, 0, 2, 6, 4, 3, 5, 8]),
        (true, vec![3, 4, 2, 6, 0, 1, 10, 9, 7, 5, 8]),
    ] {
        query.sort.as_mut().unwrap().descending = descending;
        query.limit = 500;
        let mut actual = Vec::new();
        for offset in (0..2000).step_by(500) {
            query.offset = offset;
            let page = i.query(&query).unwrap();
            assert_eq!(page.total, 2000);
            actual.extend(page.rows);
        }
        // Case-insensitive text ties and all empty ties preserve source order.
        let mut expected = Vec::new();
        for group in [
            groups[0..5].to_vec(),
            groups[5..9].to_vec(),
            groups[9..11].to_vec(),
        ] {
            for (pos, &value) in group.iter().enumerate() {
                if pos > 0
                    && ((value == 6 && group[pos - 1] == 2) || (value == 8 && group[pos - 1] == 5))
                {
                    continue;
                }
                for n in 0..2000 {
                    let rem = n % values.len();
                    if rem == value || (value == 2 && rem == 6) || (value == 5 && rem == 8) {
                        expected.push(n as u32);
                    }
                }
            }
        }
        assert_eq!(actual, expected);
    }
}
#[test]
fn column_values_count_then_value() {
    let (d, l) = setup();
    fs::write(
        d.path().join("a.csv"),
        "name,value\na,b\nb,a\nc,b\nd,c\ne,a\nf,b\ng,d\n",
    )
    .unwrap();
    let i = build(l);
    assert_eq!(
        i.column_values("inventory", "value", 10),
        vec![
            ("b".into(), 3),
            ("a".into(), 2),
            ("c".into(), 1),
            ("d".into(), 1)
        ]
    );
}
#[test]
fn consecutive_refreshes_publish_latest_generation() {
    let (d, l) = setup();
    let (tx, rx) = mpsc::channel();
    let mut worker = Indexer::start(
        l,
        Limits::default(),
        Box::new(move |e| {
            let _ = tx.send(e);
        }),
    );
    loop {
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            IndexEvent::Ready { .. } => break,
            IndexEvent::Failed(e) => panic!("{e:?}"),
            _ => {}
        }
    }
    fs::write(d.path().join("a.csv"), "name,value\nnew,3\n").unwrap();
    for _ in 0..8 {
        worker.refresh();
    }
    let first = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(first, IndexEvent::Ready { generation: 2 }));
    worker.stop();
    let mut last = match first {
        IndexEvent::Ready { generation } => generation,
        _ => unreachable!(),
    };
    for event in rx.try_iter() {
        match event {
            IndexEvent::Ready { generation } => last = generation,
            IndexEvent::Failed(e) => panic!("{e:?}"),
            _ => {}
        }
    }
    assert_eq!(worker.latest().unwrap().generation(), last);
}
#[test]
fn cap_and_indexer() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Index>();
    let (d, l) = setup();
    fs::write(
        d.path().join("a.csv"),
        format!(
            "name,value\n{}",
            (0..600).map(|n| format!("{n},{n}\n")).collect::<String>()
        ),
    )
    .unwrap();
    let i = build(l.clone());
    let p = i
        .query(&Query {
            artifact: "inventory".into(),
            limit: 1000,
            ..Default::default()
        })
        .unwrap();
    assert_eq!((p.rows.len(), p.total), (500, 600));
    let (tx, rx) = mpsc::channel();
    let mut worker = Indexer::start(
        l,
        Limits::default(),
        Box::new(move |e| {
            tx.send(e).unwrap();
        }),
    );
    for done in 0..=6 {
        assert!(
            matches!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), IndexEvent::Progress { done: n, total: 6 } if n == done)
        );
    }
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        IndexEvent::Ready { generation: 1 }
    ));
    assert!(worker.latest().is_some());
    worker.refresh();
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        IndexEvent::Ready { .. }
    ));
    worker.stop();
}
#[test]
fn serde_order_and_missing_recovery() {
    let (d, l) = setup();
    fs::write(
        d.path().join("other.jsonl"),
        "{\"z\":1,\"a\":2}\n{\"b\":3}\n",
    )
    .unwrap();
    let i = build(l);
    let t = i.entries["other"].table.as_ref().unwrap();
    assert_eq!((t.columns["z"], t.columns["a"], t.columns["b"]), (0, 1, 2));
    let q: Query = serde_json::from_str(r#"{"artifact":"inventory"}"#).unwrap();
    assert_eq!(q.limit, 50);
    assert_eq!(
        serde_json::from_str::<Query>(&serde_json::to_string(&q).unwrap()).unwrap(),
        q
    );
    fs::write(d.path().join("missing.csv"), "v\none\n").unwrap();
    let (j, report) = i.refresh().unwrap();
    assert!(report.reparsed.contains(&"missing".into()));
    assert_eq!(j.generation(), i.generation() + 1);
    assert!(matches!(j.status("missing"), ArtifactStatus::Ready(_)));
    fs::remove_file(d.path().join("missing.csv")).unwrap();
    let (k, _) = j.refresh().unwrap();
    assert_eq!(k.status("missing"), ArtifactStatus::Missing);
    assert_eq!(k.generation(), j.generation() + 1);
}
