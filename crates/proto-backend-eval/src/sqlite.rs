//! 比べる相手（#2 の `docs/backend-eval.md` §3）。SQLite のクアッド表で、提案・接続・確定の 3 段を
//! Oxigraph 側（`Proto`）と同じ意味論で書く。SPARQL の代わりに SQL と Rust で書く。試作であり本体の API ではない。

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};

use crate::{Error, Fact, IDENTITY_KIND, Obj, Source};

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

/// 確定の検査に使う、提案グラフの行（層・提案者・記録・位置）
type GraphRow = (String, Option<String>, Option<String>, Option<String>);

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
                                proposed_by TEXT, approved_by TEXT, confirmed_from TEXT,
                                introduced INTEGER, retracted INTEGER);
             CREATE TABLE change(version INTEGER PRIMARY KEY, approver TEXT NOT NULL, at INTEGER NOT NULL,
                                 retracts TEXT, confirms INTEGER);
             CREATE TABLE change_proposer(version INTEGER NOT NULL, proposer TEXT NOT NULL);
             CREATE TABLE change_move(version INTEGER NOT NULL, from_g TEXT NOT NULL, to_g TEXT NOT NULL);
             CREATE TABLE link(l INTEGER PRIMARY KEY, a TEXT NOT NULL, b TEXT NOT NULL, basis TEXT NOT NULL,
                               status TEXT NOT NULL, proposed_by TEXT NOT NULL, decided_by TEXT,
                               revoked_by TEXT, revoke_basis TEXT, introduced INTEGER, retracted INTEGER);
             CREATE TABLE conflict(c INTEGER PRIMARY KEY, target INTEGER, target_ind TEXT, kind TEXT, basis TEXT,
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
        let tx = self.c.unchecked_transaction().map_err(st)?;
        // 提案ごとに一意の名前（連番）。名前は解析しない（記録や位置に `@` や `/` が入っても、素性は列で持つ）
        let n: i64 = tx
            .query_row("SELECT COUNT(*) FROM graph", [], |r| r.get(0))
            .map_err(st)?;
        let g = format!("proposal/{}@{}/{}", src.record, src.location, n + 1);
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

    /// Change を 1 つ作る（版が 1 つ進む）。承認者・時刻（Unix 秒）・提案者（複数）を残す。
    fn new_change(
        tx: &rusqlite::Transaction<'_>,
        v: i64,
        approver: &str,
        proposers: &[String],
    ) -> Result<(), Error> {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
        tx.execute(
            "INSERT INTO change(version, approver, at) VALUES (?, ?, ?)",
            params![v, approver, at],
        )
        .map_err(st)?;
        for pr in proposers {
            tx.execute("INSERT INTO change_proposer VALUES (?, ?)", params![v, pr])
                .map_err(st)?;
        }
        Ok(())
    }

    /// 提案層のグラフを確定層へ移す。承認者は、どのグラフの提案者とも違う主体でなければならない。
    /// 検査はすべて移す前に行い、拒むときは何も動かさない。確定のたびに新しいグラフを作る
    /// （`confirmed/{記録}@{位置}/{版}`、既存のグラフには足さない）。返り値は新しい版。
    pub fn confirm(&self, graphs: &[String], approver: &str) -> Result<u64, Error> {
        let mut gs: Vec<&String> = Vec::new();
        for g in graphs {
            if !gs.contains(&g) {
                gs.push(g);
            }
        }
        if gs.is_empty() {
            return Err(Error::Empty);
        }
        let mut rows = Vec::new();
        for g in &gs {
            let row: Option<GraphRow> = self
                .c
                .query_row(
                    "SELECT layer, proposed_by, record, location FROM graph WHERE g = ?",
                    [g],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(st)?;
            match row {
                Some((layer, Some(by), rec, loc)) if layer == "Proposal" => {
                    if by == approver {
                        return Err(Error::SelfApproval);
                    }
                    rows.push((g, by, rec.unwrap_or_default(), loc.unwrap_or_default()));
                }
                _ => return Err(Error::NotFound),
            }
        }
        let v = i64::try_from(self.version()? + 1).map_err(st)?;
        let tx = self.c.unchecked_transaction().map_err(st)?;
        let mut proposers: Vec<String> = rows.iter().map(|r| r.1.clone()).collect();
        proposers.sort();
        proposers.dedup();
        Self::new_change(&tx, v, approver, &proposers)?;
        for (g, by, rec, loc) in rows {
            let mut g2 = format!("confirmed/{rec}@{loc}/{v}");
            let mut n = 1;
            while tx
                .query_row("SELECT 1 FROM graph WHERE g = ?", [&g2], |r| {
                    r.get::<_, i64>(0)
                })
                .optional()
                .map_err(st)?
                .is_some()
            {
                g2 = format!("confirmed/{rec}@{loc}/{v}-{n}");
                n += 1;
            }
            // 確定先の行を新しく作る。事実を移し、提案グラフの行は残して層だけ「移した」にする
            tx.execute(
                "INSERT INTO graph(g, layer, record, location, proposed_by, approved_by, confirmed_from, introduced)
                 VALUES (?, 'Confirmed', ?, ?, ?, ?, ?, ?)",
                params![g2, rec, loc, by, approver, g, v],
            )
            .map_err(st)?;
            tx.execute("UPDATE quad SET g = ? WHERE g = ?", params![g2, g])
                .map_err(st)?;
            tx.execute("UPDATE graph SET layer = 'Moved' WHERE g = ?", [g])
                .map_err(st)?;
            tx.execute(
                "INSERT INTO change_move VALUES (?, ?, ?)",
                params![v, g, g2],
            )
            .map_err(st)?;
        }
        tx.commit().map_err(st)?;
        Ok(v.unsigned_abs())
    }

    /// 提案から確定した先のグラフ（`confirm` が作った、版つきの名前）。
    pub fn confirmed_graphs(&self, proposal: &str) -> Result<Vec<String>, Error> {
        let mut q = self
            .c
            .prepare("SELECT g FROM graph WHERE confirmed_from = ? ORDER BY g")
            .map_err(st)?;
        q.query_map([proposal], |r| r.get(0))
            .map_err(st)?
            .collect::<Result<_, _>>()
            .map_err(st)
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
        Self::new_change(&tx, v, approver, &[proposer.to_owned()])?;
        tx.execute(
            "UPDATE change SET retracts = ? WHERE version = ?",
            params![graph, v],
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
        if a == b {
            return Err(Error::SelfLink);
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

    /// 接続を確定する。`Proposed` の接続だけが対象。確定は Change を通り、版が 1 つ進む。返り値は新しい版。
    /// 止めるのは、(1) その接続自身を対象にした衝突（種別を問わない）と、(2) 接続がつなぐ個体を対象にした
    /// 衝突のうち「同一性」の種別のもの（設計書 §2.6）。個体の属性の衝突では止まらない。
    pub fn link_confirm(&self, l: i64, approver: &str) -> Result<u64, Error> {
        let (status, by) = self.link_row(l)?;
        if status != "Proposed" {
            return Err(Error::NotFound);
        }
        if by == approver {
            return Err(Error::SelfApproval);
        }
        let open: i64 = self
            .c
            .query_row(
                "SELECT COUNT(*) FROM conflict WHERE status = 'Open' AND (target = ?1 OR (kind = ?2 AND
                   target_ind IN (SELECT a FROM link WHERE l = ?1 UNION SELECT b FROM link WHERE l = ?1)))",
                params![l, IDENTITY_KIND],
                |r| r.get(0),
            )
            .map_err(st)?;
        if open > 0 {
            return Err(Error::OpenConflict);
        }
        let v = i64::try_from(self.version()? + 1).map_err(st)?;
        let tx = self.c.unchecked_transaction().map_err(st)?;
        Self::new_change(&tx, v, approver, &[by])?;
        tx.execute(
            "UPDATE change SET confirms = ? WHERE version = ?",
            params![l, v],
        )
        .map_err(st)?;
        tx.execute(
            "UPDATE link SET status = 'Confirmed', decided_by = ?, introduced = ? WHERE l = ?",
            params![approver, v, l],
        )
        .map_err(st)?;
        tx.commit().map_err(st)?;
        Ok(v.unsigned_abs())
    }

    /// 取り消す。消さず、状態と根拠・主体を残す。`Proposed` か `Confirmed` の接続だけが対象
    /// （取り消しは 1 回だけ。2 回目は `NotFound` で、最初の記録は残る）。確定していた接続の取り消しは
    /// Change を通り、版が 1 つ進んで `retracted` に残る。`by` が承認者になる。返り値は取り消し後の版。
    pub fn link_revoke(&self, l: i64, by: &str, basis: &str) -> Result<u64, Error> {
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
        let (status, _) = self.link_row(l)?;
        if status != "Proposed" && status != "Confirmed" {
            return Err(Error::NotFound);
        }
        let tx = self.c.unchecked_transaction().map_err(st)?;
        let mut v = self.version()?;
        if status == "Confirmed" {
            let nv = i64::try_from(v + 1).map_err(st)?;
            Self::new_change(&tx, nv, by, &[])?;
            tx.execute(
                "UPDATE change SET retracts = ? WHERE version = ?",
                params![format!("link/{l}"), nv],
            )
            .map_err(st)?;
            tx.execute("UPDATE link SET retracted = ? WHERE l = ?", params![nv, l])
                .map_err(st)?;
            v = nv.unsigned_abs();
        }
        tx.execute(
            "UPDATE link SET status = 'Revoked', revoked_by = ?, revoke_basis = ? WHERE l = ?",
            params![by, basis, l],
        )
        .map_err(st)?;
        tx.commit().map_err(st)?;
        Ok(v)
    }

    /// 衝突を開く。対象は存在する接続。根拠が空なら入らない。
    pub fn conflict_open(&self, target: i64, kind: &str, basis: &str) -> Result<i64, Error> {
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
        self.link_row(target)?;
        self.c
            .execute(
                "INSERT INTO conflict(target, kind, basis, status) VALUES (?,?,?,'Open')",
                params![target, kind, basis],
            )
            .map_err(st)?;
        Ok(self.c.last_insert_rowid())
    }

    /// 個体を対象にした衝突を開く。種別が「同一性」なら、その個体を端にする接続の確定を止める。
    /// それ以外の種別（属性の食い違いなど）は接続の確定を止めない。根拠が空なら入らない。
    pub fn conflict_open_on_individual(
        &self,
        individual: &str,
        kind: &str,
        basis: &str,
    ) -> Result<i64, Error> {
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
        self.c
            .execute(
                "INSERT INTO conflict(target_ind, kind, basis, status) VALUES (?,?,?,'Open')",
                params![individual, kind, basis],
            )
            .map_err(st)?;
        Ok(self.c.last_insert_rowid())
    }

    /// 衝突を解決する。`Open` の衝突だけが対象（存在しない・解決済みは `NotFound`）。
    pub fn conflict_resolve(&self, c: i64, by: &str, basis: &str) -> Result<(), Error> {
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
        let n = self
            .c
            .execute(
                "UPDATE conflict SET status = 'Resolved', resolved_by = ?, resolution_basis = ?
                 WHERE c = ? AND status = 'Open'",
                params![by, basis, c],
            )
            .map_err(st)?;
        if n == 0 {
            return Err(Error::NotFound);
        }
        Ok(())
    }

    /// 現在の版で効いている接続から、個体の代表（辞書順で最小）を引く表を作る。
    pub fn identity_map(&self) -> Result<HashMap<String, String>, Error> {
        self.identity_map_at(None)
    }

    /// 版 `version`（`None` は現在）の時点で効いている接続（`introduced ≤ N < retracted`）だけから作る。
    pub fn identity_map_at(&self, version: Option<u64>) -> Result<HashMap<String, String>, Error> {
        let n = match version {
            Some(v) => i64::try_from(v).map_err(st)?,
            None => i64::try_from(self.version()?).map_err(st)?,
        };
        let mut q = self
            .c
            .prepare(
                "SELECT a, b FROM link WHERE introduced IS NOT NULL AND introduced <= ?1
                 AND (retracted IS NULL OR retracted > ?1)",
            )
            .map_err(st)?;
        let pairs: Vec<(String, String)> = q
            .query_map([n], |r| Ok((r.get(0)?, r.get(1)?)))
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
