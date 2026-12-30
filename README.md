# CAD

Jw_cad 風の 2D 建築作図を、**人間と AI エージェントの双方がテキスト正本（TOML + NDJSON）を直接編集し、厳格検査・SVG/PDF 出力・Git 意味差分レビューできる**ように設計したローカル完結型の CAD ツール群です。

![2D CAD SVG/PDF Output Preview](docs/assets/preview-2d-cad.png)

## システム全体像

このリポジトリは、バイナリの CAD ファイルを直接編集する代わりに、**設定を TOML・図形を NDJSON（1 行 1 図形）**として管理する **Schema `0.3` 正本**を中心に据えています。`JWW` / `JWS` / `DXF` はすべて「取り込み・書き出し境界」として扱います。

```text
  新規作図 / JWW・JWS・DXF 取り込み（境界）
                    │
                    ▼
     正本（TOML = 設定・レイヤ / NDJSON = 図形）
           ▲                 ▲
     GUI（Desktop）      CLI / AI 直接編集
           └───────┬─────────┘
                   ▼
          厳格チェッカー（全 87 コード）
                   │
        ┌──────────┴──────────┐
        ▼                     ▼
  SVG / PDF / JWW / DXF    Git 意味差分・レビュー
```

- **詳細ドキュメント入口**: [ドキュメント案内 (`docs/README.md`)](docs/README.md) · [正本フォーマット (`SOURCE_FORMAT.md`)](SOURCE_FORMAT.md) · [CLI 全 35 コマンド (`docs/cli.md`)](docs/cli.md) · [診断コード全 87 種 (`docs/diagnostics.md`)](docs/diagnostics.md) · [エージェント作業規則 (`AGENTS.md`)](AGENTS.md) · [設計判断 (`ADR.md`)](ADR.md)

## 目次

