nodes-for-each = 各要素で反復

nodes-repeat = 繰り返し

nodes-each-unit-count-times-j = 各単位を `count` 回繰り返します。j は 1 から count まで変化します。

nodes-frames = フレーム分割

nodes-unit-info = 単位情報

nodes-each-unit-of-every-karaoke = グラフを適用する各カラオケ行の単位（行全体、音節、文字、またはふりがな）を処理します。空の単位（長さ 0 または空白のみ）はスキップできます。

nodes-each-unit-once-per-step = `start` から `end`（絶対 ms）までステップごとに各単位を処理します。未指定時は各単位自身の時間範囲を使用します。

nodes-number = 数値

nodes-a-number = 数値。

nodes-text = テキスト

nodes-a-text = 文字列。

nodes-colour = 色

nodes-a-colour = 色。

nodes-point = 座標点

nodes-a-point-from-its-coordinates = 座標から点を作成します。

nodes-choose = 選択

nodes-one-of-a-list-of = 1 始まりのインデックスで一覧から値を選びます（末尾を超えると先頭に戻ります）。

nodes-calculate = 計算

nodes-compare = 比較

nodes-whether-a-stands-in-that = a と b が指定した比較条件を満たすか判定します。

nodes-progress = 進行度

nodes-how-far-index-is-through = count における index の正規化位置（0〜1）を返します。イージングも指定できます。

nodes-random = 乱数

nodes-a-seeded-random-number-from = シード値に基づく min〜max の乱数を生成します（step が 0 より大きい場合は min からの step の倍数）。同じグラフシード・ノード・スコープなら、実行回数や環境によらず同じ値になります。

nodes-retime = リタイム

nodes-a-line-s-start-and = テンプレーターの retime(mode, start_offset, end_offset) と同様に開始時刻と終了時刻を計算します。

nodes-several-tags = 複数タグ

nodes-move-after-before-with-its = `before` の後ろに \move を追加します（時間指定時は時刻も含めます）。Build 内では影経路でパーツを移動することもできます。

nodes-how-loud-the-audio-is = 単位区間（または Start〜End の ms 区間）の音声レベルを計測します。Level はピーク振幅（0〜1）、Low と High は最小・最大サンプル（−1〜1）です。音声がない場合は 0 を返します。

nodes-the-units-of-the-current = 現在の行の単位を 1 行に結合します。各単位のオーバーライドタグに続けてテキストを出力します（未接続時は単位自身のテキスト）。

nodes-one-line-per-unit-the = 単位ごとに 1 行を生成します。元の行にこの時刻・レイヤー・タグ・テキスト（または描画）を適用し、エフェクトを「fx <graph name>」に設定します。未接続の時刻は元の行から引き継がれ、出力順はテンプレーターと同じ（行単位、音節順、`order` 順）です。

nodes-a-graph-inside-a-node = ノード内に収めたグラフです。グループ入力のポートが入力、グループ出力のポートが出力になります。

nodes-lua-code-run-in-the = 自動化ヘルパーで Lua コードを 1 行につき 1 回実行します（ドキュメントの Lua を信頼する必要があります）。入力をグローバル変数として読み取り、出力をグローバル変数へ書き込みます。乱数は提供されません。

nodes-the-first-step-s-start = 最初のステップの開始時刻（null の場合は単位の開始時刻）。

nodes-the-last-step-s-end = 最後のステップの終了時刻（null の場合は単位の終了時刻）。

nodes-the-values-type = 値の型。

nodes-added-to-the-graph-s-51f1fea7 = グラフのシードに加算する値。

nodes-the-templater-s-retime-mode = テンプレーターのリタイムモード。

nodes-when-it-starts-from-the = 行の開始時刻を基準とした開始タイミング。

nodes-the-unit-s-text-while-6ff94710 = 未接続時の既定テキスト：プレーンテキスト、タグ付き、またはなし。

nodes-write-the-line = 行を書き出します。

nodes-its-layer = レイヤー番号。

nodes-the-unit-s-text-while-6fd78121 = テキストや描画が未接続時の既定テキスト：プレーンテキスト、タグ付き、またはなし。

nodes-stagger = スタッガー

nodes-clip-gradient = クリップグラデーション

nodes-each-unit-once-per-strip = 単位の領域を横並びまたは縦積みの帯に分割し、帯ごとに処理します。各帯の \clip 矩形（整数ピクセル、境界共有）とグラデーション上の色を出力します。

nodes-array = 配列配置

nodes-each-unit-once-per-copy = 各単位をグリッド、円周、またはパス上に等間隔で複製配置します。角度は度数法（\frz と同じ向き）です。

nodes-particles = パーティクル

nodes-each-unit-once-per-particle = 各単位を中心とした矩形または楕円内に複製をランダム配置します。シードと行が同じなら、実行回数や環境によらず同じ結果になります。

nodes-highlights = ハイライト

nodes-each-syllable-or-character-once = テンプレーターの multi と同様に、ハイライトごとに各音節または文字を処理し、開始・終了・長さを出力します。ふりがなや行単位は自身の 1 件のみを持ちます。

nodes-inline-fx = インライン FX

