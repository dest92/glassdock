use super::{anim::Spring, config::{Config, IconStyle, PerformanceProfile}, iconfx};
use std::sync::Mutex;

#[test]
fn spring_converges_at_common_frame_rates_and_snaps() {
    for dt in [1.0 / 20.0, 1.0 / 240.0] {
        let mut spring = Spring::new(0.0, 18.0, 1.0);
        spring.target = 1.0;
        for _ in 0..(20.0 / dt) as usize {
            spring.step(dt);
            assert!(spring.value.is_finite() && spring.velocity.is_finite());
        }
        assert!((spring.value - 1.0).abs() < 0.01, "dt={dt}: {}", spring.value);
        assert!(spring.velocity.abs() < 0.1, "dt={dt}: {}", spring.velocity);
        spring.snap(-3.5);
        assert_eq!(spring.value, -3.5);
        assert_eq!(spring.target, -3.5);
        assert_eq!(spring.velocity, 0.0);
        assert!(!spring.step(dt));
    }
}

#[test]
fn iconfx_empty_image_is_safe() {
    let result = std::panic::catch_unwind(|| iconfx::process(&[], 0, &Config::default().icons));
    assert!(result.is_ok(), "empty images should produce empty layers, not panic");
    let layers = result.unwrap();
    assert!(layers.mask.is_empty());
    assert!(layers.color.is_empty());
    assert!(layers.shine.is_empty());
    assert!(layers.shadow.is_empty());
}

#[test]
fn iconfx_opaque_square_has_expected_layers_and_premultiplied_channels() {
    let n = 256;
    let mut px = vec![0u8; n * n * 4];
    for p in px.chunks_exact_mut(4) {
        p.copy_from_slice(&[20, 80, 220, 255]); // BGRA, opaque
    }
    let layers = iconfx::process(&px, n, &Config::default().icons);
    for layer in [&layers.mask, &layers.color, &layers.shine, &layers.shadow] {
        assert_eq!(layer.len(), n * n * 4);
        for p in layer.chunks_exact(4) {
            assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3], "not premultiplied: {p:?}");
        }
    }
    assert!(layers.mask.chunks_exact(4).all(|p| p == [255, 255, 255, 255]));
    let shadow_alpha_at_bottom = layers.shadow[(n - 1) * n * 4 + 3];
    assert!(shadow_alpha_at_bottom > 0, "shadow should extend below the source");
}

#[test]
fn iconfx_transparent_256_image_produces_empty_layers() {
    let n = 256;
    let px = vec![0u8; n * n * 4];
    let layers = iconfx::process(&px, n, &Config::default().icons);
    for layer in [&layers.mask, &layers.color, &layers.shine, &layers.shadow] {
        assert_eq!(layer.len(), n * n * 4);
        assert!(layer.iter().all(|&v| v == 0));
    }
}

#[test]
fn iconfx_circle_preserves_source_alpha_in_mask() {
    let n = 256;
    let mut px = vec![0u8; n * n * 4];
    let center = (n as f32 - 1.0) / 2.0;
    for y in 0..n {
        for x in 0..n {
            let a = if (x as f32 - center).hypot(y as f32 - center) < 20.0 { 180 } else { 0 };
            px[(y * n + x) * 4..(y * n + x + 1) * 4].copy_from_slice(&[a / 2, a / 3, a / 4, a]);
        }
    }
    let layers = iconfx::process(&px, n, &Config::default().icons);
    for (src, mask) in px.chunks_exact(4).zip(layers.mask.chunks_exact(4)) {
        assert_eq!(mask, [src[3], src[3], src[3], src[3]]);
    }
    for layer in [&layers.mask, &layers.color, &layers.shine, &layers.shadow] {
        for p in layer.chunks_exact(4) {
            assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3], "not premultiplied: {p:?}");
        }
    }
    let centroid_y = |layer: &[u8]| {
        let mut mass = 0u64;
        let mut weighted = 0u64;
        for (i, p) in layer.chunks_exact(4).enumerate() {
            let a = p[3] as u64;
            mass += a;
            weighted += (i / n) as u64 * a;
        }
        (weighted as f64) / (mass.max(1) as f64)
    };
    assert!(centroid_y(&layers.shadow) > centroid_y(&layers.mask), "shadow must be displaced downward");
}

static CONFIG_ENV_LOCK: Mutex<()> = Mutex::new(());

