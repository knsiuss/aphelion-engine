use aphelion_cli::combo_pool::{ComboConfig, ComboPool, ComboStrategy, ComboTarget};
use aphelion_cli::harness_io::{load_harness_routes_cached, save_harness_route_to};
use std::collections::HashMap;

#[test]
fn sticky_session_model_prevents_round_robin_cache_thrash() {
    let pool = ComboPool::default();
    let mut combos = HashMap::new();
    combos.insert(
        "coding".to_owned(),
        vec![
            ComboTarget { model: "model-a".to_owned(), account_id: None, upstream: None, keys: vec![] },
            ComboTarget { model: "model-b".to_owned(), account_id: None, upstream: None, keys: vec![] },
        ],
    );
    let mut strategies = HashMap::new();
    strategies.insert("coding".to_owned(), ComboStrategy::RoundRobin);
    pool.replace(ComboConfig { combos, strategies });

    assert_eq!(pool.pin_session_model("sess-1", "model-b"), None);
    for _ in 0..5 {
        let slots = pool.resolve_slots_adaptive("combo:coding", &[], Some("sess-1"), false, None, None, false);
        assert_eq!(slots[0].model, "model-b");
    }
    assert_eq!(pool.pin_session_model("sess-1", "model-a").as_deref(), Some("model-b"));
}

#[test]
fn harness_routes_cached_invalidates_on_save() {
    let dir = std::env::temp_dir().join(format!("aph_routes_{}", std::process::id()));
    let path = dir.join("harness_routes.json");
    let _ = std::fs::remove_dir_all(&dir);
    save_harness_route_to(&path, "claude-cli", "https://api.example.com").unwrap();
    let m1 = load_harness_routes_cached(&path);
    assert_eq!(m1.get("claude-cli").map(String::as_str), Some("https://api.example.com"));

    save_harness_route_to(&path, "claude-cli", "https://api2.example.com").unwrap();
    let m2 = load_harness_routes_cached(&path);
    assert_eq!(m2.get("claude-cli").map(String::as_str), Some("https://api2.example.com"));
    let _ = std::fs::remove_dir_all(&dir);
}