nodes-only-the-units-whose-inline = インライン FX（{"{"}\-name{"}"}、次の指定まで継続）が `fx` と一致する単位のみを通過させます（テンプレーターの fx 修飾子と同じ挙動）。文字は属する音節の値を引き継ぎ、行単位には適用されません。

nodes-what-the-karaoke-templater-s = カラオケテンプレーターの $variables が返す現在の単位と行の値を、同じ丸め規則で出力します。音節の時刻は行の開始基準です。line_alignment は行の最初の \an、またはスタイルの配置です。

nodes-source-tags = 元タグ

nodes-the-unit-s-values-from = 元の行のオーバーライドタグから単位の値を読み取ります（未指定時はスタイルの値を使用）。

nodes-works-out-a-number-from = 選択した演算で入力から数値を計算します。

nodes-step-times-the-place-index = step に位置番号を掛けます（先頭からは index - 1、末尾からは count - index、中央からは中央との距離）。

nodes-tag = タグ

nodes-one-override-tag-after-before = `before` の後ろにオーバーライドタグを 1 つ追加します。

nodes-several-override-tags-after-before = Before の後ろに複数のオーバーライドタグを順に追加します。各行で固定値を使うか入力ポートを公開するかを選べます。

nodes-move = 移動

nodes-fade = フェード

nodes-fad-after-before = `before` の後ろに \fad を追加します。

nodes-transform = 変形

nodes-t-over-tags-after-before = `before` の後ろに `tags` に対する \t を追加します（時間指定時は t1・t2 を含め、accel が 1 以外のときは accel も含めます）。

nodes-gradient = グラデーション

nodes-the-colour-at-progress-0 = 等間隔のカラーストップ上で、進行度（0〜1）に対応する色を返します。

nodes-audio-peaks = 音声ピーク

nodes-shape = 図形

nodes-a-vector-drawing = ベクター描画。

nodes-join = 結合

nodes-build = ビルド

nodes-gathers-pieces-into-one-line = 複数のパーツを 1 行にまとめます。時刻は最も早い開始から最も遅い終了までです。未接続のパーツテキストは Emit 側の単位テキストを使用します。

nodes-emit = 出力

nodes-group = グループ

nodes-group-input = グループ入力

nodes-inside-a-group-its-inputs = グループの入力をグループ内部へ渡します。

nodes-group-output = グループ出力

nodes-inside-a-group-its-outputs = グループ内部の値をグループの出力として取り出します。

nodes-lua = Lua

nodes-what-one-unit-is = 1 単位として扱う対象。

nodes-leave-out-units-with-no = 長さが 0 または空白のみの単位を除外します。

nodes-keep-the-source-line-s = 元の行の先頭タグブロックとインラインタグを各単位に保持します。競合時はグラフ側のタグを優先します。

nodes-how-many-times = 繰り返し回数。

nodes-one-step-in-ms = 1 ステップの時間（ms）。

nodes-how-many-strips = 帯の本数。

nodes-strips-side-by-side-from = 左から右へ横並びにするか、上から下へ縦積みにするかを選びます。

nodes-the-gradient-s-stops-as = グラデーションのカラーストップ（#RRGGBB 形式、1 色以上）。

nodes-added-to-the-box-on = ボックスの四辺に加える余白（ピクセル）。

nodes-where-the-copies-go = 複製を配置する形状。

nodes-grid-copies-in-a-row = グリッド：1 行あたりの複製数。

nodes-grid-rows = グリッド：行数。

nodes-grid-from-one-copy-to = グリッド：複製間の間隔（[横, 縦]）。

nodes-circle-and-path-how-many = 円・パス：複製数。

nodes-circle-its-radius = 円：半径。

nodes-circle-the-first-copy-s = 円：最初の複製の角度（右方向を 0 度として反時計回り）。

nodes-rotate-and-scale-the-copies = 単位の位置を中心に複製のオフセットを回転・拡大縮小します。

nodes-degrees-counter-clockwise-to-rotate-2453e857 = オフセットを反時計回りに回転させ、角度に加算する度数。

nodes-scale-the-offsets-in-percent = オフセットの拡大率（%）。

nodes-how-many-particles = パーティクル数。

nodes-the-area-they-spread-over = 散布する領域の形。

nodes-the-area-s-width = 領域の幅。

nodes-the-area-s-height = 領域の高さ。

nodes-one-layout-for-the-whole = 実行全体で 1 パターン、行ごと、単位ごと（繰り返しやフレーム間で共通）、またはパーツごとに生成します。

nodes-the-span-s-start-null = 区間の開始時刻（null の場合は単位の開始時刻）。

nodes-the-span-s-end-null = 区間の終了時刻（null の場合は単位の終了時刻）。

nodes-the-window-in-ms-the = 平均化ウィンドウの長さ（ms、0 で平滑化なし）。

nodes-whether-to-read-the-whole = 区間全体を読み取るか、特定の位置付近を読み取るかを選びます。

nodes-leave-out-highlights-with-no = 長さが 0 のハイライトを除外します。

nodes-the-inline-fx-name-empty = 一致させるインライン FX 名（空欄で未指定の単位に一致）。

nodes-the-number = 数値。

nodes-the-text = テキスト。

nodes-the-colour-as-rrggbb = 色（#RRGGBB 形式）。

