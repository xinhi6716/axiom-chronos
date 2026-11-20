use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
pub(super) struct Rubric {
    label: String,
    numeric: BTreeMap<String, Scale>,
    text_fields: Vec<String>,
    flag_fields: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Scale {
    label: String,
    criterion: String,
    labels: BTreeMap<u64, String>,
}

#[derive(Deserialize)]
struct Score {
    value: u64,
    findings: Vec<usize>,
}

pub(super) fn lookup(id: Option<&str>) -> Res<Option<Rubric>> {
    let Some(id) = id.filter(|id| *id != "none") else {
        return Ok(None);
    };
    let mut venues: BTreeMap<String, Rubric> =
        serde_json::from_str(include_str!("../../../engine/paper/presets/venues.json"))
            .map_err(|e| Failure::new("invalid_rubric", e.to_string()))?;
    venues
        .remove(id)
        .map(Some)
        .ok_or_else(|| Failure::new("invalid_venue", format!("unknown review venue {id:?}")))
}

pub(super) fn specialize_schema(schema: &mut Value, rubric: Option<&Rubric>) {
    let properties = schema["properties"].as_object_mut().unwrap();
    let Some(rubric) = rubric else {
        properties.remove("scores");
        properties.get_mut("findings").unwrap()["items"]["properties"]["category"]["enum"]
            .as_array_mut()
            .unwrap()
            .retain(|category| category != "contribution_novelty");
        return;
    };
    let mut fields = BTreeMap::new();
    for (key, scale) in &rubric.numeric {
        fields.insert(
            key,
            json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["value", "findings"],
                "properties": {
                    "value": {"type": "integer", "enum": scale.labels.keys().collect::<Vec<_>>()},
                    "findings": {"type": "array", "minItems": 1, "items": {"type": "integer", "minimum": 0}}
                }
            }),
        );
    }
    for field in &rubric.text_fields {
        fields.insert(field, json!({"type": "string"}));
    }
    for field in &rubric.flag_fields {
        fields.insert(field, json!({"type": "boolean"}));
    }
    properties.insert(
        "scores".into(),
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": fields.keys().collect::<Vec<_>>(),
            "properties": fields
        }),
    );
}

impl Rubric {
    pub(super) fn validate_scores(
        &self,
        scores: &Value,
        findings: &[Value],
        input_names: &[&str],
    ) -> Res<()> {
        for key in self.numeric.keys() {
            let malformed = |message: &str| {
                Failure::new("malformed", format!("$.scores.{key}.findings: {message}"))
            };
            let score = serde_json::from_value::<Score>(scores[key].clone())
                .map_err(|e| malformed(&e.to_string()))?;
            if score.findings.is_empty() {
                return Err(malformed("expected at least one justifying finding"));
            }
            for index in score.findings {
                let finding = findings
                    .get(index)
                    .ok_or_else(|| malformed("finding index out of range"))?;
                let location = finding["location"].as_str().unwrap_or_default();
                if !location.split_once(':').is_some_and(|(file, locator)| {
                    input_names.contains(&file.trim()) && !locator.trim().is_empty()
                }) {
                    return Err(malformed("finding location must cite an input file and locator"));
                }
                if ["issue", "evidence"].iter().any(|field| {
                    finding[*field].as_str().is_none_or(|text| text.trim().is_empty())
                }) {
                    return Err(malformed("finding needs a nonblank issue and evidence"));
                }
            }
        }
        Ok(())
    }
}
