# cadc の引数一覧

<!-- scripts/check-docs.py --write で生成。直接編集しないでください。 -->

各コマンドの用途は [CLI リファレンス](cli.md) を参照してください。

## analyze-massing

`cadc analyze-massing [OPTIONS] <REQUEST>`

`--out`

## check

`cadc check [OPTIONS] --format <FORMAT> --out <PATH> <PROJECT>`

`--drawing`、`--format`、`--out`、`--target`

## copy-entities

`cadc copy-entities [OPTIONS] --drawing <DRAWING> --entity <ENTITY> --out <OUT> <PROJECT>`

`--base-point`、`--dimensions`、`--drawing`、`--entity`、`--out`

## copy-jws

`cadc copy-jws --coordinate-scale <COORDINATE_SCALE> --out <OUT> --report <REPORT> <INPUT>`

`--coordinate-scale`、`--out`、`--report`

## diff

`cadc diff [OPTIONS] --format <FORMAT> --out <PATH> <BASE> <HEAD>`

`--drawing`、`--format`、`--out`

## draft-source

`cadc draft-source [OPTIONS] --drawing <DRAWING> --request <REQUEST> --out <OUT> <PROJECT>`

`--drawing`、`--out`、`--previous`、`--request`

## edit

`cadc edit [OPTIONS] --request <REQUEST> --out <OUT> <PROJECT>`

`--apply`、`--out`、`--request`

## entity-blame

`cadc entity-blame [OPTIONS] --entity <ENTITY> --out <OUT> <PROJECT>`

`--entity`、`--limit`、`--out`、`--revision`

## entity-history

`cadc entity-history [OPTIONS] --entity <ENTITY> --out <OUT> <PROJECT>`

`--entity`、`--limit`、`--out`、`--revision`

## export-dxf

`cadc export-dxf [OPTIONS] --drawing <DRAWING> --out <OUT> --report <REPORT> <PROJECT>`

`--drawing`、`--out`、`--report`、`--strict`

## export-jww

`cadc export-jww [OPTIONS] --drawing <NAME> --out <FILE.jww> <PROJECT>`

`--allow-lossy`、`--drawing`、`--force`、`--out`、`--preserve`、`--report`、`--strict`

## export-pdf

`cadc export-pdf [OPTIONS] --drawing <NAME> --out <FILE.pdf> <PROJECT>`

`--drawing`、`--force`、`--layout`、`--out`

## export-set

`cadc export-set [OPTIONS] --out <NEW_DIRECTORY> <PROJECT>`

`--drawing`、`--jww`、`--out`、`--page`、`--preview-dpi`、`--preview-png`、`--revision`、`--strict`

## extract-original-jww

`cadc extract-original-jww [OPTIONS] --out <FILE.jww> <PROJECT>`

`--force`、`--out`

## format

`cadc format <PROJECT>`

## generate

`cadc generate [OPTIONS] --drawing <DRAWING> --request <REQUEST> --out <OUT> <PROJECT>`

`--analysis-out`、`--drawing`、`--out`、`--request`、`--text-edit`、`--text-replace`、`--text-style`

## git-commit

`cadc git-commit [OPTIONS] --message-file <MESSAGE_FILE> --out <OUT> <PROJECT>`

`--apply`、`--expected-plan`、`--message-file`、`--out`、`--without-hooks`

## git-diff

`cadc git-diff [OPTIONS] --format <FORMAT> --out <OUT> <PROJECT>`

`--base`、`--drawing`、`--format`、`--head`、`--out`

## git-merge-apply

`cadc git-merge-apply [OPTIONS] --drawing <DRAWING> --base <BASE> --theirs <THEIRS> <PROJECT>`

`--apply`、`--base`、`--drawing`、`--expected-plan`、`--out`、`--theirs`

## git-merge-plan

`cadc git-merge-plan [OPTIONS] --base <BASE> --theirs <THEIRS> --out <OUT> <PROJECT>`

`--base`、`--ours`、`--out`、`--theirs`

## git-stage

`cadc git-stage [OPTIONS] --drawing <DRAWING> --entity <ENTITY> --out <OUT> <PROJECT>`

`--apply`、`--drawing`、`--entity`、`--expected-plan`、`--out`

## import-dxf

`cadc import-dxf [OPTIONS] --out <OUT> --report <REPORT> <INPUT>`

`--out`、`--report`、`--unit-mm`

## import-jws

`cadc import-jws --out <OUT> --report <REPORT> --coordinate-scale <COORDINATE_SCALE> <INPUT>`

`--coordinate-scale`、`--out`、`--report`

## import-jww

`cadc import-jww [OPTIONS] --out <PROJECT_DIR> <INPUT>`

`--flatten`、`--out`

## inspect-jww

`cadc inspect-jww <FILE.jww>`

## list-parts

`cadc list-parts [OPTIONS] <DIRECTORY>`

`--coordinate-scale`、`--limit`、`--offset`、`--out`

## measure

`cadc measure [OPTIONS] --out <OUT> <PROJECT>`

`--area-mode`、`--curve-tolerance-mm`、`--drawing`、`--entity`、`--format`、`--out`

## paste-entities

`cadc paste-entities [OPTIONS] --drawing <DRAWING> --part <PART> <PROJECT>`

`--apply`、`--at`、`--drawing`、`--expected-plan`、`--out`、`--part`、`--rotation-deg`、`--scale`

## render

`cadc render [OPTIONS] --format <FORMAT> --out <PATH> <PROJECT>`

`--drawing`、`--format`、`--layout`、`--out`

## review-bundle

`cadc review-bundle [OPTIONS] --out <OUT> <PROJECT>`

`--base`、`--head`、`--out`

## sheet-viewports

`cadc sheet-viewports [OPTIONS] --drawing <DRAWING> --layout <LAYOUT> --request <REQUEST> <PROJECT>`

`--apply`、`--drawing`、`--expected-plan`、`--layout`、`--out`、`--preview-svg`、`--request`

## source-coordinates

`cadc source-coordinates [OPTIONS] --drawing <DRAWING> <PROJECT>`

`--drawing`、`--out`

## source-schema

`cadc source-schema --out <OUT>`

`--out`

## verify-export-set

`cadc verify-export-set <DIRECTORY>`

## verify-review-bundle

`cadc verify-review-bundle <DIRECTORY>`