nodes-across = 横方向。

nodes-down = 縦方向。

nodes-the-values-at-least-one = 値のリスト（1 件以上）。

nodes-the-place = 位置番号。

nodes-the-operation = 演算。

nodes-the-first-operand = 第 1 オペランド。

nodes-the-second-operand = 第 2 オペランド。

nodes-the-third-operand = 第 3 オペランド。

nodes-the-fourth-operand = 第 4 オペランド。

nodes-the-fifth-operand = 第 5 オペランド。

nodes-the-first-point = 第 1 の点。

nodes-the-second-point = 第 2 の点。

nodes-the-easing-quadratic-for-ease = ease 用のイージング（2 次曲線）。

nodes-the-relation = 比較演算子。

nodes-the-easing-quadratic = イージング（2 次曲線）。

nodes-the-place-from-1 = 1 始まりの位置番号。

nodes-how-many-places = 総数。

nodes-the-smallest-value = 最小値。

nodes-the-largest-value = 最大値。

nodes-0-any-value = 刻み幅（0 で任意の値）。

nodes-one-number-for-the-whole = 実行全体で 1 つの値、行ごと、単位ごと（繰り返しやフレーム間で共通）、またはパーツごとに生成します。

nodes-added-to-the-start-sylpct = 開始時刻への加算値（sylpct の場合は割合 %）。

nodes-added-to-the-end-sylpct = 終了時刻への加算値（sylpct の場合は割合 %）。

nodes-where-the-first-unit-is = 基準となる最初の単位の位置。

nodes-the-time-between-places = 各位置間の時間差。

nodes-the-tag-without-its-backslash = 先頭のバックスラッシュを除いたタグ名。

nodes-its-number = 数値。

nodes-its-point-as-x-y = 座標点（[x, y]）。

nodes-its-second-point = 第 2 の座標点。

nodes-its-colour-as-rrggbb = 色（#RRGGBB 形式）。

nodes-its-alpha-0-opaque-to = 不透明度（0 が不透明〜255）。

nodes-its-text = テキスト。

nodes-vector-drawing-commands-for-clip = clip または iclip 用のベクター描画コマンド。

nodes-seven-fade-values-a1-a2 = 7 つのフェード値：a1, a2, a3（0〜255）および t1, t2, t3, t4（ms）。

nodes-the-tag-rows-each-a = タグ行のリスト（各行にタグ、値、任意の入力ポートフラグ）。

nodes-where-it-starts-as-x = 開始位置（[x, y]）。

nodes-where-it-ends = 終了位置。

nodes-write-t1-and-t2 = t1 と t2 を書き出します。

nodes-when-it-ends = 終了タイミング。

nodes-read-from-and-to-as = from と to を単位位置からの相対オフセットとして読み取り、回転・拡大縮小を適用します。

nodes-degrees-counter-clockwise-to-rotate-e203cccf = オフセットを反時計回りに回転させる度数。

nodes-move-the-whole-line-with = 行全体を \move で動かすか、Build 内の各パーツを影経路で動かすかを選びます。

nodes-points-along-the-path-as = パス上の点（x1, y1, x2, y2…）。

nodes-lua-expression-giving-x-y = t（0〜1）、index、count、u から x, y を返す Lua 式。

nodes-how-steps-share-the-piece = パーツの時間を各ステップに配分する方法（距離比例または均等）。

nodes-the-fade-in-in-ms = フェードイン時間（ms）。

nodes-the-fade-out-in-ms = フェードアウト時間（ms）。

nodes-the-acceleration = 加速度。

nodes-the-stops-as-rrggbb-at = カラーストップ（#RRGGBB 形式、1 色以上）。

nodes-how-far-along = 進行位置。

nodes-the-drawing-commands = 描画コマンド。

nodes-the-p-scale = \p のスケール値。

nodes-what-one-built-line-holds = ビルドする 1 行に含める範囲（元の行の全パーツ、または 1 単位のパーツ）。

nodes-what-each-piece-means-for = この Build 配下の Random・Particles における「パーツごと」の範囲。

nodes-added-to-the-graph-s-3e1738af = この Build 配下のノード用グラフシードに加算する値。

nodes-its-place-among-the-emits = 1 単位に対する出力順序（同値の場合はグラフ順を維持）。

nodes-the-inner-nodes-and-wires = 内部のノードと接続線。

nodes-the-ports-each-a-name = ポートのリスト（各ポートの名前と型）。

nodes-its-inputs-each-a-name = 入力のリスト（各入力の名前と型）。

# A line under the Calculate node's operation in the Node panel, on what the operation "add" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-plus-b = A 足す B。

# A line under the Calculate node's operation in the Node panel, on what the operation "subtract" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-minus-b = A 引く B。

# A line under the Calculate node's operation in the Node panel, on what the operation "multiply" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-times-b = A 掛ける B。

# A line under the Calculate node's operation in the Node panel, on what the operation "divide" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-divided-by-b = A 割る B。

# A line under the Calculate node's operation in the Node panel, on what the operation "modulo" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-what-is-left-of-a = A を B で割った余り。

# A line under the Calculate node's operation in the Node panel, on what the operation "power" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-to-the-power-of = A の B 乗。

