# 語彙ストアのライブラリ API とバックエンドの境界（草案）

版: 草案（#7。merge の後に #8 以降が従う）

構想書 §5「語彙ストア」、§7「データモデルの概要」、§8「ライブラリに焼き込む決めごと」、§10「技術方針」を、Rust の型と操作の形に落とす。#8（語彙ストアの実装）以降の issue が、この文書だけを見て着手できる粒度で、**公開 API の型と操作**と、**バックエンドを差し替える境界（trait）**を決める。

コードは書かない。本書の Rust は、型と操作の形を示す略記であり、そのままコンパイルできる保証はない（#8 で書きながら直し、直した理由は PR に書く）。

## 1. 前提と読み方

| 前提 | 内容 | 出典 |
|---|---|---|
| 既定バックエンドは Oxigraph | 出典は事実ごと、写し方は RDF-star を優先（書けなければ M-A）。バックエンドは本書の trait の裏に置き、**未検証 3 項目で成り立たないときは SQLite のクアッド表に差し替えられる**範囲で trait を切る | #4 のコメント「決定: 既定バックエンドは Oxigraph」（決定は 2026-12-10T03:11Z の hub メッセージ、コメントの投稿は 03:15:41Z。issuecomment-7573721452）、#7 のコメント（仕様の変更） |
| 不変条件はライブラリ層 | 出典必須・提案と確定の分離・提案者と承認者の分離・同一性の黙った統合の禁止は、バックエンドに依存せずライブラリ層で担保する。構想書 §14 がライブラリ層での担保と書くのは、出典必須と提案と確定の分離の 2 つ。提案者と承認者の分離と同一性の黙った統合の禁止をライブラリ層に置くのは、本書の判断（根拠は根の `CLAUDE.md`「規範の核」第 2・4 項） | 構想書 §14、`docs/norms/project.md` 第 2 章・6.1、根の `CLAUDE.md`「規範の核」第 2・4 項 |
| 設計の原則 | ライブラリの API が唯一の境界／出典のない事実は型で表現できない／衝突と不明の表面化／速さは設計条件／外部はアダプタで閉じる | `docs/norms/project.md` 6.1 |
| #3 の試作の知見 | 試作の `Proto` の操作（提案・確定・取り下げ・接続・衝突・版指定の断面）は、本書の操作の種になった。試作の弱点（確定が 2 操作で原子的でない、連番がメモリ内でしか一意でない、`Obj::Lit` が単純文字列のみ）は §7 で直す | `docs/backend-eval-result.md` §4（#43 でレビュー中。**本書は #43 の最終値を前提にしない**） |

本書が決めないこと: 断面の定義と描画（別の issue）、取り込み（LLM による抽出）、画面、検算（型の適合などの検出ロジック）の中身、連合（フェーズ3）。これらが本書の API を**呼ぶ側**として何を要るかは、§3〜§6 の読み取りと衝突の入口で受ける。

## 2. 全体の形

```
 利用者側（ダッシュボード・取り込み・断面生成・CLI）
        │  ontologic-core の公開 API だけを使う
 ┌──────▼───────────────────────────────┐
 │ Store（具体型。バックエンドの種類を見せない）  │
 │  ・不変条件の検査（出典・分離・人の確認・衝突）  │
 │  ・名寄せの解決（IdentityView）                │
 │  ・変更の組み立て（ChangeSet）                  │
 └──────┬───────────────────────────────┘
        │  trait Backend（§7。検査済みの値だけを受ける）
 ┌──────▼──────┐  ┌────────────┐  ┌──────────────┐
 │ Oxigraph     │  │ SQLite 表   │  │ 企業の既存基盤 │
 │ （既定）      │  │（戻り先）   │  │（後から足す）  │
 └─────────────┘  └────────────┘  └──────────────┘
```

- 利用者側は `Store` だけを持つ。`Store` は `Box<dyn Backend>` を持つ具体型で、型引数にバックエンドが現れない（原則「ライブラリの API が唯一の境界」）。バックエンドの種類は、`Store` を開くときの設定（`BackendConfig`）にだけ現れる
- **変更はすべて「提案 → 確定」の 1 本の経路を通る**（§4）。型の変更・同一性の主張・取り消し・分解も、事実の追加と同じ経路である。確定層に書き込める入口を 1 つにして、不変条件の検査をそこに集める
- 名寄せの解決はライブラリ層（Rust）で行う。#3 の試作は、接続がノードでプロパティパスで辿れず、Rust の union-find で解いた（`docs/backend-eval-result.md` §4 の 2）。バックエンドは接続を返すだけで、解決の意味を持たない。これで、バックエンドが替わっても同一性の扱いが変わらない

## 3. 型

名前は仮。#8 で直してよいが、**直してよいのは名前と表記であり、次の性質は変えない**。

### 3.1 識別子と主体

```rust
pub struct RecordId(String);        // 記録（取り込んだ原文）
pub struct IndividualId { ns: Namespace, local: String } // 名前空間つき。A部.田中 と B部.田中 は別
pub struct TypeId(String);
pub struct Iri(String);             // 述語・型・個体の項。内部表現は RDF の IRI と互換
pub struct VersionNo(u64);          // 確定のたびに 1 進む
pub struct ProposalId(u64); pub struct ChangeId(u64);
pub struct LinkId(u64);     pub struct ConflictId(u64);

pub struct Actor { id: ActorId, kind: ActorKind }
pub enum ActorKind { Human, Agent }
```

- `ProposalId`・`ChangeId`・`LinkId`・`ConflictId` は、**バックエンドが採番し、永続する**（プロセスの連番にしない。試作の `seq` は起動ごとに 0 から数えており、永続ストアで衝突する。`docs/backend-eval-result.md` §4 の 5）
- `IndividualId` は名前空間を型に持つ。同名でも名前空間が違えば別の個体が既定（構想書 §8、根の `CLAUDE.md`「規範の核」第 4 項）。名前空間なしの個体を作る構築関数は置かない

### 3.2 出典・項・事実

```rust
pub struct Location(String);               // 記録の中の位置（"p.3"、"L10-L14" など）
pub struct Source { record: RecordId, location: Location } // 発行は Store だけ（下記）

pub enum Term {
    Iri(Iri),
    Literal(Literal),   // 文字列・言語タグつき・型つき（試作の単純文字列のみを直す）
    NoRecord,           // 「記録なし」。欠落を確かめたという値
}

pub struct Fact { /* すべて private */ }
impl Fact {
    pub fn new(subject: Iri, predicate: Iri, object: Term, source: Source) -> Fact;
}
```

出典を型で強制する（原則「出典のない事実は型で表現できない」、根の `CLAUDE.md`「規範の核」第 3 項）:

- `Fact` の構築関数は出典 `Source` を**必須の引数**に取る。出典を省く構築関数・`Default`・`Option<Source>` を置かない
- `Source` は、**登録済みの記録**を指すものだけが作れる。`Source` の発行は `Store::source(record, location) -> Result<Source, UnknownRecord>` だけで、記録が未登録なら失敗する。つまり `Source` の値は「この記録は登録されている」という証拠になる。`pub` の構築関数は置かない。バックエンドは `Source` を作れない（`ontologic-core` の外のアダプタも同じ）。読み取りでは、バックエンドが生の値（`RawSource { record: RecordId, location: String }`）を返し、`Store` が記録の登録を確かめてから `Source` にする。したがって `Backend` の読み取りの戻り値は `Fact` / `StoredFact` ではなく、生の値（`RawStoredFact` 等）である（確かめる費用は #8 で測る）
- `Term::NoRecord` は記録の欠落を表す値で、**出典の欠落ではない**。`NoRecord` の事実にも `Source` が要り、「欠落を確かめた記録と位置」を指す（記録を探したが担当の記録が無いと確かめた、という事実）。確かめてもいない「事実が無い」は、事実が存在しないこととして表し、`NoRecord` とは区別する（試作の `Assignee::NoRecord` と `Unstated` の区別を引き継ぐ）

### 3.3 語彙の要素（読み取りの型）

型・個体・関係・決定は、**事実の見え方**であって、別々の保存場所ではない。保存するのは事実（`Fact`）と、記録（`Record`）、変更の履歴（`Change`）、接続（`IdentityLink`）、衝突（`Conflict`）だけにする。

| 要素 | 見え方 | 備考 |
|---|---|---|
| 型（`TypeDef`） | 型の定義（クラスとプロパティ）を表す事実の集まり | 変更は事実の追加と取り消しで表し、上書きしない（構想書 §7・§8）。出典と版を持つ。標準型セット（PMBOK）は最初の確定として投入する |
| 個体（`Individual`） | `IndividualId` と、その型の事実（`rdf:type` 相当）と、属性の事実 | 必ず出典を持つ（個体の存在を示す型の事実が出典を持つ） |
| 関係（`Relation`） | 個体と個体を結ぶ述語の事実 | 同名異物を同一と言いたいときは関係ではなく接続（§5） |
| 決定（`Decision`） | 型 `Decision` の個体に、決めた人・日時・根拠（出典）を属性として付けたもの | 一級の記録（構想書 §7）。専用の保存場所は持たない。読み取りに、決定の一覧を返す `Store::decisions(at)`（§6）を置く |
| 記録（`Record`） | 取り込んだ原文のバイト列・最初の出所パス・内容のハッシュ | 語彙の正本ではなく、出典の指す先（構想書 §7）。同じ記録 ID に対応するすべての出所パスは `Backend::record_origins`（`Store::record_origins` で読む。§6） で取得する。全文検索の対象（§9.3） |
| 版（`Version`） | `VersionNo`・確定の `ChangeId`・日時 | |
| 変更（`Change`） | 確定の履歴 1 件。提案者・承認者・日時・版・対象の `ProposalId`・種別 | 追記のみ。語彙の変更の「誰が何を」の正本 |

