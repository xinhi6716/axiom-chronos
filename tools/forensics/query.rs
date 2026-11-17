use crate::base::{Failure, Res};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    path::Path,
};

fn invalid(err: impl std::fmt::Display) -> Failure {
    Failure::new("forensics", err.to_string())
}

pub fn inspect(path: &Path) -> Res<Value> {
    let mut source = BufReader::new(File::open(path).map_err(invalid)?);
    let prefix = source.fill_buf().map_err(invalid)?;
    if prefix.starts_with(b"MDMP") {
        return Ok(
            json!({"format":"minidump","query":"header","rows":[{"length":source.get_ref().metadata().map_err(invalid)?.len()}],"symbols":"not_run"}),
        );
    }
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let mut db = Connection::open_in_memory().map_err(invalid)?;
    if name.ends_with(".jsonl") {
        return rows(&mut db, source);
    }
    if name.ends_with(".spindump") || prefix.starts_with(b"Date/Time:") {
        let mut counts = std::collections::BTreeMap::new();
        for line in source.lines() {
            let line = line.map_err(invalid)?;
            if let Some((_, frame)) = line.trim_start().split_once("  ") {
                let frame: String = frame.trim().chars().take(160).collect();
                if !frame.is_empty() {
                    *counts.entry(frame).or_insert(0_u64) += 1;
                }
            }
        }
        let mut frames: Vec<_> = counts.into_iter().collect();
        frames.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        return Ok(
            json!({"format":"spindump","query":"top_frames","rows":frames.into_iter().take(10).collect::<Vec<_>>() }),
        );
    }
    let input: Box<dyn Read> = if prefix.starts_with(&[0x1f, 0x8b]) {
        Box::new(flate2::read::GzDecoder::new(source))
    } else {
        Box::new(source)
    };
    let value: Value = serde_json::from_reader(input).map_err(invalid)?;
    if value["nodes"].is_array() && value["samples"].is_array() {
        profile(&mut db, &value)
    } else if let Some(trace) = value.as_array().or_else(|| value["traceEvents"].as_array()) {
        durations(&mut db, trace)
    } else if value["snapshot"]["meta"].is_object()
        && value["nodes"].is_array()
        && value["edges"].is_array()
    {
        heap(&mut db, &value)
    } else {
        Err(invalid("unrecognized artifact format"))
    }
}

fn rows(db: &mut Connection, input: impl BufRead) -> Res<Value> {
    db.execute_batch("CREATE TABLE records (kind TEXT, record TEXT NOT NULL)")
        .map_err(invalid)?;
    let tx = db.transaction().map_err(invalid)?;
    for line in input.lines() {
        let line = line.map_err(invalid)?;
        if line.trim().is_empty() {
            continue;
        }
        let row: Value = serde_json::from_str(&line).map_err(invalid)?;
        if !row.is_object() {
            return Err(invalid("JSONL record is not an object"));
        }
        tx.execute(
            "INSERT INTO records VALUES (?1,?2)",
            params![row["kind"].as_str(), line],
        )
        .map_err(invalid)?;
    }
    tx.commit().map_err(invalid)?;
    grouped(db, "jsonl", "records_by_kind", "SELECT COALESCE(kind,'unknown'),COUNT(*) FROM records GROUP BY kind ORDER BY COUNT(*) DESC,kind LIMIT 10")
}

fn grouped(db: &Connection, format: &str, query: &str, sql: &str) -> Res<Value> {
    let mut stmt = db.prepare(sql).map_err(invalid)?;
    let rows = stmt
        .query_map([], |row| {
            Ok(json!({"name":bounded(&row.get::<_, String>(0)?),"value":row.get::<_, i64>(1)?}))
        })
        .map_err(invalid)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(invalid)?;
    Ok(json!({"format":format,"query":query,"rows":rows}))
}

fn bounded(s: &str) -> String {
    s.chars().take(160).collect()
}

fn durations(db: &mut Connection, trace: &[Value]) -> Res<Value> {
    db.execute_batch("CREATE TABLE spans(name TEXT,duration INTEGER)")
        .map_err(invalid)?;
    let tx = db.transaction().map_err(invalid)?;
    for span in trace.iter().filter(|span| span["ph"] == "X") {
        let (Some(name), Some(duration)) = (span["name"].as_str(), span["dur"].as_f64()) else {
            continue;
        };
        if duration >= 0.0 {
            tx.execute(
                "INSERT INTO spans VALUES (?1,?2)",
                params![name, duration as i64],
            )
            .map_err(invalid)?;
        }
    }
    tx.commit().map_err(invalid)?;
    grouped(db, "trace_json", "top_complete_event_duration_us", "SELECT name,SUM(duration) FROM spans GROUP BY name ORDER BY SUM(duration) DESC,name LIMIT 10")
}