# A line under the Calculate node's operation in the Node panel, on what the operation "minimum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-smaller-of-a-and = A と B の小さい方。

# A line under the Calculate node's operation in the Node panel, on what the operation "maximum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-larger-of-a-and = A と B の大きい方。

# A line under the Calculate node's operation in the Node panel, on what the operation "floor" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-down-to-a = A を整数へ切り捨てます。

# A line under the Calculate node's operation in the Node panel, on what the operation "ceil" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-up-to-a = A を整数へ切り上げます。

# A line under the Calculate node's operation in the Node panel, on what the operation "round" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-to-the-nearest = A を最も近い整数に丸めます（0.5 は切り上げ）。

# A line under the Calculate node's operation in the Node panel, on what the operation "absolute" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-without-its-sign = A の絶対値。

# A line under the Calculate node's operation in the Node panel, on what the operation "negate" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-with-its-sign-flipped = A の符号を反転します。

# A line under the Calculate node's operation in the Node panel, on what the operation "sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-sine-of-a-degrees = A 度のサイン（小数第 6 位まで）。

# A line under the Calculate node's operation in the Node panel, on what the operation "cosine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-cosine-of-a-degrees = A 度のコサイン（小数第 6 位まで）。

# A line under the Calculate node's operation in the Node panel, on what the operation "clamp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-value-between-low-and = Value を Low と High の間に収めます。

# A line under the Calculate node's operation in the Node panel, on what the operation "lerp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-point-t-of-the = A から B への割合 T の位置（0 で A、1 で B）。

# A line under the Calculate node's operation in the Node panel, on what the operation "map_range" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-moves-value-from-one-range = Value を元の範囲から別の範囲の対応位置へ写像します。

# A line under the Calculate node's operation in the Node panel, on what the operation "snap" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-value-to-the-nearest = Value を最も近い Step の倍数に丸めます。

# A line under the Calculate node's operation in the Node panel, on what the operation "sign" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-1-when-a-is-above = A が正なら 1、負なら −1、0 なら 0 を返します。

# A line under the Calculate node's operation in the Node panel, on what the operation "fraction" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-part-of-a-after = A の小数部分。

# A line under the Calculate node's operation in the Node panel, on what the operation "square_root" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-square-root-of-a = A の平方根。0 未満の値は 0 を返し、問題を報告します。

# A line under the Calculate node's operation in the Node panel, on what the operation "log" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-natural-log-of-a = A の自然対数（小数第 6 位まで）。0 以下の値は 0 を返し、問題を報告します。

# A line under the Calculate node's operation in the Node panel, on what the operation "exp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-raises-e-to-the-power = e の A 乗（小数第 6 位まで）。

# A line under the Calculate node's operation in the Node panel, on what the operation "tangent" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-tangent-of-a-degrees = A 度のタンジェント（小数第 6 位まで）。

# A line under the Calculate node's operation in the Node panel, on what the operation "atan2" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-angle-of-the-point = 右方向から反時計回りの (X, Y) の角度（度、小数第 6 位まで）。

# A line under the Calculate node's operation in the Node panel, on what the operation "distance" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-how-far-it-is-from = From から To までの距離。

# A line under the Calculate node's operation in the Node panel, on what the operation "angle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-direction-from-from-to = From から To への角度（度、\frz と同じ向きで右上方向が 45）。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-smoothly-from-low-to = Phase が 0 から 1 へ進む間に Low から High へ滑らかに往復し、繰り返します。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_triangle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-e663593c = Phase が 0 から 1 へ進む間に Low から High へ直線的に往復し、繰り返します。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_square" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-low-for-the-first-half = Phase が 0 から 1 へ進む間、前半は Low、後半は High を出力し、繰り返します。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_saw" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-71f1ecad = Phase が 0 から 1 へ進む間に Low から High へ直線的に上昇し、Low に戻って繰り返します。

# A line under the Calculate node's operation in the Node panel, on what the operation "ease" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-t-between-0-and = T を 0〜1 に収め、カーブに沿ってイージングします。

# A Random node's scope choice in the Node panel: one value for the whole graph run
# ----------
# A Particles node's scope choice in the Node panel: one layout for the whole graph run
# ----------
# A Build node's scope choice in the Node panel: one value for the whole graph run
nodes-the-graph-s-seed = グラフのシード

# A Random node's scope choice in the Node panel: one value per subtitle line
# ----------
# A Particles node's scope choice in the Node panel: one layout per subtitle line
# ----------
# A Build node's scope choice in the Node panel: one value per built line
nodes-each-line = 各行

# A Random node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
# ----------
# A Particles node's scope choice in the Node panel: one layout per unit (syllable, character or furigana)
# ----------
# A Build node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
nodes-each-unit = 各単位

# A Random node's scope choice in the Node panel: one value per generated piece
# ----------
# A Particles node's scope choice in the Node panel: one layout per generated piece
# ----------
# A Build node's scope choice in the Node panel: one value per generated piece
nodes-each-piece = 各パーツ

# An Audio peaks anchor choice in the Node panel: read across the whole span
nodes-span = 区間全体

# An Audio peaks anchor choice in the Node panel: read around the span's start
nodes-start = 開始付近

