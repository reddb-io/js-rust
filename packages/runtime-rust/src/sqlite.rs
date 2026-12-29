// SQLite kernel (feature `sqlite`): one engine behind the island's
// `bun:sqlite` facade (and, later, the `node:sqlite` one and the static
// lowerings). rusqlite with the bundled amalgamation — the C compiles
// inside cargo exactly like `ring`'s; the program TU stays
// forbid(unsafe_code).
//
// Connections live in a thread-local table keyed by a small integer the
// facades hold; a statement is (connection, SQL) and runs through
// rusqlite's prepared-statement cache, so the facade's `Statement`
// object never pins a borrow of the connection across engine calls.
// Every failure throws a JsError named SQLiteError carrying Bun's
// `code` (the extended result code's name).

use rusqlite::types::Value as SqliteNative;

thread_local! {
    static SQLITE_CONNECTIONS: RefCell<HashMap<u32, rusqlite::Connection>> = RefCell::new(HashMap::new());
    static SQLITE_NEXT_ID: Cell<u32> = const { Cell::new(1) };
    static SQLITE_STATEMENTS: RefCell<HashMap<u32, SqliteStatementHandle>> = RefCell::new(HashMap::new());
    static SQLITE_NEXT_STATEMENT_ID: Cell<u32> = const { Cell::new(1) };
}

#[derive(Clone)]
struct SqliteStatementHandle {
    database: f64,
    sql: String,
    safe_integers: bool,
    return_arrays: bool,
}

/// One SQLite value, engine-neutral: the island host converts to and
/// from engine values on both sides of the bridge.
#[derive(Clone, Debug)]
pub enum SqliteValue {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

/// Bound parameters: `?` positionals or `$name`/`:name`/`@name` keys.
pub enum SqliteParams {
    Positional(Vec<SqliteValue>),
    Named(Vec<(String, SqliteValue)>),
}

fn sqlite_code_name(code: i32) -> String {
    let primary = match code & 0xff {
        1 => "SQLITE_ERROR",
        2 => "SQLITE_INTERNAL",
        3 => "SQLITE_PERM",
        4 => "SQLITE_ABORT",
        5 => "SQLITE_BUSY",
        6 => "SQLITE_LOCKED",
        7 => "SQLITE_NOMEM",
        8 => "SQLITE_READONLY",
        9 => "SQLITE_INTERRUPT",
        10 => "SQLITE_IOERR",
        11 => "SQLITE_CORRUPT",
        12 => "SQLITE_NOTFOUND",
        13 => "SQLITE_FULL",
        14 => "SQLITE_CANTOPEN",
        15 => "SQLITE_PROTOCOL",
        16 => "SQLITE_EMPTY",
        17 => "SQLITE_SCHEMA",
        18 => "SQLITE_TOOBIG",
        19 => "SQLITE_CONSTRAINT",
        20 => "SQLITE_MISMATCH",
        21 => "SQLITE_MISUSE",
        22 => "SQLITE_NOLFS",
        23 => "SQLITE_AUTH",
        24 => "SQLITE_FORMAT",
        25 => "SQLITE_RANGE",
        26 => "SQLITE_NOTADB",
        27 => "SQLITE_NOTICE",
        28 => "SQLITE_WARNING",
        _ => "SQLITE_ERROR",
    };
    let extended = match code {
        275 => "_CHECK",
        531 => "_COMMITHOOK",
        787 => "_FOREIGNKEY",
        1043 => "_FUNCTION",
        1299 => "_NOTNULL",
        1555 => "_PRIMARYKEY",
        1811 => "_TRIGGER",
        2067 => "_UNIQUE",
        2323 => "_VTAB",
        2579 => "_ROWID",
        2835 => "_PINNED",
        3091 => "_DATATYPE",
        261 => "_RECOVERY",
        517 => "_SNAPSHOT",
        773 => "_TIMEOUT",
        262 => "_SHAREDCACHE",
        518 => "_VTAB",
        264 => "_RECOVERY",
        520 => "_CANTLOCK",
        776 => "_ROLLBACK",
        1032 => "_DBMOVED",
        1288 => "_CANTINIT",
        1544 => "_DIRECTORY",
        270 => "_NOTEMPDIR",
        526 => "_ISDIR",
        782 => "_FULLPATH",
        1038 => "_CONVPATH",
        1294 => "_DIRTYWAL",
        1550 => "_SYMLINK",
        _ => "",
    };
    format!("{primary}{extended}")
}

/// Bun's SQLiteError shape: the engine's message, `code` = the extended
/// result code's name (`SQLITE_CONSTRAINT_UNIQUE`); the facade adds the
/// numeric `errno` from the same name.
fn sqlite_throw(error: rusqlite::Error) -> ! {
    let (code, message) = match &error {
        rusqlite::Error::SqliteFailure(failure, message) => (
            failure.extended_code,
            message.clone().unwrap_or_else(|| failure.to_string()),
        ),
        rusqlite::Error::SqlInputError { error, msg, .. } => (error.extended_code, msg.clone()),
        rusqlite::Error::InvalidParameterName(name) => (25, format!("Unknown parameter \"{name}\"")),
        rusqlite::Error::InvalidParameterCount(expected, got) => {
            (25, format!("Expected {expected} values, got {got}"))
        }
        other => (1, other.to_string()),
    };
    sqlite_throw_named(&sqlite_code_name(code), message)
}

fn sqlite_throw_named(code: &str, message: String) -> ! {
    throw_value(JsError {
        identity: Rc::new(()),
        name: "SQLiteError".to_owned(),
        message,
        code: Some(code.to_owned()),
        cause: None,
        dom: None,
    })
}

fn sqlite_with_connection<T>(id: f64, body: impl FnOnce(&rusqlite::Connection) -> T) -> T {
    let key = if id.is_finite() && id >= 0.0 { id as u32 } else { 0 };
    SQLITE_CONNECTIONS.with(|table| {
        let table = table.borrow();
        match table.get(&key) {
            Some(connection) => body(connection),
            None => sqlite_throw_named("SQLITE_MISUSE", "Cannot use a closed database".to_owned()),
        }
    })
}

/// `new Database(filename, flags)`: Bun's flag bits (READONLY 1,
/// READWRITE 2, CREATE 4); ":memory:" and "" open an in-memory database.
pub fn sqlite_open(filename: &str, flags: f64) -> f64 {
    let bits = flags as i64;
    let mut open = rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX | rusqlite::OpenFlags::SQLITE_OPEN_URI;
    if bits & 1 != 0 {
        open |= rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    } else {
        if bits & 2 != 0 {
            open |= rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE;
        }
        if bits & 4 != 0 {
            open |= rusqlite::OpenFlags::SQLITE_OPEN_CREATE;
        }
        if bits & 6 == 0 {
            open |= rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_CREATE;
        }
    }
    let path = if filename.is_empty() { ":memory:" } else { filename };
    let connection = match rusqlite::Connection::open_with_flags(path, open) {
        Ok(connection) => connection,
        Err(error) => sqlite_throw(error),
    };
    let id = SQLITE_NEXT_ID.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    });
    SQLITE_CONNECTIONS.with(|table| {
        table.borrow_mut().insert(id, connection);
    });
    f64::from(id)
}

