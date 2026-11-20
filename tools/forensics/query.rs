use crate::base::{Failure, Res};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

fn invalid(err: impl std::fmt::Display) -> Failure {
    Failure::new("forensics", err.to_string())
}

pub fn summarize_stacks(stacks: &str) -> Value {
    let windbg = stacks.contains("Child-SP")
        || stacks.contains("Windows Debugger")
        || stacks.lines().any(|line| {
            let mut parts = line.split_whitespace();
            matches!((parts.next(), parts.next(), parts.next()), (Some(a), Some(b), Some(_)) if is_hex_addr(a) && is_hex_addr(b))
        });
    reduce_stacks(stacks, windbg)
}

fn is_hex_addr(tok: &str) -> bool {
    tok.len() >= 8 && tok.bytes().all(|b| b.is_ascii_hexdigit() || b == b'`')
}

pub(super) fn debugger_summary(stacks: &str) -> Value {
    reduce_stacks(stacks, true)
}

fn reduce_stacks(stacks: &str, windbg: bool) -> Value {
    let mut frames = std::collections::BTreeMap::new();
    for line in stacks
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("thread "))
    {
        let frame = if windbg {
            let mut parts = line.split_whitespace();
            let (Some(a), Some(b)) = (parts.next(), parts.next()) else {
                continue;
            };
            if !is_hex_addr(a) || !is_hex_addr(b) {
                continue;
            }
            let rest: String = parts.collect::<Vec<_>>().join(" ");
            if rest.is_empty() {
                continue;
            }
            rest
        } else {
            line.strip_prefix("[<")
                .and_then(|s| s.split_once(">]"))
                .map_or(line, |(_, frame)| frame.trim())
                .to_owned()
        };
        let frame: String = frame.chars().take(160).collect();
        *frames.entry(frame).or_insert(0_u64) += 1;
    }
    let kinds = frames.len();
    let mut frames: Vec<_> = frames.into_iter().collect();
    frames.sort_by(|(a, ac), (b, bc)| bc.cmp(ac).then_with(|| a.cmp(b)));
    json!({"distinct_frames":kinds,"top_frames":frames.into_iter().take(10).map(|(frame, count)| json!({"frame":frame,"count":count})).collect::<Vec<_>>()})
}

