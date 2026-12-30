use std::time::Duration;

const EVERY: Duration = Duration::from_secs(600);
/// One heap a processor of the server. glibc's own limit is eight a processor, and each heap keeps
/// the room of the largest job that ever ran on it.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const HEAPS: std::ffi::c_int = 4;

/// Called before any other thread starts, or the heaps are there already.
pub fn few_heaps() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: mallopt only sets a number inside the allocator.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, HEAPS);
    }
}

/// Bytes in use, and bytes freed but kept, over all the allocator's heaps.
fn in_use_and_free() -> Option<(usize, usize)> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // SAFETY: mallinfo2 takes nothing and only counts.
        let m = unsafe { libc::mallinfo2() };
        Some((m.uordblks + m.hblkhd, m.fordblks))
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    None
}

fn resident(status: &str) -> Option<usize> {
    let kb: usize = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some(kb * 1024)
}

fn line(resident: Option<usize>, heap: Option<(usize, usize)>) -> String {
    let mb = |b: Option<usize>| b.map_or("?".into(), |b| (b / (1024 * 1024)).to_string());
    format!(
        "memory: {} MB held; {} MB in use, {} MB free and kept",
        mb(resident),
        mb(heap.map(|h| h.0)),
        mb(heap.map(|h| h.1))
    )
}

pub async fn log_every_ten_minutes() {
    loop {
        let said = tokio::task::spawn_blocking(|| {
            let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
            line(resident(&status), in_use_and_free())
        });
        if let Ok(text) = said.await {
            eprintln!("{text}");
        }
        tokio::time::sleep(EVERY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_gives_whole_megabytes_and_says_when_a_number_is_missing() {
        let status = "Name:\tstation\nVmHWM:\t 9361920 kB\nVmRSS:\t 2097152 kB\nThreads:\t12\n";
        let mb = 1024 * 1024;
        assert_eq!(
            line(resident(status), Some((300 * mb, 40 * mb + 5))),
            "memory: 2048 MB held; 300 MB in use, 40 MB free and kept"
        );
        assert_eq!(resident("Name:\tstation\n"), None);
        assert_eq!(
            line(None, None),
            "memory: ? MB held; ? MB in use, ? MB free and kept"
        );
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn the_allocators_count_covers_other_threads_heaps() {
        const BLOCK: usize = 1000;
        const BLOCKS: usize = 40_000;
        let before = in_use_and_free().unwrap().0;
        let held = std::thread::spawn(|| (0..BLOCKS).map(|_| vec![1u8; BLOCK]).collect::<Vec<_>>())
            .join()
            .unwrap();
        let after = in_use_and_free().unwrap().0;
        assert!(after > before + BLOCK * BLOCKS / 2, "{before} then {after}");
        drop(held);
    }
}
