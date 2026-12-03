use super::Case;
use serde_json::{json, Value};

pub(super) fn ruling_schema(case: &Case) -> Value {
    let mut schema = json!({"type":"object","required":["decision","reason","evidence"],"additionalProperties":false,
        "properties":{
            "decision":{"type":"string","enum":case.decisions()},
            "reason":{"type":"string","minLength":1},
            "evidence":{"type":"array","items":{"type":"string"}},
            "answer":{"type":"string"},
            "why_answer":{"type":"object","required":["cited","inferred","unanswered"],"properties":{
                "cited":{"type":"array","items":{"type":"object","required":["quote","source"],"properties":{
                    "quote":{"type":"string"},"source":{"type":"string"}
                }}},
                "inferred":{"type":"array","items":{"type":"object","required":["claim","basis"],"properties":{
                    "claim":{"type":"string"},"basis":{"type":"string"}
                }}},
                "unanswered":{"type":"array","items":{"type":"object","required":["question","searched"],"properties":{
                    "question":{"type":"string"},"searched":{"type":"array","items":{"type":"string"}}
                }}}
            }}
        }
    });
    confidence_fields(&mut schema["properties"]);
    schema
}

pub(crate) fn confidence_fields(properties: &mut Value) {
    properties["confidence"] = json!({"enum":["direct","inferred","unknown"]});
    properties["quote"] = json!({"type":"string"});
    properties["searched"] = json!({"type":"array","items":{"type":"string"}});
}

