//! Both engines use the same transaction-scoped domain functions.
use super::*;
use postgres::{
    Client, NoTls,
    types::{ToSql as Bind, Type},
};
use rusqlite::types::{FromSql, ToSql, ToSqlOutput, Value as Cell};
use std::cell::RefCell;
pub type Args<'a> = &'a [&'a dyn ToSql];
pub struct Row(Vec<Cell>);
impl Row {
    pub fn col<T: FromSql>(&self, i: usize) -> Result<T> {
        T::column_result(self.0.get(i).ok_or(BAD)?.into()).map_err(internal)
    }
}
pub trait Store {
    fn binding(&self, _owner: &str) -> Result<Value> {
        Ok(json!({"accounts":{},"version":0}))
    }
    fn run(&self, sql: &str, args: Args) -> Result<usize>;
    fn rows(&self, sql: &str, args: Args) -> Result<Vec<Row>>;
    fn one(&self, sql: &str, args: Args) -> Result<Row> {
        self.rows(sql, args)?.into_iter().next().ok_or(MISSING)
    }
}
impl Store for Connection {
    fn binding(&self, id: &str) -> Result<Value> {
        Ok(parley::binding::snapshot(self, id)?)
    }
    fn run(&self, sql: &str, args: Args) -> Result<usize> {
        Ok(self.execute(sql, args)?)
    }
    fn rows(&self, sql: &str, args: Args) -> Result<Vec<Row>> {
        let mut stmt = self.prepare(sql)?;
        let n = stmt.column_count();
        Ok(stmt
            .query_map(args, |r| {
                (0..n)
                    .map(|i| r.get::<_, Cell>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map(Row)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
}
impl Store for rusqlite::Transaction<'_> {
    fn binding(&self, id: &str) -> Result<Value> {
        (**self).binding(id)
    }
    fn run(&self, sql: &str, args: Args) -> Result<usize> {
        (**self).run(sql, args)
    }
    fn rows(&self, sql: &str, args: Args) -> Result<Vec<Row>> {
        (**self).rows(sql, args)
    }
}
pub struct Pg<'a>(RefCell<&'a mut Client>);
fn pg_sql(sql: &str) -> String {
    // Parameters are always bound. This only translates static query placeholders.
    let mut n = 0;
    let mut out = String::new();
    for ch in sql.chars() {
        if ch == '?' {
            n += 1;
            out.push_str(&format!("${n}"))
        } else {
            out.push(ch)
        }
    }
    out
}
fn bind(args: Args) -> Result<Vec<Box<dyn Bind + Sync>>> {
    args.iter()
        .map(|x| -> Result<Box<dyn Bind + Sync>> {
            let val = match x.to_sql()? {
                ToSqlOutput::Borrowed(v) => Cell::column_result(v).map_err(internal)?,
                ToSqlOutput::Owned(v) => v,
                _ => return Err(BAD),
            };
            match val {
                Cell::Integer(i) => Ok(Box::new(i)),
                Cell::Text(s) => Ok(Box::new(s)),
                Cell::Blob(b) => Ok(Box::new(b)),
                Cell::Null => Ok(Box::new(None::<String>)),
                _ => Err(BAD),
            }
        })
        .collect()
}
impl Store for Pg<'_> {
    fn run(&self, sql: &str, args: Args) -> Result<usize> {
        let values = bind(args)?;
        let refs = values.iter().map(|x| x.as_ref()).collect::<Vec<_>>();
        Ok(self
            .0
            .borrow_mut()
            .execute(&pg_sql(sql), &refs)
            .map_err(internal)? as usize)
    }
    fn rows(&self, sql: &str, args: Args) -> Result<Vec<Row>> {
        let values = bind(args)?;
        let refs = values.iter().map(|x| x.as_ref()).collect::<Vec<_>>();
        let rows = self
            .0
            .borrow_mut()
            .query(&pg_sql(sql), &refs)
            .map_err(internal)?;
        rows.iter()
            .map(|r| {
                let mut fields = vec![];
                for (i, c) in r.columns().iter().enumerate() {
                    fields.push(match *c.type_() {
                        Type::INT8 => r
                            .try_get::<_, Option<i64>>(i)
                            .map_err(internal)?
                            .map(Cell::Integer)
                            .unwrap_or(Cell::Null),
                        Type::INT4 => {
                            Cell::Integer(r.try_get::<_, i32>(i).map_err(internal)?.into())
                        }
                        Type::BOOL => {
                            Cell::Integer(r.try_get::<_, bool>(i).map_err(internal)?.into())
                        }
                        _ => r
                            .try_get::<_, Option<String>>(i)
                            .map_err(internal)?
                            .map(Cell::Text)
                            .unwrap_or(Cell::Null),
                    })
                }
                Ok(Row(fields))
            })
            .collect()
    }
}
pub struct PgPool {
    cfg: postgres::Config,
    idle: std::sync::Mutex<Vec<Client>>,
}
impl PgPool {
    pub fn new(url: &str) -> Result<Self> {
        let cfg = url.parse::<postgres::Config>().map_err(|_| BAD)?;
        // This sandbox only accepts local PostgreSQL. Never send cleartext over a remote network.
        ensure(
            cfg.get_hosts().len() == 1
                && matches!(&cfg.get_hosts()[0],postgres::config::Host::Tcp(s) if s=="127.0.0.1")
                && cfg.get_hostaddrs().is_empty(),
            DENIED,
        )?;
        Ok(Self {
            cfg,
            idle: Default::default(),
        })
    }
    pub fn transaction<T>(
        &self,
        read: bool,
        install: bool,
        f: impl FnOnce(&Pg) -> Result<T>,
    ) -> Result<T> {
        let conn = self.idle.lock().map_err(internal)?.pop();
        let mut c = match conn {
            Some(c) if !c.is_closed() => c,
            _ => self.cfg.connect(NoTls).map_err(internal)?,
        };
        c.batch_execute(if read {
            "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY"
        } else {
            "BEGIN"
        })
        .map_err(internal)?;
        c.batch_execute("SET LOCAL search_path TO parley,pg_catalog; SET LOCAL lock_timeout='5s';SET LOCAL statement_timeout='15s'").map_err(internal)?;
        // Single writer preserves audit sequence ordering and makes budget checks atomic across processes.
        if !read {
            c.batch_execute("SELECT pg_advisory_xact_lock(716290411)")
                .map_err(internal)?;
        }
        if install {
            c.batch_execute(concat!(
                include_str!("postgres.sql"),
                "\n",
                include_str!("customer.sql")
            ))
            .map_err(internal)?;
        }
        let result = f(&Pg(RefCell::new(&mut c)));
        c.batch_execute(if result.is_ok() { "COMMIT" } else { "ROLLBACK" })
            .map_err(internal)?;
        self.idle.lock().map_err(internal)?.push(c);
        result
    }
}
// postgres::Client has a blocking destructor. App may be released by an async task.
impl Drop for PgPool {
    fn drop(&mut self) {
        let clients = std::mem::take(self.idle.get_mut().unwrap_or_else(|e| e.into_inner()));
        if !clients.is_empty() {
            let _ = std::thread::spawn(move || drop(clients)).join();
        }
    }
}