1. [クイックスタート（目的別 3 ルート）](#クイックスタート目的別-3-ルート)
2. [アーキテクチャとリポジトリ構成](#アーキテクチャとリポジトリ構成)
3. [正本契約（Schema 0.3）](#正本契約schema-03)
4. [主な機能](#主な機能)
5. [検証ゲートと不変条件テスト](#検証ゲートと不変条件テスト)
6. [対象外（Out of Scope）](#対象外out-of-scope)

---

## クイックスタート（目的別 3 ルート）

**前提環境**: Rust `1.97.1` 以上（CLI・検査・描画のみなら Rust だけで動作します）。ビューア・デスクトップアプリを使う場合は Node.js `24.22.1` 以上の 24 系 + `pnpm 11` を用意し、初回に `scripts/ci-bootstrap.sh` を 1 回実行してください。

DXF の読み書きには、日時処理を `time` に移行した [dxf-rs の開発元コミット](https://github.com/ixmilia/dxf-rs/commit/b5babf8612cdbf5c840385dddb31355a46421d36) を固定して使っています。初回ビルド時は GitHub への接続が必要です。

### 1. まずサンプルを検査・表示してみる（最短・無編集）

```bash
# 同梱サンプルの厳格検査と SVG / PDF 出力
cargo run -p cad-cli -- check examples/house-small --target cad --format json --out -
cargo run -p cad-cli -- render examples/house-small --format svg --out examples/house-small/build/plan_1f.svg
cargo run -p cad-cli -- export-pdf examples/house-small --drawing plan_1f --out examples/house-small/build/plan_1f.pdf
```

生成された `examples/house-small/build/plan_1f.svg` や `plan_1f.pdf` を開くと、スタイル・日本語フォント込みの出力結果を確認できます。

### 2. GUI（ブラウザ / macOS デスクトップアプリ）で作図・閲覧する

```bash
pnpm --dir apps/viewer dev           # ブラウザビューア (http://127.0.0.1:5173/)
pnpm --dir apps/viewer desktop:dev   # Tauri デスクトップアプリ（macOS・HTTP サーバ不要）
```

投影・日影・天空率の計算は既定で有効です。画面だけ簡素化するには `VITE_CAD_MASSING=0 pnpm --dir apps/viewer desktop:dev` で起動します。計算処理そのものを省く場合は、次のように Rust の既定機能も無効にします。

```bash
# CLI から建築解析を除外
cargo build --locked -p cad-cli --no-default-features
# macOS アプリの画面と Rust 側の両方から建築解析を除外
VITE_CAD_MASSING=0 pnpm --dir apps/viewer exec tauri build -- --no-default-features
```

この構成でも通常の作図・面積計測・図面出力は利用できます。既定構成に戻すときは環境変数と `--no-default-features` を外して再ビルドしてください。

### 3. CLI・AI で正本を直接編集し、意味差分を比較する

```bash
# 1. examples/house-small/drawings/plan_1f/entities.ndjson を編集（既存図形の id は維持）
# 2. 数値正規化と厳格検査
cargo run -p cad-cli -- format examples/house-small
cargo run -p cad-cli -- check examples/house-small --target cad --format json --out examples/house-small/build/check.json
# 3. 永続エンティティ ID ベースの意味差分（JSON / 重ね合わせ SVG）
cargo run -p cad-cli -- diff examples/house-small examples/house-small-modified --format json --out examples/house-small/build/diff.json
cargo run -p cad-cli -- diff examples/house-small examples/house-small-modified --format svg --out examples/house-small/build/plan_1f.diff.svg
```

すべての `cadc` サブコマンド（全 35 種）と建築検査 CLI `cad-audit` の一覧は **[CLI リファレンス (`docs/cli.md`)](docs/cli.md)** を参照してください。

---

## アーキテクチャとリポジトリ構成

ワークスペースは責務ごとに次の 6 層へ分離されています。

1. **正本モデル層 (`cad-model`)**: Schema `0.3` 型定義、設定・図形ローダ、スタイル解決、参照寸法評価、JSON Schema 生成
2. **厳格検査層 (`cad-check`, `cad-plan-audit`)**: 正本・JWW v600 互換性の静的検査（全 87 コード・`rayon` 並列検査対応）と、外部台帳ベースの建築干渉検査
3. **編集・履歴層 (`cad-edit`)**: BLAKE3 CAS リビジョン検証、OS 原子交換、Undo/Redo 履歴（最大 100 世代）、障害リカバリ、R-tree 空間スナップ
4. **描画・出力層 (`cad-render-svg`, `cad-render-pdf`)**: 共通スタイル解決による SVG 描画と、M+ 1p CID サブセット埋め込み PDF 直接出力（複数ページ並列対応）
5. **境界形式層 (`cad-jww-codec`, `cad-import-jww`, `cad-export-jww`, `cad-exchange`)**: JWW v600 / JWS / 平面 DXF の入出力と原本・レコード来歴保全
6. **差分・Git・ツール・UI 層 (`cad-diff`, `cad-git`, `cad-toolkit`, `cad-cli`, `apps/viewer`)**: 意味差分、チェックアウト不要の Git 選択ステージ/3-way マージ、作図補助・計測・2.5D 日影/天空計算、CLI、Tauri デスクトップ UI

```text
crates/
  cad-model          # Schema 0.3 型定義・ローダ・スタイル解決・寸法評価・JSON Schema 生成
  cad-check          # 正本・JWW v600 互換性チェッカー（全 87 診断コード）
  cad-render-svg     # 正規 SVG レンダラ（混在縮尺ビューポート・メタデータ付与）
  cad-render-pdf     # 直接 PDF レンダラ（M+ 1p サブセット埋め込み・ベジェ曲線）
  cad-diff           # 永続エンティティ ID・設定の意味差分と重ね合わせ SVG
  cad-git            # チェックアウト不要の Git 差分・選択 stage・commit・3-way merge・blame
  cad-toolkit        # 作図生成・文字一括編集・計測・2.5D 日影/天空・クリップボード・部品一覧
  cad-exchange       # 平面 ASCII DXF 入出力と安全な成果物パス検証
  cad-jww-codec      # JWW バイナリデコーダ & v600 エンコーダ
  cad-import-jww     # JWW / JWS インポータと原本・レコード来歴保全
  cad-export-jww     # JWW v600 preserve / best-effort / strict エクスポータ
  cad-edit           # CAS 原子編集・履歴（Undo/Redo）・リカバリ・R-tree スナップ
  cad-cli            # `cadc` CLI（全 35 サブコマンド）
  cad-plan-audit     # `cad-audit` 外部対応台帳ベースの建築干渉検査 CLI
apps/viewer          # Preact / Vite フロントエンド + Tauri (`cad-desktop`) macOS バックエンド
examples/            # 共通サンプル（house-small / direct-edit-guide / cad-acceptance / jww-fixtures）
docs/                # 機能別ガイド・CLI/診断リファレンス・互換性検証記録
plans/               # 実装計画（001–011）
scripts/             # セットアップ・ローカル CI ゲート・スキーマ検証スクリプト
.agents/skills/      # エージェント用スキル（cad-drafting / cad-review / cad-drawing-check）
```

個別の作図案件は `drawing-projects/`、納品物は `output/`（いずれも Git 管理外）に置き、リポジトリ共通フィクスチャ（`examples/`）と分離します。エージェント用スキルは [`cad-drafting`](.agents/skills/cad-drafting/SKILL.md)（作図）・[`cad-review`](.agents/skills/cad-review/SKILL.md)（版間レビュー）・[`cad-drawing-check`](.agents/skills/cad-drawing-check/SKILL.md)（建築図面チェック）を用意しています。

---

## 正本契約（Schema 0.3）

現在のワークスペースは **Schema `0.3`** のみを受け付けます（旧スキーマの読み込み・自動移行・フォールバックなし）。

- **編集可能な正本パス**: `cad.project.toml`、`rules/*.toml`、`drawings/*/layouts.toml`、`drawings/*/entities.ndjson`、`blocks/*/definition.toml`、`blocks/*/entities.ndjson`
- **アプリ管理データ**: `comments/*.ndjson`（正本の一部ですが AI の直接編集対象外）
- **非編集領域**: `interop/`（JWW 原本・来歴マニフェスト）、`build/`、`.cad-history/`、`.cad-recovery/`、および生成された SVG / PDF / JWW / DXF / PNG

詳細なスキーマ・記述例は **[`SOURCE_FORMAT.md`](SOURCE_FORMAT.md)**、直接編集時の必須検証ルールは **[`AGENTS.md`](AGENTS.md)** を参照してください。

---

## 主な機能

- **2D 作図・編集と参照寸法**: 線・ポリライン・長方形・円・円弧・楕円・文字（縦書き含む）・寸法・点・ソリッド・曲線ソリッド・ブロック・ハッチングに対応。フィレット・面取り・ストレッチ・拡大縮小・配列複写・オフセット・回転・鏡映・文字一括置換・計算文字列・2.5D 日影/天空計算・幾何計測（`sum` / `union`）を備えます。参照寸法は元図形の編集に自動追従し、参照切れ時はチェッカーエラーまたは解除/削除の明示選択を行います。
- **デスクトップアプリ（Tauri / macOS）**: HTTP サーバ不要で Rust コアを直接呼び出し、正本ファイルの 250ms デバウンス監視・自動再描画、Jw_cad 風レイヤワークスペース、最大 `4096x` ズーム・左右同時ドラッグ操作、端点/中点/交点/中心/象限/最近点/垂線スナップ、BLAKE3 CAS 原子交換と `build/.cad-recovery/` への fail-closed 保全、PDF.js 印刷プレビュー、AI コンテキスト出力を提供します（`pnpm --dir apps/viewer desktop:build` で arm64 バンドル生成）。
- **境界入出力（JWW / JWS / DXF / PDF）**:
  - **JWW v600**: 原本とレコード来歴を `interop/jww/` に保全し、未編集時はバイト完全一致出力、編集後は原ヘッダ・未編集レコードを保持して出力します。通常は best-effort（近似は JSON レポート記録）、`--strict` で全近似を拒否します。
  - **JWS / DXF**: JWS（351 / 420 / 600）の明示縮尺取り込み・部品化、平面 ASCII DXF の取り込みおよび R2013 モデル空間出力に対応（非平面や未対応要素は黙って落とさずブロックまたはレポート記録）。
  - **PDF 直接出力**: `visible && printable` レイヤのみを 3 次ベジェ曲線と M+ 1p TrueType サブセット（`ToUnicode` CMap 付き）で出力し、一枚内の混在縮尺シート（[詳細](docs/sheet-viewports.md)）にも対応します。
- **Git ネイティブ連携・クリップボード・レビューバンドル**: チェックアウト不要の `git-diff`・選択 `git-stage`・`git-commit`・フィールド単位 3-way `git-merge-apply`・`entity-history` / `entity-blame`、プロジェクト横断の `.cadpart.json` 部品クリップボード、全成果物とハッシュマニフェストを凍結する `review-bundle` / `export-set` を備えます。

各機能の詳細ガイドは **[`docs/README.md`](docs/README.md)**（[直接編集支援](docs/direct-edit.md) / [縦書き注記](docs/annotation-writing.md) / [混在縮尺シート](docs/sheet-viewports.md) / [2.5D 日影・天空](docs/massing-calculations.md) / [外部台帳建築検査](docs/plan-audit.md) / [JWS 互換範囲](docs/jws-compatibility.md)）を参照してください。

---

## 検証ゲートと不変条件テスト

変更箇所に絞る場合は `python3 scripts/test-changed.py` を使います。モジュールの担当範囲、CLI 仕様の生成、1万・10万図形での性能測定については [変更時の検証と保守](docs/maintenance.md) を参照してください。

日常の再現可能なローカル CI ゲート（追跡・未追跡ファイル一覧の不変性も検証）:

```bash
scripts/ci-local.sh
```

macOS の CI では SVG と PDF を承認済みの画像と比較し、失敗時には比較結果を保存します。ローカルで PDF の画像比較を実行するには、Poppler の `pdftoppm` が必要です（`brew install poppler`）。画面の追加検査に使う vlmkit は通常の依存から外しています。必要なときだけ `apps/viewer` で `pnpm dlx @mizchi/vlmkit@0.23.0 --help` を実行してください。

以下のコマンドで個別に検証できます。Rust の全テストとデスクトップ E2E はビルド先を共有するため、順番に実行してください。

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo check -p cad-desktop --no-default-features
cargo run -p cad-cli -- source-schema --out build/ci-source-schemas && uv run scripts/validate-source-schemas.py build/ci-source-schemas examples/direct-edit-guide
cargo audit --deny warnings          # cargo-audit が必要
pnpm --dir apps/viewer audit
pnpm --dir apps/viewer typecheck
pnpm --dir apps/viewer build
pnpm --dir apps/viewer test:unit
pnpm --dir apps/viewer test:e2e
pnpm --dir apps/viewer desktop:smoke
pnpm --dir apps/viewer desktop:e2e   # macOS 実ファイル埋め込み WebDriver ゲート
git diff --check
```

### プロパティベーステスト（`proptest`）による不変条件検証

単体テスト・`insta` スナップショット・E2E テストに加え、`proptest` で以下の数学的・システム的不変条件を継続検証しています。

- **幾何交差・自己交差 (`cad-check`)**: スタック高速経路と R-tree 経路の一致、独立ユークリッド距離オラクルとの一致、対称性・剛体変換不変性、折り返しスパイクやリボン型ソリッドの確実な拒否。
- **境界変換の代数性 (`cad-import-jww`, `cad-exchange`)**: 凸四角形ソリッド全 24 順列の面積不変性、DXF 垂直文字位置合わせの回転・鏡映可換性。
- **外接矩形・編集・出力全域性 (`cad-cli`)**: 回転楕円弧・`CurveSolid`・寸法のタイト BBox 包含性、`cadc format` のべき等性と境界半径/未知メタデータ/コメントバインディング保全、CAS 競合時 fail-closed と Undo/Redo バイト完全復元、チェッカー合格プロジェクトに対する SVG/PDF レンダラ全域性、意味差分の反射律・対称律・依存伝播、クリップボード 90° 回転時の寸法軸交換。

全 87 種の診断コード一覧は **[チェッカー診断コード一覧 (`docs/diagnostics.md`)](docs/diagnostics.md)** を参照してください。

---

## 対象外（Out of Scope）

- DWG 入出力、および完全な DXF / SXF ラウンドトリップ互換性
- BIM / 3D モデリング / パラメトリック幾何拘束 / 法規自動適合認定
- QCAD 統合プラグイン（別リポジトリ境界）
- `cadc serve` などの常駐 HTTP サーバ API
- アプリ内 LLM 実行・API キー管理・クラウド同期・チーム権限管理
- JWW 再インポートをまたいだエンティティ ID 維持、および任意編集後の無劣化 JWW ラウンドトリップ保証
