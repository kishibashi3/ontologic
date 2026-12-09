# 自律の範囲とセキュリティの fleet での割り当て（層 2）

`docs/norms/autonomy.md` と `docs/norms/security.md`（層 1）を、kishibashi3 の agent-hub fleet で運用するときの割り当て。fleet 全体の運用は `fleet/README.md` に書く。

| 項目 | 内容 |
|---|---|
| 版 | v1（草案。所有者が main に入れる merge で承認した時点で v1 とする） |
| 所有者 | kishibashi3 |
| 準拠先 | `docs/norms/autonomy.md` v1、`docs/norms/security.md` v1、`fleet/README.md` v1 |

## 層 1 と権限の段階の対応

| `docs/norms/autonomy.md` | `fleet/README.md` の段階 | 送り先 |
|---|---|---|
| 第 3 章・第 4 章（進めてよい作業） | L0 | 送らない。結果を issue か PR に書く |
| 第 5.4 節（規範に答えが無い判断）、`docs/roles/coder.md`「確認が要る変更」、この repo 以外への書き込み | L1 | @planner に送る。@planner が @muse に上げる |
| 第 5.1 節（戻せない操作）、第 5.2 節（権限の緩和）、第 5.3 節（所有者が決める事項） | L2 | issue か PR に問いを書き、@planner に知らせる。@planner が @muse 経由で kishibashi3 に上げる |

- 所有者の判断は、kishibashi3 本人か、kishibashi3 の判断を取り次いだ @muse が、対象の issue か PR のコメントで残す。DM の GO は記録にしない
- @planner と @muse は、上がってきた問いのうち記録から引ける事実と、第 5.1 節〜第 5.3 節に関わらない判断を、自分で答えて返す。kishibashi3 に上げるのは残りだけで、`docs/norms/autonomy.md` 第 6 章の形（1 件ずつ、選択肢・基準・推奨・止まっている作業）にそろえてから上げる

## 席の権限設定

`docs/norms/security.md` 第 5 章の「読める範囲と送れる範囲」を、席の起動時の権限設定で効かせる。書いただけでは、AI の読み方しか縛らない。

| 席 | 打てないコマンド（設定で禁じる） | 送れる所 |
|---|---|---|
| @ontologic-coder | `gh pr merge`、`git push origin main`、`git push --force`、`cargo publish`、`gh release create`、`gh repo edit`、`gh secret` | この repo の作業用 branch への push、この repo の issue・PR へのコメント、fleet の hub の DM |

- 設定の置き場所と書き方は、席を起動する @operator が持つ。この表を変えるときは、表の変更を先に本書に入れる（緩める向きは kishibashi3 の承認が要る）
- **現状の不足**: fleet の席は同じ GitHub アカウントを共有しており、token の範囲をこの repo に絞れていない。絞れるまで、この repo 以外への書き込みは L1 とする

## 公開の repo への書き込みの検査

`docs/norms/security.md` 第 3 章の「公開の repo に書かないもの」は、頼むだけでは止まらない。push の前に機械で引く検査を置く。

- 検査が引く語のうち、仕事の案件名・顧客名・人名の一覧は公開の repo に置けない。一覧は fleet の端末の repo の外に置き、検査はその一覧を読む
- 検査の実装は #25 で行う。実装されるまでは、席が push の前に自分の差分を確かめる

---

読み手: この repo を fleet で開発する席、その席を手配し権限を設定する人（エンジニア）。
