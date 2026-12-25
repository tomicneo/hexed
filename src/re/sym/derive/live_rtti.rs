//! What a C++ object in memory is, by the table of functions that it points to.

/// The class of the object whose table is at `vtable`. `base` is that of its module, `size` how long that is.
pub fn class(_read: &dyn Fn(u64, &mut [u8]) -> usize, _vtable: u64, _base: u64, _size: u64, _ptr: u8) -> Option<String> {
    None
}
