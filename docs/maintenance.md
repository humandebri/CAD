# 変更時の検証と保守

## 変更範囲に応じてテストする

リポジトリ直下で `python3 scripts/test-changed.py --dry-run` を実行すると、HEAD との差分と未追跡ファイルから対象を表示します。実行するには `--dry-run` を外します。ブランチの変更を含める場合は `--base origin/main` を指定します。

Rust は変更したクレートと、それに直接・間接に依存するクレートを検証します。共通設定やスクリプトの変更は全体が対象です。ビューアの変更には型検査と単体テストを使います。公開前は `bash scripts/ci-local.sh` で画像比較と実機テストを含めて確認してください。macOS 以外では macOS 専用のテストは実行されません。

開発・テスト用の Rust ビルドは行番号を残し、外部依存のデバッグ情報を省きます。変数まで調べる際は `CARGO_PROFILE_DEV_DEBUG=2 cargo build -p cad-cli` でワークスペースのデバッグ情報を増やせます。

## 担当箇所

| 変更内容 | 主な実装 | 確認する条件 |
| --- | --- | --- |
| 操作の接続 | [main.tsx](../apps/viewer/src/main.tsx) | 図面を切り替えても別の図面の選択や結果を適用しない |
| ズーム・パン・履歴 | [canvas-navigation.ts](../apps/viewer/src/canvas-navigation.ts) | ホイールの連続操作を1回で戻せる |
| 範囲選択・作図 | [svg-selection.ts](../apps/viewer/src/svg-selection.ts)、[editor-geometry.ts](../apps/viewer/src/editor-geometry.ts) | 非表示要素を除外し、変換前の図形を変更しない |
| Undo・Redo | [drawing-history.ts](../apps/viewer/src/drawing-history.ts) | 別案件の応答は破棄し、同じ図面で世代が変わったら再読込する |
| PDF 書き出し | [pdf-export.ts](../apps/viewer/src/pdf-export.ts) | 上書きは確認後だけ行い、古い要求を再実行しない |
| AI コンテキスト | [ai_context.rs](../apps/viewer/src-tauri/src/ai_context.rs) | 正本の更新を検出し、不完全な世代を公開しない |

## CLI の仕様と実装を照合する

既定機能で `cargo build --locked -p cad-cli` を実行し、`python3 scripts/check-docs.py target/debug/cadc` で検査します。コマンドを変更したら [CLI リファレンス](cli.md) の説明も直し、同じ検査コマンドに `--write` を付けて [引数一覧](cli-usage.md) を再生成します。検査はコマンド名、使用法、長いオプション名、診断コードの文字列、件数、主要文書の相対リンクが対象です。説明文の意味はレビューで確認してください。

## 性能の変化を測る

macOS または Linux で次のコマンドを実行します。同じマシンで負荷が近い状態の結果を比較してください。

```sh
mkdir -p work
python3 scripts/performance.py > work/baseline.json
# 変更後
python3 scripts/performance.py --baseline work/baseline.json > work/current.json
```

1万本と10万本の線分を格子状に配置し、CAD 検査後に各3回、別プロセスで計測して中央値を記録します。読込、索引構築、メモリ内 PDF 生成はミリ秒、端点検索は1,000回の平均マイクロ秒、ピーク常駐メモリは MiB です。文字や複雑なブロックを多用する実図面は別途測定してください。

基準ファイルを指定した場合は各指標の50%超の悪化を失敗とします。週次・手動の [CAD maintenance](../.github/workflows/maintenance.yml) では、環境の差を考慮して絶対上限と規模による伸びを検査し、結果を `cad-performance` に保存します。絶対上限は読込・索引構築各5秒、PDF 15秒、検索100マイクロ秒、メモリ2,048 MiB です。10倍の図形数で各処理時間・メモリは25倍以内、端点検索は8倍以内が目安です。

## 依存の整理

`cargo machete crates apps/viewer/src-tauri` と TypeScript の未使用検査を CI で実行します。週次の `python3 scripts/dependency-review.py` は DXF 正式版の依存と、pnpm の強制指定を一つずつ除いた一時コピーを監査します。更新候補は GitHub Actions の警告に表示されます。実際の依存更新は DXF 往復とデスクトップ操作を検証したうえで行ってください。