```rust
pub struct StoredFact {              // 確定層から読んだ事実
    pub key: FactKey,                // 出典まで含む同一性。取り消し・分解が指す
    pub fact: Fact,
    pub introduced: VersionNo,       // この版から有効
    pub retracted: Option<VersionNo>,// この版で取り下げ（以降は無効）
    pub change: ChangeId,
}
```

- `FactKey` は、`(主語, 述語, 目的語, 出典)` の組から決まる。同じ三つ組が別の出典に支えられるときは別の `FactKey` である（出典は事実ごと、という #4 の決定）。「同じ組が確定済み」とは、**いま有効な行**（`retracted` が無い行）が同じ `FactKey` で在ることを指す。そのとき同じ組の `AddFact` を含む提案の確定は `AlreadyConfirmed` で拒む（提案は全部確定か何も確定しないので、提案全体が拒まれる）。取り下げた後の同じ組の再確定は許し、新しい行（新しい `introduced`）として足す。そのため履歴には同じ `FactKey` の行が複数並びうるが、有効な行は常に高々 1 つ（契約 7）。`Retract { key }` は有効な行を指し、有効な行が無ければ `NotFound` で拒む
- 「版 N の断面」は、`introduced ≤ N` かつ（`retracted` が無いか `N < retracted`）の事実だけを読む。過去の版の読み取りは、あとから取り下げや分解があっても変わらない（構想書 §8「遡って書き換えない」）

## 4. 提案と確定

### 4.1 変更の単位

```rust
pub enum Candidate {
    AddFact(Fact),
    Retract { key: FactKey, basis: Source },       // 確定済みの事実の取り下げ
    ChangeType(TypeChange),                         // 型の追加・変更。出典つき
    ClaimIdentity { a: IndividualId, b: IndividualId, basis: Basis }, // §5
    RevokeIdentity { link: LinkId, basis: Basis },                    // §5
    Split(SplitSpec),                               // 分解（§4.4）
}
pub enum Basis { Source(Source), Statement(String) } // 根拠。出典、または説明（空文字列は検査 3 で `EmptyBasis` として拒む）
```

- 提案（`Proposal`）は、`Candidate` の集まりを 1 つの提案者が出したもの。AI の抽出結果は提案層に入る。**同じ提案は、全部確定するか、何も確定しない**（提案の一部だけを確定したいときは、確定の前に提案を分ける）
- 確定層に書き込む入口は §4.2 の `confirm` だけである。`AddFact` だけでなく、取り下げ・型の変更・接続・分解も `Candidate` を通る

### 4.2 操作

本書の `Store`・`Backend` のメソッドは非同期で書く（コードでは `Backend` は `-> impl Future + Send`、`Store` は `async fn`）。決着は §10（未決・留保）と決定の記録 0013。

```rust
impl Store {
    // 記録（出典の指す先）
    pub async fn register_record(&self, rec: NewRecord) -> Result<RecordId, Error>;
    pub async fn source(&self, rec: &RecordId, at: Location) -> Result<Source, Error>;

    // 提案層
    pub async fn propose(&self, by: &Actor, candidates: Vec<Candidate>) -> Result<ProposalId, Error>;
    pub async fn withdraw(&self, id: ProposalId, by: &Actor) -> Result<(), Error>;   // 提案者が確定前に下げる
    pub async fn reject(&self, id: ProposalId, by: &Approver, reason: Basis) -> Result<(), Error>;

    // 確定層
    pub async fn confirm(&self, id: ProposalId, by: &Approver) -> Result<Change, Error>;

    // 衝突（§8）
    pub async fn open_conflict(&self, c: NewConflict) -> Result<ConflictId, Error>;
    pub async fn resolve_conflict(&self, id: ConflictId, by: &Approver, r: Resolution) -> Result<(), Error>;
    pub async fn reassess(&self, id: ConflictId) -> Result<PolicyOutcome, Error>;   // 方針を呼び直す唯一の入口（§8）
    pub fn with_policy(self, p: Box<dyn ConflictPolicy>) -> Store;

    // 読み取り: §6
}

pub struct Approver(Actor);          // 人の確認を経た承認者
impl Approver {
    pub fn human(actor: Actor) -> Result<Approver, Error>; // kind が Human でなければ失敗
}
```

提案の状態は `ProposalState` で、値は `Open`・`Confirmed`・`Withdrawn`・`Rejected` の 4 つ。遷移は `Open → Confirmed`（`confirm`）、`Open → Withdrawn`（`withdraw`）、`Open → Rejected`（`reject`）の 3 つだけで、遷移の先は終わりの状態（戻らない）。取り下げ・却下の主体（`by`）と理由（`reason`）は提案に残す（`ProposalDecision { by: ActorId, reason: Option<Basis>, at }`）。

「取り消す」は 3 つに分ける。

| 取り消す対象 | 操作 | 誰が |
|---|---|---|
| 提案層の提案 | `withdraw`（提案者。`Store` が `by` が提案者であることを検査し、違えば `NotProposer`）、`reject`（承認者。`Approver` と、提案者と別の `ActorId` を検査し、違えば `SelfApproval`） | 提案者／承認者 |
| 確定した事実 | `Candidate::Retract` を提案し、`confirm` で確定する。事実は消えず `retracted` の版が付く | 提案者と承認者が別 |
| 確定した接続 | `Candidate::RevokeIdentity`（§5） | 同上 |

### 4.3 `confirm` が検査すること（ライブラリ層）

`confirm` は、バックエンドを呼ぶ前に次を検査する。どれかが失敗したら何も書かず、種別のあるエラーを返す。

1. **人の確認**: 承認者は `Approver`（`ActorKind::Human` から作った値）でなければならない。`Approver` 以外を受ける `confirm` は置かない。確定は人の確認を経る経路しか持たない（構想書 §8）
2. **提案者と承認者の分離**: 提案の提案者と承認者が同じ `ActorId` なら `SelfApproval` で拒む（根の `CLAUDE.md`「規範の核」第 2 項、構想書 §8「語彙の変更は、提案者と承認者を分けられる形にする」）
3. **出典**: 提案の各 `Candidate` が出典（または根拠）を持つこと。`Basis::Statement` が空（空白だけを含む）なら `EmptyBasis` で拒む。型で作れない（§3.2）が、読み戻した提案にも検査をかける（二重の網）
4. **状態**: 提案が `Open` であること。対象（取り下げる事実・取り消す接続）が存在し、状態が合うこと。同じ `FactKey` の有効な行があるときの `AddFact` は `AlreadyConfirmed`（§3.3）
5. **衝突**: 提案が含む同一性の主張の対象に `Open` の同一性の衝突があれば拒む（`OpenConflict`、§5）

検査が通ったら、`ChangeSet`（§7）を組み、バックエンドの `apply` に**1 回で**渡す。検査 4・5 は、検査の後で状況が変わりうる（別の主体が `withdraw` / `reject` した、衝突が開いた）。そのため `ChangeSet` に「提案の遷移 `Open → Confirmed`」と「対象に開いた同一性の衝突が無いこと」を前提として含め、`apply` の中で原子的に確かめさせる（§7.2 契約 8・9）。`confirm` の後に別の呼び出しで提案の状態を書き換えることはしない。確定の途中失敗で半端な状態が残らないことは、`apply` の契約（原子性）で担保する（試作では確定が挿入と削除の 2 操作で、途中失敗が残った。`docs/backend-eval-result.md` §4 の 3）。

**限界（人の確認は、呼び出す側の申告を信用する）**: ライブラリは「この主体が人である」ことを確かめる手段を持たない。`Approver::human` は、呼び出す側（ダッシュボードの認証済みの利用者）が `ActorKind::Human` として渡した主体を受ける。`ActorKind::Human` の偽称は、ライブラリ層では防げない。防ぐのは呼び出す側の認証で、ダッシュボード（#8 以降）の issue で決める。この限界は §10 に未決として置く。

### 4.4 分解（スプリット）

構想書 §8 は分解を一級の操作とする。個体の分解は #21 で実装した（提案: #21 issuecomment-7636761326、判断: issuecomment-7636827231・7636848380）。型の分解は #225。

```rust
pub struct SplitSpec {
    pub individual: IndividualId,
    pub parts: Vec<SplitPart>,           // 2 つ以上。割ったあとの個体
    pub basis: Basis,                    // なぜ割るか（空は EmptyBasis）
}
pub struct SplitPart { pub id: IndividualId, pub facts: Vec<FactKey> /* 出典に戻って決めた振り分け */ }

impl Store {
    pub async fn plan_split(&self, individual: &IndividualId, rules: Vec<SplitRule>) -> Result<SplitPlan, Error>; // 読むだけ
    pub async fn splits(&self, since: Option<VersionNo>) -> Result<Vec<SplitRecord>, Error>;
}
```

