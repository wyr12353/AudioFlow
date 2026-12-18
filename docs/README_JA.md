<p align="center">
  <img src="./banner.jpg" alt="AudioFlow" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">
    <img src="https://img.shields.io/github/v/release/wyr12353/AudioFlow?logo=github" alt="Latest Release" />
  </a>
  <a href="https://github.com/wyr12353/AudioFlow/actions/workflows/ci.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/wyr12353/AudioFlow/ci.yml?logo=githubactions&logoColor=white&label=CI" alt="CI Status" />
  </a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078d4" alt="Platform" />
  <img src="https://img.shields.io/badge/UI-GPUI%20%2B%20gpui--kit-24C8DB" alt="GPUI" />
  <img src="https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=white" alt="Rust 2021" />
  <a href="../LICENSE">
    <img src="https://img.shields.io/badge/License-GPL--3.0-97ca00" alt="License" />
  </a>
</p>

<p align="center">
  <a href="../README.md">简体中文</a> ·
  <a href="./README_ZH_TW.md">繁體中文</a> ·
  <a href="../README_EN.md">English</a> ·
  <strong>日本語</strong> ·
  <a href="./README_KO.md">한국어</a> ·
  <a href="./README_DE.md">Deutsch</a> ·
  <a href="./README_FR.md">Français</a> ·
  <a href="./README_ES.md">Español</a>
</p>

<p align="center">
  <a href="../SUPPORTED_DEVICES.md">📋 対応機種一覧 (300+)</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 インストーラーをダウンロード</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 バグ報告・機種リクエスト</a>
</p>

# AudioFlow

**GPUI + `gpui-kit` + Rust** で構築された、軽量な **Windows GPU アクセラレーション対応の USB DAC・ポータブルアンプ・DSP イヤホン・ワイヤレスヘッドホン統合コントロールセンター**です。**v0.6.0** から、UI とデスクトップホストを Tauri + React から完全にネイティブ GPUI へ移行し、Node.js、pnpm、Web フロントエンドビルド、WebView2 は不要になりました。メーカー製の肥大化したソフトをインストールすることなく、1 つのネイティブアプリで **20 以上のブランド・300 機種以上** のハードウェア PEQ、DAC チップ設定、Bluetooth EQ、PCM サンプルレート、シーンプリセット、システム全体のソフト EQ を一元管理できます（**8 言語 UI 対応**）。

---

## 📸 スクリーンショット

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="AudioFlow デバイスダッシュボード" width="100%" />
</p>
<p align="center"><em>デバイスダッシュボード：サンプルレート / ビット深度切替、Windows 音量双方向同期、ゲイン、アンプモード、DAC フィルター、LED 制御</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="AudioFlow ハードウェア PEQ スタジオ" width="100%" /><br />
      <em>インタラクティブ PEQ スタジオ：対数周波数特性エディタ、ラウドネス補正付き A/B 比較、テストトーン、PNG 共有カード</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="AudioFlow オンライン AutoEQ ライブラリ" width="100%" /><br />
      <em>8,850+ オンライン AutoEQ ライブラリ、テキスト貼付/読込、実測 FR 自動フィッティング</em>
    </td>
  </tr>
</table>

---

## ✨ 主な機能

- **インタラクティブ・ハードウェア PEQ スタジオ**
  - 対数周波数特性グラフ：ノードをドラッグして周波数とゲインを調整、マウスホイールで Q 値変更、ダブルクリックでリセット（`PK / LSQ / HSQ / LP / HP` 対応）
  - **元に戻す / やり直し（`Ctrl+Z` / `Ctrl+Y`）**、周波数順ソート、単一バンドのリセット・空きバンドへのコピー
  - **ハードウェア複数スロット切替**：FiiO（`USER 1–3`）、Topping（`Profile 1–3`）、Airoha（`Custom 1–4`）、iBasso Family A などの内蔵スロットを直接読み書き
  - **RAM リアルタイムプレビュー + Flash 保存**、クリッピング防止の自動プリアンプ（Auto Preamp）
  - **ラウドネス補正付き A/B ブラインド比較**：音量の違いによる聴感バイアスを排除し純粋な音質変化を比較
  - **ワンクリック PNG 共有カード出力**：EQ カーブと各バンドのパラメータを美しくレイアウトして出力
