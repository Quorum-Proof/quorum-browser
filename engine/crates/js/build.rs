//! Builds a V8 startup snapshot preloading Anvil's WebAPI scripts (core.js..misc.js) into
//! context index 0, keeping the default context clean for bare `anvil-js` runtimes.
use std::fs;
use std::path::{Path, PathBuf};

const WEBAPI_SCRIPTS: &[&str] = &[
    "core.js",
    "events.js",
    "dom.js",
    "html.js",
    "cssom.js",
    "timers.js",
    "url.js",
    "net.js",
    "storage.js",
    "observers.js",
    "misc.js",
];

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn write_empty(out_dir: &Path) {
    fs::write(out_dir.join("webapi_snapshot.bin"), &[]).expect("write empty snapshot");
    fs::write(
        out_dir.join("webapi_snapshot_meta.rs"),
        "pub const HAS_SNAPSHOT: bool = false;\npub const WEBAPI_CTX_INDEX: usize = 0;\npub const SNAP_SCRIPTS: &[(&str, u64)] = &[];\n",
    )
    .expect("write empty snapshot meta");
}

fn run_script(scope: &mut v8::PinScope, source: &str, url: &str) -> Result<(), String> {
    v8::tc_scope!(let tc, scope);
    let code = v8::String::new(tc, source).ok_or_else(|| format!("{url}: source too long"))?;
    let name = v8::String::new(tc, url).ok_or_else(|| format!("{url}: bad origin"))?;
    let origin = v8::ScriptOrigin::new(tc, name.into(), 0, 0, false, 0, None, false, false, false, None);
    let Some(script) = v8::Script::compile(tc, code, Some(&origin)) else {
        let msg = tc
            .exception()
            .and_then(|e| e.to_string(tc))
            .map(|s| s.to_rust_string_lossy(tc))
            .unwrap_or_else(|| "compile failed".into());
        return Err(format!("{url}: {msg}"));
    };
    if script.run(tc).is_none() {
        let msg = tc
            .exception()
            .and_then(|e| e.to_string(tc))
            .map(|s| s.to_rust_string_lossy(tc))
            .unwrap_or_else(|| "run failed".into());
        return Err(format!("{url}: {msg}"));
    }
    tc.perform_microtask_checkpoint();
    Ok(())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let js_dir = manifest_dir.join("../webapi/js");

    let mut sources: Vec<(String, String, u64)> = Vec::with_capacity(WEBAPI_SCRIPTS.len());
    for &name in WEBAPI_SCRIPTS {
        let path = js_dir.join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        let Ok(src) = fs::read_to_string(&path) else {
            write_empty(&out_dir);
            return;
        };
        let hash = fnv1a64(src.as_bytes());
        sources.push((format!("anvil:{name}"), src, hash));
    }

    v8::V8::initialize_platform(v8::new_default_platform(0, false).make_shared());
    v8::V8::initialize();

    let mut creator = v8::Isolate::snapshot_creator(None, None);
    creator.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);

    // Default context: clean empty context for bare `anvil-js` runtimes.
    {
        v8::scope!(let hs, &mut creator);
        let ctx = v8::Context::new(hs, Default::default());
        hs.set_default_context(ctx);
    }

    // Additional context 0: WebAPI core.js..misc.js pre-evaluated against a shared `__anvil` object.
    let ctx_index = {
        v8::scope!(let hs, &mut creator);
        let ctx = v8::Context::new(hs, Default::default());
        let scope = &mut v8::ContextScope::new(hs, ctx);

        // Minimal load-time stubs for events.js (`scroll()`) and dom.js (`_node_info(0)` / `node_type(0)`).
        // Removed before sealing the snapshot so real ops attach cleanly onto the same `__anvil` object.
        if let Err(e) = run_script(
            scope,
            "globalThis.__anvil = { scroll: () => ({ x: 0, y: 0 }), node_type: (id) => (id === 0 ? 9 : 1), _node_info: (id) => (id === 0 ? [9] : null) };",
            "anvil:snapshot-init",
        ) {
            panic!("snapshot init failed: {e}");
        }

        for (url, src, _) in &sources {
            if let Err(e) = run_script(scope, src, url) {
                panic!("snapshot script failed: {e}");
            }
        }

        if let Err(e) = run_script(
            scope,
            "delete globalThis.__anvil.scroll; delete globalThis.__anvil.node_type; delete globalThis.__anvil._node_info;",
            "anvil:snapshot-clean",
        ) {
            panic!("snapshot cleanup failed: {e}");
        }

        scope.add_context(ctx)
    };

    let blob = creator
        .create_blob(v8::FunctionCodeHandling::Keep)
        .expect("V8 create_blob returned None");

    fs::write(out_dir.join("webapi_snapshot.bin"), &*blob).expect("write webapi_snapshot.bin");

    let mut meta = String::new();
    meta.push_str("pub const HAS_SNAPSHOT: bool = true;\n");
    meta.push_str(&format!("pub const WEBAPI_CTX_INDEX: usize = {ctx_index};\n"));
    meta.push_str("pub const SNAP_SCRIPTS: &[(&str, u64)] = &[\n");
    for (url, _, hash) in &sources {
        meta.push_str(&format!("    ({url:?}, 0x{hash:016x}u64),\n"));
    }
    meta.push_str("];\n");
    fs::write(out_dir.join("webapi_snapshot_meta.rs"), meta).expect("write webapi_snapshot_meta.rs");
}