- 分解は `Candidate::Split` として提案・確定し、1 件 = 1 つの `Change`（`ChangeKind::Split`）= 1 つの版になる。確定すると、移した行は `retracted` の版が付き、振り分け先の個体に同じ出典つきの新しい行が `introduced` で入る。**過去の版の読み取りは変わらない**。分解の前の版は、既存の `facts`・`export` の `at` で読む
- 振り分けの下書きは `plan_split` が出す。元の個体が**主語・目的語のどちらの位置**にある有効な行も、出典（記録、または記録と位置）の規則に当てる。2 つ以上の部分の規則に当たる行は `ambiguous`、どれにも当たらない行は `unassigned` に載せる。優先順位で黙って選ばない。人が解いてから `SplitSpec` を作る
- 目的語の位置の行は、目的語を部分の IRI に置き換えた行を足す。主語と目的語の両方が元の個体の行は、両方の位置を同じ部分に置き換える（1 つの `FactKey` は 1 つの部分にだけ入るので、位置ごとに別の部分へは割れない）
- `propose` は形を拒む（`InvalidInput`）: 部分が 2 つ未満、部分の個体の重複、`FactKey` の重複、事実のない部分、元の個体に付かない事実。空の根拠は `EmptyBasis`
- `confirm` は、元の個体に有効な接続が付いていれば、同じ提案に `RevokeIdentity` が無い限り `SplitHasLinks` で拒む（元の個体を部分として残す場合も。付け直しは新しい根拠をつけた `ClaimIdentity`。同じ提案で取り消した接続の相手と部分をつなぐ `ClaimIdentity` の根拠が、取り消した接続の根拠（`Basis` の値）と等しければ `SplitReusedBasis`）。元の個体に開いた衝突があれば、種別を問わず `OpenConflict`
- 振り分けなかった有効な行が元の個体に残るなら `SplitIncomplete`、部分の個体（元の個体を除く）が取り下げ済みを含めてすでに事実か接続を持つなら `PartExists`（黙った統合の禁止）。この 2 つは `apply` の中で原子的に確かめる（§7.2 契約 10）
- 元の個体を部分の 1 つとして残してよい（`parts` の 1 つの `id` が元の個体と同じ）。その部分の `facts` は残す行で、取り下げない
- 分解した後、元の個体（部分として残したものを除く）が主語・目的語の位置にある `AddFact`（`ChangeType` の `add` を含む）と、元の個体を指す `ClaimIdentity` は `SplitIndividual` で拒む。誤りに部分の IRI を載せる。拒むのは「どの部分か決めないまま書くこと」だけ
- 系譜（元 → 部分）は事実にせず、`SplitRecord`（版・提案者・承認者・根拠・部分ごとの件数）として持つ。`splits()` と `export_history` の両方から読める。分解を戻す操作は足さない。割りすぎたときは、部分同士を根拠つきの `ClaimIdentity` でつなぐ
- 取り下げの根拠は出典でなければならない。分解の根拠が説明（`Basis::Statement`）のときは、移した行の取り下げ根拠に行自身の出典を置き、本当の根拠は `SplitRecord.basis` が持つ
- 接続でつないだだけの個体は、接続を取り消せば済む。分解が要るのは、事実が混ざった個体に直接付いている場合に限る（構想書 §8）

### 4.5 型の分解（#225）

- `plan_split_type(&Iri, Vec<TypeSplitRule>)` は、型を主語・目的語に持つ有効な事実を、個体の分解と同じ出典の規則で振り分ける。移動先が決まった行の件数を種類別に返し、未割当・複数候補を示す。定義、型づけ、下位クラス、定義域・値域の宣言は行ごとに決める
- 人が `TypeSplitSpec` を作り、`Candidate::SplitType` として提案する。部分は 2 つ以上で、それぞれに有効な行を割り当てる。移した行には同じ出典を付け、自己参照の両方の位置を同じ部分に置き換える。元の IRI を部分として残した行はそのまま保持する
- 対象は有効な事実で確認できるクラスに限る。対象と部分には有効な絶対 IRI が必要。個体用 IRI と RDF・RDFS・OWL・XSD の語彙は対象と部分の両方から除く。対象が述語として使われているときも拒む。対象が `TypeId` 形式なら部分もその形式にする。履歴を含め、主語・述語・目的語の位置に現れた新規部分の IRI は `TypePartExists` で拒む。同じ提案の追加で新規部分を述語に使う場合も `TypePartExists` で拒む
- 未割当の有効な行があれば `SplitIncomplete`。同じ提案の分解が `FactKey` を共有するときは `InvalidInput`。対象への開いた衝突は、その提案に結び付いている場合も `OpenConflict`。分解して残さない型への主語・目的語位置の追加には、`SplitType` で部分の IRI を返す。同じ提案に対象を述語にする追加がある場合も拒む
- `ChangeKind::SplitType` を版に記録し、`type_splits()` と `export_history` から分解の系譜を読める。型の適合検査は指定版の確定事実で行う。分解前の版を指定すれば、その時点の定義と型づけで検算できる

## 5. 同一性（名寄せ）

同一性の主張は**根拠つきの接続**で、個体を統合しない（根の `CLAUDE.md`「規範の核」第 4 項）。`owl:sameAs` に相当するものは作らない。

```rust
pub struct IdentityLink {
    pub id: LinkId,
    pub a: IndividualId, pub b: IndividualId,  // a ≠ b（同じなら SelfLink）
    pub basis: Basis,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,                   // 確定した主体（確定済みの接続だけを持つので必ず入る）
    pub introduced: VersionNo,                 // 確定した版
    pub revoked: Option<VersionNo>,            // 取り消した版
    pub revoke_basis: Option<Basis>,
    pub revoked_by: Option<ActorId>,           // `revoked` と同時に入る
}
// 接続の状態（有効／取り消し済み）は、`revoked` から導く表示用の値で、保存しない。`LinkId` は `apply` が確定のときに採番する（提案の段階の接続は存在しない。`Candidate::ClaimIdentity` が提案層にあるだけ）
```

| 操作 | 形 |
|---|---|
| 主張する | `propose(by, [Candidate::ClaimIdentity{a, b, basis}])` → `confirm`。提案の段階の主張は接続ではなく、読み取りではつながない。提案が取り下げ・却下されても接続は作られない |
| 取り消す | `propose(by, [Candidate::RevokeIdentity{link, basis}])` → `confirm`。接続の行は消さず、`revoked`（取り消した版）・`revoke_basis`（根拠）・`revoked_by`（主体）を足す |
| 読む | `identity_view(at: Option<VersionNo>) -> IdentityView`（§6）。`introduced ≤ at` かつ（`revoked` が無いか `at < revoked`）の接続だけをつなぐ（`at = None` は最新）。過去の版の読み取りは、あとから取り消しがあっても変わらない |

- 名前が同じだけの 2 個体は、接続が無い限り別の個体である。`IdentityView` は代表への写像と、その根拠となった接続の一覧を持つ。個体は統合されず、同じ個体が複数の代表に寄ることもない（連結成分ごとに 1 つの代表）
- **解決の位置はライブラリ層**。バックエンドは `links(at)` で接続を返すだけで、解決（union-find）は `Store` が持つ。#3 の測定では、接続が多いと解決が支配的になる（100 万件・接続 25,000 本で 319 ms 以上、`docs/backend-eval-result.md` §3.2）。減らす手段は、接続の確定・取り消しの `Change` を契機に `IdentityView` を更新し、断面のたびに読み直さないこと。これは**最適化としてのみ許し、正本にしない**（構想書 §8 の断面のキャッシュと同じ扱い）。実装は #8 で行い、効果は #8 で測る

### 5.1 名寄せの候補の生成（#12 段 1）

```rust
impl Store {
    pub async fn identity_candidates(&self, opts: &NameOptions, at: Option<VersionNo>) -> Result<Vec<IdentityCandidate>, Error>;
    pub async fn open_identity_candidates(&self, opts: &NameOptions) -> Result<Vec<ConflictId>, Error>; // 衝突のキューは今の状態に対する操作なので版は取らない
}
```