fn profile(db: &mut Connection, value: &Value) -> Res<Value> {
    db.execute_batch("CREATE TABLE frames (id INTEGER PRIMARY KEY,name TEXT,url TEXT,line INTEGER); CREATE TABLE parents(child INTEGER PRIMARY KEY,parent INTEGER); CREATE TABLE samples(frame INTEGER,us INTEGER);").map_err(invalid)?;
    let tx = db.transaction().map_err(invalid)?;
    for node in value["nodes"]
        .as_array()
        .ok_or_else(|| invalid("missing nodes"))?
    {
        let id = node["id"]
            .as_i64()
            .ok_or_else(|| invalid("invalid node id"))?;
        let frame = &node["callFrame"];
        tx.execute(
            "INSERT INTO frames VALUES(?1,?2,?3,?4)",
            params![
                id,
                frame["functionName"].as_str().unwrap_or("(anonymous)"),
                frame["url"].as_str(),
                frame["lineNumber"].as_i64()
            ],
        )
        .map_err(invalid)?;
        for child in node["children"].as_array().into_iter().flatten() {
            tx.execute(
                "INSERT INTO parents VALUES(?1,?2)",
                params![
                    child.as_i64().ok_or_else(|| invalid("invalid child id"))?,
                    id
                ],
            )
            .map_err(invalid)?;
        }
    }
    let deltas = value["timeDeltas"]
        .as_array()
        .ok_or_else(|| invalid("missing sample durations"))?;
    let samples = value["samples"]
        .as_array()
        .ok_or_else(|| invalid("missing samples"))?;
    if deltas.len() != samples.len() {
        return Err(invalid("sample/time delta count mismatch"));
    }
    for (sample, delta) in samples.iter().zip(deltas) {
        let id = sample
            .as_i64()
            .ok_or_else(|| invalid("invalid sample id"))?;
        let duration = delta
            .as_i64()
            .filter(|d| *d >= 0)
            .ok_or_else(|| invalid("invalid time delta"))?;
        tx.execute("INSERT INTO samples VALUES(?1,?2)", params![id, duration])
            .map_err(invalid)?;
    }
    tx.commit().map_err(invalid)?;
    let mut result = grouped(db, "cpuprofile", "top_self_time_us", "SELECT name,SUM(us) FROM samples JOIN frames ON frame=id GROUP BY id ORDER BY SUM(us) DESC,id LIMIT 10")?;
    let mut stmt = db.prepare("WITH RECURSIVE hottest(id) AS (SELECT frame FROM samples GROUP BY frame ORDER BY SUM(us) DESC,frame LIMIT 1), path(id) AS (SELECT id FROM hottest UNION SELECT parent FROM parents JOIN path ON child=path.id) SELECT name,url,line FROM path JOIN frames USING(id) LIMIT 32").map_err(invalid)?;
    result["hot_path"] = json!(stmt.query_map([], |row| Ok(json!({"frame":bounded(&row.get::<_, String>(0)?),"url":row.get::<_, Option<String>>(1)?.map(|s| bounded(&s)),"line_zero_based":row.get::<_, Option<i64>>(2)?}))).map_err(invalid)?.collect::<rusqlite::Result<Vec<_>>>().map_err(invalid)?);
    Ok(result)
}

fn heap(db: &mut Connection, value: &Value) -> Res<Value> {
    let meta = &value["snapshot"]["meta"];
    let fields = meta["node_fields"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| invalid("missing node fields"))?;
    let nodes = value["nodes"]
        .as_array()
        .ok_or_else(|| invalid("missing heap nodes"))?;
    let strings = value["strings"]
        .as_array()
        .ok_or_else(|| invalid("missing heap string table"))?;
    let name_at = fields
        .iter()
        .position(|field| field == "name")
        .ok_or_else(|| invalid("missing heap name index"))?;
    let size_at = fields
        .iter()
        .position(|field| field == "self_size")
        .ok_or_else(|| invalid("missing heap size index"))?;
    db.execute_batch("CREATE TABLE heap(name TEXT,bytes INTEGER)")
        .map_err(invalid)?;
    let tx = db.transaction().map_err(invalid)?;
    let chunks = nodes.chunks_exact(fields.len());
    if !chunks.remainder().is_empty() {
        return Err(invalid("partial heap node"));
    }
    for node in chunks {
        let name = node[name_at]
            .as_u64()
            .and_then(|at| usize::try_from(at).ok())
            .and_then(|at| strings.get(at))
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("invalid heap name"))?;
        let bytes = node[size_at]
            .as_i64()
            .filter(|n| *n >= 0)
            .ok_or_else(|| invalid("invalid heap size"))?;
        tx.execute("INSERT INTO heap VALUES(?1,?2)", params![name, bytes])
            .map_err(invalid)?;
    }
    tx.commit().map_err(invalid)?;
    grouped(
        db,
        "heap_snapshot",
        "top_shallow_bytes",
        "SELECT name,SUM(bytes) FROM heap GROUP BY name ORDER BY SUM(bytes) DESC,name LIMIT 10",
    )
}
