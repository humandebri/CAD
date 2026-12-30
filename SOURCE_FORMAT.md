# CAD 正本フォーマットと直接編集契約

JWW / JWS / DXF などの外部形式は、このリポジトリの **Schema `0.3`** 正本フォーマットへ取り込んでから扱います。取り込み後は TOML と NDJSON の正本ファイルを直接編集し、`interop/jww/`（原本保全・レコード来歴データ）や `build/`（生成物・履歴・リカバリ）は編集しません。

## 編集対象ファイルと検証コマンド

- **編集可能な正本パス**:
  - `cad.project.toml`（プロジェクト設定）
  - `rules/layers.toml`（レイヤグループ・レイヤ・アクティブレイヤ）
  - `rules/styles.toml`（カラー・線種・ペン・文字スタイル・寸法スタイル）
  - `drawings/<drawing>/layouts.toml`（用紙・向き・縮尺・原点・余白・印刷範囲・シートビューポート）
  - `drawings/<drawing>/entities.ndjson`（図面エンティティ）
  - `blocks/<block_id>/definition.toml` および `blocks/<block_id>/entities.ndjson`（共有ブロック定義）
- **AI 直接編集の対象外**:
  - `comments/<drawing>.ndjson`（アプリ管理の正本コメントデータ）
  - `interop/`、`build/`、`.cad-history/`、`.cad-recovery/`、出力済み PDF / SVG / JWW / DXF

`entities.ndjson` の空でない各物理行には、ちょうど 1 つの JSON エンティティを記述します（空行はエラー）。既存エンティティを更新するときは **`id` を維持**し、新規作成時のみ一意な `ent_<26文字ULID>` を採番します。削除は該当行を丸ごと削除します。レイヤ・ペン・文字スタイル・寸法スタイル・塗り色・ブロック名は `rules/` または `blocks/` の定義を参照している必要があります。

直接編集のバッチごとに必ず以下の厳格検査を実行してください。

```bash
cargo run -p cad-cli -- check <PROJECT> --target cad --format json --out -
cargo run -p cad-cli -- check <PROJECT> --drawing <NAME> --target jww-v600 --format json --out -
cargo run -p cad-cli -- export-jww <PROJECT> --drawing <NAME> --out output.jww --report output.json
```

通常の JWW 出力は best-effort です。近似・図形展開・文字置換をすべて禁止する場合は `--strict` を指定します。また、エディタ補完や自動検証用の JSON Schema 生成・座標確認・反復候補生成には以下の補助コマンドを利用できます（詳細は [`docs/direct-edit.md`](docs/direct-edit.md)）。

```bash
cargo run -p cad-cli -- source-schema --out build/schemas
cargo run -p cad-cli -- source-coordinates <PROJECT> --drawing <NAME> --out -
cargo run -p cad-cli -- draft-source <PROJECT> --drawing <NAME> --request request.json --out build/candidate.json
```

## 全 12 エンティティ型の記述例（Schema `0.3`）

以下は `examples/house-small` と同じレイヤ・スタイル識別子を使った記述例です。各オブジェクトは必ず 1 物理行で記述し、全エンティティ共通で任意の `"pen": "<pen_id>"` オーバーライドを指定できます。

