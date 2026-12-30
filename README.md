# CAD

Jw_cad 風の 2D 建築作図を、人間とコーディングエージェントの双方が安全に直接編集・厳格検査・意味差分比較・レビューできるよう再設計した Git ネイティブ CAD ツール群です。

![2D CAD SVG/PDF Output Preview](docs/assets/preview-2d-cad.png)

> **主な特徴**: Rust 製コアとトランザクション編集エンジン · AI が直接編集可能な NDJSON / TOML 正本（[`SOURCE_FORMAT.md`](SOURCE_FORMAT.md)） · 厳格チェッカー（全 87 診断コード）と永続 ID ベースの意味付き Git 差分 · Jw_cad（`JWW` / `JWS`）および平面 `DXF` の境界入出力 · スタイル保持 SVG / M+ 1p フォントサブセット埋め込み PDF 直接出力 · 設計判断の記録（[`ADR.md`](ADR.md)）

作図ガイド、正本編集契約、互換性検証記録、実装計画の一覧は **[ドキュメント案内 (`docs/README.md`)](docs/README.md)** を参照してください。エージェント向けの直接編集・検証規則は **[`AGENTS.md`](AGENTS.md)** に定義されています。

## 目次

1. [現在のフェーズと正本契約](#現在のフェーズと正本契約)
2. [クイックスタート](#クイックスタート)
3. [リポジトリ構成](#リポジトリ構成)
4. [作図・編集ワークフロー](#作図編集ワークフロー)
5. [デスクトップアプリ（Tauri / macOS）](#デスクトップアプリtauri--macos)
6. [CLI リファレンス（`cadc` 全 35 サブコマンド・`cad-audit`）](#cli-リファレンスcadc-全-35-サブコマンドcad-audit)
7. [境界形式と出力仕様（JWW / JWS / DXF / PDF）](#境界形式と出力仕様jww--jws--dxf--pdf)
8. [Git ネイティブ連携・部品クリップボード・レビューバンドル](#git-ネイティブ連携部品クリップボードレビューバンドル)
9. [検証ゲートとプロパティベース不変条件テスト](#検証ゲートとプロパティベース不変条件テスト)
10. [チェッカー診断コード一覧（全 87 コード）](#チェッカー診断コード一覧全-87-コード)
11. [対象外（Out of Scope）](#対象外out-of-scope)

---

## 現在のフェーズと正本契約

現在のワークスペースは **Schema `0.3`** を唯一の正本フォーマットとして使用します。旧スキーマの読み込み・自動移行・フォールバックは提供しません。リポジトリ同梱サンプル（`examples/`）および JWW / JWS / DXF インポートはすべて Schema `0.3` プロジェクトを生成します。

- **編集可能な正本パス**: `cad.project.toml`、`rules/*.toml`、`drawings/*/layouts.toml`、`drawings/*/entities.ndjson`、`blocks/*/definition.toml`、`blocks/*/entities.ndjson`
- **アプリ管理データ**: `comments/*.ndjson`（正本の一部ですが AI の直接編集対象外）
- **非編集領域**: `interop/`（JWW 原本・来歴マニフェスト）、`build/`、`.cad-history/`、`.cad-recovery/`、および生成された SVG / PDF / JWW / DXF / PNG

---

## クイックスタート

### CLI による基本フロー（MVP Flow）

1. `examples/house-small/drawings/plan_1f/entities.ndjson` を編集します（既存図形の `id` は維持）。
2. 数値正規化:
   ```bash
   cargo run -p cad-cli -- format examples/house-small
   ```
3. 正本厳格検査:
   ```bash
   cargo run -p cad-cli -- check examples/house-small --target cad --format json --out examples/house-small/build/check.json
   ```
4. SVG 描画:
   ```bash
   cargo run -p cad-cli -- render examples/house-small --format svg --out examples/house-small/build/plan_1f.svg
   ```
5. PDF 出力:
   ```bash
   cargo run -p cad-cli -- export-pdf examples/house-small --drawing plan_1f --out examples/house-small/build/plan_1f.pdf
   ```
6. 意味差分（JSON / 重ね合わせ SVG）出力:
   ```bash
   cargo run -p cad-cli -- diff examples/house-small examples/house-small-modified --format json --out examples/house-small/build/diff.json
   cargo run -p cad-cli -- diff examples/house-small examples/house-small-modified --format svg --out examples/house-small/build/plan_1f.diff.svg
   ```
7. ブラウザビューアまたは Tauri デスクトップアプリの起動:
   ```bash
   pnpm --dir apps/viewer dev           # http://127.0.0.1:5173/
   pnpm --dir apps/viewer desktop:dev   # Tauri デスクトップアプリ（macOS）
   ```

---

## リポジトリ構成

```text
crates/
  cad-model          # Schema 0.3 型定義・正本ローダ・スタイル解決・寸法評価・JSON Schema 生成
  cad-check          # 正本および JWW v600 出力互換性の厳格チェッカー
  cad-render-svg     # 正規 SVG レンダラ（シートビューポート・メタデータ付与）
  cad-render-pdf     # 直接 PDF レンダラ（M+ 1p CID サブセットフォント埋め込み・ベジェ曲線）
  cad-diff           # 永続エンティティ ID と設定ファイルの型付き意味差分・重ね合わせ SVG
  cad-git            # チェックアウト不要の Git スナップショット・選択 stage・commit・3-way merge・blame
  cad-toolkit        # 作図生成・文字一括編集・計測・2.5D 日影/天空計算・クリップボード・部品一覧
  cad-exchange       # 平面 ASCII DXF 入出力と安全な成果物パス検証
  cad-jww-codec      # JWW バイナリヘッダ・クラス PID・エンティティ/ブロックデコーダ & v600 エンコーダ
  cad-import-jww     # JWW / JWS インポータと原本・レコード来歴保全
  cad-export-jww     # JWW v600 preserve / best-effort / strict エクスポータ
  cad-edit           # CAS リビジョン検査・原子交換・履歴（Undo/Redo）・リカバリ・スナップ索引
  cad-cli            # `cadc` コマンドラインツール（全 35 サブコマンド）
  cad-plan-audit     # `cad-audit` 外部対応台帳ベースの建築干渉検査・修正候補生成 CLI
apps/
  viewer             # Preact / Vite フロントエンド + Tauri (`cad-desktop`) macOS バックエンド
examples/
  cad-acceptance     # 2D CAD 受入検査用プロジェクト
  direct-edit-guide  # 直接編集スキーマ・全 12 エンティティ網羅サンプル
  house-small        # 標準サンプルプロジェクト
  house-small-modified # 差分比較用サンプルプロジェクト
  jww-fixtures       # ハッシュ固定 JWW 互換性検証コーパス
docs/                # 機能別ガイド・互換性証拠・検証記録
plans/               # 実装計画（001–011）と進捗管理
scripts/             # 環境セットアップ・ローカル CI ゲート・スキーマ検証スクリプト
.agents/skills/      # エージェント用スキル（cad-drafting / cad-review / cad-drawing-check）
```

個別の作図案件は `drawing-projects/`、納品物は `output/`（いずれも Git 管理外）に配置し、リポジトリ共通フィクスチャ（`examples/`）と分離します。エージェントによる作図には [`cad-drafting`](.agents/skills/cad-drafting/SKILL.md)、版間レビューには [`cad-review`](.agents/skills/cad-review/SKILL.md)、建築図面の現状チェックには [`cad-drawing-check`](.agents/skills/cad-drawing-check/SKILL.md) を使用します。

---

## 作図・編集ワークフロー

### 基本作図・変形コマンド

ツールバーおよびコマンドバーから、線・ポリライン・長方形（`rectangle`）・円・円弧・楕円・文字・寸法・点の作成に加え、`endpoint`・`stretch`・`scale`・`fillet`・`chamfer`・`rectangular_array`・トリム・伸縮・複線（オフセット）・回転・鏡映を利用できます。

- **フィレット / 面取り**: 2 本の直線を選択し、残す側を指定します。
- **ストレッチ (`stretch`)**: 選択矩形の 2 頂点、基点、移動先を指定し、矩形内の線分/ポリライン頂点または完全に含まれる他図形のみを移動します（非表示・ロック層は除外）。
- **拡大縮小 (`scale`)**: 基点と正の有限倍率で選択図形を均等変換します。半径・寸法オフセット・ブロック/ハッチ/点の個別倍率は追従し、紙上単位の共有文字・線種スタイルは維持されます。
- **属性取得**: 選択図形のレイヤ・ペン・文字/寸法スタイル・塗りを後続作図へ引き継ぎます（図形コピーやファイル書き込みは発生しません）。
- **コマンドバー入力**: コマンド名のほか、`x,y`（絶対座標）、`@dx,dy`（相対座標）、`@distance<angle`（極座標）を受け付けます。`Enter` / `Apply` で確定、`Esc` で取消、`Backspace` で直前点取消、待機中の `Enter` / `Space` で直前の作図コマンドを繰り返します（削除や出力は繰り返しません）。

### 文字検索・一括置換・計算文字列・接円・建築補助ツール

- **文字検索・一括編集**: アクティブ図面または選択図形の注記文字列を大文字小文字区別でリテラル検索し、置換文字列・文字スタイル・書字方向（横書き / 縦書き `vertical_upright`）をプレビューして一括適用します（寸法ラベルとブロック内部は対象外）。詳細は [注記の縦書き](docs/annotation-writing.md) を参照してください。
- **計算文字列 (`calculated_text`)**: `+`, `-`, `*`, `/`, 括弧、指数表記による有限 `f64` 四則演算を評価し、小数桁（0–12 桁）と接頭辞・接尾辞付きの注記を生成します（ゼロ除算やオーバーフローは拒否。数式依存は保持しません）。
- **二線接円・外部点接線・分割点・二線・中心線・ベジェ近似**: Building tools および `cadc generate` からプレビュー付きの一括編集トランザクションとして生成できます。
- **2.5D 投影・日影・水平天空図 (`analyze-massing` / `generate --analysis-out`)**: 柱状体モデルからアクソメ投影、平坦地日影図、水平天空図を計算し、計算条件・結果・正本リビジョンを外部 JSON レポートに保存します（法規適合判定は行いません）。詳細は [2.5D投影・日影・水平天空](docs/massing-calculations.md) を参照してください。

### 参照寸法・ブロック・ハッチング・混在縮尺シート・計測

- **固定寸法と参照寸法**: 同一図面または同一ブロック内の図形特徴点（端点、ポリライン頂点・線分中点、円弧/楕円の始点・終点・中点・中心・象限点 0–3・半径点）を参照でき、元の図形編集に自動追従します。直線・水平・垂直・連段・累進・角度・半径・直径寸法を共通評価器で処理します。参照先が削除・曖昧化する編集では固定座標への解除（detach）または削除の明示選択を求め、外部編集による参照切れはチェッカーエラーとして検出します。
- **ブロック編集**: 選択図形と基点からブロック定義を作成し、ブロックエディタ内でプリミティブを追加・編集して全配置へ反映、または別定義として複製できます。配置時は回転・正の均等倍率・X/Y 鏡映に対応します。
- **ハッチング**: `pattern` は `solid`・`parallel`・`cross` のみを受け付け、`fill` には `rules/styles.toml` で定義された色 ID が必須です。複数ループは偶奇規則（even-odd）で処理し、線ハッチは 1 系統あたり最大 20,000 本の上限を超えると描画・出力を停止します。閉領域ピックにも対応します（隙間は自動補完しません）。
- **一枚内の混在縮尺 (`sheet-viewports`)**: モデル座標を変更せず、用紙 mm 単位の配置・クリップ領域・個別縮尺・レイヤフィルタを持つ複数ビューポートを 1 枚の SVG / PDF シート上に構成できます（JWW 出力では未検証のためブロックされます）。詳細は [一枚内の混在縮尺](docs/sheet-viewports.md) を参照してください。
- **幾何計測 (`measure`)**: 長さ合計と面積（単純合計 `sum` または重なりを除いた `union`、曲線の多角形近似公差と面積誤差推定付き）を JSON / CSV で出力し、未対応図形は明示除外して報告します。

直接編集用の JSON Schema 生成・座標系確認・反復作図ヘルパーは [直接編集の作図支援](docs/direct-edit.md) を参照してください。受入図面の確認状況は [2D CAD受入図面](docs/cad-acceptance.md)、Jw_cad との機能差分析は [Jw_cadとの差とGit連携の候補](docs/jwcad-gap-analysis.md) にまとめられています。

---

## デスクトップアプリ（Tauri / macOS）

デスクトップアプリは HTTP サーバを立てず、Tauri `invoke` コマンドから Rust クレートを直接呼び出します。

```bash
pnpm --dir apps/viewer desktop:dev
pnpm --dir apps/viewer desktop:build   # target/release/bundle/macos/ に arm64 バンドルを生成
```

- **プロジェクト作成・図面管理**: `New Project`（A3 / A4、縦 / 横、縮尺 1:20 / 1:50 / 1:100 / 1:200、既定は A3 横 1:100）、空白図面追加、ID 再採番付きの図面複製に対応します。既存フォルダは上書きしません。
- **ネイティブファイル監視と自動レビュー**: 正本 TOML / NDJSON の変更を 250ms デバウンスで検知し、検査・SVG 描画・`HEAD vs working tree` 意味差分を自動再実行します（`build/` や `.git/` は監視対象外）。一時的な構文エラー時は直前の正常 SVG とズーム・選択状態を維持します。
- **Jw_cad 風レイヤワークスペースとナビゲーション**: レイヤグループの展開・検索・使用中フィルタ・表示/非表示・ロック・単独表示（Isolate / Restore Visibility）を備え、`rules/layers.toml` のバイト単位リビジョン検査付きで即時保存します。画面表示は用紙全体 `100%` から最大 `4096x` ズームまで対応し、Jw_cad 風の左右ボタン同時操作ジェスチャおよびトラックパッド用 `Zoom Area` / `Previous View` を提供します（ズーム中も画面線幅は一定ピクセルを維持）。
- **スナップと選択**: 端点・中点・交点・中心・象限・最近点・垂線スナップ（画面 10px 公差、`F3` 切替、`F8` 直交、`Shift` 一時解除）および `Shift` ドラッグによる窓選択（左→右）/ 交差選択（右→左）を備えます。
- **原子交換・履歴・リカバリ**: すべての編集は `entities.ndjson` 等の BLAKE3 リビジョンを検証し、OS の原子交換（atomic exchange）で置換します。競合やクラッシュ時の曖昧状態は全候補バイト列を `build/.cad-recovery/` に保全して fail-closed で停止します。Undo / Redo 履歴は `build/.cad-history/` に最大 100 世代保存され、改行コード・末尾改行・パーミッションを含めて復元します。
- **AI コンテキスト・印刷プレビュー・コメント**: 選択図形の AI コンテキストを `build/ai-context/` に JSON / Markdown ペアとして世代管理出力し、`build/ai-context-current.json` を原子更新します。印刷プレビューは PDF 出力と同一の検査済み PDF バイト列をファイル未生成のまま PDF.js でキャンバス描画します。コメントは `open` / `resolved` 状態管理に加え、作成時点の図形と正規化正本ハッシュへの不変バインディングを記録します。

---

## CLI リファレンス（`cadc` 全 35 サブコマンド・`cad-audit`）

すべての `cadc` コマンドは `cargo run -p cad-cli -- <SUBCOMMAND>` で実行します。

### 1. 正本検査・整形・描画・直接編集支援

| サブコマンド | 用途と主なオプション |
| --- | --- |
| `check` | 正本（`--target cad`）または JWW v600 出力互換性（`--target jww-v600 --drawing NAME`）を厳格検査し JSON レポートを出力 |
| `format` | 図面・ブロック・コメント NDJSON の既知浮動小数点値を小数第 3 位へ正規化（整数型フィールド・未知フィールド・改行・コメントバインディングは保持） |
| `render` | 指定図面・レイアウト（`--drawing NAME --layout LAYOUT`）を正規 SVG へ描画 |
| `source-schema` | Rust 正本モデル型からエディタ/検証用 JSON Schema 一式を `--out DIR` に生成 |
| `source-coordinates` | 保存座標範囲・インポート縮尺根拠・用紙縮尺を読み取り専用で JSON 報告 |
| `draft-source` | 反復配置・壁面展開などの要求 JSON から永続 ID 付きの検査済み NDJSON 候補を生成（正本は直接書き換えない） |
| `generate` | 作図補助・文字一括編集（`--text-replace` / `--text-style` / `--text-edit`）・2.5D 解析（`--analysis-out`）のリビジョン拘束付き編集要求 JSON を生成 |
| `edit` | 編集要求 JSON のプレビュー出力、または `--apply` による CAS リビジョン検査付き原子適用 |
| `sheet-viewports` | 1 シート上の混在縮尺ビューポート設定のプレビュー（`--preview-svg`）および `--apply --expected-plan HASH` による適用 |
| `measure` | 図面または指定エンティティの長さ・面積（`--area-mode sum\|union`、`--curve-tolerance-mm`）を `json` / `csv` で計測 |
| `analyze-massing` | CAD プロジェクトを変更せず単独 JSON 条件ファイルから 2.5D 投影・日影・天空率を計算 |

### 2. 出図セット・PDF・境界形式（JWW / JWS / DXF）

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

### 3. 部品クリップボード・Git ネイティブ連携・レビューバンドル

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

### 4. 外部対応台帳による建築検査 CLI（`cad-audit`）

CAD 本体のスキーマに建築オブジェクトを持ち込まず、外部台帳（`cad-plan-audit/1`）と照合して壁・部屋・設備・開口・片開き扉の干渉や通路・据付有効寸法を静的に検査し、未適用の開口移動修正候補・設備表・建具寸法模式図を生成します。詳細は **[CADの外で行う建築検査 (`docs/plan-audit.md`)](docs/plan-audit.md)** を参照してください。

```bash
cargo run -p cad-plan-audit -- <PROJECT> --ledger <LEDGER.json> --out <NEW_REPORT_DIR> --proposals
```

---

## 境界形式と出力仕様（JWW / JWS / DXF / PDF）

### JWW v600 境界コーデックと来歴保全

- **インポート**: 線・円・円弧・楕円・楕円弧・文字・寸法・点・多角形ソリッド・曲線ソリッド・ブロック・レイヤ/グループ・ペン色・線種・表示/印刷パレット・印刷線幅・用紙・縮尺を取り込みます。原本バイト列と BLAKE3 / SHA-256 ハッシュを `interop/jww/` に保存し、1 対 1 対応が成立する v600 ファイルでは `records.ndjson` にレコード単位の来歴を記録します（未知クラスや未対応バージョンは読み取り専用保全プロジェクトとして取り込み、原本抽出のみを許可します）。ブロック展開上限は 250,000 エンティティ / 1,000,000 ステップで、超過時は切り詰めず失敗させます。
- **エクスポート**: 来歴は自動検出されます。関連正本が未変更なら原本 JWW をバイト完全一致で出力し、互換編集後は原ヘッダと未編集レコードを保持したまま変更図形を v600 レコードへ置換します。通常の `export-jww` は best-effort（ポリラインや線ハッチの線分展開、縦書き単文字展開、フォント代替などを互換 JSON レポートに記録）で、`--strict` 指定時はすべての近似・展開・文字置換をブロッカーとして出力を拒否します。互換性の根拠は [`examples/jww-fixtures/manifest.json`](examples/jww-fixtures/manifest.json) のハッシュ固定コーパスと再インポート意味比較に基づきます。

### JWS 部品取り込みと平面 DXF 交換

- **JWS**: 検証済みの 351 / 420 / 600 形式に対応し、`--coordinate-scale`（例: 1/100 紙面座標なら `100`）を明示してプロジェクトまたは `.cadpart.json` に変換します。未知クラス・末尾余剰バイト・再帰ブロック・欠落図形は出力をブロックし、レポートを保持します（詳細は [JWS取り込みの検証範囲](docs/jws-compatibility.md)）。
- **DXF**: 平面 ASCII DXF の取り込みと R2013 モデル空間 mm 出力に対応します。非平面（3D）・ペーパー空間・未知レコード・フィット文字は黙って落とさずブロックし、上/中/下揃え文字のベースライン変換近似などはすべて必須の JSON レポートへ記録します。

### PDF 直接レンダリング

アクティブ（または指定）レイアウトの用紙・向き・縮尺・原点・余白・印刷領域に従い、表示かつ印刷可能（`visible && printable`）なレイヤのみを原子出力します。円・円弧・楕円は 3 次ベジェ曲線で滑らかに出力し、SVG と同一の `cad-model` スタイル解決（印刷色 `print_rgb`・物理線幅・破線・塗り・文字寸法スタイル）を共有します。日本語テキストは OFL ライセンスの **M+ 1p** TrueType フォントを決定的にサブセット化し、`ToUnicode` CMap 付き CIDFontType2 として埋め込むため、閲覧環境のインストールフォントに依存せず表示・テキスト抽出が可能です。

---

## Git ネイティブ連携・部品クリップボード・レビューバンドル

- **チェックアウト不要の Git 比較・選択ステージ・コミット・3-way マージ**: コミット・index・作業ツリーを直接凍結して比較します。`git-stage` は選択図形と依存定義を含む index 候補全体を CAD 検査してからロック付きで更新します。`git-commit` は prepared reference transaction を用いてブランチロック保持下で確認済みツリーをコミットします（フック・署名は実行せず push も行いません）。`git-merge-apply` は共通 base・作業中・incoming コミットのフィールド単位マージを検査し、一括 Undo/Redo 可能な作業ツリー変更として適用します。
- **ポータブル部品クリップボード (`cad-clipboard/1`)**: 選択図形を別図面・別プロジェクトへコピー＆ペーストでき、新 ID 採番・共有ブロックの独立取り込み・同名で内容が異なるレイヤ/ペン/スタイルの自動改名を行います（上限 64 MiB、図形 10 万件、ブロック 1 万件）。90 度単位回転時の水平/垂直参照寸法の測定軸交換に対応し、任意角回転による意図しない寸法変化はブロックします。
- **CI レビューバンドル**: GitHub Actions の手動ワークフロー（**CAD source review**）または `bash scripts/cad-review-ci.sh`（環境変数 `CAD_REVIEW_PROJECT`, `CAD_REVIEW_BASE`, `CAD_REVIEW_HEAD`, `CAD_REVIEW_OUT`）により、検査失敗時もレポートを保持する完全なレビュー成果物一式を生成できます。

---

## 検証ゲートとプロパティベース不変条件テスト

初回チェックアウト時は `scripts/ci-bootstrap.sh` を 1 回実行してフロントエンド依存と Chromium を導入します。日常の再現可能なローカル CI ゲートは以下です（パッケージ追加や追跡フィクスチャの書き換えを行わず、実行前後で追跡/未追跡ファイル一覧が不変であることも検証します）。

```bash
scripts/ci-local.sh
```

個別の検証コマンド:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo check -p cad-desktop --no-default-features
pnpm --dir apps/viewer typecheck
pnpm --dir apps/viewer build
pnpm --dir apps/viewer test:unit
pnpm --dir apps/viewer test:e2e
pnpm --dir apps/viewer desktop:smoke
pnpm --dir apps/viewer desktop:e2e   # macOS 実ファイル埋め込み WebDriver ゲート
git diff --check
```

### プロパティベーステスト（`proptest`）による不変条件検証

単体テスト・`insta` インラインスナップショット・E2E テストに加え、`proptest` によるランダム入力で以下の数学的・システム的不変条件を継続検証しています。

- **幾何交差・自己交差オラクル同値性 (`cad-check`)**: スタック高速経路と R-tree 空間索引経路の一致、ユークリッド距離オラクルとの一致、対称性・剛体変換（平行移動・90° 回転・座標軸反転）不変性、折り返しスパイク閉路や 4 点リボン型（自己交差）ソリッドの確実な拒否。
- **境界変換の代数的性質 (`cad-import-jww`, `cad-exchange`)**: 凸四角形ソリッド全 24 頂点順列の正規化面積不変性、DXF 垂直文字位置合わせの回転・鏡映に対するベースライン変換可換性。
- **外接矩形の厳密性・トランザクション編集・出力全域性 (`cad-cli`)**: 回転楕円弧・扇形/環状 `CurveSolid`・寸法のタイト BBox 包含性と始終点反転対称性、`cadc format` のべき等性と整数型フィールド/ブロック/コメントバインディング保全、CAS リビジョン競合時の fail-closed と Undo/Redo バイト完全復元、`cad-check` 合格プロジェクトに対する SVG / PDF レンダラの全域性（パニック・エラーなし）、意味差分の反射律・対称律、クリップボード 90° 回転時の寸法軸交換。

---

## チェッカー診断コード一覧（全 87 コード）

`cad-check` が発行する全診断コードの一覧です。`--target cad` のエラーは常に完了阻害要因（ブロッカー）であり、`--target jww-v600` の警告は JWW 出力時の図形展開・スタイル近似・文字置換を明示します。

### 形式・スキーマ・セキュリティ（`format.*`, `security.*`, `project.*`）

- `format.missing_file` — 必須の正本ファイルまたはディレクトリが欠落・読込不能
- `format.invalid_toml` — TOML 設定ファイルの構文または型エラー（未知フィールドを含む）
- `format.invalid_ndjson` — NDJSON 行の JSON 構文またはエンティティスキーマ不一致
- `format.empty_ndjson_line` — NDJSON 内の空行・空白のみの行
- `format.unsupported_schema` — `schema_version` が `"0.3"` 以外
- `format.invalid_entity_id` — `ent_<26文字ULID>` 形式でない不正なエンティティ ID
- `format.invalid_jww_preservation` — `interop/jww/` の来歴マニフェストまたは原本/レコードハッシュ不整合
- `security.unsafe_source_path` — 正本ルート配下のシンボリックリンクまたは不正パス
- `project.missing_drawing` — プロジェクトに図面が 1 つも存在しない

### 参照整合性（`reference.*`）

- `reference.duplicate_id` — 図面・ブロック横断でのエンティティ ID 重複
- `reference.undefined_active_layer` — `active_layer` が未定義レイヤを参照
- `reference.undefined_layer` — エンティティが未定義レイヤを参照
- `reference.undefined_layer_group` — レイヤが未定義レイヤグループを参照
- `reference.undefined_color` — レイヤが未定義カラーを参照
- `reference.undefined_line_type` — レイヤが未定義線種を参照
- `reference.undefined_pen` — エンティティが未定義ペンを参照
- `reference.undefined_pen_color` — ペン定義が未定義カラーを参照
- `reference.undefined_pen_line_type` — ペン定義が未定義線種を参照
- `reference.undefined_text_style` — 文字エンティティが未定義文字スタイルを参照
- `reference.undefined_dimension_style` — 寸法エンティティが未定義寸法スタイルを参照
- `reference.undefined_dimension_text_style` — 寸法スタイルが未定義文字スタイルを参照
- `reference.undefined_fill` — ソリッド/曲線ソリッドが未定義の塗りカラーを参照
- `reference.undefined_block` — `block_ref` が未定義ブロックを参照
- `reference.block_cycle` — ブロック定義の循環参照（またはネスト深さ上限超過）

### レイヤ・ペン・スタイル・レイアウト・文字・寸法・ハッチ（`layer.*`, `pen.*`, `style.*`, `layout.*`, `text.*`, `dimension.*`, `hatch.*`）

- `layer.invalid_line_width` — レイヤ線幅が非有限または 0 以下
- `layer.non_print_annotation` — 文字または寸法が非印刷レイヤ（`printable = false`）に配置されている
- `layer_group.invalid_scale_denominator` — レイヤグループの縮尺分母が非有限または 0 以下
- `pen.invalid_line_width` — ペンの線幅が非有限または 0 以下
- `style.invalid_rgb` — `rgb` が `#RRGGBB` 16 進形式でない
- `style.invalid_print_rgb` — `print_rgb` が `#RRGGBB` 16 進形式でない
- `style.invalid_print_width` — `print_width` が非有限または 0 以下
- `style.invalid_dash` — 線種の `dash` 配列に非有限または 0 以下の値が含まれる
- `style.invalid_text_style` — 文字スタイルのフォント名空欄、または高さ・幅・字間が不正
- `style.invalid_dimension_style` — 寸法スタイルの矢印サイズ・補助線間隔・単位が不正
- `layout.missing` — 図面にレイアウトが 1 つも定義されていない
- `layout.undefined_active` — `active_layout` が未定義レイアウト名を参照
- `layout.invalid_paper` — 用紙サイズが `A0`〜`A4` 以外
- `layout.invalid_scale` — 縮尺文字列が正の有限比（`1/100` または `1:100`）でない
- `layout.invalid_range` — 原点・余白・`plot_area` が非有限または順序不正
- `layout.margins_exhaust_paper` — 余白の合計が用紙幅または高さを使い切っている
- `layout.invalid_viewports` — シートビューポートの名前・参照図面・縮尺・用紙内矩形・レイヤ指定が不正
- `text.invalid_upright_control` — 縦書き文字（`vertical_upright`）に LF 以外の制御文字が含まれる
- `text.invalid_upright_extent` — 縦書き文字の配置範囲が非有限座標になる
- `dimension.invalid_reference` — 参照寸法の参照先欠落、スコープ不一致、特徴点不正、または評価値ゼロ/非有限
- `hatch.invalid` — ハッチの `pattern`・`fill`・ループ点数・ピッチ・20,000 本展開上限違反

### 幾何妥当性（`geometry.*`）

- `geometry.invalid_bbox` — エンティティから有限の外接矩形（BBox）を計算できない
- `geometry.non_finite` — 回転角・オフセット・ループ座標などに `NaN` / `Infinity` が含まれる
- `geometry.zero_length` — 線分長が `0.001mm` 以下、ポリライン点数不足、または長さゼロ線分を含む
- `geometry.tiny_gap` — ポリラインに `1mm` 未満の微小線分が含まれる
- `geometry.open_closed_polyline` — `closed = true` のポリラインの終点が始点（`0.001mm` 以内）に戻っていない
- `geometry.self_intersection` — ポリラインの非隣接線分交差、または隣接線分の 180° 折り返し重なり
- `geometry.invalid_arc` — 円弧の半径が `0.001mm` 以下、または角度スパンが `(0°, 360°]` 外
- `geometry.invalid_circle` — 円の半径が `0.001mm` 以下
- `geometry.invalid_ellipse` — 楕円半径が `0.001mm` 以下、または角度スパンが `(0°, 360°]` 外
- `geometry.invalid_point` — 点の `scale` が非有限または 0 以下
- `geometry.invalid_solid` — ソリッドの頂点数が 3〜4 点の範囲外
- `geometry.degenerate_solid` — ソリッドの面積縮退、または 4 点の自己交差（リボン形状）
- `geometry.invalid_curve_solid` — 曲線ソリッドの半径・扁平率・角度スパン・内径パラメータ `solid_param` が不正
- `geometry.zero_dimension` — 固定寸法の測定 2 点が一致（`0.001mm` 以下）
- `geometry.invalid_block_scale` — ブロック参照の `scale` が非有限または 0 以下
- `geometry.invalid_hatch_scale` — ハッチの `scale`（ピッチ）が `0.001mm` 以下または非有限
- `geometry.empty_hatch` — ハッチに境界ループが存在しない
- `geometry.invalid_hatch_loop` — ハッチ境界ループの頂点数が 3 点未満
- `geometry.degenerate_hatch` — ハッチ境界ループの囲む面積がゼロ（縮退）
- `geometry.hatch_self_intersection` — ハッチ境界ループが自己交差している

### JWW v600 ターゲット互換性診断（`jww.*`）

- **エラー（ブロッカー）**:
  - `jww.drawing_required` — 複数図面プロジェクトで `--drawing` が指定されていない
  - `jww.drawing_not_found` — 指定または来歴記録された図面が見つからない
  - `jww.preservation_drawing_mismatch` — 来歴マニフェストの図面名と対象図面が不一致
  - `jww.exact_only_source_changed` — 安全なレコード対応がない `exact_only` インポートに対して正本が編集された
  - `jww.sheet_viewports_unsupported` — シートビューポートを含むレイアウトは JWW 出力非対応
  - `jww.layer_group_limit` — レイヤグループ数が JWW v600 上限（16）を超過
  - `jww.layer_limit` — 1 グループ内のレイヤ数が JWW v600 上限（16）を超過
  - `jww.record_limit` — トップレベル展開後レコード数が JWW v600 上限（65,534）を超過
  - `jww.block_record_limit` — ブロック内展開後レコード数が JWW v600 上限（65,534）を超過
- **警告（best-effort 時はレポート記録、`--strict` 時は出力拒否）**:
  - `jww.layout_orientation_approximated` — JWW v600 に独立した用紙向きフラグがないため近似
  - `jww.polyline_expanded` — ポリラインを個別線分レコードへ展開
  - `jww.hatch_loops_approximated` — 複数ループの塗りハッチを独立ソリッド多角形として出力
  - `jww.hatch_pattern_expanded` — `parallel` / `cross` ハッチを偶奇クリップ済み線分群へ展開
  - `jww.dimension_geometry_expanded` — 参照寸法を評価済みの線・円弧・文字レコードへ展開
  - `jww.dimension_style_approximated` — 寸法スタイル属性を JWW v600 フィールドで近似
  - `jww.upright_text_expanded` — 縦書き注記（`vertical_upright`）を単文字水平レコード群へ展開
  - `jww.mirrored_text_approximated` — 鏡映文字（`mirror_y` / `text_mirror_y`）を非鏡映として出力
  - `jww.font_substituted` — `MS Gothic` 以外のフォントを JWW v600 出力時に `MS Gothic` へ代替
  - `jww.unencodable_text_replaced` — CP932（Shift_JIS）で表現できない文字が置換される
  - `jww.stroke_color_approximated` — 線色を最も近い JWW 対応ペン色へ近似
  - `jww.line_type_approximated` — 線種を JWW 実線へ近似
  - `jww.line_width_clamped` — 線幅が JWW v600 フィールド上限を超えるためクランプ

---

## 対象外（Out of Scope）

- DWG 入出力、および完全な DXF / SXF ラウンドトリップ互換性
- BIM / 3D モデリング / パラメトリック幾何拘束 / 法規自動適合認定
- QCAD 統合プラグイン（別リポジトリ境界）
- `cadc serve` などの常駐 HTTP サーバ API
- アプリ内 LLM 実行・API キー管理・クラウド同期・チーム権限管理
- JWW 再インポートをまたいだエンティティ ID 維持、および任意編集後の無劣化 JWW ラウンドトリップ保証
