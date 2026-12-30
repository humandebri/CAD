# CLI リファレンス（`cadc` 全 35 サブコマンド・`cad-audit`）

必須引数とオプションは自動生成した [CLI 引数一覧](cli-usage.md) で確認できます。

概要・クイックスタートは [README](../README.md)、文書一覧は [ドキュメント案内](README.md) を参照してください。

以下は既定のビルドを対象にしています。`--no-default-features` でビルドすると、`analyze-massing`、`generate --analysis-out`、投影・日影・天空率の生成リクエストは利用できません。

すべての `cadc` コマンドはリポジトリルートから `cargo run -p cad-cli -- <SUBCOMMAND>` で実行します。

## 1. 正本検査・整形・描画・直接編集支援

| サブコマンド | 用途と主なオプション |
| --- | --- |
| `check` | 正本（`--target cad`）または JWW v600 出力互換性（`--target jww-v600 --drawing NAME`）を厳格検査し JSON レポートを出力 |
| `format` | 図面・ブロック・コメント NDJSON の既知浮動小数点値を小数第 3 位へ正規化（整数型フィールド・未知フィールド・改行・コメントバインディング・ε 境界の有効図形は保持） |
| `render` | 指定図面・レイアウト（`--drawing NAME --layout LAYOUT`）を正規 SVG へ描画 |
| `source-schema` | Rust 正本モデル型からエディタ/検証用 JSON Schema 一式を `--out DIR` に生成 |
| `source-coordinates` | 保存座標範囲・インポート縮尺根拠・用紙縮尺を読み取り専用で JSON 報告 |
| `draft-source` | 反復配置・壁面展開などの要求 JSON から永続 ID 付きの検査済み NDJSON 候補を生成（正本は直接書き換えない） |
| `generate` | 作図補助・文字一括編集（`--text-replace` / `--text-style` / `--text-edit`）・2.5D 解析（`--analysis-out`）のリビジョン拘束付き編集要求 JSON を生成 |
| `edit` | 編集要求 JSON のプレビュー出力、または `--apply` による CAS リビジョン検査付き原子適用 |
| `sheet-viewports` | 1 シート上の混在縮尺ビューポート設定のプレビュー（`--preview-svg`）および `--apply --expected-plan HASH` による適用 |
| `measure` | 図面または指定エンティティの長さ・面積（`--area-mode sum\|union`、`--curve-tolerance-mm`）を `json` / `csv` で計測 |
| `analyze-massing` | CAD プロジェクトを変更せず単独 JSON 条件ファイルから 2.5D 投影・日影・天空率を計算 |

## 2. 出図セット・PDF・境界形式（JWW / JWS / DXF）

| サブコマンド | 用途と主なオプション |
| --- | --- |
| `export-pdf` | 指定図面・レイアウトを PDF 出力（既存ファイル上書きは `--force` 必須） |
| `export-set` | 複数図面または `--page DRAWING@LAYOUT` 順の連番 SVG、複数ページ結合 `set.pdf`、任意の `--jww`（`--strict`）、`--preview-png`（`--preview-dpi 36..300` と `index.html` ギャラリー）、および `manifest.json` を新規ディレクトリへ一括出力 |
| `verify-export-set` | `export-set` 出力ディレクトリの完了マニフェストと全ファイルの BLAKE3 ハッシュを検証 |
| `inspect-jww` | インポートせずに `.jww` ファイルのバージョン・レコード構成・互換性を JSON 検査 |
| `import-jww` | `.jww` を新規 Schema `0.3` プロジェクトへ取り込み（既定はブロック定義保持、`--flatten` で展開） |
| `export-jww` | 指定図面を JWW v600 へ出力（来歴自動判定、`--strict` で近似拒否、`--preserve` で来歴必須、`--report` で互換レポート保存） |
| `extract-original-jww` | `interop/jww/` に保全されたインポート元 JWW をハッシュ検証の上でバイト完全抽出 |
| `import-jws` | 検証済み JWS（351 / 420 / 600）を明示 `--coordinate-scale` 付きで新規プロジェクトへ変換し互換レポートを保存 |
| `copy-jws` | JWS 部品を明示 `--coordinate-scale` 付きでポータブル部品 `.cadpart.json` へ変換し互換レポートを保存 |
| `import-dxf` | 平面 ASCII DXF（無単位時は `--unit-mm` 指定）を新規検査済みプロジェクトへ変換し互換レポートを保存 |
| `export-dxf` | 指定図面をモデル空間 R2013 DXF へ出力し互換レポートを保存（`--strict` で近似・レイアウト欠落を拒否） |

## 3. 部品クリップボード・Git ネイティブ連携・レビューバンドル

| サブコマンド | 用途と主なオプション |
| --- | --- |
| `copy-entities` | 選択図形と依存定義・参照寸法ポリシー（`--dimensions include-references\|detach-external\|reject-external`）を指定基点で `.cadpart.json` に保存 |
| `paste-entities` | `.cadpart.json` を貼付点 `--at`・回転 `--rotation-deg`・均等倍率 `--scale` でプレビューし、`--apply --expected-plan HASH` で ID 再採番・定義衝突改名付き貼付 |
| `list-parts` | 部品フォルダ内の `.cadpart.json` / `.jws` を読み取り専用・ページング付きで検査しサムネイル SVG 情報を一覧出力 |
| `diff` | 2 つのプロジェクトディレクトリ間を永続エンティティ ID と設定差分で比較（`--format json\|svg`） |
| `git-diff` | チェックアウト不要で任意の Git リビジョン（コミット / `index` / `worktree`）間を意味差分比較 |
| `git-stage` | 指定エンティティと依存定義だけを選択した検査済み Git index 候補をプレビューし、plan hash 照合でステージ適用 |
| `git-commit` | ステージ済み index 全体とパッチを検査・プレビューし、`--apply --expected-plan HASH --without-hooks` で署名/フックなしコミットを作成 |
| `git-merge-plan` | 3-way エンティティマージ候補と競合レポートを新規ディレクトリへ出力（元プロジェクトは不変） |
| `git-merge-apply` | クリーンなフィールド単位 3-way マージを Undo 可能な作業ツリー更新としてプレビュー・適用（ブランチ merge や stage は行わない） |
| `entity-history` | 指定エンティティ ID の変更履歴と意味依存の変化を first-parent Git 履歴に沿って追跡 |
| `entity-blame` | 正規化エンティティフィールドごとの最終変更コミット・作成者・値を特定（履歴不完全時は `reliable=false` を明示） |
| `review-bundle` | 2 つの Git リビジョン間の全図面・全レイアウト PDF/SVG、意味差分 SVG、設定スナップショット、コメント版評価、CAD/JWW 検査レポートを一括凍結出力 |
| `verify-review-bundle` | `review-bundle` ディレクトリのマニフェストと成果物ハッシュ整合性を検証 |

## 4. 外部対応台帳による建築検査 CLI（`cad-audit`）

CAD 本体のスキーマに建築オブジェクトを持ち込まず、外部台帳（`cad-plan-audit/1`）と照合して壁・部屋・設備・開口・片開き扉の干渉や通路・据付有効寸法を静的に検査し、未適用の開口移動修正候補・設備表・建具寸法模式図を生成します。詳細は **[CADの外で行う建築検査](plan-audit.md)** を参照してください。

```bash
cargo run -p cad-plan-audit -- <PROJECT> --ledger <LEDGER.json> --out <NEW_REPORT_DIR> --proposals
```
