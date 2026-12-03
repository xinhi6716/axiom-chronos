# Laya artifacts

Laya is off by default: without a data home it is off, and nothing loads unless
asked. It never starts Python or accesses the network at run time. Data home is
`AXIOM_DATA_HOME`, falling back to `CLAUDE_PLUGIN_DATA`. `AXIOM_LAYA_ORT_LIB`
can name a runtime library explicitly. On Windows `SystemRoot` determines the
inbox lookup location.

## Runtime lookup

The first existing library in this order is used:

1. `AXIOM_LAYA_ORT_LIB`.
2. `<home>/laya/router.json` field `runtime_lib`.
3. `<home>/laya/runtime/`.
4. `<repo>/.laya/runtime/` when a repo is supplied (for tests).
5. Windows inbox `%SystemRoot%\System32\onnxruntime.dll`.

The binding requests ONNX Runtime C API version 14; an older runtime without
that API fails with `laya_runtime_incompatible`.

## Fetch and pins

Run `python tools/laya/fetch.py --runtime --model laya-multilingual`. The
stdlib-only tool supports Windows and Linux x64 runtimes. With neither
flag it fetches the model; `--dest <dir>` overrides the default `<repo>/.laya/`,
which is git-ignored. Runtime and model files land in `runtime/` and
`models/laya-multilingual/` below that directory.

The runtime comes from Microsoft's `Microsoft.ML.OnnxRuntime` NuGet package.
`tools/laya/pins.json` records the package URL, revision, byte size and
base64-encoded SHA-512 digest. The fetcher verifies the size and digest before
extracting the platform's `onnxruntime.dll` or `libonnxruntime.so`. It also
checks the extracted library's byte size before installing it.

The first model fetch resolves the commit SHA via the Hugging Face model API,
uses commit-specific URLs and records the SHA-256 and size of each model file.
Review the resulting pins before relying on them. Later model fetches use
those pins and refuse hash or size mismatches before installing artifacts.
The tool writes `axiom-laya.json` in the model directory with format 1, source,
revision, model version, detected fused/split layout and the SHA-256 for each
model file. The runtime also refuses files whose manifest SHA-256 does not match.

To update the runtime, verify the new package against the upstream NuGet
metadata, update the package and library pins, then test the fetch on both
supported OSes. For a new model revision, clear its `revision`, `layout` and
`files`, rerun the fetch in a trusted network environment, review the resulting
diff and commit the pins.