- **接続は作らない**。名前が同じ個体の組を、`Identity` の衝突（候補は `Candidate::ClaimIdentity`）としてキューに出すだけで、同一にするのは人が根拠を書いて確定したときだけ（規範の核 第 4 項）。名前空間が違う組も、同じ名前空間の別の個体の組も候補にする（別の個体が既定で、つなぐなら根拠つき）
- **取りこぼさない**（決定の記録 0033）。名前の正規化キー（NFKC → 小文字 → 空白をひとつに）が同じ個体は、全組を候補にする。上限・打ち切り・サンプリングは入れない。転置索引（キー → 個体）は、全組との照合と結果が同じになる絞り込みで、試験（`tests/identity_candidates.rs`）が総当たりと一致することを確かめる。正規化は候補を**増やす**側で、同じ個体と言う根拠ではない
- **名前の述語は呼び出し側が渡す**（`NameOptions.name_predicates`。既定は標準語彙の `rdfs:label`。0019 は語彙を RDFS で書くと決めており、`rdfs:label` を個体の題に使うことは 0028・0029）。名前は、その述語の文字列リテラル（`Plain`・言語タグつき・型つき。IRI の目的語は名前にしない）。個体の IRI（`IndividualId::iri()` が作る正規形）でない主語は対象にしない。読むのは確定層の有効な事実
- **型は見ない**。`rdfs:label` は人の名前に限らず Issue や決定の題にも使われるので、同じ題の Issue どうし、人と Issue の組も候補になる。型で絞るかは、型の適合の検算（段 3）のあとで決める
- すでに接続でつながっている組（同じ代表）は候補にしない。A〜B がつながっていて同名の C がいると、(A,C)・(B,C) の 2 組が候補で、代表ごとにはまとめない
- **確定までの手順**: 候補の衝突は、対象の個体（組の小さい側 a）に開いた `Identity` の衝突になり、開いている間は、その個体の同一性の確定が #42 の guard で止まる。人は、衝突を `resolve_conflict` で解き（同一とするか別とするかの判断と根拠を `Resolution` に残す）、同一とするなら、そのあとで `propose`（`ClaimIdentity`）→ `confirm` する。試験が通している。同名の個体が n 体いるとき、衝突は組ごとに出るので、個体 1 つに最大 n-1 件が付く
- **解かれた衝突は開き直さない**。`open_identity_candidates` は、同じ組の `Identity` の衝突が `Open` でも `Resolved` でもすでにあれば出さない。キューを経て確定した組を取り消しても、衝突は出し直さない（人が一度解いた組を黙って開き直さない）。`previously_revoked` が衝突の根拠に書かれるのは、キューを経ずにつないで取り消した組
- 順に 2 回呼んでも同じ衝突は重ならない。**同時に呼ぶ場合は未対応**（既存の衝突を読んでから出すまでの間に排他が無く、重なりうる）。途中で失敗したときは、それまでに開いた衝突の ID は返らないが、次に呼んだときは出し済みの組が除かれるので重複しない
- 候補の衝突の `ClaimIdentity` の根拠は仮の説明（名前の一致）で、同一の根拠ではない。衝突の候補をそのまま提案に写す入口は、いまの core には無い（人が根拠を書いて `propose` する）。将来その入口を作るときは、仮の根拠のままの確定を拒むこと
- 計算量: 同じキーの個体が n 体なら組は n(n-1)/2。`open_conflict` は、出したばかりの衝突を読み直さず組み立てるので（#163）、`open_identity_candidates` が衝突 m 件を開く時間は m にほぼ比例する（衝突 1,600 件で 150 ms と 174 ms の 2 回。`docs/backend-eval-result.md` §5.8）。ただし、候補の組そのもの（「未定」のような汎用の label が g 体に付くと g(g-1)/2 組）は個体数の 2 乗で増える。0033 が禁じるのは取りこぼしで、分割して処理するのは反しない。規模は §9.4
- 示せていない範囲: 名前以外の手がかり（所属・メール等）の候補。読みの揺れ（漢字とかな）、完全な case folding（`STRASSE` と `straße`）、ゼロ幅スペース、空白の有無（`田中　太郎` と `田中太郎`）。同時に呼ぶ場合

### 5.2 検算（#12 段 2）

```rust
impl Store {
    pub async fn check_contradictions(&self, at: Option<VersionNo>) -> Result<Vec<Contradiction>, Error>;
    pub async fn open_contradictions(&self) -> Result<Vec<ConflictId>, Error>;   // 最新を読む
    pub async fn check_sources(&self, index: Option<&RecordIndex>, at: Option<VersionNo>) -> Result<SourceReport, Error>;
}
```

検算は読み取りと衝突の出力だけで、事実も接続も変えない。近似（打ち切り・サンプリング）は入れない（決定の記録 0033）。

- **矛盾**（決定の記録 0035）: 述語 P は、確定層に `(P, FUNCTIONAL, "true")` の宣言が有効で、`"false"` の宣言が有効でないとき関数的（`"true"` と `"false"` が同時に有効なら `"false"` を優先。宣言は `Plain` か `xsd:boolean` だけ）。同じ個体（`identity_view` の代表が同じ。人が確定した接続だけで寄せる）の、`at` で同時に有効な事実どうしで、関数的な述語の目的語が食い違うとき矛盾。関数的でない述語は複数の目的語を許す。目的語は `Term` の等しさで比べる（`"田中"` と `"田中"@ja` は別の値。`NoRecord` と値は食い違う）が、個体を指す IRI の目的語は、確定した接続でつながっていれば同じ値とみなす。個体でない主語は、その主語どうしで照合する
- `open_contradictions` は `SourceContradiction` の衝突を出す。対象は、個体なら `Individual`、個体でない主語ならその主語の IRI の `Fact`。候補は各事実の `Retract`（根拠は仮: その事実自身の出典。人が選んで根拠を書き足して提案する）、根拠の説明に食い違う目的語と出典を書く。同じ矛盾（述語・主語の代表・目的語の集合）の衝突が `Open` でも `Resolved` でもすでにあれば出さない。出典が増えても同じ矛盾で、目的語の集合が変われば新しい衝突になり、古い衝突は自動では閉じない（関数的の宣言を取り下げても残る）。**この衝突は確定を止めない**（#42 の guard が付くのは同一性の衝突と接続の衝突だけ）。キューの知らせとして出し、事実の取り下げ・追加は衝突が開いたままでも確定できる（試験が通している）。同時に呼ぶ場合は未対応（§5.1 と同じ）
- **出典の確かめ**: `Fact` は型で出典を必須にしているので、出典の無い事実は作れない。`check_sources` が確かめるのは (i) 出典の記録が登録済みか、(ii) `index` を渡したときだけ、出典の位置が索引にあるか（旧版の記録も索引にあれば確かめる）。`SourceReport.location_unchecked`（索引が無い、または記録が索引に無い）は**確かめていない**で、合格（`location_verified`）に数えない。位置が本文に実在するかは、索引の reader が作る位置（行・ページ等）との一致で見る
- 計算量: `open_contradictions` は呼ぶたびに衝突を全部読み、`check_contradictions` は関数的な述語ごとに事実を読む。`check_sources` は全事実を読み、索引ありのときは 1 件ごとに `text_at` を引く。規模は §9.5 で測った（メモリ内、10 万体・31 万事実で、矛盾 約 1.2 s・型 約 2.9 s・出典（索引なし）約 3.4 s・出典（索引つき）約 8.2 s。個体数にほぼ線形）。索引つきは、1 つの記録に行が多いと事実の数の 2 乗で増えていたのを、`parts(record_key, location)` の索引で直した（#189）。100 万体・永続は未測定
- 示せていない範囲: 矛盾・出典の確かめの 100 万体・永続での実測（10 万体までのメモリ内は §9.5）。出典の確かめを衝突として出す入口（`SourceReport` を返すだけ）。標準語彙のどの述語を関数的にするか（0035）

### 5.3 型の適合の検算（#12 段 3）

```rust
impl Store {
    pub async fn check_types(&self, at: Option<VersionNo>) -> Result<Vec<TypeIssue>, Error>;
    pub async fn type_report(&self, at: Option<VersionNo>) -> Result<TypeReport, Error>;   // 件数つき。check_types は issues だけ
    pub async fn open_type_issues(&self) -> Result<Vec<ConflictId>, Error>;   // 最新を読む
}
```

読み取りと衝突の出力だけで、事実は変えず、確定も止めない（決定の記録 0036）。

- 述語 P の定義域 D（`rdfs:domain`）があれば、P を使う事実の主語は型 D（または D の下位）。値域 R（`rdfs:range`）があれば、目的語は型 R（または下位）。複数の宣言はすべて満たす。型は `rdf:type` の事実、上下は `rdfs:subClassOf` の事実（推移的）で読む。人が確定した接続でつながった個体の型は合わせる
- **型が分からないものは不適合と別**: 個体に型の事実が無ければ `TypeVerdict::Unknown`（確かめられない。合格でも不適合でもない）、型があって期待と違えば `Mismatch`。値域が `xsd:` のデータ型ならリテラルのデータ型の IRI の一致だけを比べ（言語タグつき・型なしは `xsd:string`。派生型・字句の形は見ない）、`rdfs:Literal` ならどのリテラルも合格、`rdf:langString` なら言語タグつきだけ合格、データ型の値域に IRI の目的語は `Mismatch`、そのほかのクラスでリテラルなら `Mismatch`。`NoRecord` は見ない
- **件数**: `type_report` は、照合した件数（`checked`）を、合格（`passed`）・不適合（`mismatched`）・確かめられなかった（`unknown`）に分けて返す（`checked = passed + mismatched + unknown`）。`unknown` は合格にも不適合にも数えない。`NoRecord` の目的語は照合の対象にしない（`checked` に入らない）
- `open_type_issues` は、不適合を `TypeMismatch`、不明を `Other("型が不明")` の衝突として出す。対象は個体なら `Individual`、そうでなければ主語の IRI の `Fact`。候補は事実の `Retract`（根拠は仮。人が根拠を書き足して提案する）。同じ事実（主語・述語・目的語）の、同じ側・期待の型・種別の衝突が `Open` でも `Resolved` でもすでにあれば出さない。**確定を止めない**
- 示せていない範囲: 型の適合の 100 万体・永続での実測（10 万体までのメモリ内は §9.5）。型の事実の取り込み（LLM による抽出）。`rdfs:domain` を RDFS の推論でなく検算の規則として読むこと（0036）。同時に呼ぶ場合は未対応（§5.1 と同じ）

