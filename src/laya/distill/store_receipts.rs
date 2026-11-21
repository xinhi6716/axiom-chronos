use super::{invalid, io, Receipt, Source, Unit};
use crate::base::Res;
use std::{collections::BTreeMap, io::ErrorKind, path::Path, sync::OnceLock};

type ReceiptReader = fn(&Path) -> std::io::Result<Vec<u8>>;
static RECEIPT_READER: OnceLock<ReceiptReader> = OnceLock::new();

pub(crate) fn install_receipt_reader(read: ReceiptReader) {
    let _ = RECEIPT_READER.set(read);
}

fn receipts(store: &Path, source: Source) -> Res<Vec<Receipt>> {
    let path = store.join("receipts").join(source.name());
    let read = RECEIPT_READER
        .get()
        .ok_or_else(|| invalid("receipt reader is not installed"))?;
    let bytes = match read(&path) {
        Ok(data) => data,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io(e)),
    };
    bytes
        .split(|b| *b == b'\n')
        .enumerate()
        .filter(|(_, line)| !line.iter().all(u8::is_ascii_whitespace))
        .map(|(n, line)| {
            serde_json::from_slice(line)
                .map_err(|_| invalid(format!("{}:{}: malformed receipt", source.name(), n + 1)))
        })
        .collect()
}

pub(super) fn load_units(store: &Path) -> Res<BTreeMap<String, Unit>> {
    let mut units = BTreeMap::<String, Unit>::new();
    for source in [Source::Attempt, Source::Legacy, Source::Routing] {
        for mut row in receipts(store, source)? {
            if matches!(source, Source::Attempt) {
                if row.v != Some(1) || !matches!(row.kind.as_deref(), Some("open" | "settle")) {
                    return Err(invalid("unsupported attempt receipt version or event kind"));
                }
                if !matches!(row.stage.as_deref(), Some("dispatch" | "codex")) {
                    continue;
                }
            }
            let (Some(unit), Some(id)) = (row.unit.take(), row.attempt_id.take()) else {
                continue;
            };
            if unit.is_empty() || id.is_empty() {
                continue;
            }
            let unit = units.entry(unit).or_default();
            unit.wishes
                .extend(row.wish_id.take().filter(|s| !s.is_empty()));
            unit.chains
                .extend(row.fix_chain.take().filter(|s| !s.is_empty()));
            unit.attempts.entry(id).or_default().add(source, row);
        }
    }
    Ok(units)
}
