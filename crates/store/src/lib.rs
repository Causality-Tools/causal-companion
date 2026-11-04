//! Encrypted SQLite files, migrations, full-text and vector search. The only crate that names SQLite.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Stores-and-Migrations.md and ADR 0052.

use std::sync::Once;

static VECTOR_EXTENSION: Once = Once::new();

/// Registers sqlite-vec with every connection opened after this call. Safe to call more than once.
pub fn register_vector_extension() {
    VECTOR_EXTENSION.call_once(|| {
        #[allow(unsafe_code)]
        // SAFETY: `sqlite3_vec_init` is sqlite-vec's documented extension entry point with the signature
        // SQLite expects of an auto-extension; registering it only adds functions and virtual tables.
        unsafe {
            rusqlite::ffi::sqlite3_auto_extension(Some(std::mem::transmute::<
                *const (),
                unsafe extern "C" fn(
                    *mut rusqlite::ffi::sqlite3,
                    *mut *mut std::os::raw::c_char,
                    *const rusqlite::ffi::sqlite3_api_routines,
                ) -> std::os::raw::c_int,
            >(
                sqlite_vec::sqlite3_vec_init as *const (),
            )));
        }
    });
}