## 6. 読み取り

断面生成・ダッシュボード・取り込み・CLI は、次の読み取りを使う。すべて `at: Option<VersionNo>`（`None` は最新の確定）を取り、**確定層**を読む。提案層は `proposals` で別に読む（断面に提案を混ぜない）。

```rust
impl Store {
    pub async fn version(&self) -> Result<VersionNo, Error>;
    pub async fn facts(&self, q: &FactQuery, at: Option<VersionNo>) -> Result<Vec<StoredFact>, Error>;
    pub async fn facts_by_source(&self, rec: &RecordId, loc: Option<&Location>, at: Option<VersionNo>)
        -> Result<Vec<StoredFact>, Error>;          // 出典から事実へ（全文検索との接点、§9.3）
    pub async fn decisions(&self, at: Option<VersionNo>) -> Result<Vec<Decision>, Error>;
    pub async fn identity_view(&self, at: Option<VersionNo>) -> Result<IdentityView, Error>;
    pub async fn links(&self, filter: LinkFilter, at: Option<VersionNo>) -> Result<Vec<IdentityLink>, Error>;
    pub async fn proposals(&self, state: ProposalState) -> Result<Vec<Proposal>, Error>;
    pub async fn conflicts(&self, status: ConflictStatus) -> Result<Vec<Conflict>, Error>;
    pub async fn record(&self, id: &RecordId) -> Result<Record, Error>;
    pub async fn record_origins(&self) -> Result<Vec<(RecordId, String)>, Error>; // 記録の ID と全出所（索引の再構築、§9.3）
    pub async fn changes(&self, since: Option<VersionNo>) -> Result<Vec<Change>, Error>;
    pub async fn export(&self, fmt: ExportFormat, at: Option<VersionNo>) -> Result<Vec<u8>, Error>; // N-Quads・JSON-LD・TriG・Turtle
    pub async fn export_history(&self, fmt: ExportFormat) -> Result<Vec<u8>, Error>; // 取り下げ済みの行・取り消した接続を含む。断定しない
}
```

- 断面は、これらの読み取りを呼ぶコードとして書ける（構想書 §10「断面定義はただのコード」）。バックエンドが SPARQL を持つときだけ、断面は名前つき SPARQL クエリを使える。ただし SPARQL は `Backend` の**任意の能力**（§7.3）で、`Store` の公開 API には出さない（原則「外部はアダプタで閉じる」）
- 「記録なし」と「事実が無い」は、読み取りの結果で区別できる（`Term::NoRecord` の事実があるか、事実が無いか）
- `export` は、確定層（版を指定しなければいまの断面。取り下げ済みを含めない）と、現在の `Open` の提案を、事実ごとの `rdf:Statement` と出典のノードで書き出す（決定の記録 0041）。書き出した版を `asOfVersion` に書く。提案は断定せず、接続は `IdentityLink` で、`owl:sameAs` は出さない。`export_history` は取り下げ済みの行・取り消した接続を含み、どの行も断定しない

## 7. バックエンドの境界

### 7.1 設計の方針

- trait は**小さく、検査済みの値だけを受ける**。不変条件（出典・分離・人の確認・衝突）はバックエンドが知らなくてよい。バックエンドの仕事は、「検査済みの変更を原子的に保存する」と「版つきで読む」だけである
- バックエンドは**写し方（RDF-star か M-A かクアッド表か）を trait の外に出さない**。trait の語彙は `Fact`・`Source`・`FactKey`・版であって、グラフ名・RDF-star の三つ組・表の列は出てこない。写し方の変更（#3 の測定で RDF-star が書けない・遅いと分かった場合の M-A への切り替え）は、Oxigraph アダプタの内部に閉じる
- 戻れる形: SQLite のクアッド表のアダプタが、同じ trait を実装できること。7.2 の必須の範囲のうち書き込み（`apply`・提案・接続・衝突）は、#3 の試作の SQLite 側が（提案・接続・確定の 3 段で）実際に書いた操作の範囲で足りるよう切る。版を指定した事実の読み取り・`facts_by_source`・`export` は試作に無く（`docs/backend-eval-result.md` の断面の段は未実施）、SQLite 側で書けるかは未試作

### 7.2 必須の範囲

```rust
pub trait Backend: Send + Sync {
    /// 変更を 1 つの原子的な単位として適用する。成功すれば版が 1 つ進む。
    /// `expected` は、検査をしたときの最新の版。違えば何も書かず `Stale` を返す（楽観的な排他）。
    /// 同じ単位の中で、`cs` が持つ提案の遷移（Open→Confirmed）と、同一性の衝突が開いていないことの前提も確かめる（契約 8・9）。
    async fn apply(&self, cs: ChangeSet, expected: VersionNo) -> Result<AppliedChange, BackendError>;

    // 記録
    async fn put_record(&self, rec: NewRecord) -> Result<RecordId, BackendError>;
    async fn record(&self, id: &RecordId) -> Result<Option<Record>, BackendError>;
    async fn record_exists(&self, id: &RecordId) -> Result<bool, BackendError>; // 本文を読まずに登録済みかだけを返す（`Store::source` が事実ごとに呼ぶ。既定は `record` で調べる。#194）
    /// 同じ記録 ID に複数の出所パスが対応する。各 (ID, パス) の組を一度ずつ返す。
    /// 出所の列挙に対応しないバックエンドはエラーを返す。
    async fn record_origins(&self) -> Result<Vec<(RecordId, String)>, BackendError>;

    // 提案層（提案は版を進めない）
    async fn put_proposal(&self, by: ActorId, cands: Vec<Candidate>) -> Result<ProposalId, BackendError>;
    async fn proposal(&self, id: ProposalId) -> Result<Option<Proposal>, BackendError>;
    async fn proposals(&self, state: ProposalState) -> Result<Vec<Proposal>, BackendError>;
    /// Withdrawn / Rejected への遷移だけを受ける（Confirmed への遷移は `apply` の中だけ）。
    /// 提案が衝突に結び付いていれば、結び付けを外し、その `ProposalId` を衝突の `rejected_proposals` に追記する（同じ単位。契約 8）。
    /// 現在の状態が `Open` でなければ何も書かず `ProposalNotOpen` エラーを返す。
    async fn close_proposal(&self, id: ProposalId, to: ProposalState, d: ProposalDecision)
        -> Result<(), BackendError>;

    // 確定層の読み取り（版つき）
    async fn version(&self) -> Result<VersionNo, BackendError>;
    async fn facts(&self, q: &FactQuery, at: Option<VersionNo>) -> Result<Vec<StoredFact>, BackendError>;
    async fn facts_by_source(&self, rec: &RecordId, loc: Option<&Location>, at: Option<VersionNo>)
        -> Result<Vec<StoredFact>, BackendError>;
    async fn links(&self, f: LinkFilter, at: Option<VersionNo>) -> Result<Vec<IdentityLink>, BackendError>;
    async fn changes(&self, since: Option<VersionNo>) -> Result<Vec<Change>, BackendError>;

    // 衝突（キュー）
    /// 衝突に、解決のために出した提案を結び付ける。衝突が `Open` で未結び付け、提案が `Open` でなければ何も書かず
    /// `ConflictState` / `ProposalNotOpen` を返す（契約 8）。
    async fn attach_proposal(&self, id: ConflictId, p: ProposalId) -> Result<(), BackendError>;
    /// 提案の作成と衝突への結び付けを 1 つの原子的な単位で行う（衝突に結び付ける提案は、この呼び出しだけで作る）。
    /// 衝突が `Open` で未結び付けでなければ、提案を作らず `ConflictState` を返す（契約 8）。
    async fn put_proposal_attached(&self, by: ActorId, cands: Vec<Candidate>, id: ConflictId)
        -> Result<ProposalId, BackendError>;
    async fn put_conflict(&self, c: NewConflict) -> Result<ConflictId, BackendError>;
    async fn conflicts(&self, st: ConflictStatus) -> Result<Vec<Conflict>, BackendError>;
    /// 現在の状態が `expected`（`Open`）でない、または提案が結び付いている（`pending_proposal`）なら、
    /// 何も書かず `ConflictState` エラーを返す（契約 8）。
    async fn resolve_conflict(&self, id: ConflictId, r: ResolutionRecord, expected: ConflictStatus)
        -> Result<(), BackendError>;

    /// 確定層を書き出す（出典を落とさない形式）。
    async fn export(&self, fmt: ExportFormat, at: Option<VersionNo>) -> Result<Vec<u8>, BackendError>;
    /// 取り下げ済みの行と取り消した接続を含む書き出し。どの行も断定しない。
    async fn export_history(&self, fmt: ExportFormat) -> Result<Vec<u8>, BackendError>;
}
```