/// `db.close()`: a second close is a no-op, as in Bun.
pub fn sqlite_close(id: f64) {
    let key = if id.is_finite() && id >= 0.0 { id as u32 } else { 0 };
    let connection = SQLITE_CONNECTIONS.with(|table| table.borrow_mut().remove(&key));
    if let Some(connection) = connection
        && let Err((_, error)) = connection.close()
    {
        sqlite_throw(error);
    }
    SQLITE_STATEMENTS.with(|statements| {
        statements
            .borrow_mut()
            .retain(|_, statement| statement.database != id);
    });
}

/// `db.exec(sql)` — every statement in the text, no bindings.
pub fn sqlite_exec(id: f64, sql: &str) {
    sqlite_with_connection(id, |connection| {
        if let Err(error) = connection.execute_batch(sql) {
            sqlite_throw(error);
        }
    });
}

fn sqlite_bind(statement: &mut rusqlite::Statement<'_>, params: &SqliteParams) -> rusqlite::Result<()> {
    statement.clear_bindings();
    match params {
        SqliteParams::Positional(values) => {
            for (index, value) in values.iter().enumerate() {
                statement.raw_bind_parameter(index + 1, sqlite_native(value))?;
            }
        }
        SqliteParams::Named(entries) => {
            for (name, value) in entries {
                let mut index = statement.parameter_index(name)?;
                for prefix in ["$", ":", "@"] {
                    if index.is_some() {
                        break;
                    }
                    index = statement.parameter_index(&format!("{prefix}{name}"))?;
                }
                let Some(index) = index else {
                    return Err(rusqlite::Error::InvalidParameterName(name.clone()));
                };
                statement.raw_bind_parameter(index, sqlite_native(value))?;
            }
        }
    }
    Ok(())
}

