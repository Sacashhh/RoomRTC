use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn generate_random_bytes<const N: usize>() -> [u8; N] {
    let mut result = [0u8; N];

    let nanos = match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos(),
        Err(_) => 0,
    };

    let counter = COUNTER.fetch_add(1, Ordering::SeqCst);
    let ptr_addr = &result as *const _ as usize;

    let mut state = nanos
        .wrapping_add(counter as u128)
        .wrapping_add(ptr_addr as u128);

    for (i, item) in result.iter_mut().enumerate().take(N) {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        *item = (state >> (i % 16 * 8)) as u8;
    }

    result
}
