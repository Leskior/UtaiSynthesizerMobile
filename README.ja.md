# UtaiSynthesizerMobile

[English](README.md) · [简体中文](README.zh-CN.md) · **日本語**

[UtaiSynthesizer](https://github.com/yasoukyoku/UtaiSynthesizer) をベースにした、Android 専用の歌声合成・音声編集アプリです。対象は `arm64-v8a`、Android 7.0 以降です。Windows 版のインストーラーやポータブル版はこのリポジトリでは提供しません。

- [GitHub Releases](https://github.com/Leskior/UtaiSynthesizerMobile/releases) から Android APK を入手できます。
- アレンジ画面では、クリップをダブルタップすると、その下にピアノロールまたはノードエディターが開きます。
- モデルは別途取得します。Android では変換済みの ONNX モデルを利用し、PyTorch の重みを端末で ONNX に変換する機能はありません。
- Android 8.0 以降では実験的な RVC v2 学習（単一話者、40 kHz、768 次元、バッチサイズ 1）を利用できます。学習グラフはアプリからダウンロードします。

[Android ユーザーガイド（中国語）](docs/user-guide.zh-CN.md) · [Android ユーザーガイド（英語）](docs/user-guide.en.md) · [開発とビルド（英語）](README.md#development) · [ライセンス](LICENSE)