fn sqlite_native(value: &SqliteValue) -> SqliteNative {
    match value {
        SqliteValue::Null => SqliteNative::Null,
        SqliteValue::Integer(value) => SqliteNative::Integer(*value),
        SqliteValue::Real(value) => SqliteNative::Real(*value),
        SqliteValue::Text(value) => SqliteNative::Text(value.clone()),
        SqliteValue::Blob(value) => SqliteNative::Blob(value.clone()),
    }
}

fn sqlite_value_of(value: rusqlite::types::ValueRef<'_>) -> SqliteValue {
    match value {
        rusqlite::types::ValueRef::Null => SqliteValue::Null,
        rusqlite::types::ValueRef::Integer(value) => SqliteValue::Integer(value),
        rusqlite::types::ValueRef::Real(value) => SqliteValue::Real(value),
        rusqlite::types::ValueRef::Text(bytes) => SqliteValue::Text(String::from_utf8_lossy(bytes).into_owned()),
        rusqlite::types::ValueRef::Blob(bytes) => SqliteValue::Blob(bytes.to_vec()),
    }
}

/// `statement.run(...)`: steps the statement to completion (a SELECT's
/// rows are discarded, as in Bun) and answers (changes, lastInsertRowid).
pub fn sqlite_run(id: f64, sql: &str, params: &SqliteParams) -> (f64, i64) {
    sqlite_with_connection(id, |connection| {
        let outcome = (|| -> rusqlite::Result<()> {
            let mut statement = connection.prepare_cached(sql)?;
            sqlite_bind(&mut statement, params)?;
            let mut rows = statement.raw_query();
            while rows.next()?.is_some() {}
            Ok(())
        })();
        if let Err(error) = outcome {
            sqlite_throw(error);
        }
        (connection.changes() as f64, connection.last_insert_rowid())
    })
}

/// `statement.all/get/values(...)`: the column names and up to `limit`
/// rows (0 = every row).
pub fn sqlite_rows(id: f64, sql: &str, params: &SqliteParams, limit: usize) -> (Vec<String>, Vec<Vec<SqliteValue>>) {
    sqlite_with_connection(id, |connection| {
        let outcome = (|| -> rusqlite::Result<(Vec<String>, Vec<Vec<SqliteValue>>)> {
            let mut statement = connection.prepare_cached(sql)?;
            let columns: Vec<String> = statement.column_names().iter().map(|name| (*name).to_owned()).collect();
            sqlite_bind(&mut statement, params)?;
            let width = columns.len();
            let mut rows = statement.raw_query();
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                let mut values = Vec::with_capacity(width);
                for index in 0..width {
                    values.push(sqlite_value_of(row.get_ref(index)?));
                }
                out.push(values);
                if limit != 0 && out.len() >= limit {
                    break;
                }
            }
            Ok((columns, out))
        })();
        match outcome {
            Ok(result) => result,
            Err(error) => sqlite_throw(error),
        }
    })
}

/// `statement.columnNames` — the prepared statement's column names.
pub fn sqlite_columns(id: f64, sql: &str) -> Vec<String> {
    sqlite_with_connection(id, |connection| match connection.prepare_cached(sql) {
        Ok(statement) => statement.column_names().iter().map(|name| (*name).to_owned()).collect(),
        Err(error) => sqlite_throw(error),
    })
}

/// `statement.paramsCount`.
pub fn sqlite_params_count(id: f64, sql: &str) -> f64 {
    sqlite_with_connection(id, |connection| match connection.prepare_cached(sql) {
        Ok(statement) => statement.parameter_count() as f64,
        Err(error) => sqlite_throw(error),
    })
}

/// Owning numeric ABI used by the static `node:sqlite` frontend. The handle
/// retains only the connection id and SQL text; rusqlite's cache owns the
/// native prepared statement between calls, so no borrowed connection escapes.
pub fn sqlite_statement_prepare(database: f64, sql: &str) -> f64 {
    let _ = sqlite_columns(database, sql);
    let id = SQLITE_NEXT_STATEMENT_ID.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    });
    SQLITE_STATEMENTS.with(|statements| {
        statements.borrow_mut().insert(
            id,
            SqliteStatementHandle {
                database,
                sql: sql.to_owned(),
                safe_integers: false,
                return_arrays: false,
            },
        );
    });
    f64::from(id)
}