struct AppDataGuard(Option<std::ffi::OsString>);
impl Drop for AppDataGuard {
    fn drop(&mut self) {
        unsafe {
            match self.0.take() {
                Some(value) => std::env::set_var("APPDATA", value),
                None => std::env::remove_var("APPDATA"),
            }
        }
    }
}

#[test]
fn config_default_toml_roundtrips_and_load_sanitizes_legacy_tinted() {
    let cfg = Config::default();
    let parsed: Config = toml::from_str(&cfg.to_toml()).expect("default config TOML should parse");
    assert_eq!(parsed.to_toml(), cfg.to_toml());
    assert_eq!(parsed.icons, cfg.icons);
    assert_eq!(parsed.edge, cfg.edge);
    assert_eq!(parsed.autohide, cfg.autohide);

    let _guard = CONFIG_ENV_LOCK.lock().unwrap();
    let appdata = std::env::temp_dir().join(format!("glassdock-tests-{}", std::process::id()));
    std::fs::create_dir_all(&appdata).unwrap();
    let config_path = appdata.join("GlassDock").join("config.toml");
    std::fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    std::fs::write(&config_path, "icon_style = \"tinted\"\nicon_size = 999\n[icons]\nbevel_width = -4\nshadow = 4\n").unwrap();
    let _appdata_guard = AppDataGuard(std::env::var_os("APPDATA"));
    unsafe { std::env::set_var("APPDATA", &appdata); }
    let loaded = Config::load();
    assert_eq!(loaded.icons.style, IconStyle::Glass);
    assert!(loaded.onboarding_complete, "existing installs should skip the first-run page");
    assert_eq!(loaded.icon_size, 128.0);
    assert_eq!(loaded.icons.bevel_width, 1.0);
    assert_eq!(loaded.icons.shadow, 1.0);
    assert_eq!(loaded.to_toml(), Config::load().to_toml());
}