# An Audio peaks anchor choice in the Node panel: read around the span's midpoint
nodes-middle = 中央付近

# An Audio peaks anchor choice in the Node panel: read around the span's end
nodes-end = 終了付近

nodes-the-code = コード。

nodes-its-outputs = 出力一覧。

nodes-units = 単位

nodes-values = 値

nodes-math = 計算

nodes-time = 時間

nodes-tags = タグ

nodes-colours = 色

nodes-audio = 音声

nodes-drawings = 描画

nodes-output = 出力

nodes-groups = グループ

nodes-text-to-drawing = テキストを描画に変換

nodes-the-text-unwired-the-unit = テキスト（未接続時は単位自身）を行のスタイルフォントで描画します。テキスト左上基準の \p1 で、Yutils の text_to_shape と同様に生成します。width と height はテキストのサイズです。

nodes-combine-drawings = 描画を合成

nodes-a-and-b-combined-each = 描画 a と b を合成します（合体、a から b を減算、交差、排他的論理和）。各入力の \p スケールを保ち、\p1 で出力します。

nodes-how-to-combine-them = 合成方法。

nodes-group-arithmetic = 四則・べき乗
nodes-group-rounding = 丸め・符号
nodes-group-comparison = 比較
nodes-group-waves-trig = 波形・三角関数
nodes-group-curves-mapping = カーブ・補間
nodes-group-points = 座標点
nodes-group-retime-line = 行基準
nodes-group-retime-syl = 音節基準
nodes-group-retime-absolute = 絶対時刻
nodes-group-tag-position = 位置・レイアウト
nodes-group-tag-colour = 色・透明度
nodes-group-tag-border = 縁取り・影
nodes-group-tag-font = フォント・拡大縮小
nodes-group-tag-transform = 変形・クリップ
nodes-group-tag-karaoke = カラオケ

nodes-choice-precision-auto = 自動（タグ別既定）
nodes-choice-precision-0 = 整数（0）
nodes-choice-precision-1 = 小数第 1 位
nodes-choice-precision-2 = 小数第 2 位
nodes-choice-precision-3 = 小数第 3 位
nodes-choice-precision-4 = 小数第 4 位
nodes-choice-precision-5 = 小数第 5 位
nodes-choice-precision-6 = 小数第 6 位

