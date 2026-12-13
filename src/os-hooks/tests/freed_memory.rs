#![forbid(unsafe_code)]

use hikari_os_hooks::{arenas, cap_arenas};

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod linux_gnu {
    use super::*;
    use std::hint::black_box;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    const CHILD_ENV: &str = "HIKARI_FREED_MEMORY_CHILD";

    fn exit_with_arenas_of_eight_allocating_threads(cap: Option<i32>) -> ! {
        if let Some(limit) = cap {
            cap_arenas(limit);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let mut workers = Vec::with_capacity(8);
        for _ in 0..8 {
            let stop = Arc::clone(&stop);
            workers.push(thread::spawn(move || {
                let mut held: Vec<Vec<u8>> = Vec::with_capacity(64);
                while !stop.load(Ordering::Relaxed) {
                    for k in 0..64usize {
                        let len = 64 + (k * 997) % 70_000;
                        held.push(vec![0xA5u8; len]);
                    }
                    black_box(&held);
                    held.clear();
                }
            }));
        }
        let until = Instant::now() + Duration::from_secs(2);
        let mut count = 0usize;
        while Instant::now() < until {
            count = arenas();
            if count > 2 {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        stop.store(true, Ordering::Relaxed);
        for worker in workers {
            let _ = worker.join();
        }
        std::process::exit(count.min(125) as i32);
    }

    pub fn run_case(test_name: &str, mode: &str, cap: Option<i32>) -> Option<i32> {
        if std::env::var(CHILD_ENV).as_deref() == Ok(mode) {
            exit_with_arenas_of_eight_allocating_threads(cap);
        }
        if std::env::var_os("MALLOC_ARENA_MAX").is_some() {
            return None;
        }
        let exe = std::env::current_exe().expect("current test executable");
        let output = Command::new(exe)
            .arg("--exact")
            .arg(test_name)
            .env(CHILD_ENV, mode)
            .env_remove("MALLOC_ARENA_MAX")
            .output()
            .expect("spawn freed_memory child");
        Some(
            output
                .status
                .code()
                .expect("freed_memory child exited by signal"),
        )
    }
}

// parity: FreedMemoryArenas.EightAllocatingThreadsMakeMoreThanTwoWithoutACap
#[test]
fn eight_allocating_threads_make_more_than_two_without_a_cap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        if let Some(count) = linux_gnu::run_case(
            "eight_allocating_threads_make_more_than_two_without_a_cap",
            "uncapped",
            None,
        ) {
            assert!(
                count > 2,
                "expected >2 malloc arenas without a cap, got {count}"
            );
        }
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    {
        cap_arenas(2);
        assert_eq!(arenas(), 0);
    }
}

// parity: FreedMemoryArenas.ACapOfTwoKeepsEightAllocatingThreadsToTwo
#[test]
fn a_cap_of_two_keeps_eight_allocating_threads_to_two() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        if let Some(count) = linux_gnu::run_case(
            "a_cap_of_two_keeps_eight_allocating_threads_to_two",
            "capped",
            Some(2),
        ) {
            assert!(
                (1..=2).contains(&count),
                "expected 1..=2 malloc arenas with cap=2, got {count}"
            );
        }
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    {
        cap_arenas(2);
        assert_eq!(arenas(), 0);
    }
}
