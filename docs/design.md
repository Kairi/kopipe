# `kopipe` 設計・実装ドキュメント

**`kopipe`** は、macOS 向けクリップボードマネージャー **Paco (`paco.tools`)** の操作感・機能群を **Rust + GPUI** で実現し、**Atuin (`atuin.sh`)** ライクなコンテキスト付き履歴管理・将来のマシン間 E2E 同期を見据えた Linux (Wayland / Hyprland / Omarchy) 向けクリップボードツールです。

---

## 1. 確定した設計方針

- **名称**: `kopipe`（バイナリ・クレート・Omarchy プラグイン名）
- **対象プラットフォーム**: Linux (Wayland / Hyprland・Omarchy) ファースト。OS 依存部は `kopipe-core` の `trait` で抽象化し、将来 macOS 等を追加可能にする。
- **Omarchy 統合**: Rust + GPUI で本体（常駐デーモン＋ポップアップ UI）を構築。Omarchy 向けにはバー表示・状態切替・起動を担う薄い QML プラグインと Hyprland 設定・`systemd --user` ユニットを同梱。
- **プロセス構成**: 単一バイナリ `kopipe` による **デーモン＋UI 分離**（`kopipe daemon` が常駐監視・Unix Socket IPC を提供し、`kopipe ui` / `kopipe toggle` / CLI / QML プラグインが接続）。
- **クリップボード監視**: Wayland ネイティブ（`ext-data-control-v1` / `zwlr-data-control-v1`）で全 MIME を監視し、`x-kde-passwordManagerHint` を検知した場合はペイロードを読み込まず即スキップ。
- **自動ペースト**: Hyprland IPC で直前のアクティブウィンドウ `class` を判定し、ターミナルは `Ctrl+Shift+V`、通常 GUI アプリは `Ctrl+V` を自動切替して送信（アプリ別設定可）。
- **テーマ**: `~/.config/omarchy/current/theme/colors.toml` を読み込み＋ライブ追従。非 Omarchy 環境は内蔵ダーク／ライトへフォールバック。
- **UI**: `gpui-kit`（`gpui 0.3.0` + `gpui-component 1.0.0`）。Wayland `WindowKind::LayerShell`（`Layer::Overlay`）で既存タイルを崩さず中央ホバー表示。表記はシンプルな英語に統一。上部検索＆カテゴリタブ＋左リスト／右プレビューの 2 ペイン構成、キーボード完結の片手操作。
- **検索**: 通常部分一致に加え、IME オフのままローマ字入力で日本語・漢字・カタカナを検索できる **Romaji / Kanji マッチング**（`ib-matcher` / `ib-romaji`、同形異音語対応）を標準搭載。
- **データ保存 & Atuin 風 Sync 準備**:
  - v1 はローカル完結（SQLite `0600` ＋ BLAKE3 BlobStore、保持上限デフォルト 1,000 件 / 30 日、ピン＆スニペット無期限）。
  - ただし全ミューテーションを `sync_records`（`host_id`, `tag`, `idx`, `timestamp`, `payload`, tombstone）に追記する Atuin 風モデルを最初から採用し、v2 で E2E 暗号化 Sync をそのまま差し込めるようにする。

---

## 2. ワークスペース構成

- `crates/kopipe-core`: ドメインモデル、OS 抽象 trait、スニペット変数エンジン、カラー変換、Atuin 風 Record 型
- `crates/kopipe-store`: SQLite + FTS5 (`trigram`)、`sync_records` ログ、BLAKE3 BlobStore、保持 GC
- `crates/kopipe-ipc`: Unix Domain Socket IPC プロトコル
- `crates/kopipe-platform-linux`: Wayland data-control 監視＆設定、Hyprland IPC、自動ペースト、`hyprpicker` 連携、Omarchy `colors.toml` 監視
- `crates/kopipe-ui`: GPUI + `gpui-component` による 2 ペイン UI、インラインテキスト編集、Canvas 画像編集（クロップ・リサイズ・矩形ハイライト／ぼかし）
- `crates/kopipe-cli`: `kopipe` バイナリエントリポイント（`daemon`, `ui`, `toggle`, `pause`, `resume`, `search`, `stats`, `pick-color`）
- `omarchy/`: Omarchy QML プラグイン、`hyprland.conf` スニペット、`kopipe.service`、`PKGBUILD`

---

## 3. マイルストーン

- **Milestone 0**: ワークスペース初期化 ＆ `gpui` + `gpui-component` スパイク（Wayland 起動・日本語 IME 入力確認）
- **Milestone 1**: コアデーモン・Wayland 監視・SQLite/RecordStore・最小 GPUI 履歴検索＆スマート自動ペースト
- **Milestone 2**: スニペット＆カスタム変数・Atuin 風フィルタ・インラインテキスト編集
- **Milestone 3**: 最近のファイルタブ・カラーピッカー＆形式変換（HEX/RGB/HSL/OKLCH）
- **Milestone 4**: インライン画像編集（クロップ・リサイズ・矩形ハイライト／ぼかし）
- **Milestone 5 (v0.1)**: Omarchy QML バープラグイン（`bar-widget`）・`systemd --user`・Hyprland 設定・配布パッケージ
- **Milestone 6 (v0.2 — AI / MCP 統合)**: Atuin (`docs.atuin.sh/latest/ai/mcp/`) に倣った組み込み **stdio MCP サーバー**（`kopipe mcp` / `kopipe mcp --read-only` / `kopipe mcp print-config`）
  - 提供ツール案:
    - `clipboard_search`: 履歴検索（ローマ字→日本語・漢字検索、種別・アプリ・ピンフィルタ対応）
    - `clipboard_get`: 指定 ULID または最新アイテムの全文／画像（MCP `image` コンテンツブロック対応）取得
    - `clipboard_write`: テキストをクリップボードへ書き込み（任意で `source_app = "mcp-agent"` として履歴記録）
    - `snippet_list` / `snippet_save`: スニペット検索・作成
    - `clipboard_stats`: Atuin 風統計情報取得
- **Future (v1+)**: Atuin 風 E2E 暗号化 Sync、ローカル OCR、モディファイア 2 回押し、macOS バックエンド