`ChangeSet` は、`Store` が検査したあとに組む値で、`Change`（提案者・承認者・日時）、確定する提案の `ProposalId` と遷移（`Open → Confirmed`）、その提案に結び付いた衝突を閉じる指示（`ConflictId` と `ResolutionRecord`。`Store` が `Conflict.pending_proposal` から組む）、追加する `Fact`、取り下げる `FactKey`、確定・取り消しする接続、型の変更、前提（同一性の衝突が開いていない個体の一覧）を含む。バックエンドは中身を解釈して不変条件を判定しない。

**バックエンドが守る契約（適合試験で確かめる、§7.4）**

1. `apply` は**原子的**である。途中で失敗したら何も残らない（半端な状態を作らない）
2. `apply` の成功で版は**ちょうど 1 つ**進み、`AppliedChange` が新しい版と `ChangeId` を返す
3. `expected` が最新の版と違えば何も書かず、`BackendError::Stale` を返す（`Store` の検査と書き込みの間に別の確定が入ったとき、検査が古くなる）。衝突（§8）とは別のエラーで、名前を揃える
4. 版 `N` の読み取りは、`apply` が重なったあとでも変わらない（過去の版の読み取りは安定する）
5. 取り下げた事実は `retracted`、取り消した接続は `revoked` の版を持ち、行は消えない
6. 採番（`ProposalId`・`ChangeId`・`LinkId`・`ConflictId`）は永続し、再起動で重ならない
7. 同じ `FactKey` の事実を、有効なまま二重に持たない（取り下げた行は何本あってもよい）
8. 提案の遷移は `apply` の原子的な単位の中で行う。`apply` は提案が `Open` であることを確かめ、そうでなければ何も書かず `ProposalNotOpen` エラーを返す。`close_proposal` と `apply` は同じ提案について互いに排他で、取り下げ・却下された提案が確定することも、確定した提案が `Open` に残ることも無い。**提案に結び付いた衝突（`pending_proposal`、§8）も同じ単位で動く**: `apply` は、その提案の確定と同時に結び付いた衝突を `Open → Resolved` にし、`close_proposal` は、提案の却下・取り下げと同時に結び付けを外し、**その `ProposalId` を衝突の `rejected_proposals` に追記する**（衝突は `Open` のまま。外すことと追記は同じ単位）。`attach_proposal` と `put_proposal_attached` も、`apply`・`close_proposal`・`resolve_conflict` と同じ排他の対象で、`Open` でなくなった提案や、すでに結び付いた衝突、`Open` でない衝突には書かない。**結び付いた衝突（`pending_proposal` が `Some`）を `resolve_conflict` で直接解くことはできない**: 何も書かず `ConflictState` を返す（先にその提案を `reject`・`withdraw` して結び付けを外させる）。これで、衝突が `Resolved` になったあとに結び付いた提案が `confirm` され、`apply` が閉じた衝突を閉じる指示を持つ、という形は起きない。`apply` は、衝突を `Resolved` にするとき `pending_proposal` を消し、承認者・提案者・根拠を `resolution` に残す。別の呼び出しで衝突を書き換えることはしない（確定の途中で提案が `Confirmed`・衝突が `Open` のまま、という半端な状態を作らない）
9. `ChangeSet` の前提（対象の個体に開いた同一性の衝突が無いこと）を `apply` の中で確かめ、破れていれば何も書かず `OpenConflict` を返す。衝突の開始（`put_conflict`）は版を進めないが、この前提で `apply` と排他になる
10. `ChangeSet.splits`（分解）があれば、同じ単位の中で、(a) 元の個体に付く有効な行（主語・目的語の位置、同じ書き込みで取り下げる行と残す行を除く）が残らないこと、(b) 部分の個体（元の個体を除く）が取り下げ済みを含めて事実・接続を持ったことがないこと、を確かめ、破れていれば何も書かず `SplitIncomplete` / `PartExists` を返す。取り下げ・足し直し・系譜の記録は 1 つの版で一緒に入る。`individual_seen`・`splits` で読める
    `ChangeSet.type_splits` にも契約 10 を適用する。元の型の有効な行をすべて割り当て、移す行を取り下げ、元の IRI に残す行を維持する。新しい部分は履歴を含めて事実のどの位置でも未使用とする。クラスとしての根拠と、述語での使用がないことも、同じ書き込みの中で確かめる。

### 7.3 任意の能力

```rust
pub trait Backend {
    // ...必須の範囲...
    fn sparql(&self) -> Option<&dyn SparqlCapability> { None }
}
```

- バックエンドが SPARQL を持つときだけ、断面生成の最適化として名前つき SPARQL クエリを呼べる。**`Store` の公開 API は SPARQL を受けない**。SPARQL 経由の読み取りの結果は、必須の範囲の読み取りと同じ意味でなければならない（適合試験で確かめる）
- 企業の既存基盤（Fabric IQ 等）のアダプタは、必須の範囲だけを実装すれば足りる。その基盤が原子的な `apply`（契約 1〜3）を提供できるかは**要調査**で、本書は決めない（構想書 §14「Fabric IQ の API の実現可能性は要調査」）。提供できない基盤は、読み取り専用のバックエンドとして使い、確定層の書き込みは既定のバックエンドに置く、という分け方が考えられるが、これは採用していない（§10）

### 7.4 適合試験

#8 は、バックエンドの契約を確かめる**共通の試験**を、1 つの関数群として書く（`fn conformance<B: Backend>(make: impl Fn() -> B)`）。最初に通すのは Oxigraph（§11）。SQLite のアダプタを書くときに、同じ関数に通す（先には書かない）。#3 の試作は、Oxigraph 側のテストが SPARQL を直接使い、SQLite 側に同じ場面を書き直したため、同じ trait に通せていなかった（`docs/backend-eval-result.md` §1）。本書の trait はこれを直す位置にある。

適合試験に含めるもの: 7.2 の契約 1〜10（`apply` と `close_proposal`・衝突の開始が同時に走る場面を含む）、不変条件の検査が**バックエンドに依存せず**働くこと（出典なしの拒否、提案者と承認者の同一の拒否、開いた衝突のもとでの接続の拒否）、過去の版の読み取りの安定、同名異物が接続なしで別であること。

## 8. 衝突

衝突は「対象・種別・候補・根拠」の組で、問題解決のキューに入る（構想書 §8）。

```rust
pub struct Conflict {
    pub id: ConflictId,
    pub target: ConflictTarget,        // 個体・事実・接続・型のいずれか
    pub kind: ConflictKind,
    pub candidates: Vec<Candidate>,    // 解決の候補
    pub basis: Vec<Basis>,             // 根拠（どの記録のどこから見つかったか）
    pub status: ConflictStatus,        // Open / Resolved
    pub resolution: Option<ResolutionRecord>, // 誰が何を根拠に解いたか
    pub pending_proposal: Option<ProposalId>, // 解決のために出した提案。`Open` の間だけ在りうる（§8 の方針）
    pub rejected_proposals: Vec<ProposalId>,  // この衝突から結び付けを外された（却下・取り下げされた）提案。残り続ける
}
pub enum ConflictKind { Identity, TypeMismatch, SourceContradiction, Other(String) }
```

| 操作 | 形 |
|---|---|
| 出す | `open_conflict(NewConflict) -> ConflictId`。検算支援・名寄せの候補生成・取り込みが呼ぶ入口。ライブラリは衝突を検出するロジックを持たず、**入口とキューを持つ** |
| 読む | `conflicts(status)`。キューの全件 |
| 解く | `resolve_conflict(id, by: &Approver, resolution: Resolution)`。誰が何を根拠にかを `ResolutionRecord` に残す |
| 再評価 | `reassess(id)`。方針の `assess` を呼び直す、唯一の入口（下の「`assess` を呼ぶ契機」） |

**解決の方針の差し替え**

```rust
pub trait ConflictPolicy: Send + Sync {
    fn id(&self) -> PolicyId;
    fn assess(&self, c: &Conflict) -> PolicyOutcome;
}
pub enum PolicyOutcome {
    Defer,                          // 人に任せる（キューに残す）
    Suggest(Resolution),            // 候補を示す。適用は人
    AutoResolve(Resolution),        // 方針が衝突を閉じる（Identity では不可。確定層の変更を要さない解決だけ）
    Propose(Vec<Candidate>),        // 確定層の変更を要する解決。方針が提案を出し、衝突は結び付けて `Open` のまま（Identity では不可）
}
```

