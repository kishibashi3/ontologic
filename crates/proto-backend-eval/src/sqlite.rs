//! 比べる相手（#2 の `docs/backend-eval.md` §3）。SQLite のクアッド表で、提案・接続・確定の 3 段を
//! Oxigraph 側（`Proto`）と同じ意味論で書く。SPARQL の代わりに SQL と Rust で書く。試作であり本体の API ではない。

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};

use crate::{Error, Fact, Obj, Source};

fn st<E: std::fmt::Display>(e: E) -> Error {
    Error::Store(e.to_string())
}

/// 目的語は 1 列に載せるため、IRI は `<..>`、リテラルは `"..."` の形の文字列にする
/// （RDF の項の種別を列で持たない写し方。種別の判別は文字列の先頭に頼る）。
fn o_text(o: &Obj) -> String {
    match o {
        Obj::Iri(i) => format!("<{i}>"),
        Obj::Lit(l) => format!("\"{l}\""),
    }
}

pub struct SqliteProto {
    c: Connection,
}

impl SqliteProto {
    pub fn try_new() -> Result<Self, Error> {
        let c = Connection::open_in_memory().map_err(st)?;
        c.execute_batch(
            "CREATE TABLE quad(s TEXT NOT NULL, p TEXT NOT NULL, o TEXT NOT NULL, g TEXT NOT NULL);
             CREATE INDEX spog ON quad(s,p,o,g);
             CREATE INDEX posg ON quad(p,o,s,g);
             CREATE INDEX gspo ON quad(g,s,p,o);
             CREATE TABLE record(r TEXT PRIMARY KEY);
             CREATE TABLE graph(g TEXT PRIMARY KEY, layer TEXT NOT NULL, record TEXT, location TEXT,
                                proposed_by TEXT, approved_by TEXT, introduced INTEGER, retracted INTEGER);
             CREATE TABLE change(version INTEGER PRIMARY KEY, approver TEXT NOT NULL, proposer TEXT, retracts TEXT);
             CREATE TABLE link(l INTEGER PRIMARY KEY, a TEXT NOT NULL, b TEXT NOT NULL, basis TEXT NOT NULL,
                               status TEXT NOT NULL, proposed_by TEXT NOT NULL, decided_by TEXT,
                               revoked_by TEXT, revoke_basis TEXT);
             CREATE TABLE conflict(c INTEGER PRIMARY KEY, target INTEGER NOT NULL, kind TEXT, basis TEXT,
                                   status TEXT NOT NULL, resolved_by TEXT, resolution_basis TEXT);",
        )
        .map_err(st)?;
        Ok(Self { c })
    }

    pub fn connection(&self) -> &Connection {
        &self.c
    }

    pub fn add_record(&self, record: &str) -> Result<(), Error> {
        self.c
            .execute("INSERT OR IGNORE INTO record VALUES (?)", [record])
            .map_err(st)?;
        Ok(())
    }

    /// 提案層に事実を入れる。出典（登録済みの記録と位置）が無ければ何も入らない。
    pub fn propose(&self, src: &Source, by: &str, facts: &[Fact]) -> Result<String, Error> {
        if src.record.is_empty() || src.location.is_empty() {
            return Err(Error::NoSource);
        }
        let known: Option<String> = self
            .c
            .query_row("SELECT r FROM record WHERE r = ?", [src.record], |r| {
                r.get(0)
            })
            .optional()
            .map_err(st)?;
        if known.is_none() {
            return Err(Error::NoSource);
        }
        let g = format!("proposal/{}@{}", src.record, src.location);
        let tx = self.c.unchecked_transaction().map_err(st)?;
        tx.execute(
            "INSERT INTO graph(g, layer, record, location, proposed_by) VALUES (?, 'Proposal', ?, ?, ?)",
            params![g, src.record, src.location, by],
        )
        .map_err(st)?;
        for f in facts {
            tx.execute(
                "INSERT INTO quad VALUES (?,?,?,?)",
                params![f.s, f.p, o_text(&f.o), g],
            )
            .map_err(st)?;
        }
        tx.commit().map_err(st)?;
        Ok(g)
    }

    /// 現在の版（確定のたびに 1 つ進む）。確定が無ければ 0。
    pub fn version(&self) -> Result<u64, Error> {
        let v: Option<i64> = self
            .c
            .query_row("SELECT MAX(version) FROM change", [], |r| r.get(0))
            .map_err(st)?;
        Ok(v.map_or(0, |v| v.unsigned_abs()))
    }