fn sqlite_statement_handle(id: f64) -> SqliteStatementHandle {
    let key = if id.is_finite() && id >= 0.0 { id as u32 } else { 0 };
    SQLITE_STATEMENTS.with(|statements| {
        statements.borrow().get(&key).cloned().unwrap_or_else(|| {
            sqlite_throw_named("SQLITE_MISUSE", "Cannot use an invalid statement".to_owned())
        })
    })
}

pub fn sqlite_statement_set_safe_integers(id: f64, enabled: bool) {
    let key = id as u32;
    SQLITE_STATEMENTS.with(|statements| {
        let mut statements = statements.borrow_mut();
        let statement = statements.get_mut(&key).unwrap_or_else(|| {
            sqlite_throw_named("SQLITE_MISUSE", "Cannot use an invalid statement".to_owned())
        });
        statement.safe_integers = enabled;
    });
}

pub fn sqlite_statement_set_return_arrays(id: f64, enabled: bool) {
    let key = id as u32;
    SQLITE_STATEMENTS.with(|statements| {
        let mut statements = statements.borrow_mut();
        let statement = statements.get_mut(&key).unwrap_or_else(|| {
            sqlite_throw_named("SQLITE_MISUSE", "Cannot use an invalid statement".to_owned())
        });
        statement.return_arrays = enabled;
    });
}

pub fn sqlite_statement_run(id: f64, params: &SqliteParams) -> (f64, i64) {
    let statement = sqlite_statement_handle(id);
    sqlite_run(statement.database, &statement.sql, params)
}

pub fn sqlite_statement_rows(
    id: f64,
    params: &SqliteParams,
    limit: usize,
) -> (Vec<String>, Vec<Vec<SqliteValue>>, bool, bool) {
    let statement = sqlite_statement_handle(id);
    let (columns, rows) = sqlite_rows(statement.database, &statement.sql, params, limit);
    (columns, rows, statement.safe_integers, statement.return_arrays)
}

/// `db.serialize()` — the main database as an SQLite file image.
pub fn sqlite_serialize(id: f64) -> Vec<u8> {
    sqlite_with_connection(id, |connection| match connection.serialize(rusqlite::MAIN_DB) {
        Ok(data) => data.to_vec(),
        Err(error) => sqlite_throw(error),
    })
}

/// Serialize a bare static-frontend connection handle into represented bytes.
pub fn sqlite_id_serialize(id: f64) -> JsBytes<u8> {
    bytes_from_vec(sqlite_serialize(id))
}

// ── Static bun:sqlite handles ────────────────────────────────────────────
// Statically compiled `bun:sqlite` code holds these handles directly (the
// island facade holds the bare connection id). A database caches its
// `query()` statements by SQL text and each statement points back at its
// database, so both edges are traced and cleared for cycle collection.

pub struct SqliteDbData {
    id: f64,
    safe_integers: bool,
    statements: HashMap<String, JsSqliteStmt>,
}

impl Trace for SqliteDbData {
    fn trace(&self, tracer: &mut Tracer<'_>) {
        for statement in self.statements.values() {
            tracer.edge(statement);
        }
    }
}

impl ClearEdges for SqliteDbData {
    fn clear_edges(&mut self) {
        self.statements.clear();
    }
}

pub type JsSqliteDb = Gc<SqliteDbData>;

pub struct SqliteStmtData {
    db: Option<JsSqliteDb>,
    sql: String,
    safe_integers: bool,
}

impl Trace for SqliteStmtData {
    fn trace(&self, tracer: &mut Tracer<'_>) {
        if let Some(db) = &self.db {
            tracer.edge(db);
        }
    }
}

impl ClearEdges for SqliteStmtData {
    fn clear_edges(&mut self) {
        self.db = None;
    }
}

pub type JsSqliteStmt = Gc<SqliteStmtData>;

/// `new Database(filename, options)`. `readwrite`/`create` arrive already
/// defaulted to true (Bun treats only an explicit `false` as off), and
/// `readonly` wins over both, exactly as the island facade computes flags.
pub fn sqlite_db_open(filename: &JsString, readonly: bool, readwrite: bool, create: bool, safe_integers: bool) -> JsSqliteDb {
    let flags = if readonly { 1.0 } else { f64::from(u8::from(readwrite) * 2 + u8::from(create) * 4) };
    let name: &str = filename;
    let id = sqlite_open(if name.is_empty() { ":memory:" } else { name }, flags);
    Gc::new(SqliteDbData { id, safe_integers, statements: HashMap::new() })
}