nodes-choice-unit-syl = 音節
nodes-choice-unit-line = 行
nodes-choice-unit-char = 文字
nodes-choice-unit-furi = ふりがな
nodes-choice-direction-across = 横（左から右）
nodes-choice-direction-down = 縦（上から下）
nodes-choice-shape-grid = グリッド
nodes-choice-shape-circle = 円
nodes-choice-shape-path = パス
nodes-choice-area-rectangle = 矩形
nodes-choice-area-ellipse = 楕円
nodes-choice-noise-gradient = グラデーションノイズ
nodes-choice-noise-value = バリューノイズ
nodes-choice-space-screen = スクリーン空間
nodes-choice-space-unit = 単位空間
nodes-choice-pattern-stripes = ストライプ
nodes-choice-pattern-checkers = 市松模様
nodes-choice-pattern-rings = 同心円
nodes-choice-pattern-linear = 線形グラデーション
nodes-choice-pattern-radial = 放射状グラデーション
nodes-choice-region-line = 行ボックス
nodes-choice-region-unit = 単位ボックス
nodes-choice-region-frame = フレーム全体
nodes-choice-trace-smooth = 滑らか
nodes-choice-trace-blocky = ブロック状
nodes-choice-layers-stacked = 重ね積み
nodes-choice-layers-banded = 帯別分離
nodes-choice-cells-distance = 最近点までの距離
nodes-choice-cells-edge = セル境界
nodes-choice-cells-cell = セル単位の固定値
nodes-choice-mix-mix = ブレンド
nodes-choice-mix-add = 加算
nodes-choice-mix-multiply = 乗算
nodes-choice-mix-minimum = 最小値
nodes-choice-mix-maximum = 最大値
nodes-choice-image-luma = 輝度
nodes-choice-image-alpha = アルファ
nodes-choice-image-red = 赤
nodes-choice-image-green = 緑
nodes-choice-image-blue = 青
nodes-choice-image-once = 1 回のみ
nodes-choice-image-tile = タイル敷き詰め
nodes-choice-type-number = 数値
nodes-choice-type-text = テキスト
nodes-choice-type-colour = 色
nodes-choice-type-alpha = 不透明度
nodes-choice-type-time = 時刻
nodes-choice-ease-linear = リニア
nodes-choice-ease-in = イーズイン
nodes-choice-ease-out = イーズアウト
nodes-choice-ease-in-out = イーズイン・アウト
nodes-choice-cmp-less = 未満（<）
nodes-choice-cmp-less-or-equal = 以下（≤）
nodes-choice-cmp-equal = 等しい（=）
nodes-choice-cmp-not-equal = 等しくない（≠）
nodes-choice-cmp-greater-or-equal = 以上（≥）
nodes-choice-cmp-greater = より大きい（>）
nodes-choice-calc-add = 加算（+）
nodes-choice-calc-subtract = 減算（−）
nodes-choice-calc-multiply = 乗算（×）
nodes-choice-calc-divide = 除算（÷）
nodes-choice-calc-modulo = 剰余
nodes-choice-calc-power = べき乗
nodes-choice-calc-square-root = 平方根
nodes-choice-calc-log = 自然対数
nodes-choice-calc-exp = 指数関数
nodes-choice-calc-absolute = 絶対値
nodes-choice-calc-negate = 符号反転
nodes-choice-calc-sign = 符号
nodes-choice-calc-floor = 切り捨て
nodes-choice-calc-ceil = 切り上げ
nodes-choice-calc-round = 四捨五入
nodes-choice-calc-fraction = 小数部分
nodes-choice-calc-snap = 刻み幅にスナップ
nodes-choice-calc-minimum = 最小値
nodes-choice-calc-maximum = 最大値
nodes-choice-calc-clamp = 範囲制限
nodes-choice-calc-sine = サイン
nodes-choice-calc-cosine = コサイン
nodes-choice-calc-tangent = タンジェント
nodes-choice-calc-atan2 = 角度（atan2）
nodes-choice-calc-wave-sine = サイン波
nodes-choice-calc-wave-triangle = 三角波
nodes-choice-calc-wave-square = 矩形波
nodes-choice-calc-wave-saw = のこぎり波
nodes-choice-calc-lerp = 線形補間
nodes-choice-calc-map-range = 範囲マップ
nodes-choice-calc-ease = イージング
nodes-choice-calc-distance = 2 点間の距離
nodes-choice-calc-angle = 2 点間の角度
nodes-choice-retime-line = 行全体
nodes-choice-retime-preline = 行の前
nodes-choice-retime-postline = 行の後
nodes-choice-retime-syl = 音節
nodes-choice-retime-presyl = 音節の前
nodes-choice-retime-postsyl = 音節の後
nodes-choice-retime-start2syl = 行開始から音節まで
nodes-choice-retime-syl2end = 音節から行終了まで
nodes-choice-retime-sylpct = 音節割合
nodes-choice-retime-set = 開始・終了を指定
nodes-choice-stagger-centre = 中央
nodes-choice-move-line = 行全体（\move）
nodes-choice-move-pieces = パーツ（影経路）
nodes-choice-timing-by-length = 距離比例
nodes-choice-timing-even = 均等分割
nodes-choice-combine-unite = 合体
nodes-choice-combine-subtract = 減算
nodes-choice-combine-intersect = 交差
nodes-choice-combine-exclude = 排他的論理和
nodes-choice-unit-text-stripped = プレーンテキスト
nodes-choice-unit-text-raw = タグ付きの元テキスト
nodes-choice-unit-text-none = テキストなし
nodes-choice-tag-an = 配置（\an）
nodes-choice-tag-a = 旧配置（\a）
nodes-choice-tag-pos = 位置（\pos）
nodes-choice-tag-org = 基準点（\org）
nodes-choice-tag-q = 折り返し方式（\q）
nodes-choice-tag-pbo = 描画ベースラインオフセット（\pbo）
nodes-choice-tag-c = 基本色（\c）
nodes-choice-tag-1c = 基本色（\1c）
nodes-choice-tag-2c = 補助色（\2c）
nodes-choice-tag-3c = 縁取り色（\3c）
nodes-choice-tag-4c = 影色（\4c）
nodes-choice-tag-alpha = 全体の不透明度（\alpha）
nodes-choice-tag-1a = 基本色の不透明度（\1a）
nodes-choice-tag-2a = 補助色の不透明度（\2a）
nodes-choice-tag-3a = 縁取り色の不透明度（\3a）
nodes-choice-tag-4a = 影色の不透明度（\4a）
nodes-choice-tag-fade = 詳細フェード（\fade）
nodes-choice-tag-bord = 縁取り（\bord）
nodes-choice-tag-xbord = 水平縁取り（\xbord）
nodes-choice-tag-ybord = 垂直縁取り（\ybord）
nodes-choice-tag-shad = 影の深さ（\shad）
nodes-choice-tag-xshad = 水平の影（\xshad）
nodes-choice-tag-yshad = 垂直の影（\yshad）
nodes-choice-tag-be = 輪郭ぼかし（\be）
nodes-choice-tag-blur = ガウスぼかし（\blur）
nodes-choice-tag-fn = フォント名（\fn）
nodes-choice-tag-fs = フォントサイズ（\fs）
nodes-choice-tag-fscx = 水平拡大縮小（\fscx）
nodes-choice-tag-fscy = 垂直拡大縮小（\fscy）
nodes-choice-tag-fsp = 文字間隔（\fsp）
nodes-choice-tag-b = 太字（\b）
nodes-choice-tag-i = 斜体（\i）
nodes-choice-tag-u = 下線（\u）
nodes-choice-tag-s = 取り消し線（\s）
nodes-choice-tag-fe = フォントエンコーディング（\fe）
nodes-choice-tag-r = スタイルリセット（\r）
nodes-choice-tag-fr = 回転（\fr）
nodes-choice-tag-frx = X 軸回転（\frx）
nodes-choice-tag-fry = Y 軸回転（\fry）
nodes-choice-tag-frz = Z 軸回転（\frz）
nodes-choice-tag-fax = X 軸シアー（\fax）
nodes-choice-tag-fay = Y 軸シアー（\fay）
nodes-choice-tag-clip = クリップ（\clip）
nodes-choice-tag-iclip = 反転クリップ（\iclip）
nodes-choice-tag-p = 描画スケール（\p）
nodes-choice-tag-raw = 生タグ
nodes-choice-tag-k = カラオケ（\k）
nodes-choice-tag-kf = カラオケ塗り（\kf）
nodes-choice-tag-ko = カラオケ縁取り（\ko）
nodes-choice-tag-K = カラオケ塗り（\K）
nodes-choice-tag-kt = カラオケ時刻（\kt）
nodes-choice-search-placeholder = 選択肢を検索…
nodes-choice-no-matches = 一致する選択肢がありません
nodes-field-a = A
nodes-field-accel = 加速度
nodes-field-alpha = 不透明度
nodes-field-amount = 割合
nodes-field-anchor = 基準位置
nodes-field-angle = 角度
nodes-field-area = 領域
nodes-field-b = B
nodes-field-c = C
nodes-field-cell = セル
nodes-field-code = コード
nodes-field-colour = 色
nodes-field-colours = 色一覧
nodes-field-columns = 列数
nodes-field-count = 個数
nodes-field-d = D
nodes-field-detail = 細かさ
nodes-field-direction = 方向
nodes-field-drawing = 描画
nodes-field-e = E
nodes-field-ease = イージング
nodes-field-end = 終了
nodes-field-end-offset = 終了オフセット
nodes-field-fade = フェード
nodes-field-fade-in = フェードイン
nodes-field-fade-out = フェードアウト
nodes-field-from = 開始点
nodes-field-fx = エフェクト
nodes-field-height = 高さ
nodes-field-high = 上限
nodes-field-index = インデックス
nodes-field-invert = 反転
nodes-field-jitter = 揺らぎ
nodes-field-keep-tags = タグを保持
nodes-field-kind = 種類
nodes-field-layer = レイヤー
nodes-field-layers = レイヤー構造
nodes-field-levels = 階調数
nodes-field-low = 下限
nodes-field-max = 最大
nodes-field-min = 最小
nodes-field-mode = モード
nodes-field-octaves = オクターブ
nodes-field-offset = オフセット
nodes-field-op = 演算
nodes-field-order = 順序
nodes-field-channel = チャンネル
nodes-field-file = ファイル
nodes-field-repeat = 繰り返し
nodes-field-output = 出力
nodes-field-p = 描画スケール
nodes-field-padding = 余白
nodes-field-path = パス
nodes-field-path-expression = パス式
nodes-field-per = 単位
nodes-field-period = 周期
nodes-field-point = 座標点
nodes-field-point2 = 第 2 座標点
nodes-field-precision = 小数桁数
nodes-field-progress = 進行度
nodes-field-q = 折り返し方式
nodes-field-radius = 半径
nodes-field-ratio = 比率
nodes-field-region = 範囲
nodes-field-relative = 相対
nodes-field-rotation = 回転
nodes-field-roughness = 粗さ
nodes-field-rows = 行数
nodes-field-scale = 拡大縮小
nodes-field-scope = スコープ
nodes-field-seed = シード
nodes-field-shape = 形状
nodes-field-size = サイズ
nodes-field-skip-blank = 空をスキップ
nodes-field-smoothing = 平滑化
nodes-field-space = 空間
nodes-field-spacing = 間隔
nodes-field-start = 開始
nodes-field-start-angle = 開始角度
nodes-field-start-offset = 開始オフセット
nodes-field-step = ステップ
nodes-field-strips = 帯数
nodes-field-t1 = 開始時刻
nodes-field-t2 = 終了時刻
nodes-field-tag = タグ
nodes-field-tags = タグ一覧
nodes-field-text = テキスト
nodes-field-threshold = しきい値
nodes-field-time = 時刻
nodes-field-timed = 時間指定
nodes-field-timing = タイミング
nodes-field-to = 終了点
nodes-field-tolerance = 許容誤差
nodes-field-type = 型
nodes-field-unit = 単位
nodes-field-unit-text = 単位テキスト
nodes-field-value = 値
nodes-field-values = 値一覧
nodes-field-when = 条件
nodes-field-width = 幅
nodes-field-x = X
nodes-field-y = Y

