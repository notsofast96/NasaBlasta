use super::*;

#[test]
fn sweep_guard_rejects_concurrent_reentry_and_unwinds_cleanly() {
    let flag = AtomicBool::new(false);
    {
        let first = try_enter_sweep(&flag);
        assert!(first.is_some());
        assert!(flag.load(Ordering::Acquire));
        assert!(try_enter_sweep(&flag).is_none());
    }
    assert!(!flag.load(Ordering::Acquire));

    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = try_enter_sweep(&flag).expect("flag should be free");
        panic!("simulated panic in sweep");
    }));
    assert!(panicked.is_err());
    assert!(!flag.load(Ordering::Acquire));
    assert!(try_enter_sweep(&flag).is_some());
}