fn sqlite_db_id(db: &JsSqliteDb) -> f64 {
    db.with(|data| data.id)
}

/// `db.close()`: releases the connection once; later closes are no-ops and
/// later uses report the closed database.
pub fn sqlite_db_close(db: &JsSqliteDb) {
    let id = db.with_mut(|data| {
        let id = data.id;
        data.id = -1.0;
        data.statements.clear();
        id
    });
    if id >= 0.0 {
        sqlite_close(id);
    }
}

/// `db.exec(sql)` with no bindings: every statement in the text.
pub fn sqlite_db_exec(db: &JsSqliteDb, sql: &JsString) {
    sqlite_exec(sqlite_db_id(db), sql);
}

/// `db.run(sql, ...bindings)`: (changes, lastInsertRowid).
pub fn sqlite_db_run(db: &JsSqliteDb, sql: &JsString, params: &SqliteParams) -> (f64, i64) {
    sqlite_run(sqlite_db_id(db), sql, params)
}

fn sqlite_statement_new(db: &JsSqliteDb, sql: &str) -> JsSqliteStmt {
    let safe_integers = db.with(|data| data.safe_integers);
    Gc::new(SqliteStmtData { db: Some(db.clone()), sql: sql.to_owned(), safe_integers })
}

/// `db.query(sql)`: one statement per SQL text for the database's lifetime.
pub fn sqlite_db_query(db: &JsSqliteDb, sql: &JsString) -> JsSqliteStmt {
    let text: &str = sql;
    if let Some(statement) = db.with(|data| data.statements.get(text).cloned()) {
        return statement;
    }
    // Validate eagerly, as Bun prepares the statement at query() time.
    sqlite_columns(sqlite_db_id(db), text);
    let statement = sqlite_statement_new(db, text);
    db.with_mut(|data| data.statements.insert(text.to_owned(), statement.clone()));
    statement
}

/// `db.prepare(sql)`: a fresh, uncached statement.
pub fn sqlite_db_prepare(db: &JsSqliteDb, sql: &JsString) -> JsSqliteStmt {
    let text: &str = sql;
    sqlite_columns(sqlite_db_id(db), text);
    sqlite_statement_new(db, text)
}

/// `db.serialize()` as the Buffer bytes Bun answers.
pub fn sqlite_db_serialize(db: &JsSqliteDb) -> JsBytes<u8> {
    bytes_from_vec(sqlite_serialize(sqlite_db_id(db)))
}

/// A BLOB column value as the Uint8Array Bun answers.
pub fn sqlite_blob_bytes(bytes: &[u8]) -> JsBytes<u8> {
    bytes_from_vec(bytes.to_vec())
}

/// `db.loadExtension(path)`: native extensions cannot load into a compiled
/// binary (the island facade's answer).
pub fn sqlite_db_load_extension(_db: &JsSqliteDb, _path: &JsString) -> ! {
    sqlite_throw_named("SQLITE_ERROR", "loadExtension is not available in a compiled binary".to_owned())
}

fn sqlite_statement_target(statement: &JsSqliteStmt) -> (f64, String) {
    statement.with(|data| match &data.db {
        Some(db) => (sqlite_db_id(db), data.sql.clone()),
        None => (-1.0, data.sql.clone()),
    })
}

/// `statement.all/get/values(...)`: column names and up to `limit` rows
/// (0 = every row).
pub fn sqlite_stmt_rows(statement: &JsSqliteStmt, params: &SqliteParams, limit: usize) -> (Vec<String>, Vec<Vec<SqliteValue>>) {
    let (id, sql) = sqlite_statement_target(statement);
    sqlite_rows(id, &sql, params, limit)
}

/// `statement.run(...)`: (changes, lastInsertRowid).
pub fn sqlite_stmt_run(statement: &JsSqliteStmt, params: &SqliteParams) -> (f64, i64) {
    let (id, sql) = sqlite_statement_target(statement);
    sqlite_run(id, &sql, params)
}

/// Whether INTEGER columns read back as bigints for this statement.
pub fn sqlite_stmt_safe_integers(statement: &JsSqliteStmt) -> bool {
    statement.with(|data| data.safe_integers)
}

/// `statement.safeIntegers(toggle)`.
pub fn sqlite_stmt_set_safe_integers(statement: &JsSqliteStmt, enabled: bool) {
    statement.with_mut(|data| data.safe_integers = enabled);
}