    /// 提案層のグラフを確定層へ移す。承認者は、どのグラフの提案者とも違う主体でなければならない。
    /// 検査はすべて移す前に行い、拒むときは何も動かさない。返り値は新しい版。
    pub fn confirm(&self, graphs: &[String], approver: &str) -> Result<u64, Error> {
        for g in graphs {
            let row: Option<(String, Option<String>)> = self
                .c
                .query_row(
                    "SELECT layer, proposed_by FROM graph WHERE g = ?",
                    [g],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(st)?;
            match row {
                Some((layer, by)) if layer == "Proposal" => {
                    if by.as_deref() == Some(approver) {
                        return Err(Error::SelfApproval);
                    }
                }
                _ => return Err(Error::NotFound),
            }
        }
        let v = i64::try_from(self.version()? + 1).map_err(st)?;
        let tx = self.c.unchecked_transaction().map_err(st)?;
        tx.execute(
            "INSERT INTO change(version, approver) VALUES (?, ?)",
            params![v, approver],
        )
        .map_err(st)?;
        for g in graphs {
            let g2 = g.replacen("proposal/", "confirmed/", 1);
            // 事実を移す。グラフの素性（記録・位置・提案者）は同じ行に残り、提案層の行は確定層の行になる
            tx.execute("UPDATE quad SET g = ? WHERE g = ?", params![g2, g])
                .map_err(st)?;
            tx.execute(
                "UPDATE graph SET g = ?, layer = 'Confirmed', approved_by = ?, introduced = ? WHERE g = ?",
                params![g2, approver, v, g],
            )
            .map_err(st)?;
        }
        tx.commit().map_err(st)?;
        Ok(v.unsigned_abs())
    }

    /// 確定層のグラフを取り下げる（消さず、外れた版を記録する）。版が 1 つ進む。
    pub fn retract(&self, graph: &str, proposer: &str, approver: &str) -> Result<u64, Error> {
        if proposer == approver {
            return Err(Error::SelfApproval);
        }
        let ok: Option<i64> = self
            .c
            .query_row(
                "SELECT 1 FROM graph WHERE g = ? AND layer = 'Confirmed' AND retracted IS NULL",
                [graph],
                |r| r.get(0),
            )
            .optional()
            .map_err(st)?;
        if ok.is_none() {
            return Err(Error::NotFound);
        }
        let v = i64::try_from(self.version()? + 1).map_err(st)?;
        let tx = self.c.unchecked_transaction().map_err(st)?;
        tx.execute(
            "INSERT INTO change(version, approver, proposer, retracts) VALUES (?,?,?,?)",
            params![v, approver, proposer, graph],
        )
        .map_err(st)?;
        tx.execute(
            "UPDATE graph SET retracted = ? WHERE g = ?",
            params![v, graph],
        )
        .map_err(st)?;
        tx.commit().map_err(st)?;
        Ok(v.unsigned_abs())
    }

    // ---- 接続 ----

    pub fn link_propose(&self, a: &str, b: &str, basis: &str, by: &str) -> Result<i64, Error> {
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
        self.c
            .execute(
                "INSERT INTO link(a, b, basis, status, proposed_by) VALUES (?,?,?,'Proposed',?)",
                params![a, b, basis, by],
            )
            .map_err(st)?;
        Ok(self.c.last_insert_rowid())
    }

    fn link_row(&self, l: i64) -> Result<(String, String), Error> {
        self.c
            .query_row(
                "SELECT status, proposed_by FROM link WHERE l = ?",
                [l],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(st)?
            .ok_or(Error::NotFound)
    }

    pub fn link_confirm(&self, l: i64, approver: &str) -> Result<(), Error> {
        let (status, by) = self.link_row(l)?;
        if by == approver {
            return Err(Error::SelfApproval);
        }
        if status == "Revoked" {
            return Err(Error::NotFound);
        }
        let open: i64 = self
            .c
            .query_row(
                "SELECT COUNT(*) FROM conflict WHERE target = ? AND status = 'Open'",
                [l],
                |r| r.get(0),
            )
            .map_err(st)?;
        if open > 0 {
            return Err(Error::OpenConflict);
        }
        self.c
            .execute(
                "UPDATE link SET status = 'Confirmed', decided_by = ? WHERE l = ?",
                params![approver, l],
            )
            .map_err(st)?;
        Ok(())
    }

    /// 取り消す。消さず、状態と根拠・主体を残す。
    pub fn link_revoke(&self, l: i64, by: &str, basis: &str) -> Result<(), Error> {
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
        self.link_row(l)?;
        self.c
            .execute(
                "UPDATE link SET status = 'Revoked', revoked_by = ?, revoke_basis = ? WHERE l = ?",
                params![by, basis, l],
            )
            .map_err(st)?;
        Ok(())
    }

    pub fn conflict_open(&self, target: i64, kind: &str, basis: &str) -> Result<i64, Error> {
        self.c
            .execute(
                "INSERT INTO conflict(target, kind, basis, status) VALUES (?,?,?,'Open')",
                params![target, kind, basis],
            )
            .map_err(st)?;
        Ok(self.c.last_insert_rowid())
    }

    pub fn conflict_resolve(&self, c: i64, by: &str, basis: &str) -> Result<(), Error> {
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
        self.c
            .execute(
                "UPDATE conflict SET status = 'Resolved', resolved_by = ?, resolution_basis = ? WHERE c = ?",
                params![by, basis, c],
            )
            .map_err(st)?;
        Ok(())
    }

    /// 確定していて取り消されていない接続から、個体の代表（辞書順で最小）を引く表を作る。
    pub fn identity_map(&self) -> Result<HashMap<String, String>, Error> {
        let mut q = self
            .c
            .prepare("SELECT a, b FROM link WHERE status = 'Confirmed'")
            .map_err(st)?;
        let pairs: Vec<(String, String)> = q
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(st)?
            .collect::<Result<_, _>>()
            .map_err(st)?;
        let mut parent: HashMap<String, String> = HashMap::new();
        fn find(parent: &mut HashMap<String, String>, x: &str) -> String {
            let mut r = x.to_owned();
            while let Some(p) = parent.get(&r) {
                if *p == r {
                    break;
                }
                r = p.clone();
            }
            parent.entry(r.clone()).or_insert_with(|| r.clone());
            r
        }
        for (a, b) in pairs {
            let (ra, rb) = (find(&mut parent, &a), find(&mut parent, &b));
            let (lo, hi) = if ra <= rb { (ra, rb) } else { (rb, ra) };
            parent.insert(hi, lo);
        }
        let keys: Vec<String> = parent.keys().cloned().collect();
        Ok(keys
            .into_iter()
            .map(|k| (k.clone(), find(&mut parent, &k)))
            .collect())
    }
}