pub fn inspect_with_debugger(path: &Path, debugger: &Path) -> Res<Value> {
    use std::process::Stdio;
    let mut result = inspect(path)?;
    if result["format"] != "minidump" {
        return Ok(result);
    }
    let sym_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut cmd = crate::base::proc::cmd(debugger);
    cmd.arg("-y")
        .arg(sym_dir)
        .arg("-z")
        .arg(path)
        .args(["-c", "~*k 32; q"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let tool = debugger
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("WinDbg (cdb.exe)");
    let child = match crate::base::proc::spawn_group(&mut cmd) {
        Ok(child) => child,
        Err(err) => {
            result["symbolization"] = json!({"status":"not_run","tool":tool,"reason":err.to_string()});
            return Ok(result);
        }
    };
    match crate::base::proc::capture(child, std::time::Duration::from_secs(15)) {
        Ok(out) if out.exit_code == 0 && !out.holders_ended => {
            let text = String::from_utf8_lossy(&out.stdout);
            let summary = debugger_summary(&text);
            let symbolized = text.lines().any(|line| {
                let mut row = line.split_whitespace();
                matches!((row.next(), row.next(), row.next()), (Some(a), Some(b), Some(frame)) if is_hex_addr(a) && is_hex_addr(b) && frame.contains('!'))
            });
            result["symbolization"] = if symbolized {
                json!({"status":"captured","tool":tool,"summary":summary})
            } else {
                json!({"status":"not_run","tool":tool,"reason":"debugger produced no symbolized frames","summary":summary})
            };
        }
        Ok(out) => {
            result["symbolization"] = json!({"status":"not_run","tool":tool,"reason":format!("debugger exited {}", out.exit_code)});
        }
        Err(err) => {
            result["symbolization"] = json!({"status":"not_run","tool":tool,"reason":err.message});
        }
    }
    Ok(result)
}

pub fn inspect(path: &Path) -> Res<Value> {
    let mut source = BufReader::new(File::open(path).map_err(invalid)?);
    let prefix = source.fill_buf().map_err(invalid)?;
    if prefix.starts_with(b"MDMP") {
        return minidump(source.into_inner());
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

fn minidump(mut file: File) -> Res<Value> {
    fn read<const N: usize>(file: &mut File, offset: u64) -> Res<[u8; N]> {
        let mut bytes = [0; N];
        file.seek(SeekFrom::Start(offset)).map_err(invalid)?;
        file.read_exact(&mut bytes).map_err(invalid)?;
        Ok(bytes)
    }
    fn u32_at(bytes: &[u8], at: usize) -> u64 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().expect("fixed layout")) as u64
    }
    let length = file.metadata().map_err(invalid)?.len();
    let header = read::<32>(&mut file, 0)?;
    let count = u32_at(&header, 8);
    let dir = u32_at(&header, 12);
    if u32_at(&header, 4) & 0xffff != 0xa793 || dir + count * 12 > length {
        return Err(invalid("invalid minidump stream directory"));
    }
    let mut result = json!({"format":"minidump","query":"thread_stacks","length":length,"rows":[],
        "symbolization":{"status":"not_run","tool":"WinDbg (cdb.exe)","reason":"offline metadata only; debugger and matching symbols not available"}});
    for index in 0..count {
        let stream = read::<12>(&mut file, dir + index * 12)?;
        let size = u32_at(&stream, 4);
        let rva = u32_at(&stream, 8);
        if rva + size > length {
            return Err(invalid("minidump stream outside file"));
        }
        match u32_at(&stream, 0) {
            kind @ (3 | 8) if size >= 4 => {
                let stride = if kind == 3 { 48 } else { 64 };
                let threads = u32_at(&read::<4>(&mut file, rva)?, 0);
                if 4 + threads * stride > size {
                    return Err(invalid("truncated minidump thread list"));
                }
                let mut rows = Vec::new();
                for i in 0..threads.min(32) {
                    let row = read::<48>(&mut file, rva + 4 + i * stride)?;
                    for at in [32, 40] {
                        if u32_at(&row, at) + u32_at(&row, at + 4) > length {
                            return Err(invalid("minidump stack or context outside file"));
                        }
                    }
                    let start = u32_at(&row, 24) | (u32_at(&row, 28) << 32);
                    rows.push(
                        json!({"thread_id":u32_at(&row,0),"stack_start":format!("0x{start:x}"),
                        "stack_bytes":u32_at(&row,32),"context_bytes":u32_at(&row,40)}),
                    );
                }
                result["rows"] = json!(rows);
                result["thread_count"] = json!(threads);
            }
            6 if size >= 32 => {
                let row = read::<32>(&mut file, rva)?;
                let addr = u32_at(&row, 24) | (u32_at(&row, 28) << 32);
                result["exception"] = json!({"thread_id":u32_at(&row,0),"code":format!("0x{:x}",u32_at(&row,8)),"address":format!("0x{addr:x}")});
            }
            3 | 6 | 8 => return Err(invalid("truncated minidump stream")),
            _ => {}
        }
    }
    Ok(result)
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
    let mut result = grouped(
        db,
        "heap_snapshot",
        "top_shallow_bytes",
        "SELECT name,SUM(bytes) FROM heap GROUP BY name ORDER BY SUM(bytes) DESC,name LIMIT 10",
    )?;
    result["retainer_chain"] = retainer_chain(value, nodes, fields, strings, name_at, size_at)?;
    Ok(result)
}

fn retainer_chain(
    value: &Value,
    nodes: &[Value],
    fields: &[Value],
    strings: &[Value],
    name: usize,
    size: usize,
) -> Res<Value> {
    fn field(fields: &[Value], key: &str) -> Res<usize> {
        fields
            .iter()
            .position(|f| f == key)
            .ok_or_else(|| invalid(format!("missing heap field {key}")))
    }
    fn index(v: &Value) -> Res<usize> {
        v.as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| invalid("invalid heap index"))
    }
    let meta = &value["snapshot"]["meta"];
    let layout = meta["edge_fields"]
        .as_array()
        .ok_or_else(|| invalid("missing heap edge fields"))?;
    let (ty, label, destination) = (
        field(layout, "type")?,
        field(layout, "name_or_index")?,
        field(layout, "to_node")?,
    );
    let (id, count) = (field(fields, "id")?, field(fields, "edge_count")?);
    let types = meta["edge_types"][ty]
        .as_array()
        .ok_or_else(|| invalid("missing heap edge types"))?;
    let nodes: Vec<_> = nodes.chunks_exact(fields.len()).collect();
    let packed = value["edges"]
        .as_array()
        .ok_or_else(|| invalid("missing heap edges"))?;
    let chunks = packed.chunks_exact(layout.len());
    if !chunks.remainder().is_empty() {
        return Err(invalid("partial heap edge"));
    }
    let mut edges = chunks;
    let mut graph = vec![Vec::new(); nodes.len()];
    for (source, node) in nodes.iter().enumerate() {
        for _ in 0..index(&node[count])? {
            let edge = edges
                .next()
                .ok_or_else(|| invalid("truncated heap edges"))?;
            let target = index(&edge[destination])?;
            if target % fields.len() != 0 || target / fields.len() >= nodes.len() {
                return Err(invalid("invalid heap edge target"));
            }
            let kind = types
                .get(index(&edge[ty])?)
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("invalid heap edge type"))?;
            if kind != "weak" {
                let n = index(&edge[label])?;
                let label = if matches!(kind, "element" | "hidden") {
                    n.to_string()
                } else {
                    bounded(
                        strings
                            .get(n)
                            .and_then(Value::as_str)
                            .ok_or_else(|| invalid("invalid heap edge label"))?,
                    )
                };
                graph[source].push((target / fields.len(), label));
            }
        }
    }
    if edges.next().is_some() {
        return Err(invalid("unclaimed heap edges"));
    }
    if nodes.is_empty() {
        return Ok(
            json!({"query":"shortest_strong_retainer_chain","status":"no_target","rows":[]}),
        );
    }
    let root = index(
        &value["snapshot"]
            .get("root_index")
            .cloned()
            .unwrap_or(json!(0)),
    )?;
    if root % fields.len() != 0 || root / fields.len() >= nodes.len() {
        return Err(invalid("invalid heap root"));
    }
    let root = root / fields.len();
    let Some(target) = (0..nodes.len())
        .filter(|i| *i != root)
        .max_by_key(|&i| (nodes[i][size].as_u64(), std::cmp::Reverse(i)))
    else {
        return Ok(
            json!({"query":"shortest_strong_retainer_chain","status":"no_target","rows":[]}),
        );
    };
    let mut parent = vec![None; nodes.len()];
    parent[root] = Some((root, None));
    let mut queue = VecDeque::from([root]);
    while parent[target].is_none() {
        let Some(from) = queue.pop_front() else {
            return Ok(
                json!({"query":"shortest_strong_retainer_chain","status":"unreachable","target_id":nodes[target][id],"rows":[]}),
            );
        };
        for (to, label) in &graph[from] {
            if parent[*to].is_none() {
                parent[*to] = Some((from, Some(label)));
                queue.push_back(*to);
            }
        }
    }
    let mut path = vec![target];
    while let Some((from, _)) = parent[*path.last().expect("non-empty path")] {
        if from == *path.last().expect("non-empty path") {
            break;
        }
        path.push(from);
    }
    path.reverse();
    let row = |i: usize| -> Res<Value> {
        let label = strings
            .get(index(&nodes[i][name])?)
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("invalid heap name"))?;
        Ok(
            json!({"id":nodes[i][id],"name":bounded(label),"via":parent[i].and_then(|(_, via)| via)}),
        )
    };
    let omitted = path.len().saturating_sub(32);
    let rows = if omitted == 0 {
        path.iter().copied().map(row).collect::<Res<Vec<_>>>()?
    } else {
        path[..16]
            .iter()
            .chain(&path[path.len() - 16..])
            .copied()
            .map(row)
            .collect::<Res<Vec<_>>>()?
    };
    Ok(
        json!({"query":"shortest_strong_retainer_chain","status":"found","omitted_middle_rows":omitted,"rows":rows}),
    )
}
