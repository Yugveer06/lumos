//! Reads `SQLite` databases of other programs with the copy that is part of
//! Windows.

use serde_json::Value;
use std::path::Path;

const MAX_ROWS: usize = 10_000;

#[cfg(windows)]
mod native {
    use std::ffi::{c_char, c_int, c_void};

    pub const OK: c_int = 0;
    pub const ROW: c_int = 100;
    pub const DONE: c_int = 101;
    pub const OPEN_READONLY: c_int = 1;
    pub const LIMIT_ATTACHED: c_int = 7;
    pub const INTEGER: c_int = 1;
    pub const FLOAT: c_int = 2;
    pub const TEXT: c_int = 3;
    /// Tells the library to copy the text it is given.
    pub const TRANSIENT: isize = -1;

    #[link(name = "winsqlite3", kind = "raw-dylib")]
    unsafe extern "system" {
        pub fn sqlite3_open_v2(
            path: *const c_char,
            database: *mut *mut c_void,
            flags: c_int,
            vfs: *const c_char,
        ) -> c_int;
        pub fn sqlite3_close_v2(database: *mut c_void) -> c_int;
        pub fn sqlite3_busy_timeout(database: *mut c_void, ms: c_int) -> c_int;
        pub fn sqlite3_limit(database: *mut c_void, id: c_int, value: c_int) -> c_int;
        pub fn sqlite3_errmsg(database: *mut c_void) -> *const c_char;
        pub fn sqlite3_prepare_v2(
            database: *mut c_void,
            sql: *const c_char,
            length: c_int,
            statement: *mut *mut c_void,
            tail: *mut *const c_char,
        ) -> c_int;
        pub fn sqlite3_finalize(statement: *mut c_void) -> c_int;
        pub fn sqlite3_step(statement: *mut c_void) -> c_int;
        pub fn sqlite3_bind_parameter_count(statement: *mut c_void) -> c_int;
        pub fn sqlite3_bind_text(
            statement: *mut c_void,
            index: c_int,
            text: *const c_char,
            length: c_int,
            destructor: isize,
        ) -> c_int;
        pub fn sqlite3_bind_int64(statement: *mut c_void, index: c_int, value: i64) -> c_int;
        pub fn sqlite3_bind_double(statement: *mut c_void, index: c_int, value: f64) -> c_int;
        pub fn sqlite3_column_count(statement: *mut c_void) -> c_int;
        pub fn sqlite3_column_name(statement: *mut c_void, index: c_int) -> *const c_char;
        pub fn sqlite3_column_type(statement: *mut c_void, index: c_int) -> c_int;
        pub fn sqlite3_column_int64(statement: *mut c_void, index: c_int) -> i64;
        pub fn sqlite3_column_double(statement: *mut c_void, index: c_int) -> f64;
        pub fn sqlite3_column_text(statement: *mut c_void, index: c_int) -> *const c_char;
        pub fn sqlite3_column_bytes(statement: *mut c_void, index: c_int) -> c_int;
    }
}

#[cfg(windows)]
mod imp {
    use super::{MAX_ROWS, native};
    use serde_json::{Map, Value, json};
    use std::ffi::{CStr, CString, c_int, c_void};
    use std::path::Path;
    use std::ptr;

    struct Database(*mut c_void);

    impl Drop for Database {
        fn drop(&mut self) {
            // SAFETY: Opened by `sqlite3_open_v2`; closing null does nothing.
            unsafe { native::sqlite3_close_v2(self.0) };
        }
    }

    impl Database {
        fn open(path: &Path) -> Result<Self, String> {
            let name = CString::new(path.to_string_lossy().as_bytes())
                .map_err(|_| "the path is not valid".to_string())?;
            let mut database = Self(ptr::null_mut());
            // SAFETY: The name ends in a null byte, and the handle is closed even
            // after a failure, as the library requires.
            let result = unsafe {
                native::sqlite3_open_v2(
                    name.as_ptr(),
                    &raw mut database.0,
                    native::OPEN_READONLY,
                    ptr::null(),
                )
            };
            if result != native::OK {
                return Err(database.error());
            }
            // SAFETY: The database is open. Without attached databases a query
            // reaches no file but the one that was allowed.
            unsafe {
                native::sqlite3_busy_timeout(database.0, 1000);
                native::sqlite3_limit(database.0, native::LIMIT_ATTACHED, 0);
            }
            Ok(database)
        }

        fn error(&self) -> String {
            // SAFETY: The message is a string that lives until the next call.
            let message = unsafe { native::sqlite3_errmsg(self.0) };
            if message.is_null() {
                return "the database could not be opened".to_string();
            }
            // SAFETY: Not null, and ends in a null byte.
            let message = unsafe { CStr::from_ptr(message) };
            message.to_string_lossy().into_owned()
        }
    }

