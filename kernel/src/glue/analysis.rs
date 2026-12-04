//! Store-local transfer slot for the private core analysis ABI.
use crate::fiber::sites::{analyze_wire, REPORT_CAP, SOURCE_CAP};
use crate::mem::{headroom, KBytes};

static mut SLOT: Option<KBytes> = None;
// The report capacity excludes the trailing word for work used or the exhaustion sentinel.
const WORK_BYTES: usize = 4;

// SAFETY: the private core ABI reserves this unique export name with one i32 input.
#[unsafe(export_name = "__analysis_reserve")]
pub extern "C" fn reserve(src_len: u32) -> u32 {
    // SAFETY: the Wasm store is unshared and these exports perform no host calls.
    let slot = unsafe { &mut *core::ptr::addr_of_mut!(SLOT) };
    if slot.is_some() || src_len as usize > SOURCE_CAP {
        return 0;
    }
    let len = src_len as usize + REPORT_CAP + WORK_BYTES;
    let Ok(mut bytes) = KBytes::with_capacity_in(len, &headroom()) else { return 0 };
    if bytes.try_resize(len, 0).is_err() {
        return 0;
    }
    let ptr = bytes.as_mut_slice().as_mut_ptr() as u32;
    *slot = Some(bytes);
    ptr
}

// SAFETY: the private core ABI reserves this unique export name with seven i32 inputs.
#[unsafe(export_name = "__analyze_sites")]
pub extern "C" fn analyze(
    src_ptr: u32, src_len: u32, out_ptr: u32, out_capacity: u32,
    work_limit: u32, live_limit: u32, heredoc_limit: u32,
) -> i32 {
    // SAFETY: same single-entry store as reserve. Borrow only the owned buffer.
    let slot = unsafe { &mut *core::ptr::addr_of_mut!(SLOT) };
    let Some(bytes) = slot.as_mut() else { return -1 };
    if src_ptr != bytes.as_ptr() as u32
        || src_len as usize != bytes.len() - REPORT_CAP - WORK_BYTES
        || src_ptr.checked_add(src_len) != Some(out_ptr)
        || !(4..=REPORT_CAP as u32).contains(&out_capacity)
    {
        return -1;
    }
    let (source, response) = bytes.as_mut_slice().split_at_mut(src_len as usize);
    let (output, work_used) = response.split_at_mut(REPORT_CAP);
    let available = u64::from(work_limit.min(100_000));
    let mut remaining = available;
    let mut exhausted = false;
    let size = analyze_wire(source, &mut output[..out_capacity as usize], live_limit, heredoc_limit,
        &mut |units| {
            let Some(left) = remaining.checked_sub(units) else {
                exhausted = true;
                return Err(());
            };
            remaining = left;
            Ok(())
        });
    let used = if exhausted { u32::MAX } else { (available - remaining) as u32 };
    work_used.copy_from_slice(&used.to_le_bytes());
    size
}

// SAFETY: the private core ABI reserves this unique no-argument export name.
#[unsafe(export_name = "__analysis_release")]
pub extern "C" fn release() {
    // SAFETY: same single-entry store as reserve.
    let slot = unsafe { &mut *core::ptr::addr_of_mut!(SLOT) };
    *slot = None;
}
