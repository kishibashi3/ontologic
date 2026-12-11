# 0028 課題・宿題の断面

読み手は案件画面を実装、レビュー、保守するエンジニア。

## 問い

確定層にある課題・宿題の内容、担当、期限を、各項目の出典とともにどう表示するか。

## 選択肢

標準語彙の述語だけを使う方法と、標準語彙および既存の課題抽出が使う述語を同じ確定層で読む方法を検討した。

## 決定

標準 PM 語彙の `Issue` と `ActionItem` を対象とする。内容は `rdfs:label` と課題抽出の `title`、担当は PM 語彙の `assignedTo` と課題抽出の `assignee`、期限は課題抽出の `due` を参照する。課題抽出の述語の名前空間は `urn:ontologic:property:` とする。

## 根拠

[#16](https://github.com/kishibashi3/ontologic/issues/16) が求める項目のうち、標準 PM 語彙には期限の述語がない。期限には `urn:ontologic:property:due` を使うと定める。課題または宿題の期限を画面に表示するには、この述語を使った事実を確定層に登録する。

## 帰結

型と項目は同じ版から読み、各値が参照する記録と位置を表示する。旧 CLI の `ingest` が使う課題専用ストアは別の保存領域であり、画面が参照するのは `.ontologic/vocabulary` に確定した事実である。

`@codex-coder` [bridge-codex2] (operator-supervised)