#[test]
fn config_rejects_nonfinite_values_after_load() {
    let _guard = CONFIG_ENV_LOCK.lock().unwrap();
    let appdata = std::env::temp_dir().join(format!(
        "glassdock-nonfinite-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let config_path = appdata.join("GlassDock").join("config.toml");
    std::fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    std::fs::write(
        &config_path,
        "icon_size = nan\nglass_saturation = inf\n[icons]\nshadow = -inf\nlight_angle = inf\n",
    )
    .unwrap();
    let _appdata_guard = AppDataGuard(std::env::var_os("APPDATA"));
    unsafe { std::env::set_var("APPDATA", &appdata); }
    let loaded = Config::load();
    assert!(loaded.icon_size.is_finite(), "icon_size remained {:?}", loaded.icon_size);
    assert!(loaded.glass_saturation.is_finite(), "glass_saturation remained {:?}", loaded.glass_saturation);
    assert!(loaded.icons.shadow.is_finite(), "shadow remained {:?}", loaded.icons.shadow);
    assert!(loaded.icons.light_angle.is_finite(), "light_angle remained {:?}", loaded.icons.light_angle);
}

#[test]
fn performance_profiles_apply_expected_tradeoffs_and_preserve_pins() {
    let mut cfg = Config::default();
    cfg.pinned.push(r"C:\Tools\custom.exe".into());

    cfg.apply_performance_profile(PerformanceProfile::Quality);
    assert!(cfg.previews && cfg.animations && cfg.dynamic_light && cfg.reflection);
    assert_eq!(cfg.icons.style, IconStyle::Glass);
    assert_eq!(cfg.performance_profile, PerformanceProfile::Quality);

    cfg.apply_performance_profile(PerformanceProfile::Efficient);
    assert!(!cfg.previews && !cfg.animations && !cfg.dynamic_light && !cfg.reflection);
    assert_eq!(cfg.icons.style, IconStyle::Native);
    assert_eq!(cfg.pinned.last().unwrap(), r"C:\Tools\custom.exe");
    assert_eq!(cfg.performance_profile, PerformanceProfile::Efficient);
}

#[test]
fn config_save_atomically_replaces_a_parseable_file() {
    let _guard = CONFIG_ENV_LOCK.lock().unwrap();
    let appdata = std::env::temp_dir().join(format!(
        "glassdock-atomic-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&appdata).unwrap();
    let _appdata_guard = AppDataGuard(std::env::var_os("APPDATA"));
    unsafe { std::env::set_var("APPDATA", &appdata); }

    let mut cfg = Config { icon_size: 68.0, ..Config::default() };
    cfg.save().expect("first config save");
    cfg.icon_size = 74.0;
    cfg.save().expect("replace config save");

    let saved = std::fs::read_to_string(super::config::path()).unwrap();
    let parsed: Config = toml::from_str(&saved).expect("saved file stays valid TOML");
    assert_eq!(parsed.icon_size, 74.0);
    assert!(!std::fs::read_dir(super::config::dir()).unwrap().any(|entry| {
        entry.unwrap().file_name().to_string_lossy().starts_with("config.toml.tmp-")
    }));
}

#[test]
fn failed_config_replacement_keeps_the_previous_target_intact() {
    let _guard = CONFIG_ENV_LOCK.lock().unwrap();
    let appdata = std::env::temp_dir().join(format!(
        "glassdock-atomic-failure-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let config_dir = appdata.join("GlassDock");
    std::fs::create_dir_all(config_dir.join("config.toml")).unwrap();
    std::fs::write(config_dir.join("config.toml").join("preserved.txt"), "prior data").unwrap();
    let _appdata_guard = AppDataGuard(std::env::var_os("APPDATA"));
    unsafe { std::env::set_var("APPDATA", &appdata); }

    let result = Config::default().save();
    assert!(result.is_err(), "a directory at the target path should reject replacement");
    assert_eq!(std::fs::read_to_string(config_dir.join("config.toml").join("preserved.txt")).unwrap(), "prior data");
    assert!(!config_dir.join(format!("config.toml.tmp-{}", std::process::id())).exists());
}

#[test]
fn iconfx_reused_workspace_matches_fresh_processing() {
    let fx = Config::default().icons;
    // Círculo y anillo de distinto tamaño: el estado residual del primero no debe filtrarse.
    let shape = |n: usize, inner: f32, outer: f32| {
        let mut px = vec![0u8; n * n * 4];
        let c = n as f32 / 2.0;
        for (i, p) in px.chunks_exact_mut(4).enumerate() {
            let (x, y) = ((i % n) as f32 - c, (i / n) as f32 - c);
            let d = (x * x + y * y).sqrt() / c;
            if d >= inner && d <= outer {
                p.copy_from_slice(&[40, 120, 200, 255]);
            }
        }
        px
    };
    let a = shape(256, 0.0, 0.8);
    let b = shape(64, 0.4, 0.9);
    let mut ws = iconfx::Workspace::default();
    for (px, n) in [(&a, 256), (&b, 64), (&a, 256)] {
        let reused = iconfx::process_with(&mut ws, px, n, &fx);
        let fresh = iconfx::process(px, n, &fx);
        assert!(reused.mask == fresh.mask && reused.color == fresh.color);
        assert!(reused.shine == fresh.shine && reused.shadow == fresh.shadow);
    }
}

#[test]
fn icon_cache_eviction_never_returns_live_keys() {
    let keys = [
        "icon-0", "live-0", "icon-1", "live-1", "icon-2", "icon-3", "icon-4", "icon-5", "icon-6", "icon-7", "icon-8", "icon-9",
    ]
    .into_iter()
    .map(str::to_string)
    .collect::<Vec<_>>();
    let live = ["live-0", "live-1"].into_iter().map(str::to_string).collect();

    let evicted = super::dock::orphans_to_evict(&keys, &live, 8);

    assert_eq!(evicted, vec!["icon-0".to_string(), "icon-1".to_string()]);
    assert!(!evicted.is_empty(), "test must exercise an eviction");
    assert!(!evicted.iter().any(|key| live.contains(key)));
}

#[test]
fn icon_cache_eviction_keeps_the_eight_newest_orphans() {
    let keys = (0..10).map(|i| format!("icon-{i}")).collect::<Vec<_>>();
    let live = std::collections::HashSet::new();

    let evicted = super::dock::orphans_to_evict(&keys, &live, 8);

    assert_eq!(evicted, vec!["icon-0".to_string(), "icon-1".to_string()]);
}

#[test]
fn icon_cache_eviction_keeps_all_orphans_under_the_limit() {
    let keys = (0..8).map(|i| format!("icon-{i}")).collect::<Vec<_>>();
    let live = std::collections::HashSet::new();

    let evicted = super::dock::orphans_to_evict(&keys, &live, 8);

    assert!(evicted.is_empty());
}

#[test]
fn icon_cache_eviction_returns_empty_when_every_key_is_live() {
    let keys = (0..100).map(|i| format!("icon-{i}")).collect::<Vec<_>>();
    let live = keys.iter().cloned().collect();

    let evicted = super::dock::orphans_to_evict(&keys, &live, 8);

    assert!(evicted.is_empty());
}

#[test]
fn icon_cache_eviction_skips_interleaved_live_keys_and_removes_oldest_orphans() {
    let keys = [
        "old-0", "live-a", "old-1", "old-2", "live-b", "old-3", "old-4", "old-5", "live-c", "old-6", "old-7", "old-8", "old-9", "old-10",
    ]
    .into_iter()
    .map(str::to_string)
    .collect::<Vec<_>>();
    let live = ["live-a", "live-b", "live-c"].into_iter().map(str::to_string).collect();

    let evicted = super::dock::orphans_to_evict(&keys, &live, 8);

    assert_eq!(evicted, vec!["old-0".to_string(), "old-1".to_string(), "old-2".to_string()]);
}

#[test]
fn icon_cache_eviction_with_zero_keep_and_empty_keys_is_well_defined() {
    let keys = ["orphan-a", "live", "orphan-b"].map(str::to_string);
    let live = ["live".to_string()].into_iter().collect();

    assert_eq!(super::dock::orphans_to_evict(&keys, &live, 0), vec!["orphan-a".to_string(), "orphan-b".to_string()]);
    assert!(super::dock::orphans_to_evict(&[], &live, 0).is_empty());
}

#[test]
fn live_icon_recency_is_refreshed_before_its_item_becomes_an_orphan() {
    let mut entries = vec![("chrome".to_string(), 5), ("short-0".to_string(), 100)];
    entries.extend((1..8).map(|i| (format!("short-{i}"), 100 + i)));
    let live = ["chrome".to_string()].into_iter().collect();
    let mut next = 107;

    super::dock::touch_live(&mut entries, &live, &mut next);
    let chrome = entries.iter().find(|(key, _)| key == "chrome").unwrap();
    assert_eq!(chrome.1, 108);

    let mut by_recency = entries;
    by_recency.sort_by_key(|(_, stamp)| *stamp);
    let keys = by_recency.into_iter().map(|(key, _)| key).collect::<Vec<_>>();
    let no_live = std::collections::HashSet::new();
    assert_eq!(super::dock::orphans_to_evict(&keys, &no_live, 8), vec!["short-0".to_string()]);
}

#[test]
fn late_icon_result_is_not_cacheable_without_a_live_item() {
    let live = ["current-icon".to_string()].into_iter().collect();

    assert!(super::dock::should_cache_icon_result("current-icon", &live));
    assert!(!super::dock::should_cache_icon_result("removed-icon", &live));
}

// --- LP3 ---
#[test]
fn disk_icon_cache_roundtrips_layers() {
    let dir = lp3_test_dir("roundtrip");
    let cache = super::iconcache::IconCache::open(&dir, 1024 * 1024).unwrap();
    let key = lp3_key("app-a", 17, 23);
    let layers = vec![vec![1, 2, 3, 4], vec![5, 6, 7, 8]];

    cache.put(&key, &layers).unwrap();

    assert_eq!(cache.get(&key), Some(layers));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn disk_icon_cache_rejects_checksum_corruption() {
    let dir = lp3_test_dir("checksum");
    let cache = super::iconcache::IconCache::open(&dir, 1024 * 1024).unwrap();
    let key = lp3_key("app-b", 17, 23);
    cache.put(&key, &[vec![1, 2, 3, 4], vec![5, 6, 7, 8]]).unwrap();
    let file = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    let mut bytes = std::fs::read(&file).unwrap();
    *bytes.last_mut().unwrap() ^= 0x80;
    std::fs::write(&file, bytes).unwrap();

    assert_eq!(cache.get(&key), None);
    assert!(!file.exists(), "corrupt cache entry should be deleted");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn disk_icon_cache_rejects_format_version_mismatch() {
    let dir = lp3_test_dir("format-version");
    let cache = super::iconcache::IconCache::open(&dir, 1024 * 1024).unwrap();
    let key = lp3_key("app-c", 17, 23);
    cache.put(&key, &[vec![1, 2, 3, 4], vec![5, 6, 7, 8]]).unwrap();
    let file = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[4] ^= 0x01;
    std::fs::write(&file, bytes).unwrap();

    assert_eq!(cache.get(&key), None);
    assert!(!file.exists(), "version-mismatched entry should be deleted");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn disk_icon_cache_treats_truncation_as_a_miss_without_panicking() {
    let dir = lp3_test_dir("truncated");
    let cache = super::iconcache::IconCache::open(&dir, 1024 * 1024).unwrap();
    let key = lp3_key("app-d", 17, 23);
    cache.put(&key, &[vec![1, 2, 3, 4], vec![5, 6, 7, 8]]).unwrap();
    let file = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    std::fs::write(&file, [0x47, 0x44]).unwrap();

    let result = std::panic::catch_unwind(|| cache.get(&key));
    assert_eq!(result.unwrap(), None);
    assert!(!file.exists(), "truncated entry should be deleted");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn disk_icon_cache_evicts_least_recently_used_entries_to_fit_byte_limit() {
    let dir = lp3_test_dir("lru");
    let layers = [vec![1, 2, 3, 4], vec![5, 6, 7, 8]];
    let probe = super::iconcache::IconCache::open(&dir, 1024 * 1024).unwrap();
    let key_a = lp3_key("app-e", 17, 23);
    probe.put(&key_a, &layers).unwrap();
    let entry_bytes = std::fs::metadata(std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path()).unwrap().len();
    drop(probe);
    let cache = super::iconcache::IconCache::open(&dir, entry_bytes * 2 + 1).unwrap();
    let key_b = lp3_key("app-f", 17, 23);
    let key_c = lp3_key("app-g", 17, 23);

    cache.put(&key_a, &layers).unwrap();
    cache.put(&key_b, &layers).unwrap();
    assert_eq!(cache.get(&key_a), Some(layers.to_vec()));
    std::thread::sleep(std::time::Duration::from_millis(30));
    cache.put(&key_c, &layers).unwrap();

    assert_eq!(cache.get(&key_a), Some(layers.to_vec()));
    assert_eq!(cache.get(&key_b), None, "least recently accessed entry should be evicted");
    assert_eq!(cache.get(&key_c), Some(layers.to_vec()));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn disk_icon_cache_keys_distinguish_effect_hash_and_source_mtime() {
    let dir = lp3_test_dir("keys");
    let cache = super::iconcache::IconCache::open(&dir, 1024 * 1024).unwrap();
    let base = lp3_key("app-h", 17, 23);
    let mut fx_variant = base.clone();
    fx_variant.fx_hash += 1;
    let mut mtime_variant = base.clone();
    mtime_variant.mtime += 1;

    cache.put(&base, &[vec![1, 2, 3, 4], vec![5, 6, 7, 8]]).unwrap();
    cache.put(&fx_variant, &[vec![9, 10, 11, 12], vec![13, 14, 15, 16]]).unwrap();
    cache.put(&mtime_variant, &[vec![17, 18, 19, 20], vec![21, 22, 23, 24]]).unwrap();

    assert_eq!(cache.get(&base).unwrap()[0], vec![1, 2, 3, 4]);
    assert_eq!(cache.get(&fx_variant).unwrap()[0], vec![9, 10, 11, 12]);
    assert_eq!(cache.get(&mtime_variant).unwrap()[0], vec![17, 18, 19, 20]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn disk_icon_cache_removes_orphan_temporary_files_when_opened() {
    let dir = lp3_test_dir("orphan-temp");
    std::fs::create_dir_all(&dir).unwrap();
    let orphan = dir.join("entry.123.tmp");
    std::fs::write(&orphan, [1, 2, 3]).unwrap();

    let _cache = super::iconcache::IconCache::open(&dir, 1024 * 1024).unwrap();

    assert!(!orphan.exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn icon_glass_cache_hash_is_stable_and_tracks_effect_fields() {
    let fx = Config::default().icons;
    let initial = super::iconcache::icon_glass_hash(&fx);
    assert_eq!(initial, super::iconcache::icon_glass_hash(&fx));
    let mut changed = fx;
    changed.gloss += 0.01;
    assert_ne!(initial, super::iconcache::icon_glass_hash(&changed));
}

fn lp3_key(source: &str, mtime: u64, fx_hash: u64) -> super::iconcache::Key {
    super::iconcache::Key {
        source: source.to_string(),
        mtime,
        len: 42,
        fx_hash,
        size: 1,
        layers: 2,
        version: 1,
    }
}

fn lp3_test_dir(name: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "glassdock-lp3-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

// --- LP1 ---
#[test]
fn launchpad_open_plan_never_builds_synchronously() {
    use super::launchpad::{open_plan, IndexState, OpenPlan};

    assert_eq!(open_plan(IndexState::Ready), OpenPlan::UseIndex);
    assert_eq!(open_plan(IndexState::Building), OpenPlan::Wait);
    assert_eq!(open_plan(IndexState::Empty), OpenPlan::StartBuild);
    assert_eq!(open_plan(IndexState::Failed), OpenPlan::StartBuild);
}

#[test]
fn launchpad_build_gate_deduplicates_concurrent_builders() {
    use super::launchpad::try_begin_build;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};

    const WORKERS: usize = 12;
    let gate = Arc::new(AtomicBool::new(false));
    let starts = Arc::new(AtomicUsize::new(0));
    let barrier = Arc::new(Barrier::new(WORKERS));
    let joins = (0..WORKERS).map(|_| {
        let gate = gate.clone();
        let starts = starts.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            if try_begin_build(&gate) {
                // Builder falso inyectado; no accede a AppsFolder.
                starts.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(20));
                gate.store(false, Ordering::SeqCst);
            }
        })
    }).collect::<Vec<_>>();

    for join in joins {
        join.join().unwrap();
    }
    assert_eq!(starts.load(Ordering::SeqCst), 1);
}

// --- LP2 ---
#[test]
fn icon_queue_prioritizes_visible_requests_and_stably_orders_ties() {
    use super::icons::{IconQueue, Request, RequestPriority};
    let mut q = IconQueue::default();
    let req = |key: &str, priority| Request::new(key, vec![], None, Config::default().icons, 1, super::iconfx::LayerSet::COLOR, priority, 7);
    assert!(q.enqueue(req("low", RequestPriority::Low)));
    assert!(q.enqueue(req("ahead", RequestPriority::Ahead)));
    assert!(q.enqueue(req("visible-1", RequestPriority::Visible)));
    assert!(q.enqueue(req("visible-2", RequestPriority::Visible)));
    assert_eq!(q.pop().unwrap().key, "visible-1");
    assert_eq!(q.pop().unwrap().key, "visible-2");
    assert_eq!(q.pop().unwrap().key, "ahead");
    assert_eq!(q.pop().unwrap().key, "low");
}

#[test]
fn icon_queue_cancels_generations_below_threshold() {
    use super::icons::{IconQueue, Request, RequestPriority};
    let mut q = IconQueue::default();
    let req = |key: &str, generation| Request::new(key, vec![], None, Config::default().icons, 84, super::iconfx::LayerSet::COLOR, RequestPriority::Visible, generation);
    q.enqueue(req("old", 2));
    q.enqueue(req("current", 3));
    assert_eq!(q.cancel_below(3), 1);
    assert_eq!(q.pop().unwrap().key, "current");
    assert!(q.pop().is_none());
}

#[test]
fn icon_queue_deduplicates_pending_and_processing_keys_until_finished() {
    use super::icons::{IconQueue, Request, RequestPriority};
    let mut q = IconQueue::default();
    let req = || Request::new("same", vec![], None, Config::default().icons, 84, super::iconfx::LayerSet::COLOR, RequestPriority::Visible, 3);
    assert!(q.enqueue(req()));
    assert!(!q.enqueue(req()));
    let active = q.pop().unwrap();
    assert!(!q.enqueue(req()));
    q.finish(&active.key);
    assert!(q.enqueue(req()));
}

#[test]
fn iconfx_partial_layers_match_full_results_at_84px() {
    use super::iconfx::{LayerSet, Workspace};
    let n = 84;
    let mut px = vec![0u8; n * n * 4];
    for y in 12..72 {
        for x in 12..72 {
            let i = (y * n + x) * 4;
            px[i..i + 4].copy_from_slice(&[20, 120, 220, 255]);
        }
    }
    let fx = Config::default().icons;
    let full = iconfx::process_with(&mut Workspace::default(), &px, n, &fx);
    let partial = iconfx::process_with_layers(&mut Workspace::default(), &px, n, &fx, LayerSet::COLOR | LayerSet::SHINE);
    assert!(partial.mask.is_empty() && partial.shadow.is_empty());
    assert_eq!(partial.color, full.color);
    assert_eq!(partial.shine, full.shine);
    for p in partial.color.chunks_exact(4) {
        assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]);
    }
    for p in full.mask.chunks_exact(4) {
        assert_eq!(p[0], p[3]);
        assert_eq!(p[1], p[3]);
        assert_eq!(p[2], p[3]);
    }
}

#[test]
#[ignore = "microbenchmark LP2: ejecutar en release con --ignored --nocapture"]
fn iconfx_84px_color_shine_microbenchmark() {
    use super::iconfx::{LayerSet, Workspace};
    let n = 84;
    let mut px = vec![0u8; n * n * 4];
    for (i, p) in px.chunks_exact_mut(4).enumerate() {
        let alpha = if (i % n) > 8 && (i % n) < 76 { 255 } else { 0 };
        p.copy_from_slice(&[32, 128, 220, alpha]);
    }
    let fx = Config::default().icons;
    let mut ws = Workspace::default();
    for _ in 0..20 { std::hint::black_box(iconfx::process_with_layers(&mut ws, &px, n, &fx, LayerSet::COLOR | LayerSet::SHINE)); }
    let start = std::time::Instant::now();
    for _ in 0..1000 { std::hint::black_box(iconfx::process_with_layers(&mut ws, &px, n, &fx, LayerSet::COLOR | LayerSet::SHINE)); }
    let per_icon_us = start.elapsed().as_secs_f64() * 1_000_000.0 / 1000.0;
    eprintln!("LP2 process_with_layers COLOR|SHINE 84px: {per_icon_us:.1} us/icon (1000 measured, 20 warmup)");
}

#[test]
#[ignore = "microbenchmark LP2 Windows Shell: ejecutar en release con --ignored --nocapture"]
fn icon_loader_100_visible_shell_icons_microbenchmark() {
    use super::iconfx::LayerSet;
    use super::icons::{IconLoader, RequestPriority};
    use windows::Win32::Foundation::HWND;

    let mut paths = std::fs::read_dir(r"C:\Windows\System32").unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
        .collect::<Vec<_>>();
    paths.sort();
    paths.truncate(100);
    assert_eq!(paths.len(), 100, "System32 needs at least 100 executable icons for this benchmark");

    let loader = IconLoader::new(HWND::default());
    let fx = Config::default().icons;
    let started = std::time::Instant::now();
    for path in &paths {
        let path = path.to_string_lossy().into_owned();
        loader.request_with_options(path.clone(), vec![path], None, fx.clone(), 84, LayerSet::COLOR | LayerSet::SHINE, RequestPriority::Visible, 1);
    }
    let mut received = 0;
    while received < 100 && started.elapsed() < std::time::Duration::from_secs(30) {
        while let Ok(_loaded) = loader.rx.try_recv() { received += 1; }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let elapsed = started.elapsed();
    assert_eq!(received, 100, "loader returned {received}/100 results");
    eprintln!("LP2 100 visible Shell icons (84px COLOR|SHINE): {:.1} ms", elapsed.as_secs_f64() * 1000.0);
}

// --- LP4 ---
#[test]
fn lp4_launchpad_perf_harness_selftest_parses_fixture_and_slas() {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("e2e").join("launchpad_perf.ps1");
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-SelfTest")
        .output()
        .expect("launchpad_perf.ps1 self-test should start PowerShell");
    assert!(
        output.status.success(),
        "LP4 harness self-test failed. stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("LP4 SELFTEST PASS"));
}

/// PNG RGBA mínimo (deflate "stored", sin dependencias) para fixtures de íconos.
fn tiny_png(w: u32, h: u32, px: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    fn crc(data: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc(&body).to_be_bytes());
    }
    let mut raw = Vec::new();
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            raw.extend(px(x, y));
        }
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &v in &raw {
        a = (a + v as u32) % 65521;
        b = (b + a) % 65521;
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, blk) in blocks.iter().enumerate() {
        z.push((i + 1 == blocks.len()) as u8);
        z.extend((blk.len() as u16).to_le_bytes());
        z.extend((!(blk.len() as u16)).to_le_bytes());
        z.extend(*blk);
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = w.to_be_bytes().to_vec();
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// "Funcione con cualquier ícono": exe, acceso directo, app empaquetada (AUMID),
/// .ico, imagen propia con transparencia; todos deben producir capas no vacías,
/// y una ruta inexistente no debe entrar en pánico.
#[test]
fn icon_pipeline_loads_every_kind_of_icon_source() {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows_core::{HSTRING, Interface};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let dir = std::env::temp_dir().join(format!("glassdock-icons-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // Imagen propia: círculo opaco sobre fondo transparente.
    let png = tiny_png(64, 64, |x, y| {
        let (dx, dy) = (x as f32 - 31.5, y as f32 - 31.5);
        if dx * dx + dy * dy < 28.0 * 28.0 { [30, 144, 255, 255] } else { [0, 0, 0, 0] }
    });
    let png_path = dir.join("custom.png");
    std::fs::write(&png_path, &png).unwrap();

    // .ico con la misma imagen embebida como PNG.
    let mut ico = vec![0, 0, 1, 0, 1, 0, 64, 64, 0, 0, 1, 0, 32, 0];
    ico.extend((png.len() as u32).to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    ico.extend(&png);
    let ico_path = dir.join("custom.ico");
    std::fs::write(&ico_path, &ico).unwrap();

    // Acceso directo .lnk a notepad.
    let lnk_path = dir.join("notepad.lnk");
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(&HSTRING::from(r"C:\Windows\System32\notepad.exe")).unwrap();
        link.cast::<IPersistFile>().unwrap().Save(&HSTRING::from(lnk_path.as_os_str()), true).unwrap();
    }

    let size = 128;
    let fx = Config::default().icons;
    let cases: Vec<(&str, Option<Vec<u8>>)> = vec![
        ("exe", crate::icons::load_icon_at_size(r"C:\Windows\System32\notepad.exe", size)),
        ("lnk", crate::icons::load_icon_at_size(&lnk_path.to_string_lossy(), size)),
        ("aumid", crate::icons::load_icon_at_size(r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", size)),
        ("ico", crate::icons::load_icon_at_size(&ico_path.to_string_lossy(), size)),
        ("custom png", crate::icons::load_thumb_at_size(&png_path.to_string_lossy(), size)),
        ("carpeta", crate::icons::load_icon_at_size(r"C:\Windows", size)),
    ];
    for (name, px) in cases {
        let px = px.unwrap_or_else(|| panic!("{name}: sin píxeles"));
        assert_eq!(px.len(), size * size * 4, "{name}: tamaño");
        let opaque = px.chunks(4).filter(|c| c[3] > 128).count();
        let clear = px.chunks(4).filter(|c| c[3] == 0).count();
        assert!(opaque > size * size / 20, "{name}: casi vacío ({opaque} px opacos)");
        let layers = iconfx::process(&px, size, &fx);
        assert!(layers.mask.iter().skip(3).step_by(4).any(|&a| a > 0), "{name}: máscara vacía");
        if name == "custom png" {
            assert!(clear > 0, "custom png: perdió la transparencia");
        }
    }
    // Ruta inexistente: el shell puede devolver un ícono genérico o nada, pero sin pánico.
    let _ = crate::icons::load_icon_at_size(r"C:\no\existe\app.exe", size);
    let _ = std::fs::remove_dir_all(&dir);
}

/// "Altamente personalizable" + persistencia: cambiar tamaño, zoom, tema, borde,
/// posición, autohide, estilo e ícono propio, guardar y releer como tras reiniciar.
#[test]
fn customized_config_survives_save_and_restart() {
    use super::config::{Align, AutoHide, Edge, Indicator, ThemeMode};
    let _guard = CONFIG_ENV_LOCK.lock().unwrap();
    let appdata = std::env::temp_dir().join(format!(
        "glassdock-persist-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&appdata).unwrap();
    let _appdata_guard = AppDataGuard(std::env::var_os("APPDATA"));
    unsafe { std::env::set_var("APPDATA", &appdata); }

    let mut cfg = Config::default();
    cfg.onboarding_complete = true;
    cfg.icon_size = 72.0;
    cfg.max_zoom = 1.6;
    cfg.edge = Edge::Left;
    cfg.align = Align::End;
    cfg.offset = 40.0;
    cfg.autohide = AutoHide::Always;
    cfg.theme = ThemeMode::Dark;
    cfg.indicator = Indicator::Glow;
    cfg.glass_blur = 22.0;
    cfg.glass_rim = 0.0;
    cfg.icons.style = IconStyle::Native;
    cfg.icons.overrides.insert("notepad.exe".into(), r"C:\icons\notepad.png".into());
    cfg.pinned = vec![r"C:\Windows\System32\notepad.exe".into(), r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()];
    cfg.save().expect("save");

    let loaded = Config::load();
    assert_eq!(toml::to_string(&loaded).unwrap(), toml::to_string(&cfg).unwrap());
}