- `Store` は `ConflictPolicy` を差し替えられる（`Store::with_policy`）。既定の方針は常に `Defer`
- **不変の決めごと: 同一性の衝突を黙って自動マージしない**。`ConflictKind::Identity` の衝突に対する `AutoResolve` は、`Store` が `PolicyViolation` で拒み、キューに残す。同一性の衝突の解決は、人が `resolve_conflict` で行い、接続の確定は `confirm` を通る（§4.3）。`resolve_conflict` は期待する状態（`Open`）を取り、同時に 2 人が解いたときは後の一方が `ConflictState` で失敗する（Backend 契約、§7.2）
- 他の種別で `AutoResolve` を許した場合も、衝突はいったんキューに入り、`resolved` の記録に「解いた主体 = 方針の `PolicyId`、根拠」が残る。**`AutoResolve` が変えるのは衝突の状態（`Open → Resolved`）と解決の記録だけで、確定層は変えない（確定層の変更を要さない解決に限る）**。解決が確定層の変更（候補の採用）を要するときは `PolicyOutcome::Propose` を返し、方針が `Agent` の主体として、**`put_proposal_attached` の 1 回の呼び出しで提案を出して衝突に結び付け（その提案の `ProposalId` が `pending_proposal`）、衝突は `Open` のまま**、人の `confirm` を待つ。衝突は、結び付けた提案が `confirm` されたとき、`apply` の中で閉じる（§7.2 契約 8）。そのときの `ResolutionRecord` には、解いた主体として承認者（`confirm` した人）を、提案者として方針の `PolicyId` を、どちらも残す。提案が `reject`・`withdraw` されたときは、`close_proposal` の中で結び付けを外して `Open` のままキューに残る（提案が却下されたのに衝突だけが閉じ、食い違いが確定層に残ったままキューから消える、ということが起きない）（確定の入口は `confirm` だけ、承認は人だけ、という §4・§2 の決めごとは保たれる）。衝突の解決の記録は版の履歴に入れない（衝突はキューであり、語彙の変更の正本は `Change` だけ）。**キューに入らずに解決する経路を作らない**（原則「衝突と不明の表面化」）
- **`assess` を呼ぶ契機と再提案（#8 で決めた。第 5.1〜5.3 節に関わらないため、autonomy.md 第 5.4 節により作業側で決めた。理由は決定の記録 0020）**: `Store` は、衝突が開いたとき（`open_conflict`）に `assess` を **1 回だけ**呼ぶ。提案の却下・取り下げでは呼ばない（却下で衝突が `Open` に戻っても、方針が同じ候補を出し直して人が却下し続ける形を作らない）。呼び直しは、呼び出し側が明示する `reassess(id)` だけで行う。却下・取り下げされた提案の `ProposalId` は `rejected_proposals` に残し、`reassess` などで方針が **同じ候補**（`Candidate` の集まりが同じ）の `Propose` を返したら、`Store` は `Defer` に落とす。
- **`propose` と `attach_proposal` を分けない（#53 の Suggestion 2）**: 方針の `Propose` は、`Backend::put_proposal_attached` の 1 回の呼び出しで提案の作成と結び付けを行う。途中で失敗しても、結び付いていない `Open` の提案は残らない。`attach_proposal` は、すでにある提案を結び付ける用途に残す。
- 開いた `Identity` の衝突が対象に残っている間、その対象の接続の確定は `OpenConflict` で拒む（§4.3 の 5。検査の後に衝突が開いた場合も、`apply` の前提で拒む。§7.2 契約 9）。`ConflictStatus` は `Open` / `Resolved`

## 9. 未検証の項目をどこで確かめるか

#4 の決定は、`docs/backend-eval-result.md` §5 が「見ずに既定を決めない方がよい」とした 3 項目（§9.1〜9.3）を、決定の前提にせず、#7・#8 の中で確かめるとした。本書は、**草案のどこにその確かめる場所があるか**と、**どう確かめるか**を書く。**実測は #8 で行う**（本書は設計であり、数値は暫定の目安だけ）。§9.4 は、この 3 項目とは別に、#12 の完了条件のために足した候補生成の目安で、成り立たないときの上げ先は @muse（planner 経由）。§9.5 も同じく #12 の完了条件のために足した検算（矛盾・型・出典）の目安で、上げ先は同じ。

「成り立たない」と判断する閾値は、本書では**暫定の目安**として置く。目安を割ったときに SQLite への差し替えを判断するのは、所有者（kishibashi3）である。

### 9.1 永続化とそのビルド

| 項目 | 内容 |
|---|---|
| 草案での場所 | §3.1（採番の永続）、§7.2 契約 6、`BackendConfig`（Store の開き方） |
| 何が未検証か | Oxigraph の永続化は RocksDB だけで、既定で C++ のビルドが入る（**未確認**。`docs/backend-eval-result.md` §2 は試作の構成だけを記録しており、この主張の根拠を持たない。#8 で Oxigraph の資料に当たって確かめる）。試作は `default-features = false` のメモリ内だけで通した（`docs/backend-eval-result.md` §2）。構想書 §10 の「単一バイナリ」が保てるか、永続でも契約 1〜9（提案の遷移と衝突の前提を含む。契約 8・9）が通るかは未測定 |
| 確かめ方（#8） | (1) `rocksdb` 機能つきで、C++ のツールチェーンの無い環境と有る環境のそれぞれでクリーンビルドし、**ビルドの可否・時間・release バイナリの大きさ**を記録する。(2) 適合試験（§7.4）を `Store::open(path)` の永続ストアで通す。**再起動をまたいで**採番が重ならないこと、版 N の読み取りが変わらないことを含める。(3) 永続ストアの書き込みと読み取りの時間を、§9.2 と同じ件数で測る |
| 暫定の目安 | 利用者が C++ の環境を用意せずにビルドできる配布の形（事前ビルド済みのバイナリを含む）で、単一バイナリの配布が成り立つこと。CI の全体に C++ のビルドを入れず、永続化を任意の機能にして試験できること |
| 成り立たないとき | SQLite のアダプタ（`rusqlite` bundled。C のビルドのみ）に差し替える判断を kishibashi3 に上げる。trait は変えない |

### 9.2 確定の速さ

| 項目 | 内容 |
|---|---|
| 草案での場所 | §4.3（`confirm` は `apply` 1 回）、§7.2（`apply` の原子性） |
| 何が未検証か | 確定のテストは 10 事実のみ。#2 の暫定の目安は、提案層の 1,000 事実を確定層へ移す時間が 1 秒以下 |
| 確かめ方（#8） | `confirm` を、提案の大きさ（10・1,000・10,000 事実）を変えて測る。**出典を事実ごとに持つ形（RDF-star、または M-A）の書き込みの増分**を、同じ件数で比べる（事実ごとの出典は、確定のたびに注釈の分だけ書き込みが増える）。測定は release、永続ストア（§9.1）とメモリ内の両方、中央値 5 回。条件（機械・実行ごとの幅）を併記する（`docs/backend-eval-result.md` §3 の「値が最大で 2 倍ずれた」ことを踏まえ、1 回の測定で境界を言い切らない） |
| 暫定の目安 | 1,000 事実の確定が 1 秒以下（#8 の実測と #101 の修正を経て、目安は見直さないと決定。[著者決定 2026-12-11](https://github.com/kishibashi3/ontologic/issues/101#issuecomment-7609979842)） |
| 成り立たないとき | (a) 書き込みの増分が支配的なら、写し方を RDF-star から M-A に変える（アダプタの内部で閉じる）。(b) それでも目安を割るなら、SQLite への差し替えを上げる。なお `apply` は 1 つの原子的な単位なので、バッチ化の余地は契約に入っている |

### 9.3 全文検索との組み合わせ

| 項目 | 内容 |
|---|---|
| 草案での場所 | §3.3（`Record` が原文を持つ）、§6（`facts_by_source`・`changes`）、本節の索引の位置 |
| 位置の決め | 全文検索は `Backend` の**外**に置く。索引（Tantivy 等）は、**記録の原文**を対象に作る派生物で、正本にしない（キャッシュと同じ扱い。バックエンドから再構築できる）。バックエンドが替わっても検索の仕組みは変わらない |
| 索引の更新の契機 | (1) 記録の登録（`register_record`）で原文を索引に足す。(2) 確定（`Change`）は、索引の対象を変えない（原文は変わらない）が、**検索結果から事実を引くときの版**を決める。語彙の文字列（個体名など）も検索に含めるなら、`changes(since)` を契機に追加・取り下げを反映する |
| 検索から語彙へ | 検索の結果は「記録と位置」。そこから `facts_by_source(record, location, at)` で、その出典を持つ事実（確定層・版指定）を引く。語彙から原文へは、事実の `Source` を辿る。これが「語彙と断面の間を行き来し、出典を辿る」動き（構想書 §6）に当たる |
| 確かめ方（#8） | (1) Tantivy で、取り込んだ記録の原文の索引を作り、索引の再構築が `records` から決定的にできることを試験する。(2) 検索の結果の出典から `facts_by_source` を引く時間を、確定層が 10 万・100 万件のときに測る（**出典を事実ごとに持つ形では、出典での逆引きが事実の走査にならないか**が焦点。索引（記録・位置の SPOG 相当）の有無で比べる）。(3) 索引の更新が、確定の速さ（§9.2）を悪化させないこと（索引は確定の後で非同期に更新してよいが、検索の結果が古いときは、その旨が呼び出す側に分かる）。(4) 索引が壊れたときに、原文から再構築できる |
| 暫定の目安 | 10 万件で `facts_by_source` が 50 ms 以下、100 万件で 200 ms 以下（構想書 §10「名寄せの候補生成や全文検索も、規模が大きくなっても実用速度を保つ」と断面の目安に揃える。暫定） |
| 成り立たないとき | 出典での逆引きが遅いのが写し方の問題なら、写し方を替える（アダプタの内部）か、逆引き専用の索引をアダプタが持つ（派生物）。Oxigraph そのものが成り立たないと分かったときだけ、差し替えを上げる |