- **内蔵アコースティック・テストトーンジェネレーター**
  - PEQ カード内に **サイン波スイープ（20 Hz–20 kHz）**、**ピンクノイズ**、**L/R チャンネル確認**、**逆相チェック** を内蔵
  - スイープ中はグラフ上に周波数カーソルが連動し、歯擦音や共振ピークを見つけた瞬間に **「この周波数に -3 dB ノッチを追加」** が可能
  - `-24 dBFS` の安全な初期音量と 45 ms フェードイン/アウトで耳を保護
- **オンライン AutoEQ ライブラリ（8,850 機種以上）＆ 実測 FR 自動フィット**
  - オンライン AutoEQ データベースをキャッシュしオフラインでも瞬時に検索・適用可能。`squig.link` / `Equalizer APO` `.txt` のインポート/エクスポートに完全対応
  - REW / `squig.link` の実測 CSV を読み込み、Harman IE 2019 / OE 2018 / IEF Neutral 2023 やカスタムターゲットへ自動フィッティング（偏差表示・RMSE 表示対応）
- **メーカー別 DAC / アンプ固有ハードウェア制御**
  - ゲイン（2 段階 / 3 段階）、DAC デジタルフィルター、アンプ動作モード（Class AB / Class H / 真空管 / ソリッドステート / Boost / Single-Dual DAC）、L/R バランス、マイクゲイン＆ENC ノイズ低減、LED オン/オフ
  - 機種固有機能：DRE、DEPOP、RME Crossfeed & Loudness、HPF、S/PDIF、ヘッドホン/RCA 出力切替、画面輝度、オートスタンバイなど
- **有線 + ワイヤレス マルチトランスポート対応**
  - USB HID、USB-MIDI（RME ADI-2）、USB シリアル（JDS Labs Element IV / FiiO DSP）、Classic Bluetooth SPP、Windows ネイティブ BLE GATT、パッシブ `libusb0`（Tanchjim LUNA AT / Shanling A 世代、カーネルドライバ同梱なし）に対応
- **Windows Core Audio ネイティブ制御 ＆ Equalizer APO 連携**
  - ドライバ不要で PCM フォーマット（最大 `32-bit / 384 kHz`）や既定の出力デバイスを切替、システム音量・ミュートを双方向同期
  - **DAC 専用セーフティ音量上限**：スピーカー等には影響せず、高感度イヤホンを接続した DAC のみ爆音を防止
  - **ワンクリック Equalizer APO 連携**：ハードウェア EQ 非搭載の純 DAC、Apple ドングル、オンボード音声、標準 Bluetooth ヘッドホンでも同じ 10 バンド PEQ を利用可能
- **軽量ネイティブ UX ＆ 8 言語対応**
  - ネイティブ NSIS インストーラー、非同期デバイス検出、最前面固定可能なフレームレスウィンドウ、ダーク/ライトテーマ、システムトレイメニュー、SHA-256 検証付き自動アップデート

---

## 📦 ダウンロード & ソースからのビルド

[GitHub Releases](https://github.com/wyr12353/AudioFlow/releases/latest) から最新の Windows インストーラー（`AudioFlow_x.x.x_x64-setup.exe`）をダウンロードするか、以下のコマンドでビルドしてください：

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
New-Item -ItemType Directory -Force -Path installer\out
makensis /DAPP_VERSION="0.6.0" installer\audioflow.nsi
```

---

## 🤝 謝辞 & ライセンス

- オープンなハードウェアプロトコル解析にあたり、[jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ)、[minidsp-rs](https://github.com/mrene/minidsp-rs)、[AutoEQ](https://github.com/jaakkopasanen/AutoEq) のコミュニティ資産を参考にしています。
- 本プロジェクトは [GPL-3.0](../LICENSE) ライセンスの下で公開されています。
