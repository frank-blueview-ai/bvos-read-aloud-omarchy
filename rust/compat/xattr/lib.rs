// GPUI 0.2's archive dependency uses the legacy xattr interface. The maintained
// implementation has the same file attribute operations and supports current libc.
pub use xattr_current::*;
