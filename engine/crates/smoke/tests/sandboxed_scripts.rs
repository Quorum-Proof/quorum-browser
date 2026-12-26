//! One test per file: entering the sandbox can't be undone, so it gets a process of its own.
use anvil_js::{Runtime, RuntimeConfig};
use anvil_types::Value;

#[test]
fn eight_tabs_run_scripts_inside_the_sandbox() {
    anvil_js::init();
    let on = anvil_sandbox::enter(&anvil_sandbox::Policy::default()).unwrap();
    assert!(on.files && on.syscalls, "{on:?}");
    let tabs: Vec<_> = (0..8).map(|n| std::thread::spawn(move || {
        let mut rt = Runtime::new(RuntimeConfig::default()).unwrap();
        // Hot enough for the optimising compiler, which needs executable memory.
        let out = rt.eval(&format!("let s = {n}; for (let i = 0; i < 5e6; i++) s = (s * 31 + i) % 1000003; [typeof s, new Array(1e5).fill(1).length]"), "tab.js").unwrap();
        assert_eq!(out, Value::List(vec![Value::Str("number".into()), Value::Num(1e5)]));
    })).collect();
    for t in tabs { t.join().unwrap() }
    assert!(std::fs::read_to_string("/etc/passwd").is_err(), "the sandbox was not on");
}