    struct Statement(*mut c_void);

    impl Drop for Statement {
        fn drop(&mut self) {
            // SAFETY: Made by `sqlite3_prepare_v2`; finalizing null does nothing.
            unsafe { native::sqlite3_finalize(self.0) };
        }
    }

    impl Statement {
        fn bind(&self, index: c_int, value: &Value) -> Result<(), String> {
            let text = match value {
                Value::Number(number) => {
                    // SAFETY: The statement is prepared, and a wrong index is an error.
                    let result = unsafe {
                        match number.as_i64() {
                            Some(whole) => native::sqlite3_bind_int64(self.0, index, whole),
                            None => native::sqlite3_bind_double(
                                self.0,
                                index,
                                number.as_f64().unwrap_or_default(),
                            ),
                        }
                    };
                    return bound(result, index);
                }
                Value::String(text) => text,
                Value::Null => return Ok(()),
                _ => return Err(format!("value {index} must be a text or a number")),
            };
            let length = c_int::try_from(text.len()).map_err(|_| "a value is too long")?;
            // SAFETY: The library copies the text before it returns.
            let result = unsafe {
                native::sqlite3_bind_text(
                    self.0,
                    index,
                    text.as_ptr().cast(),
                    length,
                    native::TRANSIENT,
                )
            };
            bound(result, index)
        }

        fn row(&self) -> Map<String, Value> {
            // SAFETY: The statement stands on a row, and the columns exist.
            unsafe {
                (0..native::sqlite3_column_count(self.0))
                    .map(|index| {
                        let name = CStr::from_ptr(native::sqlite3_column_name(self.0, index));
                        let name = name.to_string_lossy().into_owned();
                        (name, self.value(index))
                    })
                    .collect()
            }
        }

        /// # Safety
        /// The statement must stand on a row that has this column.
        unsafe fn value(&self, index: c_int) -> Value {
            // SAFETY: As required of the caller. The text lives until the next step.
            unsafe {
                match native::sqlite3_column_type(self.0, index) {
                    native::INTEGER => json!(native::sqlite3_column_int64(self.0, index)),
                    native::FLOAT => json!(native::sqlite3_column_double(self.0, index)),
                    native::TEXT => {
                        let text = native::sqlite3_column_text(self.0, index);
                        let length = native::sqlite3_column_bytes(self.0, index);
                        let length = usize::try_from(length).unwrap_or(0);
                        if text.is_null() {
                            return Value::Null;
                        }
                        let bytes = std::slice::from_raw_parts(text.cast::<u8>(), length);
                        json!(String::from_utf8_lossy(bytes))
                    }
                    _ => Value::Null,
                }
            }
        }
    }

    fn bound(result: c_int, index: c_int) -> Result<(), String> {
        if result == native::OK {
            Ok(())
        } else {
            Err(format!("the query has no place for value {index}"))
        }
    }

    pub fn query(path: &Path, sql: &str, values: &[Value]) -> Result<Vec<Value>, String> {
        let database = Database::open(path)?;
        let sql = CString::new(sql).map_err(|_| "the query is not valid".to_string())?;
        let mut statement = Statement(ptr::null_mut());
        // SAFETY: The query ends in a null byte, which a length of -1 relies on.
        let result = unsafe {
            native::sqlite3_prepare_v2(
                database.0,
                sql.as_ptr(),
                -1,
                &raw mut statement.0,
                ptr::null_mut(),
            )
        };
        if result != native::OK || statement.0.is_null() {
            return Err(database.error());
        }
        // SAFETY: The statement is prepared.
        let expected = unsafe { native::sqlite3_bind_parameter_count(statement.0) };
        if usize::try_from(expected) != Ok(values.len()) {
            return Err(format!(
                "the query needs {expected} values, not {}",
                values.len()
            ));
        }
        for (index, value) in (1..).zip(values) {
            statement.bind(index, value)?;
        }
        let mut rows = Vec::new();
        loop {
            // SAFETY: The statement is prepared and its database still open.
            match unsafe { native::sqlite3_step(statement.0) } {
                native::DONE => return Ok(rows),
                native::ROW if rows.len() < MAX_ROWS => rows.push(Value::Object(statement.row())),
                native::ROW => return Err(format!("more than {MAX_ROWS} rows")),
                _ => return Err(database.error()),
            }
        }
    }
}

/// Rows as objects. Never changes the database.
#[cfg(windows)]
pub fn query(path: &Path, sql: &str, values: &[Value]) -> Result<Vec<Value>, String> {
    imp::query(path, sql, values)
}

#[cfg(not(windows))]
pub fn query(_path: &Path, _sql: &str, _values: &[Value]) -> Result<Vec<Value>, String> {
    Err(format!(
        "reading databases (up to {MAX_ROWS} rows) needs Windows"
    ))
}