nodes-decimal-places-for-generated-tag = 生成するタグ数値の小数桁数（自動はタグ別の既定値）。

nodes-texture-levels = テクスチャ階調
nodes-each-unit-once-per-level = テクスチャの各階調について指定範囲をトレースして描画を作成します。階調 k はテクスチャがしきい値以上の領域（重ね積み）または次のしきい値未満の領域（帯別分離）を表します。面積 0 の階調は生成されません。描画座標は \an7\pos(0,0) 向けのスクリプトピクセルです。
nodes-how-many-levels = 階調数。
nodes-the-levels-colours-as-a = 各階調のグラデーション色（#RRGGBB 形式、1 色以上）。
nodes-what-area-is-traced-the = トレース対象の範囲：行ボックス、単位ボックス（いずれも余白を追加）、またはスクリプト解像度全体。
nodes-added-to-a-line-or = 行または単位ボックスの四辺に加える余白（ピクセル）。
nodes-the-sampling-grid-s-step = サンプリンググリッドの間隔（ピクセル）。
nodes-how-far-a-simplified-outline = 輪郭の単純化で許容するずれの上限（ピクセル）。
nodes-traced-outlines-or-one-rectangle = トレースした輪郭、または同階調セルの連続ごとの矩形。
nodes-each-level-on-top-of = 下の階調の上に重ねて積むか、各ピクセルを 1 階調のみに属させるかを選びます。
nodes-the-drawings-p-scale = 描画の \p スケール。
nodes-trace = トレース
nodes-where-a-texture-is-at = テクスチャがしきい値以上の領域を 1 つの描画へトレースします（描画合成、配列配置のパス、\clip タグなどに利用可能）。描画はスクリプトピクセル基準です。
nodes-the-value-from-which-the = 内側とみなすしきい値。
nodes-noise = ノイズ
nodes-seeded-noise-from-0-to = シード付きの 0〜1 ノイズ（改良グラデーションノイズまたはバリューノイズをオクターブ加算）。time に時刻を接続すると第 3 軸方向へ変化します。同じグラフシード・ノード・スコープなら、実行回数や環境によらず同じテクスチャになります。
nodes-where-the-noise-is-along = ノイズの第 3 軸上の位置（ms）。
nodes-moves-the-pattern-by-this = サンプリング前にパターンを移動するピクセル数。
nodes-improved-gradient-noise-or-value = 改良グラデーションノイズまたはバリューノイズ。
nodes-pixels-per-feature = 模様の単位サイズ（ピクセル）。
nodes-octaves-summed-1-plain-noise = 重ね合わせるオクターブ数（1 で単層ノイズ）。
nodes-each-octave-s-strength-against = 前のオクターブに対する各オクターブの強さ。
nodes-each-octave-s-frequency-against = 前のオクターブに対する各オクターブの周波数。
nodes-the-ms-one-unit-of = ノイズが 1 単位変化するのにかかる時間（ms）。
nodes-one-pattern-for-the-whole = 実行全体で 1 パターン、行ごと、単位ごと、またはパーツごとに生成します。
nodes-sample-at-script-pixels-so = スクリーン空間（パターン固定）または単位空間（単位と一緒に移動）でサンプリングします。
nodes-pattern = パターン
nodes-an-exact-pattern-from-0 = 0〜1 の幾何パターンを生成します（ストライプ、市松模様、同心円、または `from`（0）から `to`（1）への線形・放射状グラデーション）。
nodes-the-pattern = パターンの種類。
nodes-pixels-per-repeat = 1 周期あたりのピクセル数。
nodes-degrees-counter-clockwise = 反時計回りの角度（度）。
nodes-the-share-of-each-repeat = ストライプ、市松模様、同心円で値が 1 になる区間の割合。
nodes-where-a-linear-or-radial-fc616378 = 線形・放射状グラデーションが 0 になる位置（同心円の中心）。
nodes-where-a-linear-or-radial-9360ed86 = 線形・放射状グラデーションが 1 になる位置。
nodes-sample = サンプル
nodes-a-texture-s-value-at = 指定座標におけるテクスチャの値（0〜1）。
nodes-where-to-read-the-texture = テクスチャを読み取る位置（スクリプトピクセル）。
nodes-cells = セルノイズ
nodes-seeded-cell-noise-from-0 = シード付きの 0〜1 セルノイズ。各セルに 1 点ずつランダム配置し、最近点までの距離、セル境界（2 番目に近い距離との差）、またはセルごとの固定値を返します。
nodes-pixels-per-cell = 1 セルあたりのピクセル数。
nodes-how-far-each-point-may = セル中心からの最大ずれ量（0 で規則的な格子）。
nodes-the-distance-to-the-nearest = 最近点までの距離、セル境界、またはセルごとの固定値。
nodes-mix = ミックス
nodes-two-textures-combined-point-by = 2 つのテクスチャを点ごとに合成し、0〜1 に収めます（割合ブレンド、加算、乗算、最小値、最大値）。
nodes-how-much-of-b-0 = b の混合割合（0 で a、1 で b）。
nodes-adjust = 調整
nodes-a-texture-s-values-with = テクスチャの値を low〜high から 0〜1 へ再マップして範囲内に収めます。反転も指定できます。
nodes-the-value-that-becomes-0 = 0 にマップする元の値。
nodes-the-value-that-becomes-1 = 1 にマップする元の値。
nodes-turn-0-into-1-and = 0 と 1 を反転します。
nodes-image = 画像
nodes-an-image-file-beside-the = ドキュメントと同じ場所にある画像ファイルを 0〜1 でサンプリングし、ベクター描画へのトレースに使います。テンプレート行へは書き出せません。
nodes-relative-path-to-an-image = ドキュメントからの画像ファイルの相対パス。
nodes-image-size-as-a-percentage = 元ピクセルに対する画像サイズ（%）。
nodes-which-channel-of-the-image = サンプリングする画像チャンネル。
nodes-place-the-image-once-or = 画像を 1 回だけ配置するか、縦横にタイル敷き詰めするかを選びます。
nodes-textures = テクスチャ