```json
{"schema_version":"0.3","id":"ent_01JZ0000000000000000000000","type":"line","layer":"0-1","p1":[0,0],"p2":[1000,0]}
{"schema_version":"0.3","id":"ent_01JZ0000000000000000000001","type":"polyline","layer":"0-1","points":[[0,0],[1000,0],[1000,500]],"closed":false}
{"schema_version":"0.3","id":"ent_01JZ0000000000000000000002","type":"arc","layer":"0-1","center":[0,0],"radius":500,"start_deg":0,"end_deg":90}
{"schema_version":"0.3","id":"ent_01JZ0000000000000000000003","type":"circle","layer":"0-1","center":[0,0],"radius":500}
{"schema_version":"0.3","id":"ent_01JZ0000000000000000000004","type":"ellipse","layer":"0-1","center":[0,0],"radius_x":500,"radius_y":250,"rotation_deg":0,"start_deg":0,"end_deg":360}
{"schema_version":"0.3","id":"ent_01JZ0000000000000000000005","type":"text","layer":"0-1","style":"note","at":[0,0],"rotation_deg":0,"mirror_y":false,"writing_mode":"vertical_upright","value":"室名\nA2"}
{"schema_version":"0.3","id":"ent_01JZ0000000000000000000006","type":"dimension","layer":"0-1","style":"dim_100","p1":[0,0],"p2":[1000,0],"offset":200,"text_rotation_deg":0,"text_mirror_y":false,"value":null}
{"schema_version":"0.3","id":"ent_01JZ0000000000000000000007","type":"point","layer":"0-1","at":[0,0],"temporary":false,"marker_code":null,"rotation_deg":0,"scale":1}
{"schema_version":"0.3","id":"ent_01JZ0000000000000000000008","type":"solid","layer":"0-1","points":[[0,0],[100,0],[0,100]],"fill":"jw_black"}
{"schema_version":"0.3","id":"ent_01JZ0000000000000000000009","type":"curve_solid","layer":"0-1","center":[0,0],"radius":500,"flatness":1,"rotation_deg":0,"start_deg":0,"end_deg":180,"solid_param":100,"encoding_code":101,"fill":"jw_black"}
{"schema_version":"0.3","id":"ent_01JZ000000000000000000000A","type":"block_ref","layer":"0-1","block":"door","at":[0,0],"rotation_deg":0,"scale":1,"mirror_x":false,"mirror_y":false}
{"schema_version":"0.3","id":"ent_01JZ000000000000000000000B","type":"hatch","layer":"0-1","loops":[[[0,0],[1000,0],[1000,1000],[0,1000]]],"pattern":"solid","angle_deg":0,"scale":1,"fill":"jw_black"}
```

- `text.writing_mode`: 省略時は既定の横書き（`"horizontal"`、シリアライズ時は省略）となり、縦書き注記列には `"vertical_upright"` を指定します。
- `hatch`: `pattern` は `"solid"`・`"parallel"`・`"cross"` のいずれか、`fill` は定義済みカラー ID が必須です。複数ループは偶奇規則で塗られます。
- `layouts.toml` のシートビューポート: `[[layouts.<name>.viewports]]` に `name`、`drawing`、`origin`、`at_mm`、`size_mm`、`scale`、および任意の `layers = [...]` を記述すると、1 シート上に異なる縮尺のクリップ済み図面ビューを配置できます。

移動・複写・回転・鏡映・拡大縮小・ストレッチ・トリム・伸縮・分割・結合・面取り・フィレットの結果は、専用コマンドオブジェクトではなく上記のプリミティブ座標の更新または線分・円弧への置換として表現されます。

## 参照寸法アンカー（Associated Dimension Anchors）

`dimension` の `measurement`（`aligned` / `horizontal` / `vertical` / `radius` / `diameter` / `angle` / `angle_lines`）では、各アンカーに固定座標（`{"kind":"fixed","point":[0,0]}`）または同一図面・同一ブロック内の図形参照（例: `{"kind":"entity","entity_id":"ent_01JZ0000000000000000000000","feature":"midpoint"}`）を指定できます。

- **線分 (`line`)**: `start`、`end`、`midpoint`
- **ポリライン (`polyline`)**: `vertex`（0 始まりの頂点 `index` 必須）、`midpoint`（0 始まりの線分 `index` 必須。最終閉路線分は `closed = true` の場合のみ有効）
- **円 (`circle`)**: `center`、`radius`（+X 方向の外周点）、`quadrant`（`index` 0–3 = 0°, 90°, 180°, 270°）
- **円弧 (`arc`)・楕円 (`ellipse`)**: `center`、`start`、`end`、`midpoint`（角度スパン中点）、`quadrant`（符号付き角度スパン内に含まれる 0–3 のみ有効）、および `arc` の `radius`

これらの参照は元の図形の編集に追従します。ポリラインのトリムで一意な残存線分が特定できる場合は `midpoint` の線分 `index` が再採番されますが、削除または曖昧化する参照は保存前に固定座標への解除（detach）または寸法削除の明示判断が必要です。参照切れや別スコープ（配置済みブロック内部など）への参照はチェッカーエラーとなり、自動修復は行われません。交点や任意最近点ピックは固定アンカーとして保存されます。
