use crate::mem::{Budget, KBytes, MemResult};
pub fn bytes_in(s: &[u8], b: &Budget) -> MemResult<KBytes> {
    let mut v = KBytes::with_capacity_in(s.len(), b)?;
    v.try_extend_from_slice(s)?;
    Ok(v)
}
