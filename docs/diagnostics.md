# チェッカー診断コード一覧（全 87 コード）

概要は [README](../README.md)、CLI コマンド一覧は [CLI リファレンス](cli.md) を参照してください。

`cad-check` が発行する全診断コードの一覧です。`--target cad` のエラーは常に完了阻害要因（ブロッカー）であり、`--target jww-v600` の警告は JWW 出力時の図形展開・スタイル近似・文字置換を明示します。

## 形式・スキーマ・セキュリティ（`format.*`, `security.*`, `project.*`）

- `format.missing_file` — 必須の正本ファイルまたはディレクトリが欠落・読込不能
- `format.invalid_toml` — TOML 設定ファイルの構文または型エラー（未知フィールドを含む）
- `format.invalid_ndjson` — NDJSON 行の JSON 構文またはエンティティスキーマ不一致
- `format.empty_ndjson_line` — NDJSON 内の空行・空白のみの行
- `format.unsupported_schema` — `schema_version` が `"0.3"` 以外
- `format.invalid_entity_id` — `ent_<26文字ULID>` 形式でない不正なエンティティ ID
- `format.invalid_jww_preservation` — `interop/jww/` の来歴マニフェストまたは原本/レコードハッシュ不整合
- `security.unsafe_source_path` — 正本ルート配下のシンボリックリンクまたは不正パス
- `project.missing_drawing` — プロジェクトに図面が 1 つも存在しない

## 参照整合性（`reference.*`）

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

## レイヤ・ペン・スタイル・レイアウト・文字・寸法・ハッチ（`layer.*`, `pen.*`, `style.*`, `layout.*`, `text.*`, `dimension.*`, `hatch.*`）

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

## 幾何妥当性（`geometry.*`）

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

## JWW v600 ターゲット互換性診断（`jww.*`）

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
