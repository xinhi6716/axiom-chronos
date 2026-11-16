"""Read-only event and receipt investigation."""

def load_records(path):
    return []

def query_store(store):
    return {"events": 0, "receipts": 0, "failures": []}

def classify_release(reason):
    return "not_implemented"

def classify_failure(text):
    return {"class": "unknown", "cause": "unknown", "rule": "not_implemented"}

def failures(store):
    return []