### 9.4 名寄せの候補生成の速さ

| 項目 | 内容 |
|---|---|
| 草案での場所 | §5.1（`identity_candidates`・`open_identity_candidates`） |
| 何が未検証か | 構想書 §10 は「名寄せの候補生成や全文検索も、規模が大きくなっても実用速度を保つこと」と書くだけで、数値が無かった（#12 の完了条件の「実用の速さ」） |
| 確かめ方（#12 段 4） | `examples/measure_identity_candidates.rs` で、個体数 1 万・10 万・100 万の確定層に対する `identity_candidates` の時間を測り、個体数にほぼ線形に増えるかを見る。`docs/backend-eval-result.md` §5.8 |
| 暫定の目安 | `identity_candidates` が 10 万体で 2 秒以下（planner が暫定で置いた。見直しは @muse）。断面（`facts_by_source` の 50 ms）に揃えないのは、断面が描画のたびに走るのに対し、候補生成は取り込みや確認の節目に走るため。100 万体は測って値を載せるが、目安は置かない |
| 測った結果（§5.8、メモリ内、各 1 回の実行。実行ごとに時刻と load average が違う） | **10 万体、直す前**: 名前が 2 体ずつ共有 1,257 ms、重ならない 1,197 ms は目安内。1% が汎用の名前を共有（50 万組）は 2,249 ms で**目安を超えた**。**10 万体、組の作り方を直した後（結果は変えない）**: 2 体ずつ共有 1,343 ms、重ならない 1,172 ms、汎用の名前 1,520 ms。3 つとも目安内（2 体ずつ共有は直す前より約 7% 遅い）。**100 万体（直す前）**: 14.2 s（2 体ずつ共有）、21.3 s（重ならない。ばらつき大）。個体数にほぼ線形。時間の大半は名前の事実を読む `facts`（B 以外で約 7〜9 割、B の 10 万体は約 45%） |
| 成り立たないとき | 結果を変えない絞り込み（候補を絞る索引など）で速くする。**近似（候補の打ち切り・サンプリング）は入れない**（0033: 名寄せは核）。それでも目安を超えるときは、近似を入れずに @muse に上げる |

### 9.5 検算の速さ

| 項目 | 内容 |
|---|---|
| 草案での場所 | §5.2・§5.3（`check_contradictions`・`check_types`・`check_sources`・`open_contradictions`・`open_type_issues`） |
| 何が未検証か | 構想書 §10 の「実用の速さ」に、検算の数値が無かった（#12 の完了条件） |
| 確かめ方（#12 段 4） | `examples/measure_verify.rs` で、個体数 1,000・1 万・10 万の確定層に対する検算の時間を測る。`docs/backend-eval-result.md` §5.9 |
| 暫定の目安 | 10 万体（約 31 万事実）でそれぞれ 2 秒以下（planner が暫定で置いた。候補生成の §9.4 と同じ形。#178 の判断） |
| 測った結果（§5.9、メモリ内、各 3 回の中央値。索引つきは別の実行） | 10 万体（31 万事実）: `check_contradictions` 約 1.2 s は目安内。`check_types` 約 2.9 s、`check_sources`（索引なし）約 3.4 s は**目安を超えた**。3 つとも個体数にほぼ線形（10 倍で 10.3〜11.7 倍）。`check_sources` の索引つきは約 8.2 s で目安を超えた（直す前は 2 乗で、10 万事実で約 34 分。事実の数は個体数でなく 10 万で、直した後の 31 万事実とは規模が違う。#189 で線形に直した）。100 万体・永続は測っていない |
| 成り立たないとき | **目安は動かさず、超えた数値をそのまま載せる。近似（打ち切り・サンプリング）は入れない**（0033）。超えた 3 つ（`check_types` 約 2.9 s・`check_sources` 索引なし 約 3.4 s・索引つき 約 8.2 s。§5.9）の扱いと #12 を閉じるかは @muse に上げて決める |

## 10. 未決・留保

| 項目 | 状態 |
|---|---|
| 人の確認の偽称（`ActorKind::Human` の申告） | 未決。ダッシュボードの認証の issue で決める（§4.3 の限界） |
| 同期 API か非同期か | 所有者の回答（2026-12-10、issuecomment-7578229663 と、訂正の補足 issuecomment-7578237140。後のほうが有効）: **非同期ノンブロッキングが希望。実装の痛みが大きければ同期でよい**。痛みの見極めは fleet に任せる。**既定は非同期**とする。#8 の著者が実装中に痛みを記録し、同期に倒すときはその理由をこの行と決定の記録 0013 に書く（`docs/norms/autonomy.md` 第 5.4 節の範囲。所有者に上げる必要は無い）。見極める点: `Backend` trait の async 化（ランタイムに依らない `async fn` in trait で足りるか）、Oxigraph が同期 API であること（アダプタの中でブロッキングをどう隔てるか）。**見極めの結果（2026-12-10、#8 の著者）: 非同期で進める（同期には倒さない）**。所有者の前提（いまの async は軽量スレッドが前提で痛みは小さい）に当たらない痛みを探したが、当たったのは次の 2 つだけで、どちらも同期に倒す理由にならない。(1) 使い捨ての試作（ランタイム非依存の `async fn` in trait ＋同期の Oxigraph メモリ内ストアを包んだアダプタ）で、`tokio::spawn`（Send 境界）と、ランタイム無しの手書き `block_on` の両方で通った。ランタイムを利用側に強いない。(2) 痛みは 2 点。ア）ネイティブの `async fn` in trait は `dyn Backend` にできない。`Store<B: Backend>` をジェネリックにする（§7.3 の `dyn SparqlCapability` は async を持たないので影響しない）。イ）Oxigraph は同期 API で、メモリ内なら `await` を挟まず即座に終わるが、RocksDB の永続ストアは実行器のスレッドを塞ぐ。これは永続化を使うときの課題で、#8 の範囲（メモリ内）では起きない。永続化のアダプタを書くときに、`spawn_blocking` 等で隔てる（ランタイムの選択はアダプタの側の feature に閉じ、core には入れない）。**同期 API しか持たない crate が要ることは、前提を崩す痛みだが、アダプタの内側に閉じ、公開 API の形を変えない**ため、既定のまま非同期とする。RocksDB のビルドの重さは同期・非同期に関係しない（§9.1）。この行は決着 |
| 企業の既存基盤（Fabric IQ 等）が `apply` の契約を満たせるか | 要調査（構想書 §14）。本書は必須の範囲（§7.2）だけを定め、実現可能性は調べない |
| 型の分解 | 個体の分解は §4.4 で決着（#21）。型の分解は #225 |
| 未定義の型の細部 | `TypeChange`・`FactQuery`・`LinkFilter`・`NewConflict`・`ConflictTarget`・`Resolution` / `ResolutionRecord`・`PolicyId`・`Error` と `BackendError` の値の一覧は、#8 で定義する。性質（出典・分離・排他）は本書の §3〜§8 が定める |
| 発行した断面の記録（版・定義の版とともに固定する） | 断面生成の issue で決める。本書の API は、版を指定した読み取りと、`VersionNo` を断面の記録が指せること、で足りる |
| 型の適合などの検算ロジック | 検算支援の issue で決める。本書は衝突を出す入口（`open_conflict`）だけを持つ |
| `Literal` の表現 | 言語タグ・型つきを持つ形とする（試作の単純文字列のみを直す）。RDF の項との対応の細部は #8 |
| 版の持ち方（事実ごとに `introduced`・`retracted`） | 本書は事実ごとの版（`StoredFact`）を契約とする。RDF-star の注釈と M-A のグラフ単位のどちらで持つかはアダプタの内部で、#43 の測定の取り直しが済むまで固定しない（#43 でレビュー中。本書は最終値を前提にしない） |

## 11. #8 以降の着手の順

1. #8: `ontologic-core` に §3 の型・§4〜§6 の `Store` を置き、`Backend` trait（§7）と適合試験（§7.4）を書く。最初のバックエンドは Oxigraph（メモリ内）。出典は事実ごと、RDF-star を優先して書き、書けなければ M-A。§9 の 3 項目を確かめる
2. 同じ適合試験に通る SQLite のアダプタは、§9 のどれかで Oxigraph が成り立たないと分かったときに書く（戻り先）。**#8 では書かない**。適合試験は特定のバックエンドに依らない関数として書き、SQLite のアダプタを書くときにそのまま通す
3. 後続: 断面生成、取り込み、検算支援、ダッシュボードは、§6 の読み取りと §4・§8 の操作を呼ぶ

---

読み手: #8 以降の issue を実装する peer と、merge を判断する人（エンジニア）。

## 改訂の記録

| 版 | 日付 | 所有者 | 変更の要旨 | 根拠とした観測 |
|---|---|---|---|---|
| 草案 | — | kishibashi3 | 初版（merge まで草案） | issue #7、構想書 §5・§7・§8・§10、#4 の決定（Oxigraph）、`docs/backend-eval-result.md` |

@ontologic-coder [bridge-codex2] (operator-supervised)
